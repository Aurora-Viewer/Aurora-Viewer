// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, llcrashlogger/llcrashlogger.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Crash recovery, independent of the viewer's event loop and GPU.
//! Firestorm reference: llappviewer.cpp (errorCallback, marker files) and
//! llcrashlogger.cpp (recovery on the next launch). Deliberate difference:
//! a report is sent only as a public GitHub issue in the tester's name
//! (`github.rs`), with the text they can read first (`summary.rs`), and
//! asked for by default; the full diagnostics stay in the session folder.

pub mod github;
mod gpu_lost_lately;
mod gpu_pass_kept;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod mac_start;
mod native;
mod open_files;
mod os_events;
pub mod photo;
pub mod privacy;
// Bug report form (disabled, see main.rs):
// mod report;
pub(crate) mod software;
mod summary;
mod threads;
mod watchdog;
mod window;
mod windows_end;

#[cfg(test)]
pub(crate) use summary::state_value as summary_state_value;
#[cfg(test)]
pub(crate) use watchdog::{HUNG_AFTER, OPTION_WORDS, WINDOW_STATES};
pub use watchdog::{State, headless_pumped, headless_started, note as note_state, pumped, watch_window};

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_RECORD: u64 = 128 * 1024;
const MAX_TRACE: u64 = 256 * 1024;
static SESSION: OnceLock<Session> = OnceLock::new();

#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub schema: u32,
    pub pid: u32,
    pub process_started: u64,
    pub started_unix: u64,
    pub version: String,
    #[serde(default)]
    pub commit: String,
    pub profile: String,
    pub language: String,
    pub font: String,
    pub font_scale: f32,
    pub theme: crate::theme::Theme,
    pub log_path: PathBuf,
    pub demo: bool,
    #[serde(default)]
    pub os: String,
    /// The processor and its logical processors (`system_info::AtStart`),
    /// empty in a record from before it was kept.
    #[serde(default)]
    pub cpu: String,
    /// The PC's physical memory at the start, 0 when unknown or in a
    /// record from before it was kept.
    #[serde(default)]
    pub pc_ram_mb: u64,
    /// The Preferences choice of the session that crashed.
    #[serde(default)]
    pub crash_reports: crate::settings::CrashReports,
}

struct Session {
    dir: PathBuf,
    panic_file: std::fs::File,
}

/// The log has an immutable session-specific path, so a second instance or
/// an immediate restart cannot rotate it into another crash's report.
/// With that path, which the start's message box names when the viewer's own
/// log could not be opened (`app/graphics_start.rs`).
pub fn session_log() -> Option<(std::fs::File, PathBuf)> {
    let path = SESSION.get()?.dir.join("session.log");
    Some((std::fs::File::create(&path).ok()?, path))
}

fn root() -> PathBuf {
    root_for(std::env::var_os("AURORA_DEMO").is_some(), std::env::var_os("AURORA_DEMO_CRASH_DIR"))
}

fn root_for(demo: bool, demo_dir: Option<std::ffi::OsString>) -> PathBuf {
    if demo && let Some(path) = demo_dir {
        return PathBuf::from(path);
    }
    crate::logging::logs_dir()
        .join("crashes")
        .join(if demo { "demo" } else { "sessions" })
}

fn read_limited(path: &Path, limit: u64) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > limit {
        return Err(std::io::Error::other("crash file exceeds the size limit"));
    }
    let mut text = String::new();
    file.take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        return Err(std::io::Error::other("crash file grew beyond the size limit"));
    }
    Ok(text)
}

fn load(dir: &Path) -> anyhow::Result<Record> {
    let record: Record = serde_json::from_str(&read_limited(&dir.join("session.json"), MAX_RECORD)?)?;
    anyhow::ensure!(record.schema == 1, "unsupported crash session format");
    Ok(record)
}

fn save(dir: &Path, record: &Record) -> anyhow::Result<()> {
    // Rename publishes a complete snapshot, including when the viewer dies
    // midway through an update. The watcher never reads a half-written JSON.
    let pending = dir.join("session.pending");
    let mut file = std::fs::File::create(&pending)?;
    file.write_all(&serde_json::to_vec_pretty(record)?)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(pending, dir.join("session.json"))?;
    Ok(())
}

/// Internal helpers are dispatched before logging, credentials, networking,
/// or renderer initialization. They cannot recursively start another watcher.
pub fn helper() -> anyhow::Result<bool> {
    let args: Vec<_> = std::env::args_os().collect();
    let Some(index) = args.iter().position(|arg| arg == "--crash-watch" || arg == "--crash-show") else {
        return Ok(false);
    };
    let id = args.get(index + 1).ok_or_else(|| anyhow::anyhow!("missing crash session"))?;
    // a report it sends follows the viewer's proxy rule (Preferences ›
    // Network › Proxy): this process reads it for itself
    crate::proxy::install(&crate::settings::Settings::load().proxy);
    let dir = session_dir(&root(), id)?;
    let record = load(&dir)?;
    if args[index] == "--crash-watch" {
        native::watch(&dir, &record)?;
    } else {
        show_once(&dir)?;
    }
    Ok(true)
}

/// Never accept arbitrary files or paths from a command line / report: a
/// session is named by its id and looked up under the helper's own root.
/// Do not compare canonical paths instead. A viewer started from a packaged
/// (MSIX) application has its new folders stored in the package's cache,
/// while the root they appear in keeps its ordinary location: the canonical
/// parent of a session is then not the canonical root.
fn session_dir(root: &Path, id: &std::ffi::OsStr) -> anyhow::Result<PathBuf> {
    let id = uuid::Uuid::parse_str(&id.to_string_lossy()).map_err(|_| anyhow::anyhow!("invalid session id"))?;
    let dir = root.join(id.to_string());
    // A link under that name would lead out of the root.
    anyhow::ensure!(
        dir.symlink_metadata().is_ok_and(|entry| entry.is_dir()),
        "invalid crash session directory"
    );
    // Where the folder is really stored: the file manager opened from the
    // window is not redirected like this process and needs that location.
    Ok(dir.canonicalize()?)
}

fn helper_command(dir: &Path, mode: &str, demo: bool) -> std::io::Result<std::process::Command> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    let (Some(session_root), Some(id)) = (dir.parent(), dir.file_name()) else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    let session_root = std::path::absolute(session_root)?;
    command.arg(mode).arg(id);
    // An inherited installation working directory would block the updater's
    // directory swap on Windows, even after the viewer itself has exited.
    command.current_dir(&session_root);
    if demo {
        // The helper's working directory differs from the viewer's: a
        // relative AURORA_DEMO_CRASH_DIR would name another folder there.
        command.env("AURORA_DEMO_CRASH_DIR", &session_root);
    }
    Ok(command)
}

fn spawn_helper(dir: &Path, mode: &str) -> std::io::Result<std::process::Child> {
    let mut command = helper_command(dir, mode, std::env::var_os("AURORA_DEMO").is_some())?;
    if let Some(title) = &crate::cli::get().title {
        command.arg("--title").arg(title);
    }
    if let Some(fps) = crate::cli::get().fps_limit {
        command.arg("--fps-limit").arg(fps.to_string());
    }
    command
        .env_remove("AURORA_DEMO_CRASH")
        .env_remove("AURORA_CAPTURE")
        .env_remove("AURORA_CAPTURE_EXIT");
    // the crash window of a test comes no more in front than the test's own
    // (its capture's variable is gone from here)
    if crate::window_show::leaves_front() {
        command.env(crate::window_show::NO_FOCUS, "1");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    aurora_child::spawn(&mut command)
}

/// Best effort: failure to start crash recovery must not prevent startup.
pub fn start() {
    if let Err(error) = start_inner() {
        eprintln!("cannot start crash recovery: {error}");
    }
}

fn start_inner() -> anyhow::Result<()> {
    // the census of open files at a GPU loss needs its directory opened
    // while descriptors are still free (open_files.rs, #2970)
    open_files::prime();
    std::fs::create_dir_all(root())?;
    recover();
    let settings = crate::settings::Settings::load();
    crate::language_file::select(&settings.language, settings.custom_language);
    let dir = root().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir)?;
    let machine = crate::system_info::at_start();
    let record = Record {
        schema: 1,
        pid: std::process::id(),
        process_started: native::current_process_started(),
        started_unix: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
        version: aurora_version::version().to_owned(),
        commit: aurora_version::commit().to_owned(),
        profile: env!("AURORA_BUILD_PROFILE").to_owned(),
        language: aurora_i18n::language().into(),
        font: settings.font,
        font_scale: settings.font_scale,
        theme: crate::ui::skin::recovery_theme(),
        log_path: crate::logging::log_path(),
        demo: std::env::var_os("AURORA_DEMO").is_some(),
        os: format!(
            "{} ({}, {})",
            sysinfo::System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into()),
            sysinfo::System::kernel_version().unwrap_or_default(),
            std::env::consts::ARCH
        ),
        cpu: machine.cpu,
        pc_ram_mb: machine.ram_mb,
        crash_reports: settings.crash_reports,
    };
    save(&dir, &record)?;
    if record.demo && crate::cli::get().title.as_deref().is_some_and(crate::cli::automation_title) {
        // best effort: without it a forced kill is reported like any other
        let _ = std::fs::write(dir.join(AUTOMATION), []);
    }
    let panic_file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("panic.txt"))?;
    native::install(&dir)?;
    watchdog::start(&dir);
    let _ = SESSION.set(Session {
        dir: dir.clone(),
        panic_file,
    });
    // the driver's fault report (aurora-render gpu_diagnostics): written
    // when a device opens and once read after the first loss
    aurora_render::gpu_diagnostics::set_sink(|report, private| {
        save_gpu_fault(report);
        if !private.is_empty()
            && let Some(session) = SESSION.get()
        {
            let _ = std::fs::write(session.dir.join(GPU_FAULT_PRIVATE), private);
        }
    });
    // the pass markers of the losses after it, and what the next starts
    // must know of a loss
    aurora_render::gpu_diagnostics::set_loss_sink(|note| match note {
        aurora_render::gpu_diagnostics::LossNote::Later => save_later_loss(),
        aurora_render::gpu_diagnostics::LossNote::Remember(what) => gpu_lost_lately::remember(what),
    });
    gpu_lost_lately::at_start();
    if record.demo && std::env::var("AURORA_DEMO_CRASH").as_deref() == Ok("recovery") {
        return Ok(());
    }
    #[cfg(windows)]
    if !crate::cli::get().headless {
        let mut child = spawn_helper(&dir, "--crash-watch")?;
        // The child must hold a process handle before a very early crash.
        // A bounded handshake also avoids losing crashes to PID reuse.
        let deadline = Instant::now() + Duration::from_secs(3);
        while !dir.join("watching").exists() && Instant::now() < deadline {
            if child.try_wait()?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    note_vulkan_layers(&dir);
    Ok(())
}

/// Loader-enumerated and known-eligible Vulkan layers are recorded on a
/// worker. Installed enumeration is available even before instance creation.
fn note_vulkan_layers(dir: &Path) {
    let dir = dir.to_owned();
    let spawned = std::thread::Builder::new().name("aurora-crash-facts".into()).spawn(move || {
        let names = aurora_render::vulkan_layers::loaded_names();
        let eligible = aurora_render::vulkan_layers::eligible_known_names(
            &names,
            |variable| std::env::var_os(variable).is_some(),
            std::env::var("VK_LOADER_LAYERS_DISABLE").ok().as_deref(),
        );
        if !names.is_empty() {
            let _ = std::fs::write(dir.join("vulkan-layers.txt"), names.join(","));
            let _ = std::fs::write(dir.join("vulkan-layers-eligible.txt"), eligible.join(","));
        }
    });
    if let Err(error) = spawned {
        eprintln!("the Vulkan layers are not noted for a crash report: {error}");
    }
}

pub fn update(theme: &crate::theme::Theme, settings: &crate::settings::Settings) {
    if let Some(session) = SESSION.get()
        && let Ok(mut record) = load(&session.dir)
    {
        record.theme = theme.clone();
        record.language = aurora_i18n::language().into();
        record.font.clone_from(&settings.font);
        record.font_scale = settings.font_scale;
        record.crash_reports = settings.crash_reports;
        if let Err(error) = save(&session.dir, &record) {
            log::warn!("cannot update crash session: {error}");
        }
    }
}

pub fn panic(info: &std::panic::PanicHookInfo<'_>, trace: &std::backtrace::Backtrace) {
    if let Some(session) = SESSION.get() {
        let mut file = &session.panic_file;
        // A line of the message that reads like a part of the stack is
        // indented, so the summary reads the stack written below it.
        let message = summary::quoted_message(&info.to_string());
        let _ = writeln!(file, "Rust panic: {message}\n{trace}");
        // A release build has no debug info for the trace above to resolve.
        native::write_stack(&mut file);
        let _ = file.sync_all();
        threads::on_panic(&session.dir);
    }
}

/// An allocation the allocator could not give, even after `waited_ms`
/// (allocator/refused.rs): recorded with its stack before the standard
/// library aborts. Allocates nothing. Threads refused together give up
/// together: while one writes, another waits for it up to `give_way`, or its
/// abort would cut that record short. Returns whether it did.
#[cold]
pub fn out_of_memory(size: usize, waited_ms: u32, give_way: Duration) -> bool {
    static WRITING: AtomicBool = AtomicBool::new(false);
    if !WRITING.swap(true, Ordering::Acquire) {
        native::out_of_memory(size, waited_ms);
        WRITING.store(false, Ordering::Release);
        return false;
    }
    let since = std::time::Instant::now();
    while WRITING.load(Ordering::Acquire) && since.elapsed() < give_way {
        std::thread::sleep(Duration::from_millis(10));
    }
    !give_way.is_zero()
}

/// The renderer was dropped and its driver is being unloaded: a fatal
/// signal the driver gave a handler of its own comes back to the crash
/// handler before that handler's code is gone (crash/linux.rs).
#[cfg(target_os = "linux")]
pub fn renderer_dropped() {
    native::reclaim();
}

/// The long-lived thread whose panic means the session cannot go on
/// (`threads.rs`): the app ends the session when it sees one.
pub fn thread_died() -> Option<&'static str> {
    threads::died()
}

pub fn finished(success: bool) {
    report_loss_only_the_renderer_saw();
    if let Some(session) = SESSION.get() {
        end_session(&session.dir, success, GPU_LOST.get().map(Vec::as_slice));
    }
}

/// A loss only the renderer saw, after the last frame (while the close
/// waits, or as the renderer is let go of): reported as the loss it is, not
/// as a clean close the next start deletes. A loss of a renderer replaced
/// since is not this one (`aurora_render::loss_details`). Once more at the
/// end of `main` ([`end_process`]), for a loss recorded after [`finished`]
/// marked the session: its `failed` marker outweighs `normal`.
fn report_loss_only_the_renderer_saw() {
    if GPU_LOST.get().is_none() && aurora_render::loss_details().is_some() {
        // it begins a run of its own unless the viewer saw a loss within
        // `LOSS_CHAIN_S` before it: an earlier run's state is not its own,
        // and the report takes `alive.txt`, the state at the end, instead
        let last = LAST_LOSS_SEEN.lock().ok().and_then(|last| *last);
        if !in_the_same_run(last, std::time::Instant::now()) {
            forget_state_at_loss();
        }
        gpu_lost();
    }
}

/// The session's end marker. A device lost for good ends it as failed
/// whatever the event loop returned, with the loss marked again: when the
/// loss came from running out of open files (#2970), the markers written
/// at the loss failed, and only `normal` would have reached the disk, a
/// clean close whose folder the next start deletes.
fn end_session(dir: &Path, success: bool, gpu_lost: Option<&[u8]>) {
    if let Some(when) = gpu_lost {
        write_gpu_lost(dir, when);
        return;
    }
    let marker = if success { "normal" } else { "failed" };
    let _ = std::fs::write(dir.join(marker), []);
}

pub fn failure(message: &str) {
    if let Some(session) = SESSION.get() {
        let _ = std::fs::write(session.dir.join("failure.txt"), message);
        let _ = std::fs::write(session.dir.join("failed"), []);
    }
}

/// The text of `failure.txt` for a window the driver kept refusing.
const WINDOW_REFUSED: &str = "The graphics driver refused to show the window again.";

/// The same for a window whose surface the driver refused until it was given
/// up (app.rs): reported under its own title.
pub fn window_refused() {
    failure(WINDOW_REFUSED);
}

/// Whether the session of `dir` ended on a window given up
/// ([`window_refused`]): an allocation that failed in it was handled.
fn ended_window_refused(dir: &Path) -> bool {
    read_limited(&dir.join("failure.txt"), MAX_TRACE).is_ok_and(|text| text.trim() == WINDOW_REFUSED)
}

/// The GPU has kept a frame for `seconds` while the window still answers:
/// `gpu-stall.txt` (with the render thread's stack on Windows and Linux), so a
/// session ended now is reported as such. [`gpu_answered`] takes it back.
/// `setup`: the render thread's setup inside the hold, named in the file
/// ([`watchdog::stall_header`]); `software`: a software renderer was drawing.
pub fn gpu_stalled(seconds: u64, setup: Option<&str>, software: bool) {
    CARD_TROUBLED.store(true, Ordering::Relaxed);
    if let Some(session) = SESSION.get() {
        note_trouble(&session.dir);
        watchdog::save_gpu_stall(&session.dir, &watchdog::stall_header(seconds, setup, software));
    }
}

/// The GPU device is lost for good (app/gpu_stall.rs): the session, which
/// ends now, is reported as such, with the safe graphics offered next.
pub fn gpu_lost() {
    gpu_loss_snapshot();
    mark_gpu_lost(b"");
}

/// The app's state at the GPU loss that began a run of losses (losses
/// less than [`LOSS_CHAIN_S`] apart, app/gpu_recovery.rs). A recovery
/// notes the new renderer's state from then on, the safe graphics level
/// included, so `alive.txt` ends as the last loss of the run saw it, not
/// the first; the report says what was on at the first (#2968).
pub const STATE_AT_LOSS: &str = "state-at-loss.txt";

/// Losses this close to the next one belong to the same end of the
/// session: the recovery counts them together over the same span
/// (`LOSS_SPAN`, app/gpu_recovery.rs), and the report names the first.
pub(crate) const LOSS_CHAIN_S: i64 = 5 * 60;

/// Keeps `state` as the state at the loss that begins a run of losses
/// ([`STATE_AT_LOSS`]), in place of an earlier run's.
pub fn note_state_at_loss(state: &State) {
    if let Some(session) = SESSION.get() {
        write_state_at_loss(&session.dir, state);
        photo::keep_at_loss(&session.dir, unix_now());
    }
}

/// A loss began a run with no state noted yet: an earlier run's is not
/// this one's.
pub fn forget_state_at_loss() {
    if let Some(session) = SESSION.get() {
        let _ = std::fs::remove_file(session.dir.join(STATE_AT_LOSS));
        photo::keep_at_loss(&session.dir, unix_now());
    }
}

/// Now, in Unix seconds, as the session's files date things.
fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn write_state_at_loss(dir: &Path, state: &State) {
    let mut text = String::new();
    state.lines(&mut text);
    // an earlier run's goes first: a write that fails (out of open files,
    // #2970) must not leave it to be reported as this run's
    let _ = std::fs::remove_file(dir.join(STATE_AT_LOSS));
    // written apart then renamed, as `alive.txt`
    let pending = dir.join("state-at-loss.pending");
    if std::fs::write(&pending, text).is_ok() {
        let _ = std::fs::rename(pending, dir.join(STATE_AT_LOSS));
    }
}

/// The viewer noticed a device loss (app/gpu_stall.rs), once per loss: an
/// open-file limit reached looks like video memory out (#2970), so the
/// log says what held the descriptors, for the crash report.
pub fn open_files_at_loss() {
    CARD_TROUBLED.store(true, Ordering::Relaxed);
    if let Ok(mut last) = LAST_LOSS_SEEN.lock() {
        *last = Some(std::time::Instant::now());
    }
    open_files::log_at_loss();
}

/// When the viewer last saw a loss ([`open_files_at_loss`]).
static LAST_LOSS_SEEN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// A loss at `now` belongs to the run of the loss the viewer last saw, at
/// `last`: within [`LOSS_CHAIN_S`] of it, as the recovery counts a run
/// (`begins_run`, app/gpu_recovery.rs).
fn in_the_same_run(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    let span = std::time::Duration::from_secs(LOSS_CHAIN_S.unsigned_abs());
    last.is_some_and(|at| now.saturating_duration_since(at) <= span)
}

/// The renderer reported a confirmed device loss, including one the viewer
/// may recover from. Keep only the first loss snapshot for this session.
pub fn gpu_loss_snapshot() {
    crate::overlay_hooks::loss_snapshot();
    // the fault report as it stands: pending if the driver has not given
    // it yet, which its reader writes over once it has
    if let Some(report) = aurora_render::gpu_diagnostics::first_loss() {
        save_gpu_fault(&report);
    }
    save_later_loss();
}

/// The public part of the driver's fault report, numbers only
/// (`Report::encode_public`), read back into the crash report's row.
pub(crate) const GPU_FAULT: &str = "gpu-fault.txt";
/// [`GPU_FAULT`] being written, before it is renamed over it.
const GPU_FAULT_PENDING: &str = "gpu-fault.pending";

/// The pass markers of a later loss of the session
/// (`LaterLoss::encode_public`), beside the first one's report.
pub(crate) const GPU_FAULT_LATER: &str = "gpu-fault-later.txt";

/// Its addresses and the driver's texts: kept on the PC, never read into
/// the crash report.
const GPU_FAULT_PRIVATE: &str = "gpu-device-fault-private.txt";

fn save_gpu_fault(report: &aurora_render::gpu_diagnostics::Report) {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_write) = WRITE.lock() else {
        return;
    };
    // the newest after the lock: a snapshot taken while the report was
    // pending never writes over the report read since
    let newest = aurora_render::gpu_diagnostics::first_loss();
    let report = newest.as_ref().unwrap_or(report);
    if let Some(session) = SESSION.get() {
        write_loss(&session.dir, GPU_FAULT_PENDING, GPU_FAULT, &report.encode_public());
    }
}

/// Writes `text` beside `name`, then renames it over it (as `save`): a
/// failed write leaves the one before it whole. Not when `name` says the
/// same already: every later loss saves them all again, and the time of the
/// file is that of its own loss (gpu_pass_kept.rs), which the driver's
/// report, added to the first one whenever the driver gives it, leaves too,
/// and so does the pass of a later one, read after it.
fn write_loss(dir: &Path, pending: &str, name: &str, text: &str) {
    use aurora_render::gpu_diagnostics::{LaterLoss, Report};
    let (pending, path) = (dir.join(pending), dir.join(name));
    let written = read_limited(&path, 256).ok();
    if written.as_deref() == Some(text) {
        return;
    }
    let same_loss = |written: &String| match LaterLoss::decode_public(written) {
        Some(later) => LaterLoss::decode_public(text).is_some_and(|new| new.same_loss(&later)),
        None => Report::decode_public(written).is_some_and(|first| first.after_loss()),
    };
    let lost_at = written
        .filter(same_loss)
        .and_then(|_| std::fs::metadata(&path).ok()?.modified().ok());
    if std::fs::write(&pending, text).is_ok() {
        if let Some(at) = lost_at
            && let Ok(file) = std::fs::File::options().write(true).open(&pending)
        {
            let _ = file.set_modified(at);
        }
        let _ = std::fs::rename(pending, path);
    }
}

/// The later loss on record, if any: written by the snapshot at the loss
/// (not read yet) and by the reader once it is, the newest after the lock.
fn save_later_loss() {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_write) = WRITE.lock() else {
        return;
    };
    if let (Some(later), Some(session)) = (aurora_render::gpu_diagnostics::later_loss(), SESSION.get()) {
        write_loss(&session.dir, "gpu-fault-later.pending", GPU_FAULT_LATER, &later.encode_public());
    }
}

#[cfg(windows)]
pub(crate) fn overlay_hooks_at_loss(files: &[&str]) {
    if let Some(session) = SESSION.get() {
        write_first_overlay_loss_snapshot(&session.dir, files);
    }
}

#[cfg(any(windows, test))]
fn write_first_overlay_loss_snapshot(dir: &Path, files: &[&str]) {
    let known: Vec<_> = files
        .iter()
        .filter(|file| crate::overlay_hooks::known(file).is_some())
        .copied()
        .collect();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("overlay-hooks-loss.txt"))
    {
        let _ = file.write_all(known.join("\n").as_bytes());
    }
}

/// A GPU device loss the viewer recovered from (app/gpu_recovery.rs), `ms`
/// to its new window and renderer, `safe` with the safe graphics level: one
/// line each in `gpu-recoveries.txt`, which the session's report counts if
/// it ends badly later. The session goes on: nothing marks it failed.
pub fn gpu_recovered(ms: u128, safe: bool) {
    use std::io::Write;
    CARD_TROUBLED.store(true, Ordering::Relaxed);
    let Some(session) = SESSION.get() else {
        return;
    };
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(session.dir.join("gpu-recoveries.txt"));
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{unix} {ms} {}", if safe { "safe" } else { "same" });
    }
}

/// Why a new renderer could not be made after a GPU device loss, or without
/// the VR runtime (app/gpu_recovery.rs `open_renderer_after_loss`). The
/// report names these and nothing else: the error's own text, which may hold
/// a card's name or a path, stays in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartFailure {
    /// The new window could not be created.
    Window,
    /// The new device was lost while the renderer started.
    DeviceLost,
    /// The renderer's start panicked on the new device.
    Panicked,
    /// No card opened (`RenderError::NoAdapter`).
    NoAdapter,
    /// The card refused the device (`RenderError::Device`).
    Device,
    /// The window's surface was refused (`RenderError::Surface`).
    Surface,
    /// The card's video memory was full (`RenderError::VideoMemoryFull`).
    VideoMemoryFull,
    /// Every card failed and one lacks a feature (`RenderError::Lacks`).
    Lacks,
}

impl RestartFailure {
    pub(crate) const ALL: [Self; 8] = [
        Self::Window,
        Self::DeviceLost,
        Self::Panicked,
        Self::NoAdapter,
        Self::Device,
        Self::Surface,
        Self::VideoMemoryFull,
        Self::Lacks,
    ];

    /// The word of `gpu-restart-failed.txt`.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::DeviceLost => "device-lost",
            Self::Panicked => "panicked",
            Self::NoAdapter => "no-adapter",
            Self::Device => "device",
            Self::Surface => "surface",
            Self::VideoMemoryFull => "memory-full",
            Self::Lacks => "lacks",
        }
    }

    /// What the report says.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Window => "no new window",
            Self::DeviceLost => "the new device was lost while the renderer started",
            Self::Panicked => "the renderer's start panicked on the new device",
            Self::NoAdapter => "no card opened",
            Self::Device => "the card refused the device",
            Self::Surface => "the window's surface was refused",
            Self::VideoMemoryFull => "video memory full",
            Self::Lacks => "every card failed, one lacking a feature",
        }
    }
}

/// A start of the new renderer that failed (app/gpu_recovery.rs): one line
/// each in `gpu-restart-failed.txt`, `<unix> <word> again|end`, which the
/// session's report names. `gave_up`: no other start follows (`end`), the
/// viewer closes; else the renderer is to be started once more (`again`),
/// and `gpu_restart_retried` says when that start began. Without the line a
/// report says a loss and no recovery, never that one was tried nor how it
/// failed.
pub fn gpu_restart_failed(why: RestartFailure, gave_up: bool) {
    restart_line(format_args!("{} {}", why.word(), if gave_up { "end" } else { "again" }));
}

/// The start that follows a failed one begins (app/gpu_recovery.rs, after
/// its wait): a `<unix> retry` line in `gpu-restart-failed.txt`. Without it
/// the report of a session that ended during the wait would say the
/// renderer was started again.
pub fn gpu_restart_retried() {
    restart_line(format_args!("retry"));
}

/// One line of `gpu-restart-failed.txt`, after the time.
fn restart_line(rest: std::fmt::Arguments) {
    use std::io::Write;
    let Some(session) = SESSION.get() else {
        return;
    };
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(session.dir.join("gpu-restart-failed.txt"));
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{unix} {rest}");
    }
}

/// The text of `gpu-lost.txt` for a device lost before the first frame.
const GPU_LOST_AT_START: &str = "start";

/// The same before the first frame (app.rs): reported under its own title,
/// apart from the driver resets of a running session.
pub fn gpu_lost_at_start() {
    open_files_at_loss();
    gpu_loss_snapshot();
    mark_gpu_lost(GPU_LOST_AT_START.as_bytes());
}

/// The device was lost for good, with the text of `gpu-lost.txt`: kept in
/// memory as well, for [`finished`] to write again ([`end_session`]).
static GPU_LOST: OnceLock<Vec<u8>> = OnceLock::new();

/// The graphics card was lost in this process, recovered or not (a new
/// renderer's start that panicked included, [`new_device_lost`]), or held a
/// frame long enough to be recorded ([`gpu_stalled`], answered since or
/// not), or the viewer closes while it is stalled or lost
/// ([`closing_on_card_trouble`]): [`end_process`] then ends the process at
/// once on Windows too.
static CARD_TROUBLED: AtomicBool = AtomicBool::new(false);

/// The viewer closes because the graphics card is stalled or lost, or
/// because no renderer could be made again without the VR runtime's device
/// (app/gpu_stall.rs), whether or not a loss was recorded first: the end of
/// `main` skips the libraries' exit ([`end_process`]).
pub fn closing_on_card_trouble() {
    CARD_TROUBLED.store(true, Ordering::Relaxed);
}

/// A new renderer's device was lost while it started, and the start is made
/// again (app/gpu_recovery.rs): a start that panicked may have no loss on
/// record (`aurora_render::ever_lost`), and a reopen without the VR runtime
/// that then succeeds records no recovery, so the card is marked here.
pub fn new_device_lost() {
    CARD_TROUBLED.store(true, Ordering::Relaxed);
}

fn mark_gpu_lost(when: &[u8]) {
    CARD_TROUBLED.store(true, Ordering::Relaxed);
    let _ = GPU_LOST.set(when.to_vec());
    if let Some(session) = SESSION.get() {
        write_gpu_lost(&session.dir, when);
    }
}

fn write_gpu_lost(dir: &Path, when: &[u8]) {
    let _ = std::fs::write(dir.join("gpu-lost.txt"), when);
    let _ = std::fs::write(dir.join("failed"), []);
    ending_in_gpu_trouble(dir);
}

/// In the session folder while the photo window's "Photo quality" holds
/// every graphics setting at its maximum (app/snapshot.rs).
const PHOTO_QUALITY_ON: &str = "photo-quality";
/// Left in the crash root when a session ended badly with it on: the next
/// launch turns the switch off once ([`take_photo_quality_crash`]). A modest
/// PC that crashes or freezes with the boost would otherwise do it again at
/// every opening of the photo window, and the switch is only in there.
const PHOTO_QUALITY_CRASH: &str = "photo-quality-crash";

/// The photo quality raises the graphics (`on`) or gives the user's back.
pub fn photo_quality(on: bool) {
    if let Some(session) = SESSION.get() {
        let path = session.dir.join(PHOTO_QUALITY_ON);
        if on {
            let _ = std::fs::write(path, []);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn note_photo_quality(dir: &Path) {
    if dir.join(PHOTO_QUALITY_ON).exists()
        && let Some(root) = dir.parent()
    {
        let _ = std::fs::write(root.join(PHOTO_QUALITY_CRASH), []);
    }
}

/// The last session that ended badly had the photo quality on: true once,
/// then the mark is gone. Read after [`start`], like [`take_gpu_trouble`].
pub fn take_photo_quality_crash() -> bool {
    std::fs::remove_file(root().join(PHOTO_QUALITY_CRASH)).is_ok()
}

/// In the session folder while a renderer opens the graphics card
/// through the VR runtime (`aurora_render::start_progress::on_vr_step`,
/// app/vr_start.rs).
const VR_START_ON: &str = "vr-start";
/// Left in the crash root when a session ended there: the next launch
/// starts without VR once ([`take_vr_start_crash`]). A runtime or a driver
/// layer that crashes as it opens the card (SteamVR's `amdlvr64`, #6217)
/// does it at every start, before the window shows, and Preferences is
/// then out of reach.
const VR_START_CRASH: &str = "vr-start-crash";

/// A renderer opens the card through the VR runtime (`on`), or that is
/// over, opened or not.
pub fn vr_start(on: bool) {
    if let Some(session) = SESSION.get() {
        let path = session.dir.join(VR_START_ON);
        if on {
            let _ = std::fs::write(path, []);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Once per session: the Windows watcher and the next start may both look
/// at it, and only the one that moves the step's mark out writes the
/// crash's, or a start that used it would be followed by another. One
/// rename, so a start that looks meanwhile always finds one of the two.
fn note_vr_start(dir: &Path) {
    if let Some(root) = dir.parent() {
        let _ = std::fs::rename(dir.join(VR_START_ON), root.join(VR_START_CRASH));
    }
}

/// The last session that ended badly ended while the VR runtime opened the
/// card: true once, then the mark is gone. Read after [`start`] and before
/// the first renderer.
pub fn take_vr_start_crash() -> bool {
    std::fs::remove_file(root().join(VR_START_CRASH)).is_ok()
}

/// A known overlay hook arrived in the process (overlay_hooks.rs): its file
/// name goes to `overlay-hooks.txt`, so the report names it however long
/// ago it came (the log's tail may no longer hold its line).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn overlay_hook(file: &str) {
    if let Some(session) = SESSION.get()
        && let Ok(mut out) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(session.dir.join("overlay-hooks.txt"))
    {
        let _ = writeln!(out, "{file}");
    }
}

/// The user closed the viewer from the notice while the GPU did not answer:
/// the session is reported even though it ends through the usual way out.
pub fn gpu_closed() {
    if let Some(session) = SESSION.get() {
        let _ = std::fs::write(session.dir.join("failed"), []);
        ending_in_gpu_trouble(&session.dir);
    }
}

pub fn gpu_answered() {
    // first, so that a stall's stacks still being read do not bring the
    // file back once it is removed
    #[cfg(target_os = "linux")]
    watchdog::gpu_answered();
    if let Some(session) = SESSION.get() {
        let _ = std::fs::remove_file(session.dir.join("gpu-stall.txt"));
    }
}

/// Left in the crash root when a session ended with the GPU in trouble
/// (stalled, lost, or the window frozen): the next launch offers the safe
/// graphics once ([`take_gpu_trouble`]).
const GPU_TROUBLE: &str = "gpu-trouble";

fn gpu_trouble(dir: &Path) -> bool {
    ["gpu-stall.txt", "gpu-lost.txt", "freeze.txt"]
        .iter()
        .any(|name| dir.join(name).exists())
        || summary::device_lost(dir)
}

fn note_gpu_trouble(dir: &Path) {
    if gpu_trouble(dir)
        && let Some(root) = dir.parent()
    {
        let _ = std::fs::write(root.join(GPU_TROUBLE), []);
    }
}

/// The session ends now with the GPU in trouble. On Windows its watcher
/// marks it once the viewer is gone ([`preserve`], which also leaves out a
/// session Windows itself ended); elsewhere no watcher outlives the viewer
/// (crash/native.rs), so the session marks itself.
fn ending_in_gpu_trouble(dir: &Path) {
    #[cfg(not(windows))]
    note_gpu_trouble(dir);
    #[cfg(windows)]
    let _ = dir;
}

/// The last session that ended badly had the GPU in trouble: true once,
/// then the mark is gone. Read after [`start`], which marks a session
/// whose watcher died with it.
pub fn take_gpu_trouble() -> bool {
    std::fs::remove_file(root().join(GPU_TROUBLE)).is_ok()
}

/// How long the watcher of a viewer an update started waits for the
/// update's helper to say it rolled the update back.
#[cfg(windows)]
const UPDATE_ROLLBACK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// A viewer an update's helper ended itself, when no first frame came within
/// its wait: the helper then restores the previous version, which says that
/// the update did not complete. That is no crash: nothing is reported. Only
/// the helper's own end (`TerminateProcess` leaves exit code 1), with no
/// record of the viewer's own ([`own_record`]), and `ended` (the helper's rollback
/// note, `aurora_updater::install::ended_by_update`). The "ended from
/// outside, window never shown, 90 s" reports were these. Windows only, as
/// the helper is; the tests run it everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
fn ended_by_update(dir: &Path, exit_code: u32, ended: impl FnOnce() -> bool) -> bool {
    exit_code == 1 && !own_record(dir) && ended()
}

/// Left in the session of an offline demo started for an automated test (a
/// title with the [`crate::cli::AUTOMATION_TAG`], docs/TESTING.md): the watcher then reads
/// the viewer's forced end as the test's own ([`killed_by_test_harness`]).
const AUTOMATION: &str = "automation";

/// A demo viewer of an automated test that the harness ended from outside
/// (`Stop-Process`, `Process.Kill`: `TerminateProcess` leaves 0xFFFFFFFF, and
/// `taskkill /F` 1) is no crash: its report would only be a window for each
/// test run. Only when nothing says the viewer itself had a problem
/// ([`healthy_until_ended`]): a crash's exception code, a panic, a GPU stall,
/// a freeze or a window that never answered stay reported.
/// A viewer that is not an automated test keeps its report, whoever ended it.
#[cfg_attr(not(windows), allow(dead_code))]
fn killed_by_test_harness(dir: &Path, exit_code: u32) -> bool {
    matches!(exit_code, 1 | 0xFFFF_FFFF) && dir.join(AUTOMATION).exists() && healthy_until_ended(dir)
}

/// Claims a session the watcher keeps from the reports
/// ([`killed_by_test_harness`]) before it removes it. The next start's
/// recovery claims a session it shows the same way, with
/// `recovery-attempted` created only if absent ([`recover_in`]): whichever
/// comes first owns the session. Another viewer started meanwhile with the
/// same crash root then never shows a window for a test's own end, nor a
/// window whose files are removed under it. `AlreadyExists` when the
/// recovery came first: the session is left to it. Any other error (the
/// claim cannot be written) hands nobody the session: the watcher then
/// reports it as it would without the tag.
#[cfg_attr(not(windows), allow(dead_code))]
fn claim_quiet_end(dir: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("recovery-attempted"))
        .map(drop)
}

/// Removes a session [`claim_quiet_end`] claimed, so that no recovery can
/// take it while it goes: first moved aside under another name in the crash
/// root, so a recovery that read it before the claim finds nothing left at
/// the path it holds (no marker to create, no note or window to write);
/// then its record (`session.json`) goes, before the claim it holds is
/// removed with the rest, so a recovery reading the root meanwhile never
/// loads it; a record that cannot be removed keeps the claim, as below. A
/// session that cannot be moved (an antivirus, the search
/// indexer or an Explorer window holding it open) keeps its folder and its
/// claim for good: only its record and its other files go. A recovery that
/// read it before the claim then still finds `recovery-attempted` there and
/// shows nothing, and what is left is a folder holding one empty file.
#[cfg_attr(not(windows), allow(dead_code))]
fn remove_quiet_end(dir: &Path) {
    remove_quiet_end_with(dir, |from, to| std::fs::rename(from, to));
}

#[cfg_attr(not(windows), allow(dead_code))]
fn remove_quiet_end_with(dir: &Path, rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>) {
    let aside = dir.with_extension("removing");
    let moved = rename(dir, &aside).is_ok();
    let dir = if moved { aside } else { dir.to_owned() };
    let record_gone = match std::fs::remove_file(dir.join("session.json")) {
        Ok(()) => true,
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    if moved && record_gone {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name() == "recovery-attempted" {
            continue;
        }
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// What a GPU loss leaves in the session, from its first moment on, even
/// empty: the first loss's overlay snapshot (`overlay-hooks-loss.txt`)
/// and the state that began a run of losses ([`STATE_AT_LOSS`]), both written
/// before any recovery; a loss for good (`gpu-lost.txt`, with `failed`); a
/// recovery that succeeded (`gpu-recoveries.txt`) or a restart that failed
/// (`gpu-restart-failed.txt`). Not `gpu-fault.txt` by itself: every device
/// that opens writes it; [`healthy_until_ended`] reads whether it saw a loss.
#[cfg_attr(not(windows), allow(dead_code))]
const GPU_LOSS_SIGNS: [&str; 5] = [
    "overlay-hooks-loss.txt",
    STATE_AT_LOSS,
    "gpu-lost.txt",
    "gpu-recoveries.txt",
    "gpu-restart-failed.txt",
];

/// In the session of an automated test viewer only: a freeze or a GPU stall
/// was seen, even if it ended since. Written the moment it is seen, before
/// its stacks are read (which takes a while, and `freeze.txt` or
/// `gpu-stall.txt` only appear once they are): a harness that kills the
/// viewer during the reading must not find it healthy.
const TROUBLE_SEEN: &str = "trouble-seen";

/// Marks [`TROUBLE_SEEN`], for an automated test viewer's session.
pub(crate) fn note_trouble(dir: &Path) {
    note_trouble_with(dir, |path| std::fs::write(path, []));
}

/// [`note_trouble`], with the write given. A marker that cannot be written
/// takes the session out of the automated tests instead (its `automation`
/// marker removed): it is then reported like any other.
fn note_trouble_with(dir: &Path, write: impl FnOnce(&Path) -> std::io::Result<()>) {
    if dir.join(AUTOMATION).exists() && write(&dir.join(TROUBLE_SEEN)).is_err() {
        let _ = std::fs::remove_file(dir.join(AUTOMATION));
    }
}

/// No sign that the viewer had a problem before it ended: no record of its
/// own ([`own_record`]), its window answered (`responsive` of `alive.txt`; a
/// viewer that never showed a window is a startup hang, not a test's end),
/// the watchdog saw no freeze, even one the window came out of (it looks
/// once a second, so a freeze barely longer than 5 s can pass unseen):
/// `freezes`, written the moment a freeze begins, in `alive.txt` or a copy
/// of it not yet in place ([`watchdog::freezes_begun`]), `answered_at` of
/// `alive.txt`, the stacks of one it came out of in
/// [`watchdog::FREEZE_ANSWERED`]), its start never waited for its window
/// ([`watchdog::START_STACKS`]),
/// no failure was being recorded (`failure.txt`, which [`failure`] writes
/// before `failed`), no freeze or GPU stall was ever seen ([`TROUBLE_SEEN`]),
/// not even one
/// whose stacks were still being read when it ended,
/// and its GPU was never lost ([`GPU_LOSS_SIGNS`]), recovered from or not,
/// including a loss whose recovery the harness ended halfway, nor reported
/// lost by the driver ([`GPU_FAULT`], or its copy not yet renamed over it,
/// saying so: its reader thread can write
/// it before the frame that sees the lost device writes any of those signs;
/// the crash report reads it the same way, `summary.rs`). A missing or
/// unreadable `alive.txt` is no proof of health: the session is reported.
#[cfg_attr(not(windows), allow(dead_code))]
fn healthy_until_ended(dir: &Path) -> bool {
    // `failure.txt` without `failed` yet: killed between the two writes
    // of `failure`
    if own_record(dir)
        || dir.join("failure.txt").exists()
        || dir.join(TROUBLE_SEEN).exists()
        || dir.join(watchdog::FREEZE_ANSWERED).exists()
        || dir.join(watchdog::START_STACKS).exists()
        || watchdog::freezes_begun(dir).is_some()
        || GPU_LOSS_SIGNS.iter().any(|name| dir.join(name).exists())
        || [GPU_FAULT, GPU_FAULT_PENDING].iter().any(|name| {
            read_limited(&dir.join(name), MAX_RECORD)
                .ok()
                .and_then(|text| aurora_render::gpu_diagnostics::Report::decode_public(&text))
                .is_some_and(|report| report.after_loss())
        })
    {
        return false;
    }
    let Ok(alive) = read_limited(&dir.join("alive.txt"), MAX_TRACE) else {
        return false;
    };
    let has = |key: &str| alive.lines().any(|line| line.starts_with(key));
    has("responsive=") && !has("freezes=") && !has("answered_at=")
}

/// Whether the session holds a record of its own end: the `failed` marker
/// (written empty on purpose), or a trace with something in it. Every session
/// opens `panic.txt`, `native.txt` and `oom.txt` empty at start, as the
/// crash window and the report read an empty one as none (`len() > 0`). A GPU
/// stall before the first frame (`gpu-stall.txt`, after 6 s) or a freeze is
/// the viewer's too: its report and the safe graphics offered at the next
/// start must stay.
#[cfg_attr(not(windows), allow(dead_code))]
fn own_record(dir: &Path) -> bool {
    dir.join("failed").exists()
        || ["panic.txt", "native.txt", "oom.txt", "gpu-stall.txt", "freeze.txt"]
            .iter()
            .any(|name| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.len() > 0))
}

/// A viewer stopped by Windows ending the session (shutdown, restart, sign
/// out) did not crash: nothing to report. A session marked `normal` with a
/// fatal trace crashed after its end was marked, in the exit that follows
/// (a graphics driver's own exit handlers on Linux): no watcher reads its
/// exit code there, and the next start would delete it unseen. Linux only:
/// on Windows the watcher has the exit code, and the stack overflow handler
/// writes `native.txt` before a native handler may still recover.
fn should_report(dir: &Path, exit_code: u32) -> bool {
    !dir.join("system-ending").exists()
        && (exit_code != 0
            || dir.join("failed").exists()
            || !dir.join("normal").exists()
            || (cfg!(target_os = "linux") && fatal_trace(dir)))
}

/// The native crash handler's trace: on Linux a fatal signal writes it (a
/// fatal out-of-memory abort too, as SIGABRT), and the process ends unless a
/// handler installed before ours, which it hands the signal on to, recovers
/// from it. Not `panic.txt`:
/// a panic the session survives (a background thread's) writes it too; nor
/// `oom.txt`: an allocation that fails without ending the process
/// (`try_reserve`) writes it too.
fn fatal_trace(dir: &Path) -> bool {
    std::fs::metadata(dir.join("native.txt")).is_ok_and(|m| m.len() > 0)
}

fn preserve(dir: &Path, exit_code: u32) -> anyhow::Result<()> {
    std::fs::write(dir.join("exit-code.txt"), format!("0x{exit_code:08X}"))?;
    std::fs::write(dir.join("failed"), [])?;
    std::fs::write(
        dir.join("stopped-unix.txt"),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string(),
    )?;
    note_gpu_trouble(dir);
    note_photo_quality(dir);
    note_vr_start(dir);
    Ok(())
}

fn recover() {
    let show_dialogs = !crate::cli::get().headless;
    recover_in_mode(&root(), show_dialogs, |dir| {
        let _ = spawn_helper(dir, "--crash-show");
    });
    // apart: a slow disk never delays the start
    let _ = std::thread::Builder::new()
        .name("aurora-crash-prune".into())
        .spawn(|| prune_shown(&root(), SystemTime::now()));
}

/// Crashed sessions kept whatever their age: the latest ones.
const KEEP_NEWEST: usize = 5;
/// Crashed sessions this recent are kept whatever their number, as the log
/// files are (logging.rs): time enough to report one.
const KEEP_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Delete the folders of the crashes already shown, past the
/// [`KEEP_NEWEST`] newest and [`KEEP_FOR`]: each holds a full copy of its
/// session's log, which the logs folder has let go of by then.
fn prune_shown(root: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut shown: Vec<(PathBuf, SystemTime)> = entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            // (of the entry itself: a link is never followed)
            let meta = entry.metadata().ok().filter(std::fs::Metadata::is_dir)?;
            // (a recovery alone is not enough: its window may have failed)
            let seen = dir.join("acknowledged").exists();
            seen.then_some((dir, meta.modified().ok()?))
        })
        .collect();
    shown.sort_by_key(|(_, changed)| std::cmp::Reverse(*changed));
    let mut removed = 0;
    for (dir, changed) in shown.into_iter().skip(KEEP_NEWEST) {
        let old = now.duration_since(changed).is_ok_and(|age| age > KEEP_FOR);
        let running = load(&dir).is_ok_and(|record| native::is_alive(record.pid, record.process_started));
        if old && !running && !dialog_open(&dir) && std::fs::remove_dir_all(&dir).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        log::info!("{removed} old crash folders removed");
    }
}

/// Whether the crash window of the session `dir` is on the screen
/// (`show_once` holds its lock).
fn dialog_open(dir: &Path) -> bool {
    std::fs::File::open(dir.join("dialog.lock")).is_ok_and(|lock| lock.try_lock().is_err())
}

#[cfg(test)]
fn recover_in(root: &Path, show: impl FnMut(&Path)) {
    recover_in_mode(root, true, show);
}

fn recover_in_mode(root: &Path, show_dialogs: bool, mut show: impl FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    // shown once all are looked at: a report names the pass of a session
    // without one, which can come after it here
    let mut reports = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir.join("acknowledged").exists() || dir.join("recovery-attempted").exists() {
            continue;
        }
        let Ok(record) = load(&dir) else { continue };
        if native::is_alive(record.pid, record.process_started) {
            continue;
        }
        if !should_report(&dir, 0) {
            // Nothing to report (a normal close with no crash trace after
            // it, or a system shutdown), and no watcher removed it: none
            // outlives the viewer on Linux, and on Windows it could not
            // start. Nobody else will ever clean it.
            gpu_pass_kept::remove_session(&dir, root);
            continue;
        }
        if !show_dialogs {
            // Headless runs still clean up completed sessions above, but leave
            // reportable crashes untouched (without recovery-attempted) so a
            // later windowed launch can offer recovery.
            continue;
        }
        reports.push((dir, record.process_started));
    }
    for (dir, process_started) in &reports {
        // At most one recovery attempt per session, even if the dialog itself
        // cannot start. Files remain available locally; no restart loop.
        // Marked at its turn: the next start shows the others if this viewer
        // ends here.
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("recovery-attempted"))
            .is_ok()
            // A session the system cannot tell from a live one (written on
            // Linux before its start time was recorded) is kept, not shown:
            // a window for each of those older sessions at once would report
            // what may only have been a viewer killed or still running.
            && native::identifies(*process_started)
        {
            // Its watcher died with it: nobody marked it at its end.
            note_gpu_trouble(dir);
            note_photo_quality(dir);
            note_vr_start(dir);
            show(dir);
        }
    }
}

fn show_once(dir: &Path) -> anyhow::Result<()> {
    // Held as an OS file lock, so a failed helper cannot leave a stale lock.
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("dialog.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    if dir.join("acknowledged").exists() {
        return Ok(());
    }
    let record = load(dir)?;
    collect_os_events_once(dir, record.pid, record.started_unix, record.process_started);
    // What a crash report would publish, kept beside the private files.
    let summary = summary::build(&record, dir);
    if let Err(error) = std::fs::write(dir.join("public-report.md"), format!("# {}\n\n{}", summary.title, summary.body)) {
        let _ = std::fs::write(dir.join("summary-error.txt"), error.to_string());
    }
    aurora_i18n::select(&record.language, None);
    if let Err(error) = window::show(dir, record, summary) {
        let _ = std::fs::write(dir.join("dialog-error.txt"), format!("{error:#}"));
        return Err(error);
    }
    std::fs::write(dir.join("acknowledged"), [])?;
    Ok(())
}

/// The OS's own GPU reset records around the crash, and on Linux the
/// kernel's out-of-memory kill of the session's process `pid`, started at
/// `started` (on Windows its own records, by its creation time
/// `process_started`), read once per
/// crash by the process that shows the report (the watcher right after the
/// exit, or the helper a later start spawns), never by the viewer's own
/// start: the queries may take up to their two-second budget.
fn collect_os_events_once(dir: &Path, pid: u32, started: u64, process_started: u64) {
    if dir.join("os-gpu-events.status").exists() {
        return;
    }
    let stopped = read_limited(&dir.join("stopped-unix.txt"), 32)
        .ok()
        .and_then(|s| s.trim().parse().ok());
    let tick = watchdog::read_alive(dir)
        .iter()
        .find(|(k, _)| k == "tick")
        .and_then(|(_, v)| v.parse().ok())
        .or_else(|| watchdog::alive_written(dir));
    os_events::collect(dir, stopped.or(tick), pid, started, process_started);
}

fn trace(dir: &Path) -> String {
    let mut result = String::new();
    for name in ["panic.txt", "native.txt", "oom.txt", "failure.txt", "gpu-stall.txt", "freeze.txt"] {
        if let Ok(text) = read_limited(&dir.join(name), MAX_TRACE)
            && !text.trim().is_empty()
        {
            result.push_str(&text);
            result.push('\n');
        }
    }
    result
}

/// Deliberate failures are only available in the offline demo.
pub fn demo() -> bool {
    if std::env::var_os("AURORA_DEMO").is_none() {
        return false;
    }
    match std::env::var("AURORA_DEMO_CRASH").as_deref() {
        Ok("panic") => panic!("Offline crash recovery demonstration"),
        // A panic whose message prints an I/O error, as tokio's does when
        // the system fails its network poll: the report gives the number.
        Ok("panic-os") => panic!("Offline crash recovery demonstration: {:?}", std::io::Error::from_raw_os_error(2)),
        Ok("native") => native::demo_exception(),
        // A call to an address where no code is, as a call through a stale
        // pointer makes (the first pages are never mapped), then through a
        // null one: the report names the address as in no module, and the
        // code that called it.
        // SAFETY: the first 64 KB of the address space are never mapped.
        Ok("native-jump") => unsafe { call_nowhere(0x1000) },
        // SAFETY: as above.
        Ok("native-null") => unsafe { call_nowhere(0) },
        // An allocation no machine can give: the allocator's failure path,
        // then the standard library's abort (fast fail).
        Ok("oom") => {
            let block = vec![0u8; 1 << 46];
            std::hint::black_box(&block);
            false
        }
        Ok("overflow") => {
            demo_overflow(0);
            false
        }
        // An abort, the fast fail no handler of the process sees (exit code
        // 0xC0000409 on Windows, whose "Application Error" record the
        // report reads; SIGABRT elsewhere).
        Ok("abort") => std::process::abort(),
        Ok("missing" | "recovery") => std::process::exit(9),
        Ok("normal") => true,
        _ => false,
    }
}

/// Calls `address`, where no code may be: the processor faults on its
/// first instruction, with the return address where the call leaves it.
/// In assembly: a call through a Rust function pointer that points at no
/// function is undefined behaviour, which the compiler may compile to
/// anything. For the offline demo and the crash handlers' tests only.
///
/// # Safety
/// No code may run at `address`: nothing is mapped there, or nothing
/// executable. The call then faults and the crash handler ends the
/// process; a call that returned would break the `noreturn` promise.
pub(crate) unsafe fn call_nowhere(address: usize) -> ! {
    // SAFETY: the contract of this function: the instruction at `address`
    // faults and the crash handler ends the process, so control never
    // comes back and no Rust state is seen in between.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!("call {0}", in(reg) address, options(noreturn));
    }
    // SAFETY: as above; `blr` leaves the return address in the link register.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("blr {0}", in(reg) address, options(noreturn));
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = address;
        std::process::abort()
    }
}

/// Endless recursion with a frame the optimiser cannot remove.
#[allow(unconditional_recursion)]
fn demo_overflow(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    demo_overflow(depth + 1) + frame[0]
}

/// `AURORA_DEMO_CRASH=thread`, once the window shows: a background thread
/// under a critical name panics, as the network runtime's session loop
/// could; the app ends the session at its next frame.
pub fn demo_thread_death() {
    if std::env::var_os("AURORA_DEMO").is_none() || std::env::var("AURORA_DEMO_CRASH").as_deref() != Ok("thread") {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("aurora-net".into())
        .spawn(|| panic!("Offline thread death demonstration"));
}

/// `AURORA_DEMO_CRASH=oom-wait`, once the window shows: the system refuses
/// the main thread 4 MB for 0.6 s, then a background thread for 1.5 s; both
/// get them and the viewer goes on. `oom-full`: the background thread is then
/// refused for good, and the viewer ends out of memory after its wait
/// (allocator/refused.rs).
pub fn demo_refused_memory() {
    let full = match demo_mode() {
        Some("oom-wait") => false,
        Some("oom-full") => true,
        _ => return,
    };
    // once a session: a recovery's new window comes through here too
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::Relaxed) {
        return;
    }
    use crate::allocator::refused::demo;
    demo(Some(Duration::from_millis(600)));
    let _ = std::thread::Builder::new().name("aurora-demo-oom".into()).spawn(move || {
        demo(Some(Duration::from_millis(1500)));
        // past the window its waits add up in
        std::thread::sleep(Duration::from_secs(11));
        if full && !demo(None) {
            std::alloc::handle_alloc_error(std::alloc::Layout::new::<[u8; 4 << 20]>());
        }
    });
}

/// `AURORA_DEMO_CRASH`'s mode in the offline demo.
fn demo_mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        std::env::var("AURORA_DEMO_CRASH").ok()
    })
    .as_deref()
}

/// `AURORA_DEMO_CRASH=start-hang`, just before the renderer is made: the
/// start stops there, its window never shown, the watchdog saves its
/// stacks after 10 s (`watchdog::START_STACKS_AFTER` for a real start),
/// then the process is ended from outside, as Task Manager's End task would
/// (exit code 1). Windows and Linux only for the stacks and the Window and
/// Startup step rows: macOS has no watchdog to write them.
pub fn demo_start_hang() {
    if demo_mode() == Some("start-hang") {
        std::thread::sleep(std::time::Duration::from_secs(14));
        demo_end(1);
    }
}

/// `AURORA_DEMO_CRASH=freeze`, once the window shows: the main thread stops
/// answering, the watchdog saves its stacks, then the process is ended
/// from outside like Task Manager's End task (exit code 1).
/// `freeze-answered`: the main thread stops answering for 8 s, answers again,
/// and 3 s later the process ends with STATUS_APPLICATION_HANG, as Windows
/// ends a window it took for hung (#5278).
pub fn demo_freeze() {
    if std::env::var_os("AURORA_DEMO").is_none() {
        return;
    }
    match std::env::var("AURORA_DEMO_CRASH").as_deref() {
        Ok("freeze") => {
            std::thread::sleep(std::time::Duration::from_secs(watchdog::HUNG_AFTER + 8));
            demo_end(1);
        }
        Ok("freeze-answered") => {
            let frozen = std::time::Duration::from_secs(watchdog::HUNG_AFTER + 3);
            let _ = std::thread::Builder::new().name("aurora-demo-end".into()).spawn(move || {
                std::thread::sleep(frozen + std::time::Duration::from_secs(3));
                demo_end(0xCFFF_FFFF);
            });
            std::thread::sleep(frozen);
        }
        _ => {}
    }
}

/// Ends this process with that exit code, as another program would: 1 for
/// the `freeze` and `start-hang` demos, 0xCFFFFFFF for `freeze-answered` (exit status 255 on
/// Unix, which keeps only the low byte).
fn demo_end(code: u32) -> ! {
    #[cfg(windows)]
    // SAFETY: ends this process, as another program would.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), code);
    }
    // No exit handlers either: run from a side thread while the main thread
    // renders, the graphics driver's own crashed in a demo run on NVIDIA
    // and left a SIGSEGV report in place of the shutdown being shown.
    #[cfg(unix)]
    // SAFETY: ends this process at once; nothing runs after it.
    unsafe {
        libc::_exit(code as i32);
    }
    #[allow(unreachable_code)]
    {
        std::process::exit(code as i32)
    }
}

/// The end of `main`, once [`finished`] has marked the session. On Linux
/// the process ends here, without the exit handlers the libraries
/// registered: the NVIDIA driver's own (libGLX_nvidia) takes a lock to tear
/// its state down while its shader compiler's threads may still run, and
/// one of them crashed there in demo quits (SIGSEGV in libnvidia-gpucomp,
/// the main thread in that handler), after the session was marked closed.
/// Firestorm ends its fast quit the same way (`_exit` in
/// LLAppViewer::fastQuit).
///
/// On Windows the same once the graphics card was lost or stalled in this
/// process ([`CARD_TROUBLED`], or a loss of any device the renderer opened,
/// `aurora_render::ever_lost`, among them one the app did not handle, which
/// [`finished`] reports, and one of a renderer replaced since, as the old
/// device of a reopen without the VR runtime): after a GPU loss and a
/// recovery that failed, the process faulted in NVIDIA's shader compiler
/// (nvgpucomp64) below the C runtime's exit after `main` returned
/// (`__scrt_common_main_seh`, then ucrtbase, kernel32 and ntdll; #6266), and
/// the report named a native exception in place of the loss. Which work the
/// compiler still held there is not known: a lost renderer is let go of
/// without waiting for its pipeline workers (`Renderer`'s drop), and the
/// failed recovery had built a renderer on a device lost again. Elsewhere,
/// and on Windows after a session the card never troubled, the result goes
/// back to `main`.
pub fn end_process(result: anyhow::Result<()>) -> anyhow::Result<()> {
    report_loss_only_the_renderer_saw();
    #[cfg(target_os = "linux")]
    end_at_once(exit_code(&result));
    #[cfg(windows)]
    if CARD_TROUBLED.load(Ordering::Relaxed) || aurora_render::ever_lost() {
        end_at_once(exit_code(&result));
    }
    #[allow(unreachable_code)]
    {
        result
    }
}

/// The exit code `main` returning `result` would give, its error printed as
/// it prints it: a stderr that cannot be written (a closed pipe, a full
/// disk) does not stop the exit.
#[cfg(any(target_os = "linux", windows))]
fn exit_code(result: &anyhow::Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "Error: {error:?}");
            1
        }
    }
}

/// Ends this process at once with `code`, without the exit handlers and
/// the libraries' detach, Rust's and C's output flushed first: for
/// [`end_process`]. See [`end_unflushed`].
#[cfg(any(target_os = "linux", windows))]
fn end_at_once(code: i32) -> ! {
    let _ = std::io::stdout().flush();
    #[cfg(target_os = "linux")]
    // SAFETY: fflush(NULL) flushes every C output stream.
    unsafe {
        libc::fflush(std::ptr::null_mut());
    }
    #[cfg(windows)]
    {
        unsafe extern "C" {
            fn fflush(stream: *mut std::ffi::c_void) -> i32;
        }
        // SAFETY: fflush(NULL) flushes every stream of the C runtime.
        unsafe {
            fflush(std::ptr::null_mut());
        }
    }
    end_unflushed(code)
}

/// Ends this process at once with `code`, without the exit handlers and
/// the libraries' detach: `_exit` on Linux, `TerminateProcess` on Windows,
/// the usual exit elsewhere. Nothing is flushed: the exit guard of a close
/// while the card is stalled or lost (app/gpu_stall.rs) calls it, its log
/// already written, and a thread stuck in the driver may hold an output
/// stream's lock that a flush would wait for.
pub fn end_unflushed(code: i32) -> ! {
    #[cfg(target_os = "linux")]
    // SAFETY: _exit ends the process at once, and nothing of it runs
    // afterwards.
    unsafe {
        libc::_exit(code);
    }
    #[cfg(windows)]
    // SAFETY: TerminateProcess ends this process at once, every thread with
    // it, without the libraries' detach, and nothing of it runs afterwards
    // when it succeeds.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), code as u32);
    }
    // TerminateProcess returned (it failed) on Windows, or another system:
    // std::process::exit, the error already printed (on Windows
    // ExitProcess, which skips the program's atexit handlers but not the
    // libraries' detach)
    #[allow(unreachable_code)]
    {
        std::process::exit(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `end_process` runs in a test process of its own, which gets the
    /// way to end in this variable: `ok`, `error`, `error-full` (an error
    /// with stderr on a full device), or `exit` (the standard exit, the
    /// check that the exit handler would have run).
    #[cfg(target_os = "linux")]
    const END_ALONE: &str = "AURORA_TEST_END_ALONE";

    /// The end of `main` on Linux: the exit handler registered in the
    /// process never runs, the output written before it (Rust's, unended
    /// line included, and C's, held in its buffer by the pipe) is all there,
    /// and an error ends with `main`'s own line and exit code 1, also when
    /// that line cannot be written.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_end_of_main_skips_the_exit_handlers_and_keeps_the_output() {
        extern "C" fn handler() {
            const RAN: &[u8] = b"the exit handler ran\n";
            // SAFETY: writes the bytes of a static string to stdout.
            unsafe { libc::write(1, RAN.as_ptr().cast(), RAN.len()) };
        }
        if let Ok(mode) = std::env::var(END_ALONE) {
            // SAFETY: a handler with the ABI atexit expects, for this process.
            unsafe { libc::atexit(handler) };
            print!("Rust output, no line end");
            // SAFETY: a string literal with no conversion in it.
            unsafe { libc::printf(c"C output\n".as_ptr()) };
            if mode == "exit" {
                let _ = std::io::stdout().flush();
                std::process::exit(3);
            }
            if mode == "error-full" {
                let full = std::fs::OpenOptions::new().write(true).open("/dev/full").expect("/dev/full");
                // SAFETY: points this test process's stderr at /dev/full.
                unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&full), 2) };
            }
            let result = if mode.starts_with("error") {
                Err(anyhow::anyhow!("the event loop failed"))
            } else {
                Ok(())
            };
            let _ = end_process(result);
            unreachable!("end_process returned");
        }
        let path = format!("{}::the_end_of_main_skips_the_exit_handlers_and_keeps_the_output", module_path!());
        let test = path.split_once("::").map_or(&*path, |(_, rest)| rest);
        for (mode, code, handler_ran) in [("exit", 3, true), ("ok", 0, false), ("error", 1, false), ("error-full", 1, false)] {
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([test, "--exact", "--test-threads=1", "--nocapture"])
                .env(END_ALONE, mode)
                .output()
                .expect("the test binary starts");
            let out = String::from_utf8_lossy(&run.stdout);
            let err = String::from_utf8_lossy(&run.stderr);
            assert_eq!(run.status.code(), Some(code), "{mode}: {out}\n{err}");
            assert!(out.contains("Rust output, no line end"), "{mode}: {out}");
            assert!(out.contains("C output"), "{mode}: {out}");
            assert_eq!(out.contains("the exit handler ran"), handler_ran, "{mode}: {out}");
            assert_eq!(err.contains("Error: the event loop failed"), mode == "error", "{mode}: {err}");
        }
    }

    /// The fiber-local storage callback of the Windows end of `main`'s test
    /// process, set in its slot there: ExitProcess runs it for the thread
    /// that ends the process, as it runs the libraries' detach (where #6266
    /// crashed), and TerminateProcess does not, so its line tells the two
    /// apart where an `atexit` handler does not (both skip it).
    #[cfg(windows)]
    unsafe extern "system" fn on_process_end(_value: *const std::ffi::c_void) {
        use windows_sys::Win32::{
            Storage::FileSystem::WriteFile,
            System::Console::{GetStdHandle, STD_OUTPUT_HANDLE},
        };
        const RAN: &[u8] = b"the fiber-local callback ran\n";
        let mut written = 0;
        // SAFETY: writes the bytes of a static string to this process's
        // stdout handle; nothing else of the process is used at its end.
        unsafe {
            WriteFile(
                GetStdHandle(STD_OUTPUT_HANDLE),
                RAN.as_ptr(),
                RAN.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
    }

    #[test]
    fn a_loss_seen_at_the_close_joins_the_run_of_a_loss_seen_minutes_before() {
        let t = std::time::Instant::now();
        let m = |n: u64| std::time::Duration::from_secs(n * 60);
        assert!(!in_the_same_run(None, t));
        assert!(in_the_same_run(Some(t), t + m(4)));
        assert!(in_the_same_run(Some(t), t + m(5)));
        assert!(!in_the_same_run(Some(t), t + m(6)));
    }

    /// The end of `main` on Windows, in a test process of its own that gets
    /// the way to end in this variable: `calm` (no trouble with the card),
    /// `stalled`, `recovered`, `closing` and `lost` (each way the app marks
    /// the card; `new_device_lost` sets the mark `closing` sets), or
    /// `lost-error` (a loss and an error).
    #[cfg(windows)]
    const END_WINDOWS: &str = "AURORA_TEST_END_WINDOWS";

    /// After a loss or a stall of the card, the end of `main` on Windows
    /// ends the process without the C runtime's exit (an `atexit` handler
    /// never runs) and without ExitProcess (its fiber-local callbacks never
    /// run), with `main`'s exit code and error line and Rust's and C's
    /// buffered output; with the card never troubled, the result goes back
    /// to `main` and the exit is the usual one, handler and callback included.
    #[cfg(windows)]
    #[test]
    fn after_gpu_trouble_the_end_of_main_skips_the_c_runtime_exit_on_windows() {
        unsafe extern "C" {
            fn atexit(handler: extern "C" fn()) -> i32;
            fn exit(code: i32) -> !;
            fn puts(text: *const std::ffi::c_char) -> i32;
        }
        extern "C" fn handler() {
            let mut out = std::io::stdout();
            let _ = out.write_all(b"the exit handler ran\n");
            let _ = out.flush();
        }
        if let Ok(mode) = std::env::var(END_WINDOWS) {
            // SAFETY: a handler with the ABI atexit expects, for this process.
            unsafe { atexit(handler) };
            // SAFETY: a callback with the ABI FlsAlloc expects, and a value
            // that is never read (only its callback runs).
            unsafe {
                use windows_sys::Win32::System::Threading::{FLS_OUT_OF_INDEXES, FlsAlloc, FlsSetValue};
                let slot = FlsAlloc(Some(on_process_end));
                assert_ne!(slot, FLS_OUT_OF_INDEXES, "a fiber-local slot");
                FlsSetValue(slot, std::ptr::dangling::<u8>().cast());
            }
            print!("Rust output, no line end");
            // SAFETY: a string literal, ended by its NUL.
            unsafe { puts(c"C output".as_ptr()) };
            match mode.as_str() {
                "stalled" => gpu_stalled(7, None, false),
                "recovered" => gpu_recovered(1200, false),
                "closing" => closing_on_card_trouble(),
                "lost" | "lost-error" => gpu_lost(),
                _ => {}
            }
            let result = if mode == "lost-error" {
                Err(anyhow::anyhow!("the event loop failed"))
            } else {
                Ok(())
            };
            let _ = end_process(result);
            // given back to `main`: the C runtime's exit, which returning
            // from `main` runs (`std::process::exit` is ExitProcess, which
            // skips the program's own atexit handlers)
            let _ = std::io::stdout().flush();
            // SAFETY: the C runtime's exit, as the end of `main` calls it.
            unsafe { exit(5) };
        }
        let path = format!(
            "{}::after_gpu_trouble_the_end_of_main_skips_the_c_runtime_exit_on_windows",
            module_path!()
        );
        let test = path.split_once("::").map_or(&*path, |(_, rest)| rest);
        // (the handler and the fiber-local callback run together, or neither)
        for (mode, code, handler_ran) in [
            ("calm", 5, true),
            ("stalled", 0, false),
            ("recovered", 0, false),
            ("closing", 0, false),
            ("lost", 0, false),
            ("lost-error", 1, false),
        ] {
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([test, "--exact", "--test-threads=1", "--nocapture"])
                .env(END_WINDOWS, mode)
                .output()
                .expect("the test binary starts");
            let out = String::from_utf8_lossy(&run.stdout);
            let err = String::from_utf8_lossy(&run.stderr);
            assert_eq!(run.status.code(), Some(code), "{mode}: {out}\n{err}");
            assert!(out.contains("Rust output, no line end"), "{mode}: {out}");
            assert!(out.contains("C output"), "{mode}: {out}");
            assert_eq!(out.contains("the exit handler ran"), handler_ran, "{mode}: {out}");
            assert_eq!(out.contains("the fiber-local callback ran"), handler_ran, "{mode}: {out}");
            assert_eq!(err.contains("Error: the event loop failed"), mode == "lost-error", "{mode}: {err}");
        }
    }

    #[test]
    fn the_state_at_a_loss_is_written_whole_and_the_next_run_replaces_it() {
        let dir = scratch_root();
        let state = |preset| State {
            screen: "world",
            preset,
            ..Default::default()
        };
        write_state_at_loss(&dir, &state("high"));
        let first = watchdog::read_state_at_loss(&dir);
        assert!(first.contains(&("preset".into(), "high".into())), "{first:?}");
        write_state_at_loss(&dir, &state("ultra"));
        let next = watchdog::read_state_at_loss(&dir);
        assert!(next.contains(&("preset".into(), "ultra".into())), "{next:?}");
        assert!(!dir.join("state-at-loss.pending").exists());
        // a run whose write fails leaves no earlier run's state behind
        std::fs::create_dir(dir.join("state-at-loss.pending")).unwrap();
        write_state_at_loss(&dir, &state("low"));
        assert!(watchdog::read_state_at_loss(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overlay_hook_loss_snapshot_is_private_to_known_names_and_keeps_the_first_loss() {
        let dir = scratch_root();
        write_first_overlay_loss_snapshot(&dir, &["DiscordHook64.dll", "C:\\Users\\Private\\evil.dll"]);
        write_first_overlay_loss_snapshot(&dir, &["RTSSHooks64.dll"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("overlay-hooks-loss.txt")).unwrap(),
            "DiscordHook64.dll"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn session_snapshot_survives_language_theme_changes_and_rejects_unknown_formats() {
        let dir = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut record = Record {
            schema: 1,
            pid: 17,
            process_started: 123,
            started_unix: 456,
            version: "0.2.0+7.gabcdef".into(),
            commit: "abcdef".into(),
            profile: "debug".into(),
            language: "fr".into(),
            font: "Inter".into(),
            font_scale: 1.25,
            theme: Default::default(),
            log_path: dir.join("viewer.log"),
            demo: true,
            os: String::new(),
            cpu: String::new(),
            pc_ram_mb: 0,
            crash_reports: Default::default(),
        };
        save(&dir, &record).unwrap();
        record.language = "en".into();
        record.theme.panel = "#fafafa".into();
        save(&dir, &record).unwrap();
        let restored = load(&dir).unwrap();
        assert_eq!(restored.language, "en");
        assert_eq!(restored.theme.panel, "#fafafa");
        assert_eq!(restored.version, "0.2.0+7.gabcdef");
        assert_eq!(restored.font_scale, 1.25);
        assert!(!dir.join("session.pending").exists());
        record.schema = 2;
        save(&dir, &record).unwrap();
        assert!(load(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn scratch_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        root
    }

    /// Off Windows no watcher outlives the viewer: a session that ends with
    /// the GPU stalled or lost marks the next start itself, once.
    #[cfg(not(windows))]
    #[test]
    fn a_session_ending_in_gpu_trouble_marks_the_next_start_itself() {
        let root = scratch_root();
        for trouble in ["stall", "lost"] {
            let dir = root.join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir(&dir).unwrap();
            if trouble == "stall" {
                watchdog::save_gpu_stall(&dir, &watchdog::stall_header(6, None, false));
                let text = std::fs::read_to_string(dir.join("gpu-stall.txt")).unwrap();
                assert_eq!(text, "GPU stall: no frame for 6 s\n");
            } else {
                std::fs::write(dir.join("gpu-lost.txt"), []).unwrap();
            }
            assert!(!root.join(GPU_TROUBLE).exists());
            ending_in_gpu_trouble(&dir);
            assert!(root.join(GPU_TROUBLE).exists(), "{trouble}");
            std::fs::remove_file(root.join(GPU_TROUBLE)).unwrap();
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// What the viewer hands to its helper process (session argument, demo
    /// root, working directory) must lead that process back to the folder
    /// the viewer created.
    #[test]
    fn the_helper_finds_the_session_its_viewer_created() {
        let root = scratch_root();
        let dir = root.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let exported = |command: &std::process::Command| {
            command
                .get_envs()
                .find(|(name, _)| *name == "AURORA_DEMO_CRASH_DIR")
                .and_then(|(_, value)| value.map(std::ffi::OsStr::to_owned))
        };
        for mode in ["--crash-watch", "--crash-show"] {
            let command = helper_command(&dir, mode, true).unwrap();
            let args: Vec<_> = command.get_args().collect();
            assert_eq!(args[0], mode);
            let helper_root = root_for(true, exported(&command));
            assert_eq!(command.get_current_dir(), Some(helper_root.as_path()));
            assert_eq!(session_dir(&helper_root, args[1]).unwrap(), dir.canonicalize().unwrap());
        }
        // A relative AURORA_DEMO_CRASH_DIR is resolved by the viewer: the
        // helper does not start in the same working directory.
        let relative = Path::new("crash-reports").join(uuid::Uuid::new_v4().to_string());
        let command = helper_command(&relative, "--crash-watch", true).unwrap();
        assert_eq!(
            root_for(true, exported(&command)),
            std::env::current_dir().unwrap().join("crash-reports")
        );
        // Outside the demo both processes derive the root from the logs.
        let command = helper_command(&dir, "--crash-watch", false).unwrap();
        assert_eq!(exported(&command), None);
        assert!(root_for(false, Some("ignored".into())).ends_with("crashes/sessions"));
        assert!(root_for(true, None).ends_with("crashes/demo"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_helper_only_opens_session_folders_of_its_root() {
        let root = scratch_root();
        let elsewhere = scratch_root();
        let session = uuid::Uuid::new_v4().to_string();
        let outside = uuid::Uuid::new_v4().to_string();
        let file = uuid::Uuid::new_v4().to_string();
        std::fs::create_dir(root.join(&session)).unwrap();
        std::fs::create_dir(elsewhere.join(&outside)).unwrap();
        std::fs::write(root.join(&file), []).unwrap();
        let open = |id: &str| session_dir(&root, std::ffi::OsStr::new(id));
        assert_eq!(open(&session).unwrap(), root.join(&session).canonicalize().unwrap());
        let escape = format!("../{}/{outside}", elsewhere.file_name().unwrap().to_string_lossy());
        let absolute = elsewhere.join(&outside).to_string_lossy().into_owned();
        let missing = uuid::Uuid::new_v4().to_string();
        for refused in ["", ".", "..", "session", &escape, &absolute, &outside, &missing, &file] {
            assert!(open(refused).is_err(), "{refused}");
        }
        #[cfg(windows)]
        {
            // A junction needs no privilege, unlike a symbolic link.
            let link = uuid::Uuid::new_v4().to_string();
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(root.join(&link))
                .arg(elsewhere.join(&outside))
                .output()
                .unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            assert!(root.join(&link).is_dir());
            assert!(open(&link).is_err());
            std::fs::remove_dir(root.join(&link)).unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(elsewhere).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn test_session(root: &Path, pid: u32, process_started: u64, markers: &[&str]) -> PathBuf {
        let dir = root.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let record = Record {
            schema: 1,
            pid,
            process_started,
            started_unix: 456,
            version: "0.4.0".into(),
            commit: "abcdef".into(),
            profile: "debug".into(),
            language: "en".into(),
            font: "Inter".into(),
            font_scale: 1.0,
            theme: Default::default(),
            log_path: dir.join("viewer.log"),
            demo: true,
            os: String::new(),
            cpu: String::new(),
            pc_ram_mb: 0,
            crash_reports: Default::default(),
        };
        save(&dir, &record).unwrap();
        for marker in markers {
            std::fs::write(dir.join(marker), []).unwrap();
        }
        dir
    }

    /// The folders of old crashes go once shown; the newest ones, one never
    /// shown and one whose window is still open stay.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn old_crash_folders_go_once_shown() {
        let root = scratch_root();
        let shown: Vec<_> = (0..KEEP_NEWEST + 2)
            .map(|_| test_session(&root, std::process::id(), 1, &["failed", "acknowledged"]))
            .collect();
        let fresh = test_session(&root, std::process::id(), 1, &["failed"]);
        let tried = test_session(&root, std::process::id(), 1, &["failed", "recovery-attempted"]);
        let left = || shown.iter().filter(|dir| dir.exists()).count();
        let now = SystemTime::now();
        prune_shown(&root, now);
        assert_eq!(left(), shown.len(), "recent ones stay");
        let locks: Vec<_> = shown
            .iter()
            .map(|dir| std::fs::File::create(dir.join("dialog.lock")).unwrap())
            .collect();
        for lock in &locks {
            lock.try_lock().unwrap();
        }
        prune_shown(&root, now + KEEP_FOR * 2);
        assert_eq!(left(), shown.len(), "their windows are open");
        // Unlocked, not only closed: a process another test starts at this
        // moment holds a copy of each file, and its lock, until it runs.
        for lock in &locks {
            lock.unlock().unwrap();
        }
        drop(locks);
        prune_shown(&root, now + KEEP_FOR * 2);
        assert_eq!(left(), KEEP_NEWEST);
        assert!(fresh.exists() && tried.exists(), "never shown");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A test viewer's quiet end and another viewer's recovery started at
    /// that moment never both take the session: the first claim owns it.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_quiet_end_and_the_next_start_never_both_take_a_session() {
        let root = scratch_root();
        // No process started at instant 1: these viewers have stopped.
        // The watcher first: the recovery shows nothing.
        let quiet = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        assert!(claim_quiet_end(&quiet).is_ok());
        assert_eq!(
            claim_quiet_end(&quiet).map_err(|error| error.kind()),
            Err(std::io::ErrorKind::AlreadyExists),
            "claimed once only"
        );
        let mut shown = Vec::new();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "{shown:?}");
        std::fs::remove_dir_all(&quiet).unwrap();
        // The recovery first: the watcher leaves the session to its window.
        let recovered = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert_eq!(shown, std::slice::from_ref(&recovered));
        assert_eq!(
            claim_quiet_end(&recovered).map_err(|error| error.kind()),
            Err(std::io::ErrorKind::AlreadyExists)
        );
        assert!(recovered.join("session.json").exists());
        // A claimed session goes whole, also from the name it was moved to,
        // and a recovery holding its old path can write nothing there.
        let quiet = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        assert!(claim_quiet_end(&quiet).is_ok());
        remove_quiet_end(&quiet);
        assert!(!quiet.exists() && !quiet.with_extension("removing").exists());
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(quiet.join("recovery-attempted"))
                .is_err()
        );
        // One that cannot be moved (held open by another program) keeps its
        // folder and its claim: a recovery that loaded it before the claim
        // cannot take it, and nothing else of it is left.
        let held = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        std::fs::create_dir(held.join("sub")).unwrap();
        std::fs::write(held.join("sub").join("trace.txt"), "x").unwrap();
        assert!(claim_quiet_end(&held).is_ok());
        remove_quiet_end_with(&held, |_, _| Err(std::io::Error::other("held open")));
        let left: Vec<_> = std::fs::read_dir(&held).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(left, ["recovery-attempted"]);
        assert!(!held.with_extension("removing").exists());
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(held.join("recovery-attempted"))
                .is_err()
        );
        shown.clear();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "{shown:?}");
        std::fs::remove_dir_all(&held).unwrap();
        // Moved aside but its record cannot be removed (here a folder in its
        // place): the claim stays, so no recovery takes it.
        let stuck = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        assert!(claim_quiet_end(&stuck).is_ok());
        let aside = stuck.with_extension("removing");
        std::fs::remove_file(stuck.join("session.json")).unwrap();
        std::fs::create_dir(stuck.join("session.json")).unwrap();
        remove_quiet_end(&stuck);
        assert!(!stuck.exists());
        assert!(aside.join("recovery-attempted").exists());
        shown.clear();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "{shown:?}");
        std::fs::remove_dir_all(&aside).unwrap();
        // Halfway through, its record gone before its claim: never loaded.
        let halfway = test_session(&root, std::process::id(), 1, &["failed", AUTOMATION]);
        std::fs::remove_file(halfway.join("session.json")).unwrap();
        shown.clear();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "{shown:?}");
        assert!(!halfway.join("recovery-attempted").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A session whose watcher never started (on Linux there is none) stays
    /// behind: the next launch removes it after a normal close and reports
    /// it once after a crash.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_next_launch_clears_closed_sessions_and_reports_crashed_ones_once() {
        let root = scratch_root();
        let session = |pid: u32, process_started: u64, markers: &[&str]| test_session(&root, pid, process_started, markers);
        // No process started at instant 1: these viewers have stopped.
        let closed = session(std::process::id(), 1, &["normal"]);
        let failed = session(std::process::id(), 1, &["normal", "failed"]);
        let killed = session(std::process::id(), 1, &[]);
        let seen = session(std::process::id(), 1, &["failed", "acknowledged"]);
        let running = session(std::process::id(), native::current_process_started(), &["normal"]);
        std::fs::create_dir(root.join("not-a-session")).unwrap();
        let mut shown = Vec::new();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        shown.sort();
        let mut crashed = vec![failed.clone(), killed.clone()];
        crashed.sort();
        assert_eq!(shown, crashed);
        assert!(!closed.exists());
        for kept in [&failed, &killed, &seen, &running, &root.join("not-a-session")] {
            assert!(kept.exists(), "{}", kept.display());
        }
        shown.clear();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A crash in the exit that follows the `normal` marker (a graphics
    /// driver's own exit handlers, on Linux): the next launch reports it
    /// instead of deleting it. The traces every session opens empty, a
    /// panic the session survived and an allocation failure it handled
    /// still make a clean close; so does any trace on Windows, whose
    /// watcher has the exit code.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_crash_after_the_normal_marker_is_reported_by_the_next_launch() {
        let root = scratch_root();
        let session = |trace: &str, text: &str| {
            let dir = test_session(&root, std::process::id(), 1, &["normal"]);
            for name in ["panic.txt", "native.txt", "oom.txt"] {
                std::fs::write(dir.join(name), if name == trace { text } else { "" }).unwrap();
            }
            dir
        };
        let closed = session("", "");
        let survived = session("panic.txt", "Rust panic: on a background thread\n");
        let crashed = session("native.txt", "Native signal 11 (SIGSEGV)\n");
        let handled = session("oom.txt", "Out of memory: 64 bytes\n");
        let mut shown = Vec::new();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        let linux = cfg!(target_os = "linux");
        assert_eq!(shown, if linux { vec![crashed.clone()] } else { Vec::new() });
        assert!(!closed.exists());
        assert!(!survived.exists());
        assert!(!handled.exists());
        assert_eq!(crashed.exists(), linux);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A crashed session with the photo quality on marks the root once; a
    /// crashed one without it, or one closed normally with it, does not.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_crash_with_the_photo_quality_on_is_marked_for_the_next_launch() {
        let root = scratch_root();
        let mark = root.join(PHOTO_QUALITY_CRASH);
        test_session(&root, std::process::id(), 1, &["normal", PHOTO_QUALITY_ON]);
        test_session(&root, std::process::id(), 1, &["failed"]);
        recover_in(&root, |_| {});
        assert!(!mark.exists());
        test_session(&root, std::process::id(), 1, &[PHOTO_QUALITY_ON]);
        recover_in(&root, |_| {});
        assert!(mark.exists());
        // the Windows watcher's own note, at the end of the session
        std::fs::remove_file(&mark).unwrap();
        let watched = test_session(&root, std::process::id(), 1, &[PHOTO_QUALITY_ON]);
        preserve(&watched, 0xC0000005).unwrap();
        assert!(mark.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A session that ended while the VR runtime opened the card marks the
    /// root once; one that got past it, or closed normally, does not (#6217).
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_crash_while_the_vr_runtime_opens_the_card_is_marked_for_the_next_launch() {
        let root = scratch_root();
        let mark = root.join(VR_START_CRASH);
        test_session(&root, std::process::id(), 1, &["normal", VR_START_ON]);
        test_session(&root, std::process::id(), 1, &["failed"]);
        recover_in(&root, |_| {});
        assert!(!mark.exists());
        test_session(&root, std::process::id(), 1, &[VR_START_ON]);
        recover_in(&root, |_| {});
        assert!(mark.exists());
        // the Windows watcher's own note, at the end of the session
        std::fs::remove_file(&mark).unwrap();
        let watched = test_session(&root, std::process::id(), 1, &[VR_START_ON]);
        preserve(&watched, 0xC0000005).unwrap();
        assert!(mark.exists());
        // the next start, after the watcher: the mark it used is not
        // written again for the same session
        std::fs::remove_file(&mark).unwrap();
        recover_in(&root, |_| {});
        assert!(!mark.exists());
        // and the watcher after the next start (a fast relaunch)
        let late = test_session(&root, std::process::id(), 1, &[VR_START_ON]);
        recover_in(&root, |_| {});
        std::fs::remove_file(&mark).unwrap();
        preserve(&late, 0xC0000005).unwrap();
        assert!(!mark.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Sessions written on Linux before the start time was recorded: the
    /// ones closed normally are removed, the others kept without a window,
    /// and one whose PID still runs is left alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn sessions_without_a_start_time_are_cleared_but_never_reported() {
        let root = scratch_root();
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let closed = test_session(&root, dead, 0, &["normal"]);
        let killed = test_session(&root, dead, 0, &[]);
        let running = test_session(&root, std::process::id(), 0, &[]);
        let mut shown = Vec::new();
        recover_in(&root, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "{shown:?}");
        assert!(!closed.exists());
        assert!(killed.join("recovery-attempted").exists());
        assert!(!running.join("recovery-attempted").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The viewer recovered from a loss recorded with its pass, then was
    /// closed normally: no report, and its folder goes. The next report
    /// names the pass.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_pass_of_a_session_without_a_report_is_in_the_next_one() {
        let root = scratch_root();
        let quiet = test_session(&root, std::process::id(), 1, &["normal"]);
        std::fs::write(quiet.join("gpu-recoveries.txt"), "1 1000 same\n2 1000 safe\n").unwrap();
        std::fs::write(quiet.join(GPU_FAULT), "f1 1 1 3 0 0 0 1\n").unwrap();
        std::fs::write(quiet.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        recover_in(&root, |dir| panic!("{} is not to be reported", dir.display()));
        assert!(!quiet.exists());
        let next = test_session(&root, std::process::id(), 1, &["failed"]);
        let body = summary::build(&load(&next).unwrap(), &next).body;
        assert!(body.contains("loss 2: the ray-traced passes [ray-traced] |"), "{body}");
        // not as a loss of its own: the crash triage groups by those rows
        assert!(!body.contains("GPU pass at"), "{body}");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A session's watcher and the next start, or two starts at once: what is
    /// kept is whole at every moment, and says what one of them alone would.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn two_that_remove_a_session_at_once_keep_its_whole_pass() {
        for _ in 0..200 {
            let root = scratch_root();
            let quiet = test_session(&root, std::process::id(), 1, &["normal"]);
            let card = "[t INFO  aurora_render::main_thread] GPU: One (Vulkan, driver 1, memory 8192 MB)\n";
            std::fs::write(quiet.join("session.log"), card).unwrap();
            let lost = unix_now() - 2 * 3600;
            for (name, text, at) in [
                (GPU_FAULT, "f2 1 1 3 0 0 0 1 8 1\n", lost - 28 * 3600),
                (GPU_FAULT_LATER, "l1 2 8 6\n", lost),
            ] {
                std::fs::write(quiet.join(name), text).unwrap();
                let file = std::fs::File::options().write(true).open(quiet.join(name)).unwrap();
                file.set_modified(UNIX_EPOCH + Duration::from_secs(at)).unwrap();
            }
            let whole = format!(
                "k1 {lost} {}\non Aurora 0.4.0, One (Vulkan, driver 1, memory 8192 MB)\nf2 1 1 3 0 0 0 1 8 1\nl1 2 8 6\n",
                28 * 3600
            );
            let kept = root.join("gpu-pass-kept");
            let start = std::sync::Barrier::new(3);
            std::thread::scope(|scope| {
                let remove = || {
                    start.wait();
                    gpu_pass_kept::remove_session(&quiet, &root);
                };
                let removing = [scope.spawn(remove), scope.spawn(remove)];
                start.wait();
                while !removing.iter().all(|thread| thread.is_finished()) {
                    // (refused or absent for a moment: read again)
                    if let Ok(text) = std::fs::read_to_string(&kept) {
                        assert_eq!(text, whole);
                    }
                }
            });
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), whole);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// Whichever of them the folder lists first.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_report_is_shown_once_the_passes_of_all_sessions_are_kept() {
        let root = scratch_root();
        let mut quiet = Vec::new();
        for _ in 0..8 {
            test_session(&root, std::process::id(), 1, &["failed"]);
            let dir = test_session(&root, std::process::id(), 1, &["normal"]);
            std::fs::write(dir.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
            quiet.push(dir);
        }
        let mut shown = 0;
        recover_in(&root, |dir| {
            shown += 1;
            assert!(quiet.iter().all(|quiet| !quiet.exists()));
            let body = summary::build(&load(dir).unwrap(), dir).body;
            assert!(body.contains("loss 2: the ray-traced passes [ray-traced] |"), "{body}");
        });
        assert_eq!(shown, 8);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_viewer_that_ends_while_showing_reports_leaves_the_others_to_the_next_start() {
        let root = scratch_root();
        for _ in 0..4 {
            test_session(&root, std::process::id(), 1, &["failed"]);
        }
        let ended = std::panic::catch_unwind(|| recover_in(&root, |_| std::panic::resume_unwind(Box::new(()))));
        assert!(ended.is_err());
        let mut shown = 0;
        recover_in(&root, |_| shown += 1);
        assert_eq!(shown, 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_kept_pass_names_the_viewer_and_the_card_of_its_session() {
        let root = scratch_root();
        let quiet = test_session(&root, std::process::id(), 1, &["normal"]);
        std::fs::write(quiet.join(GPU_FAULT_LATER), "l1 2 8 6\n").unwrap();
        let line = "2026-12-25 10:00:00 INFO [aurora_render::renderer] GPU: NVIDIA GeForce RTX 4080 (discrete)\n";
        std::fs::write(quiet.join("session.log"), line).unwrap();
        recover_in(&root, |dir| panic!("{} is not to be reported", dir.display()));
        let next = test_session(&root, std::process::id(), 1, &["failed"]);
        let body = summary::build(&load(&next).unwrap(), &next).body;
        assert!(
            body.contains("before this report, Aurora 0.4.0, NVIDIA GeForce RTX 4080 (discrete), loss 2: "),
            "{body}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_session_ending_after_a_lost_device_is_reported_as_one() {
        let root = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        let dir = root.join("session");
        std::fs::create_dir_all(&dir).unwrap();
        // the markers written at the loss failed (no open file left, #2970);
        // the event loop then returned Ok
        end_session(&dir, true, Some(b""));
        assert!(!dir.join("normal").exists());
        assert!(dir.join("failed").exists());
        assert!(dir.join("gpu-lost.txt").exists());
        // (on Windows the watcher marks it once the viewer is gone)
        #[cfg(not(windows))]
        assert!(root.join(GPU_TROUBLE).exists());
        assert!(should_report(&dir, 0));
        // with no loss, the same end is a clean close
        let clean = root.join("clean");
        std::fs::create_dir(&clean).unwrap();
        end_session(&clean, true, None);
        assert!(clean.join("normal").exists());
        assert!(!should_report(&clean, 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normal_exit_and_crashes_are_distinct() {
        let dir = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        assert!(should_report(&dir, 0));
        std::fs::write(dir.join("normal"), []).unwrap();
        assert!(!should_report(&dir, 0));
        assert!(should_report(&dir, 0xC0000005));
        std::fs::write(dir.join("failed"), []).unwrap();
        assert!(should_report(&dir, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_an_update_helpers_own_end_is_kept_from_the_reports() {
        let dir = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        // ended by the helper, which rolled the update back
        assert!(ended_by_update(&dir, 1, || true));
        // the traces every session opens empty at start are no record
        for name in ["panic.txt", "native.txt", "oom.txt"] {
            std::fs::write(dir.join(name), []).unwrap();
        }
        assert!(ended_by_update(&dir, 1, || true), "the empty traces of a start");
        // a start's stacks are no record of its own end: a start the
        // helper waited out has them too (`watchdog::START_STACKS_AFTER`)
        std::fs::write(dir.join(watchdog::START_STACKS), "Start: no window after 90 s\n").unwrap();
        assert!(ended_by_update(&dir, 1, || true), "a start's stacks");
        // no rollback said, or another exit code (a crash's exception)
        assert!(!ended_by_update(&dir, 1, || false));
        assert!(!ended_by_update(&dir, 0xC0000005, || true));
        assert!(!ended_by_update(&dir, 0, || true));
        // the viewer's own crash, panic, out-of-memory, GPU stall or freeze,
        // even then: a trace with something in it, or the `failed` marker
        for name in ["native.txt", "panic.txt", "oom.txt", "gpu-stall.txt", "freeze.txt"] {
            std::fs::write(dir.join(name), b"trace").unwrap();
            assert!(!ended_by_update(&dir, 1, || true), "{name}");
            std::fs::write(dir.join(name), []).unwrap();
        }
        std::fs::write(dir.join("failed"), []).unwrap();
        assert!(!ended_by_update(&dir, 1, || true), "failed");
        std::fs::remove_file(dir.join("failed")).unwrap();
        // the helper is not even asked when the exit already says no
        assert!(!ended_by_update(&dir, 3, || panic!("not asked")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The `alive.txt` of a viewer whose window answered, never froze and
    /// never lost its GPU (what the sessions of a test harness' kills held).
    const ALIVE_HEALTHY: &str = "tick=100\nresponsive=100\nscreen=world\n";

    #[test]
    fn only_a_forced_end_of_an_automated_test_viewer_is_kept_from_the_reports() {
        let dir = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        // not an automated test: the same kill is reported
        for code in [1, 0xFFFF_FFFF] {
            assert!(should_report(&dir, code) && !killed_by_test_harness(&dir, code));
        }
        // and a freeze seen there leaves nothing new in its session
        note_trouble(&dir);
        assert!(!dir.join(TROUBLE_SEEN).exists());
        std::fs::write(dir.join(AUTOMATION), []).unwrap();
        // the traces every session opens empty at start are no record
        for name in ["panic.txt", "native.txt", "oom.txt"] {
            std::fs::write(dir.join(name), []).unwrap();
        }
        // no sign of life yet (alive.txt), or a window that never answered:
        // not proof that the viewer was healthy, so reported
        for code in [1, 0xFFFF_FFFF] {
            assert!(!killed_by_test_harness(&dir, code), "no alive.txt");
        }
        std::fs::write(dir.join("alive.txt"), "tick=100\n").unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "window never answered");
        // a window that stopped answering for 5 s, then answered again
        std::fs::write(
            dir.join("alive.txt"),
            "tick=100\nresponsive=100\nanswered_at=99\nanswered_after_s=7\n",
        )
        .unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "freeze it came out of");
        // a freeze begun (the line written before its stacks are read),
        // and the one the window came out of just before the end (#6627)
        std::fs::write(dir.join("alive.txt"), "tick=100\nresponsive=100\nfreezes=1\n").unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "freeze begun");
        std::fs::write(
            dir.join("alive.txt"),
            "tick=100\nresponsive=100\nfreezes=1\nanswered_freeze=1\nanswered_at=99\nanswered_after_s=7\n",
        )
        .unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "freeze answered just before the end");
        std::fs::write(dir.join("alive.txt"), ALIVE_HEALTHY).unwrap();
        // a freeze begun whose sign of life was not in place yet: in the
        // pending copy, or a copy a refused rename left beside
        for name in ["alive.pending", "alive-3.tmp"] {
            std::fs::write(dir.join(name), "tick=101\nresponsive=100\nfreezes=1\n").unwrap();
            assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "{name}");
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        // the stacks of a freeze it came out of, or of a start that waited
        // for its window (#6628), even with a healthy sign of life
        for name in [watchdog::FREEZE_ANSWERED, watchdog::START_STACKS] {
            std::fs::write(dir.join(name), "Answered at: 99 (freeze 1)\n").unwrap();
            assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "{name}");
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        // a freeze or a GPU stall seen, its stacks still being read (or
        // a stall the GPU answered since): only the session of an
        // automated test viewer is marked
        note_trouble(&dir);
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "trouble seen");
        std::fs::remove_file(dir.join(TROUBLE_SEEN)).unwrap();
        // a marker that cannot be written: no longer an automated test
        note_trouble_with(&dir, |_| Err(std::io::Error::other("disk full")));
        assert!(!dir.join(TROUBLE_SEEN).exists() && !dir.join(AUTOMATION).exists());
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "trouble marker not written");
        std::fs::write(dir.join(AUTOMATION), []).unwrap();
        // a failure being recorded: `failure.txt` before `failed`
        std::fs::write(dir.join("failure.txt"), "The render thread terminated unexpectedly.").unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "failure.txt");
        std::fs::remove_file(dir.join("failure.txt")).unwrap();
        // a GPU loss, from its first moment (killed while it recovers),
        // lost for good or recovered from: each sign alone, even empty
        for name in GPU_LOSS_SIGNS {
            std::fs::write(dir.join(name), []).unwrap();
            assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "{name}");
            std::fs::remove_file(dir.join(name)).unwrap();
        }
        // the driver's fault report: every device that opens writes one,
        // so only a report that saw the loss counts
        std::fs::write(dir.join(GPU_FAULT), "f1 1 1 0 0 0 0 0\n").unwrap();
        assert!(killed_by_test_harness(&dir, 0xFFFF_FFFF), "fault report with no loss");
        std::fs::write(dir.join(GPU_FAULT), "f1 1 1 0 0 0 0 1\n").unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "fault report of a loss");
        // the report of the loss still pending, the published one healthy
        std::fs::write(dir.join(GPU_FAULT), "f1 1 1 0 0 0 0 0\n").unwrap();
        std::fs::write(dir.join(GPU_FAULT_PENDING), "f1 1 1 0 0 0 0 1\n").unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "pending fault report of a loss");
        std::fs::write(dir.join(GPU_FAULT_PENDING), "f1 1 1 0 0 0 0 0\n").unwrap();
        assert!(killed_by_test_harness(&dir, 0xFFFF_FFFF), "pending fault report with no loss");
        std::fs::remove_file(dir.join(GPU_FAULT)).unwrap();
        std::fs::remove_file(dir.join(GPU_FAULT_PENDING)).unwrap();
        // Stop-Process / Process.Kill (0xFFFFFFFF), taskkill /F (1)
        for code in [1, 0xFFFF_FFFF] {
            assert!(killed_by_test_harness(&dir, code), "{code:#X}");
        }
        // a crash's exception, a clean code, any other code
        for code in [0xC000_0005, 0xC000_00FD, 0xCFFF_FFFF, 0, 3] {
            assert!(!killed_by_test_harness(&dir, code), "{code:#X}");
        }
        // the viewer's own record, even with such a code
        for name in ["native.txt", "panic.txt", "oom.txt", "gpu-stall.txt", "freeze.txt"] {
            std::fs::write(dir.join(name), b"trace").unwrap();
            assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "{name}");
            std::fs::write(dir.join(name), []).unwrap();
        }
        std::fs::write(dir.join("failed"), []).unwrap();
        assert!(!killed_by_test_harness(&dir, 0xFFFF_FFFF), "failed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn absent_and_oversized_traces_are_not_read_as_valid_reports() {
        let dir = std::env::temp_dir().join(format!("aurora-crash-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        assert!(trace(&dir).is_empty());
        let file = std::fs::File::create(dir.join("panic.txt")).unwrap();
        file.set_len(MAX_TRACE + 1).unwrap();
        assert!(trace(&dir).is_empty());
        drop(file);
        std::fs::write(dir.join("native.txt"), "Exception 0xC0000005\n").unwrap();
        assert!(trace(&dir).contains("0xC0000005"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn headless_recovery_cleans_completed_sessions_without_suppressing_crashes() {
        let root = std::env::temp_dir().join(format!("aurora-crash-headless-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();

        let clean = test_session(&root, u32::MAX, 1, &["normal"]);
        let crashed = test_session(&root, u32::MAX - 1, 1, &["failed"]);
        std::fs::write(crashed.join("panic.txt"), b"boom").unwrap();

        let mut shown = Vec::new();
        recover_in_mode(&root, false, |dir| shown.push(dir.to_owned()));
        assert!(shown.is_empty(), "headless mode must not launch crash dialogs");
        assert!(!clean.exists(), "completed non-reportable session should be cleaned up");
        assert!(crashed.exists(), "reportable crash session must be preserved");
        assert!(
            !crashed.join("recovery-attempted").exists(),
            "headless run must not mark recovery-attempted on reportable crash"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
