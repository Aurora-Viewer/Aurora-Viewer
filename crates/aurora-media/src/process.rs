// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llfilesystem/lldir_mac.cpp, llplugin/llpluginprocessparent.cpp,
//   llplugin/llpluginprocessparent.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Plugin process parent (LLPluginProcessParent): listens on a loopback TCP
//! port, launches SLPlugin with that port, tells it which plugin DLL to load
//! and exchanges `\0`-terminated LLSD XML messages with it. Internal messages
//! (hello, load_plugin_response, heartbeat, shm_*) are handled here; the
//! others are queued for the media class.
//!
//! Port of indra/llplugin/llpluginprocessparent.cpp (Copyright (C) Linden
//! Research, Inc., originally LGPL 2.1). Everything runs from `idle()` with non-blocking
//! sockets, like the parent's idle loop without its optional pump thread.

use crate::cef_profile::Profile;
use crate::message::PluginMessage;
#[cfg(target_os = "linux")]
use crate::sandbox;
use crate::shm::SharedMemory;
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const CLASS_INTERNAL: &str = "internal";

/// mPluginLaunchTimeout / mPluginLockupTimeout.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
const LOCKUP_TIMEOUT: Duration = Duration::from_secs(15);
/// GOODBYE_SECONDS of the child is 12 s: give it a little more.
const EXIT_TIMEOUT: Duration = Duration::from_secs(14);
/// Bytes read from the plugin per `idle` at most. The CEF and LibVLC
/// plugins send small LLSD messages (the pixels go through shared memory),
/// a few KB per frame; 256 KiB parses in a few milliseconds and still lets
/// about 15 MB/s through at 60 fps.
const INPUT_BUDGET: usize = 256 * 1024;
/// Size of one socket read.
const READ_CHUNK: usize = 16 * 1024;

/// The web page plugins (`media_plugin_cef`) whose process runs, by id, with
/// when each was launched: the crash report says how many ran and how long
/// ago the newest and the oldest started. Each starts its own Chromium, with
/// a fresh profile, whose GPU work at a set time after its start (a GPU
/// check of its own) shows only against that time.
static WEB_PAGES: Mutex<Vec<(u64, Instant)>> = Mutex::new(Vec::new());
static WEB_PAGE_ID: AtomicU64 = AtomicU64::new(0);

/// A web page plugin's process counted in [`WEB_PAGES`] while this lives:
/// dropped once the process has ended. A process killed or left to quit (a
/// failed or dropped plugin) goes to the exit thread with it, so the plugin
/// process that hosts Chromium is counted until it has ended, not only until
/// the viewer let go of it. Chromium's own child processes are not followed,
/// and a process whose exit thread could not start is no longer counted.
struct WebPageRunning(u64);

impl WebPageRunning {
    fn start(now: Instant) -> Self {
        let id = WEB_PAGE_ID.fetch_add(1, Ordering::Relaxed);
        WEB_PAGES.lock().unwrap_or_else(PoisonError::into_inner).push((id, now));
        WebPageRunning(id)
    }
}

impl Drop for WebPageRunning {
    fn drop(&mut self) {
        WEB_PAGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _)| *id != self.0);
    }
}

/// The web page plugins running at `now`: how many, and the seconds since
/// the newest and since the oldest of them started (0 and 0 with none).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WebPages {
    pub running: usize,
    pub newest_s: u64,
    pub oldest_s: u64,
}

impl WebPages {
    pub fn now(now: Instant) -> WebPages {
        let starts: Vec<Instant> = WEB_PAGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, at)| *at)
            .collect();
        Self::of(&starts, now)
    }

    fn of(starts: &[Instant], now: Instant) -> WebPages {
        let ages = starts.iter().map(|at| now.saturating_duration_since(*at).as_secs());
        WebPages {
            running: starts.len(),
            newest_s: ages.clone().min().unwrap_or(0),
            oldest_s: ages.max().unwrap_or(0),
        }
    }
}

/// The web page plugin, whatever the system names its library
/// (`libmedia_plugin_cef.so`, `media_plugin_cef.dll`, `media_plugin_cef.dylib`).
fn is_web_page_plugin(plugin_file: &Path) -> bool {
    plugin_file
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy().trim_start_matches("lib") == "media_plugin_cef")
}

/// Chromium's switch that states the computer's class for its on-device AI
/// model instead of measuring it, at 8, `kGpuBlocked`: the value Chromium
/// gives Chrome for Testing, outside the classes a model runs on (3 to 6).
const ON_DEVICE_MODEL_CLASS: &str = "--optimization-guide-performance-class=8";

/// What SLPlugin is started with: the port first, then for a web page the
/// switch above.
///
/// Three minutes after its start, the Chromium of a web page plugin starts a
/// service (OnDeviceModelService) that makes a device on the graphics card,
/// only to rate it for an AI model the viewer does not use (#4098). With the
/// class stated, Chromium has nothing to measure and does not start it
/// (`PerformanceClassifier`, Chromium 152).
///
/// Windows only: there the launcher reads the port at the start of its command
/// line (it quits if anything else comes first) and leaves the rest, which CEF
/// reads from the process. On Linux and macOS Dullahan hands CEF an empty
/// command line, so the switch would go nowhere.
fn launcher_args(port: u16, plugin_file: &Path, windows: bool) -> Vec<String> {
    let mut args = vec![port.to_string()];
    if windows && is_web_page_plugin(plugin_file) {
        args.push(ON_DEVICE_MODEL_CLASS.to_owned());
    }
    args
}

/// Windows: the program that runs `media_plugin_cef.dll`. Chromium's sandbox
/// needs one program for the browser and for its page processes: CEF's
/// `bootstrap.exe`, which loads the DLL it shares its name with. SLPlugin.exe
/// would run the pages without the sandbox; it still runs LibVLC's plugin.
const WEB_PAGE_LAUNCHER: &str = "media_plugin_cef.exe";

/// Windows: [`WEB_PAGE_LAUNCHER`] in `plugin_dir`, or why no web page may
/// show. The sandbox takes the page processes' rights away, not those of the
/// browser and of its network service: with an administrator's, a flaw there
/// would open the whole computer.
#[cfg_attr(not(windows), allow(dead_code))]
fn web_page_launcher(plugin_dir: &Path, elevated: bool) -> Result<PathBuf, PageStop> {
    let launcher = plugin_dir.join(WEB_PAGE_LAUNCHER);
    if elevated {
        Err(PageStop::Administrator)
    } else if launcher.is_file() {
        Ok(launcher)
    } else {
        Err(PageStop::OtherPlugins)
    }
}

/// Whether this viewer runs with an administrator's rights. When Windows does
/// not say, it counts as if it did.
#[cfg(windows)]
fn elevated() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = std::ptr::null_mut();
    // SAFETY: the current process' pseudo handle and a valid output pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return true;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // SAFETY: a live token and an exactly sized TOKEN_ELEVATION output.
    let asked = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } != 0;
    // SAFETY: the token was opened above and is closed once.
    unsafe { CloseHandle(token) };
    !asked || elevation.TokenIsElevated != 0
}

/// Why the viewer itself does not start a web page's browser, or ended it
/// (Linux: `sandbox.rs`; Windows: `web_page_launcher`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStop {
    /// The browser cannot have its sandbox here.
    NoSandbox,
    /// The viewer runs with an administrator's rights (Windows).
    Administrator,
    /// The plugins, of a folder chosen by the user, have no browser with a
    /// sandbox (Windows).
    OtherPlugins,
    /// The browser ended, or was not started by the system, before it could
    /// take a page (its files do not belong together, or are not all there).
    NotStarted,
    /// The page took too much memory.
    Memory,
}

impl std::fmt::Display for PageStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PageStop::NoSandbox => "the browser cannot start its sandbox",
            PageStop::Administrator => "the viewer runs as administrator",
            PageStop::OtherPlugins => "no media_plugin_cef.exe beside the plugin",
            PageStop::NotStarted => "the browser did not start",
            PageStop::Memory => "the page used too much memory",
        })
    }
}

impl std::error::Error for PageStop {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcState {
    /// Listening, process launched, waiting for its connection.
    Launched,
    /// Connected, waiting for "hello".
    Connected,
    /// load_plugin sent.
    Loading,
    Running,
    /// shutdown_plugin sent.
    Exiting,
    Done,
    Error(String),
}

pub struct PluginProcess {
    listener: Option<TcpListener>,
    stream: Option<TcpStream>,
    child: Option<Child>,
    state: ProcState,
    input: MessageFramer,
    output: Vec<u8>,
    heartbeat: Instant,
    /// LLPluginProcessParent::mBlocked: no heartbeat is sent while CEF
    /// waits for a native file picker (or another blocking response).
    blocked: bool,
    plugin_file: String,
    plugin_dir: String,
    shm: HashMap<String, SharedMemory>,
    received: VecDeque<PluginMessage>,
    sleep_time: f64,
    exit_deadline: Option<Instant>,
    pub plugin_version: String,
    pub cpu_usage: f64,
    /// Counts the process in [`WEB_PAGES`] while it runs (web pages only).
    web_page: Option<WebPageRunning>,
    /// The folder of the process's browser profile (web pages only),
    /// removed once the process has ended (`cef_profile.rs`).
    profile: Option<Profile>,
    /// The sandbox and the memory of the browser (web pages only).
    #[cfg(target_os = "linux")]
    watch: Option<sandbox::Watch>,
    stopped: Option<PageStop>,
}

impl PluginProcess {
    /// The system id of the plugin process while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Bind the listening socket and launch `launcher` (SLPlugin) with
    /// `launcher_args`, in `plugin_dir`, with `env` added to its environment.
    ///
    /// Linux: a web page's browser starts only where it can have its sandbox
    /// ([`PageStop::NoSandbox`] otherwise), and leads a process group of its
    /// own, so that all its processes are found and ended together.
    /// Windows: it has a launcher of its own ([`WEB_PAGE_LAUNCHER`]).
    pub fn launch(launcher: &Path, plugin_dir: &Path, plugin_file: &Path, env: &[(String, String)]) -> std::io::Result<PluginProcess> {
        #[cfg(target_os = "linux")]
        if is_web_page_plugin(plugin_file) && !launcher.parent().is_some_and(sandbox::ready) {
            return Err(std::io::Error::new(ErrorKind::PermissionDenied, PageStop::NoSandbox));
        }
        #[cfg(windows)]
        let own_launcher = is_web_page_plugin(plugin_file)
            .then(|| web_page_launcher(plugin_dir, elevated()))
            .transpose()
            .map_err(|stop| std::io::Error::new(ErrorKind::PermissionDenied, stop))?;
        #[cfg(windows)]
        let launcher = own_launcher.as_deref().unwrap_or(launcher);
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let mut cmd = Command::new(launcher);
        cmd.args(launcher_args(port, plugin_file, cfg!(windows))).current_dir(plugin_dir);
        cmd.envs(env.iter().map(|(name, value)| (name, value)));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        // Linux: CEF's host process (dullahan_host, started by CEF with this
        // environment) has no rpath that finds libcef.so; see
        // `plugin_library_path`.
        #[cfg(target_os = "linux")]
        if let Some(dir) = launcher.parent() {
            let inherited = std::env::var_os("LD_LIBRARY_PATH");
            if let Ok(joined) = std::env::join_paths(plugin_library_path(dir, inherited.as_deref())) {
                cmd.env("LD_LIBRARY_PATH", joined);
            }
        }
        #[cfg(target_os = "linux")]
        if is_web_page_plugin(plugin_file) {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let child = aurora_child::spawn(&mut cmd).map_err(|e| {
            if !is_web_page_plugin(plugin_file) {
                return e;
            }
            log::warn!("media: {} did not start: {e}", launcher.display());
            std::io::Error::new(e.kind(), PageStop::NotStarted)
        })?;
        #[cfg(target_os = "linux")]
        let watch = is_web_page_plugin(plugin_file).then(|| {
            sandbox::limit_memory(child.id());
            sandbox::Watch::start(child.id())
        });
        let web_page = is_web_page_plugin(plugin_file).then(|| WebPageRunning::start(Instant::now()));
        log::info!(
            "media: launched {} (port {port}) for {}",
            launcher.display(),
            plugin_file
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        Ok(PluginProcess {
            listener: Some(listener),
            stream: None,
            child: Some(child),
            state: ProcState::Launched,
            input: MessageFramer::default(),
            output: Vec::new(),
            heartbeat: Instant::now() + LAUNCH_TIMEOUT,
            blocked: false,
            plugin_file: plugin_file.to_string_lossy().into_owned(),
            plugin_dir: plugin_dir.to_string_lossy().into_owned(),
            shm: HashMap::new(),
            received: VecDeque::new(),
            sleep_time: 0.01,
            exit_deadline: None,
            plugin_version: String::new(),
            cpu_usage: 0.0,
            web_page,
            profile: None,
            #[cfg(target_os = "linux")]
            watch,
            stopped: None,
        })
    }

    /// Remove `profile`, the folder of this process's browser profile, once
    /// the process has ended (`cef_profile.rs`).
    pub(crate) fn remove_profile_after_exit(&mut self, profile: Profile) {
        self.profile = Some(profile);
    }

    pub fn state(&self) -> &ProcState {
        &self.state
    }

    pub fn is_running(&self) -> bool {
        self.state == ProcState::Running
    }

    pub fn is_done(&self) -> bool {
        matches!(self.state, ProcState::Done | ProcState::Error(_))
    }

    /// Whether a page may be asked of the browser: on Linux, once its
    /// sandbox was seen at work (`sandbox.rs`).
    pub(crate) fn page_allowed(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(watch) = &self.watch {
            return watch.seen() == sandbox::Seen::Sandboxed;
        }
        true
    }

    /// The browser says that its sandbox did not let a page process start.
    pub(crate) fn no_page_process(&mut self) {
        self.stopped = Some(PageStop::NoSandbox);
        self.fail(PageStop::NoSandbox.to_string());
    }

    /// Why the viewer itself ended the browser, if it did.
    pub(crate) fn stopped(&self) -> Option<PageStop> {
        self.stopped
    }

    /// Whether the browser had no sandbox because the plugins switched it
    /// off, on a system that would allow it (Linux, `sandbox.rs`).
    pub(crate) fn plugins_too_old(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(watch) = &self.watch {
            return watch.seen() == sandbox::Seen::SwitchedOff;
        }
        false
    }

    pub fn error(&self) -> Option<&str> {
        match &self.state {
            ProcState::Error(e) => Some(e),
            _ => None,
        }
    }

    fn fail(&mut self, why: String) {
        if !matches!(self.state, ProcState::Error(_)) {
            log::warn!("media: plugin {} failed: {why}", self.plugin_file);
        }
        self.state = ProcState::Error(why);
        self.stream = None;
        self.listener = None;
        let web_page = self.web_page.take();
        let profile = self.profile.take();
        if let Some(mut c) = self.child.take() {
            // Killing returns at once; waiting for the end does not when the
            // process is stuck in a driver (160 s in #3464), so the wait runs
            // on a thread of its own, as on a normal close.
            #[cfg(target_os = "linux")]
            if web_page.is_some() {
                sandbox::kill_group(c.id());
            }
            let _ = c.kill();
            end_in_background(c, None, Duration::ZERO, web_page, profile);
        }
    }

    /// Queue a message on the socket (sent by the next `idle`).
    pub fn send(&mut self, m: &PluginMessage) {
        if self.stream.is_none() {
            return;
        }
        if m.has("blocking_response") {
            self.blocked = false;
            // LLPluginProcessParent::sendMessage resets the timeout after
            // a blocking request: the resident may have taken any time.
            self.heartbeat = Instant::now() + LOCKUP_TIMEOUT;
        }
        log::trace!("media → plugin: {}:{}", m.class, m.name);
        self.output.extend_from_slice(m.generate().as_bytes());
        self.output.push(0);
    }

    /// setSleepTime: how long the plugin sleeps between idles.
    pub fn set_sleep_time(&mut self, t: f64, force: bool) {
        if force || (t - self.sleep_time).abs() > 1e-6 {
            self.sleep_time = t;
            let m = PluginMessage::new(CLASS_INTERNAL, "sleep_time").with("time", t);
            self.send(&m);
        }
    }

    /// Messages for the media class, in arrival order.
    pub fn take_messages(&mut self) -> VecDeque<PluginMessage> {
        std::mem::take(&mut self.received)
    }

    pub fn add_shared_memory(&mut self, size: usize) -> Option<String> {
        let seg = SharedMemory::create(size)?;
        let name = seg.name().to_string();
        let m = PluginMessage::new(CLASS_INTERNAL, "shm_add")
            .with("name", name.as_str())
            .with("size", size as i32);
        self.shm.insert(name.clone(), seg);
        self.send(&m);
        Some(name)
    }

    /// The plugin unmaps first; ours is released on shm_remove_response.
    pub fn remove_shared_memory(&mut self, name: &str) {
        if self.shm.contains_key(name) {
            let m = PluginMessage::new(CLASS_INTERNAL, "shm_remove").with("name", name);
            self.send(&m);
        }
    }

    pub fn shared_memory(&self, name: &str) -> Option<&SharedMemory> {
        self.shm.get(name)
    }

    /// requestShutdown: ask the plugin to exit; killed if it lingers.
    pub fn shutdown(&mut self) {
        match self.state {
            ProcState::Running | ProcState::Loading | ProcState::Connected => {
                let m = PluginMessage::new(CLASS_INTERNAL, "shutdown_plugin");
                self.send(&m);
                let _ = self.pump_output();
                self.state = ProcState::Exiting;
                self.exit_deadline = Some(Instant::now() + EXIT_TIMEOUT);
            }
            ProcState::Launched => self.fail("shut down before connecting".into()),
            _ => {}
        }
    }

    fn child_exited(&mut self) -> bool {
        match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(Some(status))) => {
                log::info!("media: plugin process exited ({status})");
                self.child = None;
                self.web_page = None;
                if let Some(mut profile) = self.profile.take() {
                    profile.ended();
                }
                true
            }
            Some(Ok(None)) => false,
            Some(Err(_)) | None => true,
        }
    }

    pub fn idle(&mut self) {
        #[cfg(target_os = "linux")]
        if !matches!(self.state, ProcState::Done | ProcState::Error(_))
            && let Some(stop) = self.watch.as_ref().and_then(|w| match w.seen() {
                sandbox::Seen::Open | sandbox::Seen::SwitchedOff => Some(PageStop::NoSandbox),
                sandbox::Seen::Greedy => Some(PageStop::Memory),
                sandbox::Seen::Starting | sandbox::Seen::Sandboxed => None,
            })
        {
            self.stopped = Some(stop);
            return self.fail(stop.to_string());
        }
        match self.state {
            ProcState::Done | ProcState::Error(_) => return,
            ProcState::Exiting => {
                let _ = self.pump_output();
                let _ = self.pump_input();
                if self.child_exited() {
                    self.state = ProcState::Done;
                    self.stream = None;
                } else if self.exit_deadline.is_some_and(|d| Instant::now() > d) {
                    self.fail("did not exit in time".into());
                }
                return;
            }
            _ => {}
        }
        if self.state == ProcState::Launched {
            match self.listener.as_ref().map(|l| l.accept()) {
                Some(Ok((stream, _))) => {
                    let _ = stream.set_nonblocking(true);
                    let _ = stream.set_nodelay(true);
                    self.stream = Some(stream);
                    self.listener = None;
                    self.state = ProcState::Connected;
                }
                Some(Err(e)) if e.kind() == ErrorKind::WouldBlock => {}
                Some(Err(e)) => return self.fail(format!("accept: {e}")),
                None => {}
            }
        }
        if self.stream.is_some() {
            if let Err(e) = self.pump_output() {
                return self.fail(format!("send: {e}"));
            }
            if let Err(e) = self.pump_input() {
                return self.fail(format!("receive: {e}"));
            }
        }
        // pluginLockedUpOrQuit
        if self.child_exited() {
            return self.fail("plugin process quit".into());
        }
        if self.timed_out(Instant::now()) {
            self.fail(
                if self.state == ProcState::Running {
                    "plugin locked up"
                } else {
                    "plugin launch timed out"
                }
                .into(),
            );
        }
    }

    fn timed_out(&self, now: Instant) -> bool {
        !self.blocked && now > self.heartbeat
    }

    fn pump_output(&mut self) -> std::io::Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        while !self.output.is_empty() {
            match stream.write(&self.output) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => {
                    self.output.drain(..n);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Read at most [`INPUT_BUDGET`] bytes from the plugin, then handle every
    /// complete message, in order. The budget keeps one frame short however
    /// much the plugin has queued (issue #2882: the old loop read until the
    /// socket was empty, which a plugin writing as fast as it is read never
    /// allows, then took each message off the front of one buffer, which
    /// grows with the square of the backlog); the rest stays in the socket
    /// for the next `idle`.
    fn pump_input(&mut self) -> std::io::Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        // The messages read before an error or the end are still handled.
        let end = read_budgeted(stream, &mut self.input, INPUT_BUDGET);
        while let Some(raw) = self.input.next_message() {
            let len = raw.len();
            match PluginMessage::parse(raw) {
                Some(m) => self.receive(m),
                None => log::debug!("media: unparsable plugin message ({} bytes)", len + 1),
            }
        }
        match end? {
            ReadEnd::Drained => {}
            // More is waiting: the plugin is talking, so it is not locked up
            // even while its heartbeat still waits behind the rest.
            ReadEnd::Budget => {
                if self.state == ProcState::Running {
                    self.heartbeat = self.heartbeat.max(Instant::now() + LOCKUP_TIMEOUT);
                }
            }
            ReadEnd::Closed if self.state == ProcState::Exiting => self.stream = None,
            ReadEnd::Closed => return Err(ErrorKind::ConnectionAborted.into()),
        }
        Ok(())
    }

    fn receive(&mut self, m: PluginMessage) {
        if m.has("blocking_request") {
            self.blocked = true;
        }
        if m.class != CLASS_INTERNAL {
            log::trace!("media ← plugin: {}:{}", m.class, m.name);
            self.received.push_back(m);
            return;
        }
        match m.name.as_str() {
            "hello" => {
                if self.state == ProcState::Connected {
                    let lp = PluginMessage::new(CLASS_INTERNAL, "load_plugin")
                        .with("file", self.plugin_file.as_str())
                        .with("dir", self.plugin_dir.as_str());
                    self.send(&lp);
                    self.state = ProcState::Loading;
                } else {
                    self.fail("hello in wrong state".into());
                }
            }
            "load_plugin_response" => {
                if self.state == ProcState::Loading {
                    self.plugin_version = m.string("plugin_version");
                    log::info!("media: plugin version {}", self.plugin_version);
                    let t = self.sleep_time;
                    self.set_sleep_time(t, true);
                    self.state = ProcState::Running;
                    self.heartbeat = Instant::now() + LOCKUP_TIMEOUT;
                } else {
                    self.fail("load_plugin_response in wrong state".into());
                }
            }
            "heartbeat" => {
                self.heartbeat = Instant::now() + LOCKUP_TIMEOUT;
                self.cpu_usage = m.real("cpu_usage");
            }
            "shm_add_response" => {}
            "shm_remove_response" => {
                let name = m.string("name");
                self.shm.remove(&name);
            }
            other => log::debug!("media: unknown internal message {other}"),
        }
    }
}

/// Splits the plugin's byte stream into its `\0`-terminated messages. The
/// bytes are walked forward once: handing out a message only moves the start
/// offset, and the consumed front is dropped once, before the next bytes are
/// appended (only a partial message is left to move by then), so the cost
/// stays linear in the data received.
#[derive(Default)]
struct MessageFramer {
    buf: Vec<u8>,
    /// Start of the first message not handed out yet.
    start: usize,
    /// Where the search for the next `\0` resumes: `start..scanned` holds
    /// none, so a long message arriving over several reads is scanned once.
    scanned: usize,
}

impl MessageFramer {
    fn push(&mut self, bytes: &[u8]) {
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.scanned -= self.start;
            self.start = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete message, without its `\0`.
    fn next_message(&mut self) -> Option<&[u8]> {
        match self.buf[self.scanned..].iter().position(|&b| b == 0) {
            Some(i) => {
                let begin = self.start;
                let end = self.scanned + i;
                self.start = end + 1;
                self.scanned = self.start;
                Some(&self.buf[begin..end])
            }
            None => {
                self.scanned = self.buf.len();
                None
            }
        }
    }

    /// Bytes received and not handed out yet.
    #[cfg(test)]
    fn pending(&self) -> usize {
        self.buf.len() - self.start
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadEnd {
    /// Nothing more is waiting for now.
    Drained,
    /// The budget is used up; more may be waiting.
    Budget,
    /// The other side closed the connection.
    Closed,
}

/// Read from the non-blocking `reader` into `framer` until it would block,
/// closes, or `budget` bytes were read.
fn read_budgeted(reader: &mut impl Read, framer: &mut MessageFramer, budget: usize) -> std::io::Result<ReadEnd> {
    let mut buf = [0u8; READ_CHUNK];
    let mut left = budget;
    while left > 0 {
        let want = left.min(buf.len());
        match reader.read(&mut buf[..want]) {
            Ok(0) => return Ok(ReadEnd::Closed),
            Ok(n) => {
                framer.push(&buf[..n]);
                left -= n;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(ReadEnd::Drained),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(ReadEnd::Budget)
}

impl Drop for PluginProcess {
    fn drop(&mut self) {
        if matches!(self.state, ProcState::Running | ProcState::Loading | ProcState::Connected) {
            self.shutdown();
        }
        // give the plugin time to shut CEF down cleanly, then make sure it is gone
        if let Some(child) = self.child.take() {
            end_in_background(child, self.stream.take(), EXIT_TIMEOUT, self.web_page.take(), self.profile.take());
        }
    }
}

/// Ends `child` on a thread of its own: gives it `grace` to quit by itself,
/// then closes `stream`, kills it and waits for it to end. A web page
/// plugin's `web_page` and `profile` are dropped once it has ended, its
/// profile removed only when the wait saw the end (dropped at once if the
/// thread cannot start: nothing then watches the process, and the profile
/// stays for the start-up purge). Nothing here runs on the caller's thread,
/// which is the UI thread. Returns the thread, for the tests.
fn end_in_background(
    child: Child,
    stream: Option<TcpStream>,
    grace: Duration,
    web_page: Option<WebPageRunning>,
    profile: Option<Profile>,
) -> Option<std::thread::JoinHandle<()>> {
    let mut child = Reap(child);
    #[cfg(target_os = "linux")]
    let leads_group = web_page.is_some();
    let spawned = std::thread::Builder::new().name("media plugin exit".into()).spawn(move || {
        // both dropped once the process has ended
        let mut profile = profile;
        let _web_page = web_page;
        let mut reaped = || {
            if let Some(profile) = profile.as_mut() {
                profile.ended();
            }
        };
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.0.try_wait() {
                return reaped();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(stream);
        #[cfg(target_os = "linux")]
        if leads_group {
            sandbox::kill_group(child.0.id());
        }
        let _ = child.0.kill();
        #[cfg(test)]
        held_exit(child.0.id());
        if child.0.wait().is_ok() {
            reaped();
        }
    });
    spawned
        .map_err(|e| log::warn!("media: no thread to end the plugin process: {e}"))
        .ok()
}

/// A plugin process handed to the exit thread. If that thread cannot start,
/// the closure, and this with it, is dropped on the caller's thread: it then
/// reaps the process only if it has already ended (`try_wait`), never waits,
/// so the UI thread cannot block; a process still stuck in a driver stays
/// until the viewer exits. Once the exit thread's `wait` has returned, std
/// keeps the status and `try_wait` sends nothing.
struct Reap(Child);

impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.try_wait();
    }
}

/// Tests only: the exit threads of these pids wait here before their
/// `wait`, so a test can see that the caller did not wait (10 s at most).
#[cfg(test)]
static HELD_EXITS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn held_exit(pid: u32) {
    let until = Instant::now() + Duration::from_secs(10);
    while HELD_EXITS.lock().is_ok_and(|held| held.contains(&pid)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `LD_LIBRARY_PATH` of the plugin process on Linux: SLPlugin's folder
/// (Aurora's pack keeps libcef.so there, in `llplugin/`), then the `lib`
/// folder beside it when there is one (a Legacy Viewer install chosen as the
/// plugins folder: `bin/SLPlugin`, `lib/libcef.so`; its wrapper.sh puts
/// `lib` first in LD_LIBRARY_PATH, indra/newview/linux_tools/wrapper.sh),
/// then the inherited value. The folder is resolved first, as wrapper.sh
/// resolves its own path with `readlink -f`: `lib` sits beside the real
/// `bin`, not beside a link to it. Empty entries are dropped: the loader
/// reads one as the current folder, which wrapper.sh adds when
/// LD_LIBRARY_PATH was unset or empty.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn plugin_library_path(launcher_dir: &Path, inherited: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let dir = launcher_dir.canonicalize().unwrap_or_else(|_| launcher_dir.to_path_buf());
    let mut paths = vec![dir.clone()];
    if let Some(lib) = dir.parent().map(|p| p.join("lib")).filter(|lib| lib.is_dir()) {
        paths.push(lib);
    }
    if let Some(old) = inherited {
        paths.extend(std::env::split_paths(old).filter(|p| !p.as_os_str().is_empty()));
    }
    paths
}

/// File names of the launcher: `SLPlugin.exe` on Windows, `SLPlugin`
/// elsewhere.
const LAUNCHERS: &[&str] = if cfg!(windows) {
    &["SLPlugin.exe", "slplugin.exe"]
} else {
    &["SLPlugin"]
};

/// Where SLPlugin and the media plugin libraries live.
#[derive(Debug, Clone)]
pub struct PluginPaths {
    pub launcher: PathBuf,
    pub plugin_dir: PathBuf,
}

impl PluginPaths {
    /// Path of a plugin library (`media_plugin_cef`, `media_plugin_libvlc`,
    /// `media_plugin_gstreamer`): `<name>.dll` on Windows, `<name>.dylib` on
    /// macOS (LLDir_Mac::getLLPluginFilename), `lib<name>.so` elsewhere.
    pub fn plugin_file(&self, basename: &str) -> PathBuf {
        let file = if cfg!(windows) {
            format!("{basename}.dll")
        } else if cfg!(target_os = "macos") {
            format!("{basename}.dylib")
        } else {
            format!("lib{basename}.so")
        };
        self.plugin_dir.join(file)
    }

    pub fn has_plugin(&self, basename: &str) -> bool {
        self.plugin_file(basename).is_file()
    }

    /// A folder holding `llplugin\` and SLPlugin (either inside `llplugin\`,
    /// as in Aurora's pack, or next to it, as in a Firestorm / SL install);
    /// on macOS, a folder holding SLPlugin.app ([`Self::bundle_in`]).
    pub fn in_dir(dir: &Path) -> Option<PluginPaths> {
        if cfg!(target_os = "macos") {
            return Self::bundle_in(dir);
        }
        let plugin_dir = dir.join("llplugin");
        if !plugin_dir.is_dir() {
            return None;
        }
        for exe in LAUNCHERS {
            for base in [dir, plugin_dir.as_path()] {
                let launcher = base.join(exe);
                if launcher.is_file() {
                    return Some(PluginPaths {
                        launcher,
                        plugin_dir: plugin_dir.clone(),
                    });
                }
            }
        }
        None
    }

    /// macOS: SLPlugin.app laid out as in the Legacy Viewer's application
    /// (indra/llfilesystem/lldir_mac.cpp: the launcher in its Contents/MacOS,
    /// the plugins, CEF's framework and helpers and LibVLC in its
    /// Contents/Frameworks, the folder SLPlugin runs in). Found in
    /// `llplugin/` (Aurora's pack), in the folder itself, or in the
    /// Contents/Resources of an application chosen as the folder (an
    /// installed Legacy Viewer's .app).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn bundle_in(dir: &Path) -> Option<PluginPaths> {
        [dir.join("llplugin"), dir.to_path_buf(), dir.join("Contents").join("Resources")]
            .into_iter()
            .map(|base| base.join("SLPlugin.app"))
            .find_map(|app| {
                let contents = app.join("Contents");
                let launcher = contents.join("MacOS").join("SLPlugin");
                launcher.is_file().then(|| PluginPaths {
                    launcher,
                    plugin_dir: contents.join("Frameworks"),
                })
            })
    }

    /// Search order: the folder chosen by the user, the viewer's own folder,
    /// then Aurora's media plugins pack. The plugins of another program are
    /// only used when the user names its folder: an installed Firestorm or
    /// Second Life viewer is not looked for.
    ///
    /// A relative folder is made absolute against the viewer's current folder
    /// first: SLPlugin is started in `plugin_dir`, so a relative launcher
    /// (Unix), `LD_LIBRARY_PATH` (Linux) or plugin file and folder sent in
    /// `load_plugin` would then be looked for from there and never found.
    /// `std::path::absolute`, not `canonicalize`, so that Windows paths keep
    /// no `\\?\` prefix and links stay as the user chose them. A folder that
    /// cannot be made absolute (current folder deleted) is skipped.
    pub fn discover(explicit: Option<&Path>, pack: Option<&Path>) -> Option<PluginPaths> {
        let own = std::env::current_exe().ok();
        let own = own.as_deref().and_then(Path::parent);
        [explicit, own, pack]
            .into_iter()
            .flatten()
            .filter_map(|dir| std::path::absolute(dir).ok())
            .find_map(|dir| PluginPaths::in_dir(&dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A running process on the viewer's end of a loopback connection, and
    /// the plugin's end.
    fn running(heartbeat: Instant) -> (PluginProcess, TcpStream) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listener");
        let plugin = TcpStream::connect(listener.local_addr().expect("address")).expect("connect");
        let (stream, _) = listener.accept().expect("accept");
        stream.set_nonblocking(true).expect("non-blocking");
        let process = PluginProcess {
            listener: None,
            stream: Some(stream),
            child: None,
            state: ProcState::Running,
            input: MessageFramer::default(),
            output: Vec::new(),
            heartbeat,
            blocked: false,
            plugin_file: String::new(),
            plugin_dir: String::new(),
            shm: HashMap::new(),
            received: VecDeque::new(),
            sleep_time: 0.01,
            exit_deadline: None,
            plugin_version: String::new(),
            cpu_usage: 0.0,
            web_page: None,
            profile: None,
            #[cfg(target_os = "linux")]
            watch: None,
            stopped: None,
        };
        (process, plugin)
    }

    /// A process that ends at once, on every system.
    fn quick() -> Command {
        if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "exit", "0"]);
            cmd
        } else {
            Command::new("true")
        }
    }

    #[test]
    fn the_browser_profile_goes_once_its_process_has_ended() {
        let root = std::env::temp_dir().join(format!("aurora-plugin-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache_path = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
        // a web page plugin launched as `launch` does, with its profile
        let launched = |state: ProcState| {
            let (mut process, plugin) = running(Instant::now() + Duration::from_secs(60));
            let child = quick().spawn().expect("spawn");
            let profile = Profile::create(&cache_path, child.id()).expect("profile");
            let dir = profile.dir().to_path_buf();
            let made = dir.join("cef_cache").join(child.id().to_string()).join("Default");
            std::fs::create_dir_all(&made).expect("profile");
            std::fs::write(made.join("Cookies"), b"db").expect("file");
            process.child = Some(child);
            process.remove_profile_after_exit(profile);
            process.state = state;
            (process, plugin, dir)
        };
        let gone = |dir: &Path| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while dir.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            !dir.exists()
        };
        // asked to quit, and seen to have quit by `idle`
        let (mut process, _plugin, dir) = launched(ProcState::Exiting);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !process.is_done() && Instant::now() < deadline {
            process.idle();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(process.is_done());
        assert!(gone(&dir));
        // dropped while it runs: the exit thread sees its end
        let (process, _plugin, dir) = launched(ProcState::Running);
        drop(process);
        assert!(gone(&dir));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn web_pages_give_their_count_and_the_newest_and_oldest_ages() {
        let now = Instant::now() + Duration::from_secs(1000);
        assert_eq!(WebPages::of(&[], now), WebPages::default());
        let starts = [
            now - Duration::from_secs(185),
            now - Duration::from_millis(12_400),
            now - Duration::from_secs(900),
        ];
        assert_eq!(
            WebPages::of(&starts, now),
            WebPages {
                running: 3,
                newest_s: 12,
                oldest_s: 900
            }
        );
        // a start noted after `now` (another thread) counts as just started
        assert_eq!(WebPages::of(&[now + Duration::from_secs(1)], now).newest_s, 0);
    }

    #[test]
    fn a_web_page_counts_while_its_process_runs() {
        let listed = |id: u64| {
            WEB_PAGES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|(i, _)| *i == id)
        };
        let page = WebPageRunning::start(Instant::now());
        let id = page.0;
        assert!(listed(id));
        let (mut process, _plugin) = running(Instant::now() + Duration::from_secs(60));
        process.web_page = Some(page);
        process.fail("test".into());
        assert!(!listed(id), "a failed plugin with no process left is not counted");
        let page = WebPageRunning::start(Instant::now());
        let id = page.0;
        let (mut process, _plugin) = running(Instant::now() + Duration::from_secs(60));
        process.web_page = Some(page);
        drop(process);
        assert!(!listed(id), "a dropped plugin with no process left is not counted");
    }

    #[cfg(unix)]
    #[test]
    fn a_closed_web_page_counts_until_its_process_quits() {
        let listed = |id: u64| {
            WEB_PAGES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|(i, _)| *i == id)
        };
        // a plugin that quits by itself within the exit grace, as CEF does
        // once asked to shut down
        let (mut process, _plugin) = running(Instant::now() + Duration::from_secs(60));
        process.child = Some(Command::new("sleep").arg("1").spawn().expect("sleep"));
        let page = WebPageRunning::start(Instant::now());
        let id = page.0;
        process.web_page = Some(page);
        drop(process);
        assert!(listed(id), "still quitting: still counted");
        let deadline = Instant::now() + Duration::from_secs(10);
        while listed(id) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!listed(id), "no longer counted once it has quit");
    }

    #[test]
    fn only_a_web_page_on_windows_gets_the_chromium_switch_after_the_port() {
        let dir = Path::new("llplugin");
        let args = |file: &str, windows| launcher_args(50123, &dir.join(file), windows);
        assert_eq!(
            args("media_plugin_cef.dll", true),
            ["50123", "--optimization-guide-performance-class=8"]
        );
        assert_eq!(args("media_plugin_libvlc.dll", true), ["50123"]);
        for file in ["media_plugin_cef.dll", "libmedia_plugin_cef.so", "media_plugin_cef.dylib"] {
            assert_eq!(args(file, false), ["50123"], "{file}");
        }
    }

    #[test]
    fn a_web_page_on_windows_needs_its_own_launcher_and_ordinary_rights() {
        let dir = std::env::temp_dir().join(format!("aurora-web-page-launcher-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("fixture");
        // the plugins of the Second Life viewer or Firestorm: SLPlugin.exe alone
        std::fs::write(dir.join("SLPlugin.exe"), b"").expect("fixture");
        assert_eq!(web_page_launcher(&dir, false), Err(PageStop::OtherPlugins));
        std::fs::write(dir.join(WEB_PAGE_LAUNCHER), b"").expect("fixture");
        assert_eq!(web_page_launcher(&dir, false), Ok(dir.join(WEB_PAGE_LAUNCHER)));
        assert_eq!(web_page_launcher(&dir, true), Err(PageStop::Administrator));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_page_process_the_sandbox_refused_ends_the_browser_with_its_reason() {
        let (mut process, _plugin) = running(Instant::now() + LOCKUP_TIMEOUT);
        process.no_page_process();
        assert!(process.error().is_some());
        assert_eq!(process.stopped(), Some(PageStop::NoSandbox));
    }

    #[test]
    fn only_the_web_page_plugin_is_counted() {
        for web in ["libmedia_plugin_cef.so", "media_plugin_cef.dll", "media_plugin_cef.dylib"] {
            assert!(is_web_page_plugin(Path::new(web)), "{web}");
        }
        for other in [
            "libmedia_plugin_gstreamer.so",
            "media_plugin_libvlc.dll",
            "media_plugin_cef_extra.dll",
        ] {
            assert!(!is_web_page_plugin(Path::new(other)), "{other}");
        }
    }

    /// `count` media messages numbered from 0, each ended by its `\0`.
    fn numbered(count: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        for i in 0..count {
            let m = PluginMessage::new("media", "navigate_complete").with("index", i as i32);
            bytes.extend_from_slice(m.generate().as_bytes());
            bytes.push(0);
        }
        bytes
    }

    /// A non-blocking stream holding a backlog: `chunk` bytes per read at
    /// most, then `WouldBlock` once it is empty.
    struct Backlog {
        data: Vec<u8>,
        pos: usize,
        chunk: usize,
    }

    impl Read for Backlog {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.chunk).min(self.data.len() - self.pos);
            if n == 0 {
                return Err(ErrorKind::WouldBlock.into());
            }
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn indices(framer: &mut MessageFramer, into: &mut Vec<i32>) {
        while let Some(raw) = framer.next_message() {
            into.push(PluginMessage::parse(raw).expect("message").s32("index"));
        }
    }

    #[test]
    fn many_messages_in_one_read_come_out_in_order() {
        let mut framer = MessageFramer::default();
        framer.push(&numbered(5000));
        let mut seen = Vec::new();
        indices(&mut framer, &mut seen);
        assert_eq!(seen, (0..5000).collect::<Vec<_>>());
        assert_eq!(framer.pending(), 0);
        // the next bytes start a fresh message
        framer.push(&numbered(1));
        indices(&mut framer, &mut seen);
        assert_eq!(seen.len(), 5001);
        assert_eq!(seen[5000], 0);
    }

    #[test]
    fn a_message_split_across_reads_is_handed_out_once_complete() {
        let bytes = numbered(3);
        // every split point, including inside a terminator's neighbours
        for cut in 0..=bytes.len() {
            let mut framer = MessageFramer::default();
            let mut seen = Vec::new();
            framer.push(&bytes[..cut]);
            indices(&mut framer, &mut seen);
            framer.push(&bytes[cut..]);
            indices(&mut framer, &mut seen);
            assert_eq!(seen, vec![0, 1, 2], "cut at {cut}");
            assert_eq!(framer.pending(), 0);
        }
        // one byte per read
        let mut framer = MessageFramer::default();
        let mut seen = Vec::new();
        for b in &bytes {
            framer.push(std::slice::from_ref(b));
            indices(&mut framer, &mut seen);
        }
        assert_eq!(seen, vec![0, 1, 2]);
    }

    #[test]
    fn a_huge_backlog_is_read_within_the_budget_of_each_frame_and_nothing_is_lost() {
        let count = 100_000;
        let data = numbered(count);
        let total = data.len();
        let largest = data.split(|&b| b == 0).map(<[u8]>::len).max().unwrap_or(0);
        let mut stream = Backlog {
            data,
            pos: 0,
            chunk: READ_CHUNK,
        };
        let mut framer = MessageFramer::default();
        let mut seen = Vec::with_capacity(count);
        let started = Instant::now();
        let mut frames = 0;
        loop {
            let before = stream.pos;
            let end = read_budgeted(&mut stream, &mut framer, INPUT_BUDGET).expect("read");
            assert!(stream.pos - before <= INPUT_BUDGET, "frame {frames} read past its budget");
            indices(&mut framer, &mut seen);
            // only a partial message is ever carried to the next frame
            assert!(framer.pending() <= largest);
            frames += 1;
            if end == ReadEnd::Drained {
                break;
            }
            assert_eq!(end, ReadEnd::Budget);
        }
        assert_eq!(seen, (0..count as i32).collect::<Vec<_>>());
        assert_eq!(frames, total / INPUT_BUDGET + 1);
        // Linear work: well under a second even in a debug build (the old
        // reader took minutes on such a backlog).
        assert!(started.elapsed() < Duration::from_secs(30), "{:?}", started.elapsed());
    }

    #[test]
    fn a_closed_connection_still_delivers_what_was_read() {
        let mut framer = MessageFramer::default();
        let mut seen = Vec::new();
        let mut closed: &[u8] = &numbered(2);
        assert_eq!(
            read_budgeted(&mut closed, &mut framer, INPUT_BUDGET).expect("read"),
            ReadEnd::Closed
        );
        indices(&mut framer, &mut seen);
        assert_eq!(seen, vec![0, 1]);
    }

    #[test]
    fn a_flooding_plugin_is_read_a_budget_per_idle_in_order_and_stays_alive() {
        let (mut process, mut plugin) = running(Instant::now() + LOCKUP_TIMEOUT);
        let count = 20_000;
        let data = numbered(count);
        let shortest = data.split(|&b| b == 0).map(<[u8]>::len).filter(|&n| n > 0).min().unwrap_or(1) + 1;
        let writer = std::thread::spawn(move || {
            plugin.write_all(&data).expect("write");
            plugin
        });
        let mut seen = Vec::with_capacity(count);
        let deadline = Instant::now() + Duration::from_secs(60);
        while seen.len() < count {
            assert!(Instant::now() < deadline, "only {} of {count} messages arrived", seen.len());
            process.pump_input().expect("pump");
            let got = process.take_messages();
            // one budget of bytes, plus the message completed from before
            assert!(got.len() <= INPUT_BUDGET / shortest + 1, "{} messages in one idle", got.len());
            seen.extend(got.iter().map(|m| m.s32("index")));
            if got.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(seen, (0..count as i32).collect::<Vec<_>>());
        assert!(!process.timed_out(Instant::now()));
        drop(writer.join().expect("writer"));
        process.state = ProcState::Done;
    }

    #[test]
    fn media_file_picker_suspends_lockup_timeout_until_the_blocking_response() {
        let now = Instant::now();
        let (mut process, _plugin) = running(now - Duration::from_secs(1));
        assert!(process.timed_out(now));
        process.receive(
            PluginMessage::new("media", "pick_file")
                .with("blocking_request", true)
                .with("multiple_files", true),
        );
        assert!(!process.timed_out(now + Duration::from_secs(600)));
        assert_eq!(process.take_messages().front().expect("file request").name, "pick_file");
        // Ordinary traffic must not release the wait for the picker.
        process.send(&PluginMessage::new("media", "set_volume").with("volume", 0.5));
        assert!(!process.timed_out(now + Duration::from_secs(600)));
        process.send(&crate::file_picker::response(Vec::new()));
        assert!(!process.blocked);
        assert!(!process.timed_out(Instant::now()));
        assert!(process.timed_out(Instant::now() + LOCKUP_TIMEOUT + Duration::from_secs(1)));
        process.state = ProcState::Done;
    }

    fn folder(root: &Path, name: &str, launcher_inside: bool) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join("llplugin")).expect("fixture");
        let launcher = if launcher_inside { dir.join("llplugin") } else { dir.clone() }.join(LAUNCHERS[0]);
        std::fs::write(launcher, b"").expect("fixture");
        dir
    }

    // (macOS looks for SLPlugin.app instead: the test below)
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_chosen_folder_comes_before_the_pack_and_nothing_else_is_searched() {
        let root = std::env::temp_dir().join(format!("aurora-media-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let chosen = folder(&root, "chosen", false);
        let pack = folder(&root, "pack", true);
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).expect("fixture");

        let found = PluginPaths::discover(Some(&chosen), Some(&pack)).expect("chosen folder");
        assert_eq!(found.launcher, chosen.join(LAUNCHERS[0]));
        // a folder without plugins falls through to the pack
        let found = PluginPaths::discover(Some(&empty), Some(&pack)).expect("pack");
        assert_eq!(found.launcher, pack.join("llplugin").join(LAUNCHERS[0]));
        assert_eq!(found.plugin_dir, pack.join("llplugin"));
        assert_eq!(
            found.plugin_file("media_plugin_cef"),
            pack.join("llplugin").join(if cfg!(windows) {
                "media_plugin_cef.dll"
            } else {
                "libmedia_plugin_cef.so"
            })
        );
        // no pack: nothing, even on a PC where another viewer is installed
        assert!(PluginPaths::discover(Some(&empty), None).is_none());
        assert!(PluginPaths::discover(None, None).is_none());
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn plugin_library_path_adds_the_lib_folder_beside_slplugin_and_drops_empty_entries() {
        let root = std::env::temp_dir().join(format!("aurora-media-ldpath-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // a Legacy Viewer install: bin/SLPlugin, lib/libcef.so
        let bin = root.join("legacy").join("bin");
        let lib = root.join("legacy").join("lib");
        std::fs::create_dir_all(&bin).expect("fixture");
        std::fs::create_dir_all(&lib).expect("fixture");
        // Aurora's pack: llplugin/SLPlugin, nothing beside llplugin
        let pack = root.join("pack").join("llplugin");
        std::fs::create_dir_all(&pack).expect("fixture");
        // the paths come back resolved (macOS' temp folder is a link,
        // Windows' gets its `\\?\` prefix)
        let (bin, lib, pack) = (
            bin.canonicalize().expect("fixture"),
            lib.canonicalize().expect("fixture"),
            pack.canonicalize().expect("fixture"),
        );
        let sep = if cfg!(windows) { ";" } else { ":" };

        assert_eq!(plugin_library_path(&bin, None), vec![bin.clone(), lib.clone()]);
        assert_eq!(plugin_library_path(&pack, None), vec![pack.clone()]);
        let inherited = std::ffi::OsString::from(format!("/usr/local/lib{sep}{sep}/opt/x"));
        assert_eq!(
            plugin_library_path(&pack, Some(&inherited)),
            vec![pack.clone(), PathBuf::from("/usr/local/lib"), PathBuf::from("/opt/x")]
        );
        // set but empty: no trailing empty entry (the current folder)
        assert_eq!(
            plugin_library_path(&bin, Some(std::ffi::OsStr::new(""))),
            vec![bin.clone(), lib.clone()]
        );
        // a link to the install's bin: lib is found beside the real folder
        #[cfg(unix)]
        {
            let link = root.join("link-to-bin");
            std::os::unix::fs::symlink(&bin, &link).expect("fixture");
            assert_eq!(plugin_library_path(&link, None), vec![bin.clone(), lib]);
        }
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn macos_finds_slplugin_app_in_the_pack_a_folder_or_an_application() {
        let root = std::env::temp_dir().join(format!("aurora-media-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bundle = |base: &Path| {
            let macos = base.join("SLPlugin.app").join("Contents").join("MacOS");
            std::fs::create_dir_all(&macos).expect("fixture");
            std::fs::write(macos.join("SLPlugin"), b"").expect("fixture");
            base.join("SLPlugin.app").join("Contents")
        };
        let pack = root.join("pack");
        let pack_contents = bundle(&pack.join("llplugin"));
        let legacy = root.join("Legacy.app");
        let legacy_contents = bundle(&legacy.join("Contents").join("Resources"));
        let found = PluginPaths::bundle_in(&pack).expect("pack");
        assert_eq!(found.launcher, pack_contents.join("MacOS").join("SLPlugin"));
        assert_eq!(found.plugin_dir, pack_contents.join("Frameworks"));
        let found = PluginPaths::bundle_in(&legacy).expect("an application");
        assert_eq!(found.plugin_dir, legacy_contents.join("Frameworks"));
        assert!(PluginPaths::bundle_in(&root).is_none(), "nothing directly in the root");
        let _ = std::fs::remove_dir_all(&root);
    }

    // (macOS looks for SLPlugin.app instead)
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_relative_folder_gives_an_absolute_launcher_and_plugin_dir() {
        // relative to the test's current folder, as a folder typed in the
        // preferences is relative to the viewer's
        let rel = PathBuf::from(format!("aurora-media-relative-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rel);
        folder(Path::new("."), rel.to_str().expect("ascii name"), false);
        let found = PluginPaths::discover(Some(&rel), None).expect("relative folder");
        let abs = std::env::current_dir().expect("current folder").join(&rel);
        std::fs::remove_dir_all(&rel).expect("cleanup");
        assert!(found.launcher.is_absolute(), "{}", found.launcher.display());
        assert_eq!(found.launcher, abs.join(LAUNCHERS[0]));
        assert_eq!(found.plugin_dir, abs.join("llplugin"));
    }

    /// Whether process `pid` still exists (a zombie counts: it is gone once
    /// reaped).
    #[cfg(unix)]
    fn exists(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_plugin_is_killed_and_reaped_off_the_callers_thread() {
        let (mut process, _plugin) = running(Instant::now());
        let child = Command::new("sleep").arg("30").spawn().expect("sleep");
        let pid = child.id();
        process.child = Some(child);
        // the exit thread's wait is held, as a process stuck in a driver
        // holds it: `fail` must not be the one waiting
        HELD_EXITS.lock().expect("held").push(pid);
        let started = Instant::now();
        process.fail("test".into());
        assert!(started.elapsed() < Duration::from_secs(1), "fail returned at once");
        assert!(exists(pid), "killed but not reaped by the caller");
        assert!(process.child.is_none(), "the process is handed off");
        assert!(process.error().is_some());
        HELD_EXITS.lock().expect("held").retain(|p| *p != pid);
        let deadline = Instant::now() + Duration::from_secs(10);
        while exists(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!exists(pid), "killed and reaped by the exit thread");
    }

    #[cfg(unix)]
    #[test]
    fn a_killed_web_page_counts_until_its_process_is_gone() {
        let listed = |id: u64| {
            WEB_PAGES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|(i, _)| *i == id)
        };
        let (mut process, _plugin) = running(Instant::now());
        let child = Command::new("sleep").arg("30").spawn().expect("sleep");
        let pid = child.id();
        process.child = Some(child);
        let page = WebPageRunning::start(Instant::now());
        let id = page.0;
        process.web_page = Some(page);
        // the exit thread's wait is held, as a process stuck in a driver holds it
        HELD_EXITS.lock().expect("held").push(pid);
        process.fail("test".into());
        assert!(process.web_page.is_none(), "handed to the exit thread");
        assert!(listed(id), "Chromium still runs: still counted");
        HELD_EXITS.lock().expect("held").retain(|p| *p != pid);
        let deadline = Instant::now() + Duration::from_secs(10);
        while listed(id) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!listed(id), "no longer counted once reaped");
        assert!(!exists(pid));
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_thread_waits_out_the_grace_then_kills() {
        let quick = Command::new("sleep").arg("0.1").spawn().expect("sleep");
        let started = Instant::now();
        end_in_background(quick, None, Duration::from_secs(20), None, None)
            .expect("thread")
            .join()
            .expect("join");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "a process that quits by itself is not waited for the whole grace"
        );

        let stuck = Command::new("sleep").arg("30").spawn().expect("sleep");
        let pid = stuck.id();
        let started = Instant::now();
        let exit = end_in_background(stuck, None, Duration::from_millis(200), None, None).expect("thread");
        std::thread::sleep(Duration::from_millis(50));
        assert!(exists(pid), "left alone during the grace");
        exit.join().expect("join");
        assert!(started.elapsed() >= Duration::from_millis(200), "the whole grace was given");
        assert!(!exists(pid), "killed once the grace is over");
    }
}
