// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llwatchdog.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The session's sign of life, for the report of a session that ends
//! without a word of its own (killed, frozen then ended, Windows gone):
//! every few seconds a thread writes `alive.txt` with the time, the last
//! time the window answered and the viewer's last state (screen, frame
//! rate, memory, graphics; numbers and fixed names only, see `State`).
//! When the window stops answering (Windows' own test, the one behind
//! "Not responding"; on Linux the main loop not going round for as long),
//! it saves the stacks of the main and render threads in `freeze.txt`,
//! removed again if the window answers once more; that freeze's length and
//! the time the window answered again then go into `alive.txt`, written at
//! once, so a session ended seconds later still tells it.
//! Until the window first answers, the sign of life also tells how far the
//! renderer's start went, and a start that shows no window for
//! `START_STACKS_AFTER` saves the same stacks in `start.txt`.
//! Legacy Viewer reference: llwatchdog.cpp (LLWatchdogTimeout), which ends
//! a frozen viewer itself; this one only observes, the user decides.

use std::path::Path;
use std::sync::Mutex;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
#[cfg(any(windows, target_os = "linux"))]
use std::sync::atomic::Ordering;
#[cfg(any(windows, target_os = "linux"))]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the window is tested.
const TICK: Duration = Duration::from_secs(1);
/// How often `alive.txt` is written.
const ALIVE_EVERY: Duration = Duration::from_secs(5);
/// While the window stays frozen, the stacks are read again this often: the
/// last ones show where it stays.
const RECAPTURE: Duration = Duration::from_secs(15);
/// `IsHungAppWindow` answers after this long without a message taken; on
/// Linux the main loop is taken for frozen after as long without a pass.
pub const HUNG_AFTER: u64 = 5;
/// The threads whose stacks a freeze report shows, after the main one.
const THREADS: &[&str] = &["aurora-render"];
/// A start that has shown no window for this long has its stacks saved
/// (`START_STACKS`), then again every `RECAPTURE` while it stays: the
/// reports of starts that never showed a window (#3351, #5177, #5529,
/// #5923) said nothing of where they stood. As long as an update's helper
/// waits for a sign of the start (aurora-updater's `START_STALL`). A slow
/// first start can still be making its pipelines then: the stacks are only
/// published when the window never showed, and the last ones, read again
/// while it waits, say where it stayed. The file is no record of the
/// viewer's own (`super::own_record`): a start the helper ended stays
/// unreported (`super::ended_by_update`).
#[cfg(any(windows, target_os = "linux"))]
const START_STACKS_AFTER: Duration = Duration::from_secs(90);
/// The stacks of a start that showed no window, removed once it shows one:
/// the report gives them only when the window was never shown.
pub const START_STACKS: &str = "start.txt";

static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// Linux: the main loop's last pass, in milliseconds since [`EPOCH`].
#[cfg(target_os = "linux")]
static PUMPED: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "linux")]
static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The session's `START_STACKS`, removed by `watch_window` itself: the
/// watchdog only sees the window at its next tick, and a viewer ended in
/// between would leave stacks of a start that went through.
#[cfg(any(windows, target_os = "linux"))]
static START_FILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// What the viewer was doing, noted by the app every few seconds. Only
/// numbers and names fixed in the code: the report publishes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `login`, `loading` or `world`.
    pub screen: &'static str,
    pub fps: f32,
    pub frame_ms: f32,
    pub window: (u32, u32),
    /// The graphics preset the settings match, `custom` otherwise.
    pub preset: &'static str,
    pub vram_used_mb: Option<u64>,
    pub vram_budget_mb: Option<u64>,
    /// The tightest headroom of the last minute: budget less usage,
    /// negative while the viewer was past the budget (vram.rs).
    pub vram_headroom_min_mb: Option<i64>,
    /// Texture memory pressure step and its maximum.
    pub texture_pressure: (u32, u32),
    pub objects: usize,
    pub avatars: usize,
    pub regions: usize,
    /// Swapchain recreations (window resizes among them) in the 10 s
    /// before this note, or before the GPU was lost.
    pub swapchain_10s: u64,
    /// The GPU effects and quality switches on, as fixed words
    /// ([`EFFECT_WORDS`]) with a number where they have a level, comma
    /// separated: `shadows3,contact-shadows,ao-gtao2,aa-smaa,scale100`.
    pub effects: String,
    /// Every option of Preferences › Graphics, as fixed words
    /// ([`OPTION_WORDS`]): a switch's word when it is on, a level or an
    /// amount as its word and a number (a fraction in hundredths), the
    /// options under a switch only when it is on. Kept apart from
    /// [`State::effects`], whose words the risk factors read.
    pub options: String,
    /// `focused`, `background`, `minimized` or `occluded`.
    pub window_state: &'static str,
    /// The latest GPU frame time measured, the longest one of the last
    /// 10 s (up to a GPU loss), and the pass that took most of each
    /// (`GpuElement::key`). A driver reset follows a GPU task of about 1.1 s
    /// on NVIDIA (measured, `HANG_AFTER` in aurora-render) and of Windows'
    /// 2 s setting otherwise: frames getting longer before the loss show it.
    /// The frame that hung is never measured.
    pub gpu_ms: Option<f32>,
    pub gpu_peak_ms: Option<f32>,
    pub gpu_peak_pass: Option<&'static str>,
    /// The ambient occlusion and contact shadows of that longest frame (ms),
    /// which its `effects` pass gathers with others.
    pub gpu_peak_ao_contact: Option<(f32, f32)>,
    /// The ray-traced passes of that longest frame (ms), in the same
    /// `effects` pass; None while nothing is traced.
    pub gpu_peak_traced: Option<f32>,
    pub gpu_last_pass: Option<&'static str>,
    /// Texture uploads since the previous note: how many and how many MB,
    /// and the most MB one frame uploaded in that time.
    pub uploads: (u32, f32),
    pub upload_peak_mb: f32,
    /// Seconds since the login began, since the world showed (None while
    /// loading) and since the agent's region changed (a teleport, a
    /// crossing).
    pub session_s: Option<u64>,
    pub world_s: Option<u64>,
    pub region_s: Option<u64>,
    /// Still loading: textures being fetched or decoded, textures waiting
    /// for their upload, geometry pending.
    pub loading: (usize, usize, usize),
    /// What is known of a GPU loss, as fixed words: the reason wgpu gave,
    /// what its message is about, and how the loss was first seen.
    pub loss: Option<(&'static str, &'static str, &'static str)>,
    /// The longest time the render thread was held by the GPU past 2 s
    /// (ms); 0 when it never was, and then no row.
    pub stall_ms: u64,
    /// The other Aurora viewers on this card and how many of them are in
    /// front (instances.rs); None when the registry does not run (demo).
    pub viewers_on_card: Option<(u32, u32)>,
    /// The card's memory in use by every program and by the others, in MB
    /// (gpu_load.rs, Windows only).
    pub card_used_mb: Option<u64>,
    pub card_others_mb: Option<u64>,
    /// The web page plugins running (aurora-media's `WebPages`): how many,
    /// and the seconds since the newest and the oldest started. Each runs a
    /// Chromium of its own, whose GPU work a loss can follow; written as 0
    /// with none, which an older viewer's report cannot say.
    pub web_pages: (usize, u64, u64),
}

/// The words of [`State::effects`], before an optional level number.
pub const EFFECT_WORDS: &[&str] = &[
    "shadows",
    "projector-shadows",
    "contact-shadows",
    "soft-shadows",
    "ray-tracing",
    "rt-lights",
    "rt-indirect",
    "rt-reflections",
    "ao-legacy",
    "ao-gtao",
    "ssr",
    "aa-fxaa",
    "aa-msaa",
    "aa-taa",
    "aa-smaa",
    "aa-fsr",
    "aa-dlss",
    "aa-dlaa",
    "aa-dlss-rr",
    "aa-metalfx",
    "dlss-fg",
    "blend-exact",
    "bloom",
    "glow",
    "indirect-light",
    "probes",
    "water-reflections",
    "mirrors",
    "scale",
    "draw",
    "hdr",
    "photo",
    "vr",
];

/// The words of [`State::options`], before an optional number, grouped by
/// the sections of Preferences › Graphics (`options` in app/crash_state.rs).
pub const OPTION_WORDS: &[&str] = &[
    // Environment
    "sky-time",
    "sky-fade",
    "night-legacy",
    "night-clock",
    "night-gain",
    "milky-way",
    "sky-ambient",
    "sun-rays",
    "sun-rays-strength",
    "curvature",
    "planet-km",
    "env-persist",
    // Ray tracing
    "rt",
    "rt-quality",
    "rt-sun-soft",
    "rt-lights",
    "rt-lamp-soft",
    "rt-lamps",
    "rt-indirect",
    "rt-gi-probes",
    "rt-reflections",
    // Anti-aliasing, graphics card, frames per second, parcels
    "aa",
    "dlss",
    "metalfx",
    "metalfx-reactive",
    "overlays",
    "scale-auto",
    "scale",
    "vsync",
    "fullscreen",
    "fps-cap",
    "bg-fps-cap",
    "bg-gpu-pause",
    "gpu-recovery",
    "gaming-leave-focus",
    "parcels",
    "parcels-same-owner",
    "parcels-same-group",
    // Quality
    "weather",
    "draw",
    "draw-stepping",
    "lod",
    "tree-lod",
    "particles",
    "attached-particles",
    "occlusion",
    "smooth-lod",
    "object-fade",
    "tex-auto",
    "tex-mb",
    "aniso",
    "max-tex",
    "avatars",
    "complexity",
    "attach-area",
    "complexity-notice",
    "loading-avatars",
    "avatar-cache",
    "complexity-mode",
    "avatar-physics",
    "physics-detail",
    "photo-quality",
    "photo-quality-crash-off",
    // Light
    "lights",
    "others-lights",
    "shadows",
    "projector-shadows",
    "projector-limit",
    "contact-shadows",
    "soft-shadows",
    "shadow-soft",
    "shadow-intensity",
    "ssao",
    "ao-method",
    "gtao",
    "indirect-light",
    "indirect-intensity",
    "exposure",
    "glow",
    "bloom",
    "bloom-strength",
    // Reflections and water
    "water-reflections",
    "mirrors",
    "ssr",
    "normals",
    "probes",
    "probe-count",
    "probe-range",
    "water-fx",
    "water-fx-quality",
    "water-waves",
    "water-absorption",
    "water-fresnel",
    "water-shore-foam",
    "water-wet-ground",
    "water-contact-foam",
    "water-crest-foam",
    "water-ripples",
    "water-caustics",
    "water-splashes",
    "water-bubbles",
    "wet-avatars",
    "wet-beads",
    "wet-line",
    "wet-drips",
    "wet-others",
    // Image
    "specular-aa",
    "blend",
    "fsr-quality",
    "dlss-model",
    "dlss-rr",
    "dlss-rr-model",
    "dlss-fg",
    "reflex",
    "fsr-sharpness",
    "fsr-fg",
    "metalfx-fg",
    "hdr",
    "tonemapper",
    "tonemap-mix",
    "sharpen",
    // Motion blur, world look, depth of field
    "motion-blur",
    "motion-blur-strength",
    "world-look",
    "dof",
    "dof-edit",
    "dof-focus",
    "dof-focus-point",
    "dof-f",
    "dof-focal",
    "dof-fov",
    "dof-coc",
    "dof-transition",
    "dof-quality",
    // Not an option: the draw lists built on the CPU (no
    // MULTI_DRAW_INDIRECT_COUNT, AURORA_CPU_CULL, or a scene past the GPU
    // tables)
    "cull-cpu",
];

/// The names `window_state` takes.
pub const WINDOW_STATES: &[&str] = &["focused", "background", "minimized", "occluded"];

impl State {
    pub(super) fn lines(&self, out: &mut String) {
        use std::fmt::Write;
        let _ = writeln!(out, "screen={}", self.screen);
        let _ = writeln!(out, "fps={:.1}", self.fps);
        let _ = writeln!(out, "frame_ms={:.1}", self.frame_ms);
        let _ = writeln!(out, "window={}x{}", self.window.0, self.window.1);
        let _ = writeln!(out, "preset={}", self.preset);
        if let (Some(used), Some(budget)) = (self.vram_used_mb, self.vram_budget_mb) {
            let _ = writeln!(out, "vram_mb={used}/{budget}");
        }
        if let Some(headroom) = self.vram_headroom_min_mb {
            let _ = writeln!(out, "vram_headroom_60s_mb={headroom}");
        }
        let _ = writeln!(out, "texture_pressure={}/{}", self.texture_pressure.0, self.texture_pressure.1);
        let _ = writeln!(out, "objects={}", self.objects);
        let _ = writeln!(out, "avatars={}", self.avatars);
        let _ = writeln!(out, "regions={}", self.regions);
        let _ = writeln!(out, "swapchain_10s={}", self.swapchain_10s);
        if !self.effects.is_empty() {
            let _ = writeln!(out, "effects={}", self.effects);
        }
        if !self.options.is_empty() {
            let _ = writeln!(out, "options={}", self.options);
        }
        if !self.window_state.is_empty() {
            let _ = writeln!(out, "window_state={}", self.window_state);
        }
        if let Some(ms) = self.gpu_ms {
            let _ = writeln!(out, "gpu_ms={ms:.1}");
        }
        if let Some(ms) = self.gpu_peak_ms {
            let _ = writeln!(out, "gpu_peak_ms={ms:.1}");
        }
        if let Some(pass) = self.gpu_peak_pass {
            let _ = writeln!(out, "gpu_peak_pass={pass}");
        }
        if let Some((ao, contact)) = self.gpu_peak_ao_contact {
            let _ = writeln!(out, "gpu_peak_ao_contact={ao:.1}/{contact:.1}");
        }
        if let Some(ms) = self.gpu_peak_traced {
            let _ = writeln!(out, "gpu_peak_traced={ms:.1}");
        }
        if let Some(pass) = self.gpu_last_pass {
            let _ = writeln!(out, "gpu_last_pass={pass}");
        }
        let _ = writeln!(out, "uploads={}/{:.1}", self.uploads.0, self.uploads.1);
        let _ = writeln!(out, "upload_peak_mb={:.1}", self.upload_peak_mb);
        if let Some(s) = self.session_s {
            let _ = writeln!(out, "session_s={s}");
        }
        if let Some(s) = self.world_s {
            let _ = writeln!(out, "world_s={s}");
        }
        if let Some(s) = self.region_s {
            let _ = writeln!(out, "region_s={s}");
        }
        let _ = writeln!(out, "loading={}/{}/{}", self.loading.0, self.loading.1, self.loading.2);
        if let Some((reason, cause, seen)) = self.loss {
            let _ = writeln!(out, "loss_reason={reason}");
            let _ = writeln!(out, "loss_cause={cause}");
            let _ = writeln!(out, "loss_seen_by={seen}");
        }
        if self.stall_ms > 0 {
            let _ = writeln!(out, "stall_ms={}", self.stall_ms);
        }
        if let Some((n, front)) = self.viewers_on_card {
            let _ = writeln!(out, "other_viewers={n}/{front}");
        }
        if let Some(mb) = self.card_used_mb {
            let _ = writeln!(out, "card_used_mb={mb}");
        }
        if let Some(mb) = self.card_others_mb {
            let _ = writeln!(out, "card_others_mb={mb}");
        }
        match self.web_pages {
            (0, _, _) => {
                let _ = writeln!(out, "web_pages=0");
            }
            (n, newest, oldest) => {
                let _ = writeln!(out, "web_pages={n}/{newest}/{oldest}");
            }
        }
    }
}

/// The app's latest state, kept for the next `alive.txt`.
pub fn note(state: State) {
    if let Ok(mut kept) = STATE.try_lock() {
        *kept = Some(state);
    }
}

/// The window to test, once it exists.
pub fn watch_window(window: &winit::window::Window) {
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            WINDOW.store(handle.hwnd.get() as usize, Ordering::SeqCst);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        pumped();
        WINDOW.store(1, Ordering::SeqCst);
    }
    // after the window is told (`save_start` asks it after writing): the
    // start's stacks go whichever of the two comes last
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(path) = START_FILE.get() {
        let _ = std::fs::remove_file(path);
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = window;
}

/// From the main loop at each pass (`about_to_wait`, which runs at every
/// pass of the loop as it polls): Linux has no system test of a hung
/// window, so the loop's own passes stand for the messages Windows sees
/// taken.
pub fn pumped() {
    #[cfg(target_os = "linux")]
    PUMPED.store(since_epoch(), Ordering::Relaxed);
}

#[cfg(target_os = "linux")]
fn since_epoch() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Whether the window stopped answering.
#[cfg(windows)]
fn window_hung(window: usize) -> bool {
    super::native::window_hung(window)
}

#[cfg(target_os = "linux")]
fn window_hung(_window: usize) -> bool {
    since_epoch().saturating_sub(PUMPED.load(Ordering::Relaxed)) >= HUNG_AFTER * 1000
}

/// Started from the main thread, whose handle it keeps.
pub fn start(dir: &Path) {
    #[cfg(any(windows, target_os = "linux"))]
    {
        let main = super::native::Thread::current();
        let _ = START_FILE.set(dir.join(START_STACKS));
        let dir = dir.to_owned();
        if let Err(error) = std::thread::Builder::new()
            .name("aurora-watchdog".into())
            .spawn(move || run(&dir, main.as_ref()))
        {
            eprintln!("crash watchdog not started: {error}");
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = dir;
}

fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[cfg(any(windows, target_os = "linux"))]
fn run(dir: &Path, main: Option<&super::native::Thread>) {
    let mut hung_since: Option<Instant> = None;
    let mut captured: Option<Instant> = None;
    let mut responsive: Option<u64> = None;
    let mut answered: Option<Answered> = None;
    let mut written: Option<Instant> = None;
    let started = Instant::now();
    let mut start_captured: Option<Instant> = None;
    let mut shown = false;
    // the demo's start that never shows its window waits less
    // (`AURORA_DEMO_CRASH=start-hang`, `super::demo_start_hang`)
    let start_stacks_after = if super::demo_mode() == Some("start-hang") {
        Duration::from_secs(10)
    } else {
        START_STACKS_AFTER
    };
    loop {
        std::thread::sleep(TICK);
        // A graphics driver gives a fatal signal its own handler when it
        // first compiles a shader, at any time in the session.
        #[cfg(target_os = "linux")]
        super::native::reclaim_lasting();
        let window = WINDOW.load(Ordering::Relaxed);
        if window == 0 {
            if started.elapsed() >= start_stacks_after && start_captured.is_none_or(|at| at.elapsed() >= RECAPTURE) {
                start_captured = Some(Instant::now());
                let stacks = stacks(&format!("Start: no window after {} s", started.elapsed().as_secs()), main);
                save_start(dir, stacks, || WINDOW.load(Ordering::SeqCst) != 0);
            }
        } else {
            if !shown {
                shown = true;
                // the start went through: its stacks no longer say anything,
                // and the sign of life tells the window at once, not at its
                // next 5 s note (a session ended in between would read
                // "never shown" with no stacks, as before them)
                let _ = std::fs::remove_file(dir.join(START_STACKS));
                written = None;
            }
            if window_hung(window) {
                let since = *hung_since.get_or_insert_with(Instant::now);
                if captured.is_none_or(|at| at.elapsed() >= RECAPTURE) {
                    captured = Some(Instant::now());
                    save_freeze(dir, main, since.elapsed().as_secs() + HUNG_AFTER);
                }
            } else {
                let now = unix();
                responsive = Some(now);
                if let Some(since) = hung_since.take() {
                    captured = None;
                    let after_s = since.elapsed().as_secs() + HUNG_AFTER;
                    answered = Some(came_out_of_freeze(dir, now, after_s));
                    written = Some(Instant::now());
                    // Only now: the frozen thread may have held the logger.
                    log::warn!("the window did not answer for about {after_s} s, then answered again");
                }
            }
        }
        if written.is_none_or(|at| at.elapsed() >= ALIVE_EVERY) {
            written = Some(Instant::now());
            write_alive(dir, responsive, answered);
        }
    }
}

/// The window answered again at `now` after `after_s` s: the sign of life
/// tells it at once, not at its next 5 s note, as Windows may end a window
/// it took for hung seconds after it answers again (0xCFFFFFFF, #5278) and
/// the report would then read "answering until the end". Written before
/// the freeze's stacks go and before the log line, which can block on a
/// logger the main thread holds: a viewer ended in between keeps the
/// freeze told one way or the other.
fn came_out_of_freeze(dir: &Path, now: u64, after_s: u64) -> Answered {
    let answered = Answered { at: now, after_s };
    write_alive(dir, Some(now), Some(answered));
    let _ = std::fs::remove_file(dir.join("freeze.txt"));
    answered
}

/// The last freeze the window came out of: when it answered again (Unix
/// seconds) and how long it had not answered, as the log line gives it.
#[derive(Clone, Copy)]
struct Answered {
    at: u64,
    after_s: u64,
}

/// Written apart then renamed: a session stopped midway leaves the last
/// complete one.
fn write_alive(dir: &Path, responsive: Option<u64>, answered: Option<Answered>) {
    use std::fmt::Write;
    let mut text = format!("tick={}\n", unix());
    if let Some(at) = responsive {
        let _ = writeln!(text, "responsive={at}");
    }
    if let Some(Answered { at, after_s }) = answered {
        let _ = writeln!(text, "answered_at={at}");
        let _ = writeln!(text, "answered_after_s={after_s}");
    }
    if let Some(memory) = crate::sys_probe::process_memory() {
        let _ = writeln!(text, "ram_mb={}", memory.working_set >> 20);
        // committed, resident or not: the working set alone said 97 MB of
        // a viewer whose memory Windows had paged out (#2998)
        let _ = writeln!(text, "private_mb={}", memory.private >> 20);
    }
    if let Some(pc) = crate::sys_probe::system_memory() {
        let _ = writeln!(text, "pc_ram_mb={}/{}", pc.available >> 20, pc.total >> 20);
        if pc.commit_limit > 0 {
            let _ = writeln!(text, "pc_commit_mb={}/{}", pc.committed >> 20, pc.commit_limit >> 20);
        }
    }
    if let Some(state) = STATE.try_lock().ok().and_then(|s| s.clone()) {
        state.lines(&mut text);
    }
    if responsive.is_none() {
        start_lines(&mut text, aurora_render::start_progress::snapshot());
    }
    let pending = dir.join("alive.pending");
    if std::fs::write(&pending, text).is_ok() {
        let _ = std::fs::rename(pending, dir.join("alive.txt"));
    }
}

/// Until the window first answers: the renderer's step and its pipelines
/// made, of those expected (`aurora_render::start_progress`), so a start
/// ended before it showed anything says where it stood. Fixed words and
/// numbers only: the report publishes them (the Startup step row).
fn start_lines(out: &mut String, progress: aurora_render::start_progress::Snapshot) {
    use aurora_render::start_progress::Phase;
    use std::fmt::Write;
    let step = match progress.phase {
        Phase::Starting => "starting",
        Phase::GpuDevice => "gpu-device",
        Phase::Pipelines => "pipelines",
        Phase::Ready => "ready",
    };
    let _ = writeln!(out, "start_step={step}");
    let _ = writeln!(out, "start_pipelines={}/{}", progress.pipelines, progress.expected);
}

/// A start's stacks (`START_STACKS`), unless its window showed while they
/// were read (`shown`, asked after): they would then tell a start that went
/// through as one that never showed its window.
#[cfg(any(windows, target_os = "linux"))]
fn save_start(dir: &Path, stacks: Vec<u8>, shown: impl FnOnce() -> bool) {
    write_stacks(dir, START_STACKS.trim_end_matches(".txt"), stacks);
    if shown() {
        let _ = std::fs::remove_file(dir.join(START_STACKS));
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn save_freeze(dir: &Path, main: Option<&super::native::Thread>, seconds: u64) {
    save_stacks(dir, "freeze", &format!("Freeze: no answer for {seconds} s"), main);
}

/// `gpu-stall.txt`'s line when the renderer drawing at the stall was a
/// software one: the CPU drew, no GPU hung (#3740). Written from the
/// renderer of that moment, which a reset may have changed since the start.
pub const STALL_SOFTWARE: &str = "Renderer: software (the CPU draws)";

/// `gpu-stall.txt`'s header: the stall's length on the first line, the one
/// the crash summary parses, then the render thread's setup inside it when
/// there was some (`aurora_render::Renderer::stall_setup`), then
/// [`STALL_SOFTWARE`] when the CPU was drawing.
pub fn stall_header(seconds: u64, setup: Option<&str>, software: bool) -> String {
    let mut header = format!("GPU stall: no frame for {seconds} s");
    if let Some(setup) = setup {
        header.push_str("\nIn setup: ");
        header.push_str(setup);
    }
    if software {
        header.push('\n');
        header.push_str(STALL_SOFTWARE);
    }
    header
}

/// The render thread kept a frame in the GPU (the window still answers,
/// `aurora_render::Renderer::stalled_for`): `header` ([`stall_header`]) and
/// its stack in `gpu-stall.txt`.
#[cfg(windows)]
pub fn save_gpu_stall(dir: &Path, header: &str) {
    save_stacks(dir, "gpu-stall", header, None);
}

/// On Linux the render thread's stack is asked for by a signal, which a
/// thread held in the driver may take up to half a second to refuse: the
/// header is written at once (all the next start's safe graphics offer
/// needs), the stack by a thread of its own, the main thread going on.
/// Kept only while the stall is (`crash::gpu_answered` removes the file):
/// the stacks replace the header only if it is still there once read, so a
/// GPU that answered during the reading leaves no stall behind.
#[cfg(target_os = "linux")]
pub fn save_gpu_stall(dir: &Path, header: &str) {
    let header = header.to_owned();
    let answers = GPU_ANSWERS.load(Ordering::SeqCst);
    let pending = dir.join("gpu-stall.pending");
    if std::fs::write(&pending, format!("{header}\n")).is_err() || std::fs::rename(&pending, dir.join("gpu-stall.txt")).is_err() {
        return;
    }
    let dir = dir.to_owned();
    let _ = std::thread::Builder::new().name("aurora-crash-stall".into()).spawn(move || {
        let out = stacks(&header, None);
        if GPU_ANSWERS.load(Ordering::SeqCst) == answers && dir.join("gpu-stall.txt").exists() {
            write_stacks(&dir, "gpu-stall", out);
            // an answer between the test and the rename may have removed
            // the header before the stacks took its place
            if GPU_ANSWERS.load(Ordering::SeqCst) != answers {
                let _ = std::fs::remove_file(dir.join("gpu-stall.txt"));
            }
        }
    });
}

/// How many times the GPU answered again after a stall
/// ([`gpu_answered`]): a stall's stacks, read by a thread of their own,
/// are dropped when it changed meanwhile.
#[cfg(target_os = "linux")]
static GPU_ANSWERS: AtomicU64 = AtomicU64::new(0);

/// Called by `crash::gpu_answered` before it removes `gpu-stall.txt`.
#[cfg(target_os = "linux")]
pub fn gpu_answered() {
    GPU_ANSWERS.fetch_add(1, Ordering::SeqCst);
}

/// Elsewhere no other thread's stack can be read: the header alone, which
/// is all the next start's safe graphics offer needs.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn save_gpu_stall(dir: &Path, header: &str) {
    let pending = dir.join("gpu-stall.pending");
    if std::fs::write(&pending, format!("{header}\n")).is_ok() {
        let _ = std::fs::rename(pending, dir.join("gpu-stall.txt"));
    }
}

/// `<name>.txt`: a header line, then the main thread's stack when given and
/// those of [`THREADS`].
#[cfg(any(windows, target_os = "linux"))]
fn save_stacks(dir: &Path, name: &str, header: &str, main: Option<&super::native::Thread>) {
    write_stacks(dir, name, stacks(header, main));
}

#[cfg(any(windows, target_os = "linux"))]
fn stacks(header: &str, main: Option<&super::native::Thread>) -> Vec<u8> {
    let mut out = format!("{header}\n").into_bytes();
    if let Some(main) = main {
        out.extend_from_slice(b"Thread: main\n");
        main.write_stack(&mut out);
    }
    for (id, name) in super::native::named_threads() {
        if THREADS.contains(&name.as_str())
            && let Some(thread) = super::native::Thread::open(id)
        {
            out.extend_from_slice(format!("Thread: {name}\n").as_bytes());
            thread.write_stack(&mut out);
        }
    }
    out
}

#[cfg(any(windows, target_os = "linux"))]
fn write_stacks(dir: &Path, name: &str, out: Vec<u8>) {
    let pending = dir.join(format!("{name}.pending"));
    if std::fs::write(&pending, out).is_ok() {
        let _ = std::fs::rename(pending, dir.join(format!("{name}.txt")));
    }
}

/// The values of `alive.txt`, by key.
pub fn read_alive(dir: &Path) -> Vec<(String, String)> {
    read_values(&dir.join("alive.txt"))
}

/// The values of `state-at-loss.txt` (`super::note_state_at_loss`), by key.
pub fn read_state_at_loss(dir: &Path) -> Vec<(String, String)> {
    read_values(&dir.join(super::STATE_AT_LOSS))
}

fn read_values(path: &Path) -> Vec<(String, String)> {
    super::read_limited(path, 4096)
        .map(|text| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// When `alive.txt` was last written, in Unix seconds: the last sign of life
/// when its content is lost. The file is renamed into place without a flush
/// (every 5 s, a flush would cost the disk): a system that stops at once
/// (Windows crash, power cut, forced restart) can leave it empty or full of
/// zeros, while its date, journaled with the rename, survives. The pending
/// copy counts too: a rename lost with the system leaves only it.
pub fn alive_written(dir: &Path) -> Option<u64> {
    ["alive.txt", "alive.pending"]
        .iter()
        .filter_map(|name| std::fs::metadata(dir.join(name)).and_then(|m| m.modified()).ok())
        .filter_map(|at| at.duration_since(UNIX_EPOCH).ok())
        .map(|at| at.as_secs())
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_of_life_keeps_the_last_freeze_the_window_came_out_of() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        write_alive(&dir, Some(1099), None);
        assert_eq!(value("responsive").as_deref(), Some("1099"));
        assert_eq!(value("answered_at"), None);
        write_alive(&dir, Some(1099), Some(Answered { at: 1099, after_s: 12 }));
        assert_eq!(value("answered_at").as_deref(), Some("1099"));
        assert_eq!(value("answered_after_s").as_deref(), Some("12"));
        assert!(!dir.join("alive.pending").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_that_answers_again_is_told_at_once_and_its_freeze_cleared() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        // the 5 s note before the freeze, then the freeze's stacks
        write_alive(&dir, Some(1080), None);
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        came_out_of_freeze(&dir, 1092, 12);
        // no 5 s note in between: the viewer may be ended right after
        assert_eq!(value("responsive").as_deref(), Some("1092"));
        assert_eq!(value("answered_at").as_deref(), Some("1092"));
        assert_eq!(value("answered_after_s").as_deref(), Some("12"));
        assert!(!dir.join("freeze.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_sign_of_life_tells_the_start_until_the_window_answers() {
        use aurora_render::start_progress::{Phase, Snapshot};
        let mut out = String::new();
        start_lines(
            &mut out,
            Snapshot {
                phase: Phase::Pipelines,
                pipelines: 37,
                expected: 140,
            },
        );
        assert_eq!(out, "start_step=pipelines\nstart_pipelines=37/140\n");
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        write_alive(&dir, None, None);
        assert!(value("start_step").is_some());
        assert!(value("start_pipelines").is_some());
        // once the window answered, the start is over
        write_alive(&dir, Some(1099), None);
        assert_eq!(value("start_step"), None);
        assert_eq!(value("start_pipelines"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_start_s_stacks_are_kept_only_while_its_window_never_showed() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        save_start(&dir, b"Start: no window after 90 s\n".to_vec(), || false);
        assert_eq!(
            std::fs::read_to_string(dir.join(START_STACKS)).unwrap(),
            "Start: no window after 90 s\n"
        );
        // the window showed while the stacks were read: none kept, not
        // even the earlier ones
        save_start(&dir, b"Start: no window after 105 s\n".to_vec(), || true);
        assert!(!dir.join(START_STACKS).exists());
        assert!(!dir.join("start.pending").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_web_pages_are_noted_even_when_none_runs() {
        let line = |web_pages| {
            let mut out = String::new();
            State {
                web_pages,
                ..Default::default()
            }
            .lines(&mut out);
            out.lines().find_map(|l| l.strip_prefix("web_pages=")).map(str::to_owned)
        };
        // "0" tells a viewer with no web page from one that never noted them
        assert_eq!(line((0, 0, 0)).as_deref(), Some("0"));
        assert_eq!(line((2, 12, 185)).as_deref(), Some("2/12/185"));
        // both pass the report's filter of published values
        for value in ["0", "2/12/185"] {
            assert_eq!(super::super::summary::state_value(value).as_deref(), Some(value));
        }
    }
}
