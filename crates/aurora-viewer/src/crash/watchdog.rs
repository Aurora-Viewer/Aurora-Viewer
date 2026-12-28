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
//! it saves the stacks of the main and render threads in `freeze.txt`;
//! if the window answers once more, they move to `freeze-answered.txt`
//! (`FREEZE_ANSWERED`, under the freeze's number in the session), and that
//! freeze's number, its length and the time the window answered again go
//! into `alive.txt`, written at once, so a session ended seconds later
//! still tells it, with the stacks of what held the window.
//! Until the window first answers, the sign of life also tells how far the
//! renderer's start went, and a start that shows no window for
//! `START_STACKS_AFTER` saves the same stacks in `start.txt` (on a Mac,
//! which has no such stacks, the log gets the main thread's: mac_start.rs).
//! Legacy Viewer reference: llwatchdog.cpp (LLWatchdogTimeout), which ends
//! a frozen viewer itself; this one only observes, the user decides.

use std::path::Path;
use std::sync::Mutex;
#[cfg(any(windows, target_os = "linux"))]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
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
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
const START_STACKS_AFTER: Duration = Duration::from_secs(90);
/// The stacks of a start that showed no window, removed once it shows one:
/// the report gives them only when the window was never shown.
pub const START_STACKS: &str = "start.txt";

static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// Headless sessions have no native window: the main loop's tick timestamps
/// stand for window responsiveness on both Windows and Linux, and startup
/// completion cancels the "no window" startup diagnostic across platforms.
#[cfg(any(windows, target_os = "linux"))]
static HEADLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Linux (and Windows headless): the main loop's last pass, in milliseconds
/// since [`EPOCH`].
#[cfg(any(windows, target_os = "linux"))]
static PUMPED: AtomicU64 = AtomicU64::new(0);
#[cfg(any(windows, target_os = "linux"))]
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
    /// An integrated GPU's memories apart (used, budget): the memory set
    /// aside for it and the one it shares with the PC, whose sums are the
    /// two figures above, and what the driver lists beside them, in no sum.
    /// None on a discrete card (vram.rs).
    pub vram_dedicated_mb: Option<(u64, u64)>,
    pub vram_shared_mb: Option<(u64, u64)>,
    pub vram_left_out_mb: Option<(u64, u64)>,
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
    /// The images of the viewer's window that timed out, each after 1 s or
    /// more without a frame (the driver gave none, or the GPU had not
    /// finished an earlier frame): in the last 10 s, and since the start. No
    /// row when there was none.
    pub image_timeouts: (u64, u64),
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
    /// The mesh assets in memory (scene/meshes.rs `held_counted`): how many,
    /// their MB, and the MB of those nothing uses any more. None: not
    /// counted yet.
    pub meshes: Option<(usize, usize, usize)>,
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
    "rt-sky-kept",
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
    "direct-present",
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
    "exposure-steady",
    "local-exposure",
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
        if let Some((used, budget)) = self.vram_dedicated_mb {
            let _ = writeln!(out, "vram_dedicated_mb={used}/{budget}");
        }
        if let Some((used, budget)) = self.vram_shared_mb {
            let _ = writeln!(out, "vram_shared_mb={used}/{budget}");
        }
        if let Some((used, budget)) = self.vram_left_out_mb {
            let _ = writeln!(out, "vram_left_out_mb={used}/{budget}");
        }
        if let Some(headroom) = self.vram_headroom_min_mb {
            let _ = writeln!(out, "vram_headroom_60s_mb={headroom}");
        }
        let _ = writeln!(out, "texture_pressure={}/{}", self.texture_pressure.0, self.texture_pressure.1);
        let _ = writeln!(out, "objects={}", self.objects);
        let _ = writeln!(out, "avatars={}", self.avatars);
        let _ = writeln!(out, "regions={}", self.regions);
        let _ = writeln!(out, "swapchain_10s={}", self.swapchain_10s);
        if self.image_timeouts.1 > 0 {
            let _ = writeln!(out, "image_timeouts={}/{}", self.image_timeouts.0, self.image_timeouts.1);
        }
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
        let _ = match self.meshes {
            Some((count, mb, unused)) => writeln!(out, "meshes={count}/{mb}/{unused}"),
            None => writeln!(out, "meshes=unknown"),
        };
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
    #[cfg(target_os = "macos")]
    WINDOW.store(1, Ordering::SeqCst);
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = window;
}

/// Headless startup completed: mark the session as running without a native
/// window so the startup watchdog does not emit false "no window" diagnostics
/// while keeping freeze detection active via [`headless_pumped`].
pub fn headless_started() {
    #[cfg(any(windows, target_os = "linux"))]
    {
        HEADLESS.store(true, Ordering::SeqCst);
        PUMPED.store(since_epoch(), Ordering::Relaxed);
        WINDOW.store(1, Ordering::SeqCst);
        if let Some(path) = START_FILE.get() {
            let _ = std::fs::remove_file(path);
        }
    }
    #[cfg(target_os = "macos")]
    WINDOW.store(1, Ordering::SeqCst);
}

/// From the headless tick loop: records main-loop liveness on Windows and Linux.
pub fn headless_pumped() {
    #[cfg(any(windows, target_os = "linux"))]
    PUMPED.store(since_epoch(), Ordering::Relaxed);
}

/// From the main loop at each pass (`about_to_wait`, which runs at every
/// pass of the loop as it polls): Linux has no system test of a hung
/// window, so the loop's own passes stand for the messages Windows sees
/// taken.
pub fn pumped() {
    #[cfg(target_os = "linux")]
    PUMPED.store(since_epoch(), Ordering::Relaxed);
}

#[cfg(any(windows, target_os = "linux"))]
fn since_epoch() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Whether the window stopped answering.
#[cfg(windows)]
fn window_hung(window: usize) -> bool {
    if HEADLESS.load(Ordering::Relaxed) {
        return since_epoch().saturating_sub(PUMPED.load(Ordering::Relaxed)) >= HUNG_AFTER * 1000;
    }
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
    #[cfg(target_os = "macos")]
    super::mac_start::watch(dir, START_STACKS_AFTER, || WINDOW.load(Ordering::SeqCst) != 0);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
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
    // the freezes begun this session: the number of the last one
    let mut begun: u64 = 0;
    let mut written: Option<Instant> = None;
    // whether this freeze's stacks were saved once: a `freeze.txt` left
    // by an earlier one (its removal failed) is not this freeze's
    let mut freeze_saved = false;
    let started = Instant::now();
    let mut start_captured: Option<Instant> = None;
    let mut shown = false;
    let mut refused = crate::allocator::refused::Counts::default();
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
                let since = match hung_since {
                    Some(since) => since,
                    None => {
                        // a new freeze: the last one's stacks are no longer
                        // the ones to show, whether this one saves any or not
                        begun += 1;
                        written = freeze_began(dir, responsive, begun, answered).then(Instant::now);
                        *hung_since.insert(Instant::now())
                    }
                };
                if captured.is_none_or(|at| at.elapsed() >= RECAPTURE) {
                    captured = Some(Instant::now());
                    freeze_saved |= save_freeze(dir, main, since.elapsed().as_secs() + HUNG_AFTER);
                }
            } else {
                let now = unix();
                responsive = Some(now);
                if let Some(since) = hung_since.take() {
                    captured = None;
                    let after_s = since.elapsed().as_secs() + HUNG_AFTER;
                    let (out, told) = came_out_of_freeze(dir, begun, now, after_s, freeze_saved);
                    freeze_saved = false;
                    answered = Some(out);
                    // a sign of life that could not be written is tried
                    // again below, then at each tick until one is
                    written = told.then(Instant::now);
                    // Only now: the frozen thread may have held the logger.
                    log::warn!("the window did not answer for about {after_s} s, then answered again");
                }
            }
        }
        if written.is_none_or(|at| at.elapsed() >= ALIVE_EVERY) {
            written = write_alive(dir, responsive, begun, answered).then(Instant::now);
        }
        // told here: the allocator itself can't log. Not during a freeze: the
        // frozen thread may hold the logger, and the stacks still to come
        // would wait with it; `alive.txt` has the counts meanwhile. After it:
        // the line allocates, and can itself wait for memory
        let now = crate::allocator::refused::counts();
        if now != refused && hung_since.is_none() {
            refused = now;
            log::warn!(
                "the system refused memory {} times so far, {} of them given after a wait; longest wait {} ms",
                now.refused,
                now.saved,
                now.longest_ms
            );
        }
    }
}

/// The stacks of the last freeze the window came out of: no longer a
/// freeze at the end (`freeze.txt` is that), but what held the window when
/// Windows ends it seconds after it answered again (0xCFFFFFFF, #5718),
/// which the report shows then only (`summary.rs`, `LATE_FREEZE`). Its
/// first line ([`FREEZE_NUMBER`]) names that freeze by its number in the
/// session (1 for the first), the `answered_freeze` of `alive.txt`.
pub const FREEZE_ANSWERED: &str = "freeze-answered.txt";

/// The first line of [`FREEZE_ANSWERED`], before the number.
const FREEZE_NUMBER: &str = "Freeze number: ";

/// The number of the freeze [`FREEZE_ANSWERED`]'s stacks were taken in.
/// The report shows them only for the freeze `alive.txt` tells as the last
/// one the window came out of, and only while no later one began
/// (`freezes`): a viewer ended between the two files, or a file that could
/// not be written, replaced or removed, never gives a freeze another's
/// stacks. A number, not a time: the clock can step back, and two freezes
/// would share a second; each session has a folder of its own, so the
/// numbers never meet another session's.
pub fn freeze_number(text: &str) -> Option<u64> {
    text.lines().next()?.strip_prefix(FREEZE_NUMBER)?.trim().parse().ok()
}

/// Freeze number `begun` began: the last freeze's stacks go, and the sign
/// of life says at once that a later freeze began (`freezes`), in
/// `alive.txt` or at least in one of its copies on the way, which the
/// report reads too ([`freezes_begun`]): it leaves the last freeze's stacks
/// out even when they could not be removed and this freeze saves none of
/// its own. Only a folder that refuses the removal and every copy of the
/// sign of life until the viewer ends keeps them shown. Returns whether
/// `alive.txt` was written.
fn freeze_began(dir: &Path, responsive: Option<u64>, begun: u64, answered: Option<Answered>) -> bool {
    let _ = std::fs::remove_file(dir.join(FREEZE_ANSWERED));
    write_alive(dir, responsive, begun, answered)
}

/// The window answered again at `now` after `after_s` s: the sign of life
/// tells it at once, not at its next 5 s note, as Windows may end a window
/// it took for hung seconds after it answers again (0xCFFFFFFF, #5278) and
/// the report would then read "answering until the end". Written before
/// the freeze's stacks move and before the log line, which can block on a
/// logger the main thread holds: a viewer ended in between keeps the
/// freeze told one way or the other. The stacks are then kept under the
/// freeze's number (`id`, [`freeze_number`]), when this freeze saved some
/// (`saved`): a `freeze.txt` left by an earlier freeze is never kept as
/// this one's. The second value says whether the sign of life was written.
fn came_out_of_freeze(dir: &Path, id: u64, now: u64, after_s: u64, saved: bool) -> (Answered, bool) {
    let answered = Answered { id, at: now, after_s };
    let told = write_alive(dir, Some(now), id, Some(answered));
    let kept = saved
        && std::fs::read(dir.join("freeze.txt")).is_ok_and(|stacks| {
            let mut text = format!("{FREEZE_NUMBER}{id}\n").into_bytes();
            text.extend_from_slice(&stacks);
            let pending = dir.join("freeze-answered.pending");
            std::fs::write(&pending, text).is_ok() && std::fs::rename(pending, dir.join(FREEZE_ANSWERED)).is_ok()
        });
    if !kept {
        // an earlier freeze's would not be shown (another number), but has
        // nothing more to tell
        let _ = std::fs::remove_file(dir.join(FREEZE_ANSWERED));
    }
    // never a live freeze left behind, whatever stopped the copy
    let _ = std::fs::remove_file(dir.join("freeze.txt"));
    (answered, told)
}

/// The last freeze the window came out of: its number in the session,
/// when it answered again (Unix seconds) and how long it had not answered,
/// as the log line gives it.
#[derive(Clone, Copy)]
struct Answered {
    id: u64,
    at: u64,
    after_s: u64,
}

/// Written apart then renamed, twice: a session stopped midway leaves the
/// last complete one, in `alive.txt` or one of its copies. `begun`: the number of the last freeze begun (0: none
/// yet). Returns whether `alive.txt` now holds this one.
fn write_alive(dir: &Path, responsive: Option<u64>, begun: u64, answered: Option<Answered>) -> bool {
    use std::fmt::Write;
    let mut text = format!("tick={}\n", unix());
    if let Some(at) = responsive {
        let _ = writeln!(text, "responsive={at}");
    }
    if begun > 0 {
        let _ = writeln!(text, "freezes={begun}");
    }
    if let Some(Answered { id, at, after_s }) = answered {
        let _ = writeln!(text, "answered_freeze={id}");
        let _ = writeln!(text, "answered_at={at}");
        let _ = writeln!(text, "answered_after_s={after_s}");
    }
    if let Some(memory) = crate::sys_probe::process_memory() {
        let _ = writeln!(text, "ram_mb={}", memory.working_set >> 20);
        // committed, resident or not: the working set alone said 97 MB of
        // a viewer whose memory Windows had paged out (#2998)
        let _ = writeln!(text, "private_mb={}", memory.private >> 20);
    }
    // of it, what the viewer's own allocator has: the rest comes from
    // outside it (allocator.rs)
    if let Some(committed) = crate::allocator::committed() {
        let _ = writeln!(text, "allocator_mb={}", committed >> 20);
    }
    // always, zeros too: a report without it comes from an older viewer
    let _ = writeln!(text, "memory_refused={}", crate::allocator::refused::counts());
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
    // Each attempt writes a new copy beside (`alive-<n>.tmp`), never a file
    // an earlier attempt left, then renames it to the pending copy, then
    // into place: a complete copy is only ever replaced by a later complete
    // one, so a write cut short or refused never takes back the word that
    // a later freeze began ([`freezes_begun`]), wherever a refused rename
    // left it. Once this copy is complete, those earlier attempts left go:
    // `begun` only grows, so this one tells at least as much, and a refusal
    // that lasts keeps one copy beside, not one per second.
    let copy = dir.join(format!(
        "{ALIVE_COPY}{}.tmp",
        ALIVE_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let pending = dir.join("alive.pending");
    if std::fs::write(&copy, text).is_err() {
        // cut short: a number in it can only read lower than the truth
        let _ = std::fs::remove_file(&copy);
        return false;
    }
    // refused, the complete copy stays beside until a later one is pending
    let moved = std::fs::rename(&copy, &pending).is_ok();
    // whether pending or beside, this copy is newer than any other (a look
    // at the session's own folder, a few files)
    for older in alive_copies(dir).into_iter().filter(|older| older.file_name() != copy.file_name()) {
        let _ = std::fs::remove_file(older);
    }
    moved && std::fs::rename(pending, dir.join("alive.txt")).is_ok()
}

/// The start of the name of a copy of `alive.txt` on its way ([`write_alive`]).
const ALIVE_COPY: &str = "alive-";

/// The number of the next copy of `alive.txt` ([`write_alive`]): never one
/// an earlier attempt left.
static ALIVE_COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The copies of `alive.txt` a refused rename left beside ([`write_alive`]).
fn alive_copies(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(ALIVE_COPY) && name.ends_with(".tmp"))
        })
        .map(|entry| entry.path())
        .collect()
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
/// Returns whether `freeze.txt` now holds them.
fn save_freeze(dir: &Path, main: Option<&super::native::Thread>, seconds: u64) -> bool {
    super::note_trouble(dir);
    save_stacks(dir, "freeze", &format!("Freeze: no answer for {seconds} s"), main)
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
    let _ = save_stacks(dir, "gpu-stall", header, None);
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
            let _ = write_stacks(&dir, "gpu-stall", out);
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
fn save_stacks(dir: &Path, name: &str, header: &str, main: Option<&super::native::Thread>) -> bool {
    write_stacks(dir, name, stacks(header, main))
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
fn write_stacks(dir: &Path, name: &str, out: Vec<u8>) -> bool {
    let pending = dir.join(format!("{name}.pending"));
    std::fs::write(&pending, out).is_ok() && std::fs::rename(pending, dir.join(format!("{name}.txt"))).is_ok()
}

/// The values of `alive.txt`, by key.
pub fn read_alive(dir: &Path) -> Vec<(String, String)> {
    read_values(&dir.join("alive.txt"))
}

/// The number of the last freeze begun: the largest `freezes` of
/// `alive.txt`, its pending copy and the copies a refused rename left
/// beside ([`write_alive`]). A viewer ended between a copy and its rename,
/// a rename refused, or a later attempt cut short still leaves the word
/// that a later freeze began. Any number found is a freeze that began
/// (they only grow, and a number cut short reads lower), so the largest
/// can only leave out stacks of a freeze another one followed.
pub fn freezes_begun(dir: &Path) -> Option<u64> {
    let begun = |path: &Path| {
        read_values(path)
            .into_iter()
            .find(|(k, _)| k == "freezes")
            .and_then(|(_, v)| v.parse::<u64>().ok())
    };
    [dir.join("alive.txt"), dir.join("alive.pending")]
        .into_iter()
        .chain(alive_copies(dir))
        .filter_map(|path| begun(&path))
        .max()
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
/// copies count too: a rename lost with the system leaves only them.
pub fn alive_written(dir: &Path) -> Option<u64> {
    [dir.join("alive.txt"), dir.join("alive.pending")]
        .into_iter()
        .chain(alive_copies(dir))
        .filter_map(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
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
        write_alive(&dir, Some(1099), 0, None);
        assert_eq!(value("responsive").as_deref(), Some("1099"));
        assert_eq!((value("freezes"), value("answered_at")), (None, None));
        write_alive(
            &dir,
            Some(1099),
            1,
            Some(Answered {
                id: 1,
                at: 1099,
                after_s: 12,
            }),
        );
        assert_eq!(value("freezes").as_deref(), Some("1"));
        assert_eq!(value("answered_freeze").as_deref(), Some("1"));
        assert_eq!(value("answered_at").as_deref(), Some("1099"));
        assert_eq!(value("answered_after_s").as_deref(), Some("12"));
        assert!(!dir.join("alive.pending").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_window_that_answers_again_is_told_at_once_and_its_freeze_stacks_kept_apart() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        let kept = || std::fs::read_to_string(dir.join(FREEZE_ANSWERED)).unwrap();
        // the 5 s note before the freeze, then the freeze's stacks
        write_alive(&dir, Some(1080), 0, None);
        assert!(freeze_began(&dir, Some(1080), 1, None));
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        let (first, told) = came_out_of_freeze(&dir, 1, 1092, 12, true);
        assert!(told);
        // no 5 s note in between: the viewer may be ended right after
        assert_eq!(value("responsive").as_deref(), Some("1092"));
        assert_eq!(value("freezes").as_deref(), Some("1"));
        assert_eq!(value("answered_freeze").as_deref(), Some("1"));
        assert_eq!(value("answered_at").as_deref(), Some("1092"));
        assert_eq!(value("answered_after_s").as_deref(), Some("12"));
        // no live freeze, its stacks kept for a window Windows ends next,
        // under the number `alive.txt` tells
        assert!(!dir.join("freeze.txt").exists());
        assert_eq!(kept(), "Freeze number: 1\nFreeze: no answer for 7 s\n");
        assert_eq!(freeze_number(&kept()), Some(1));
        // a later freeze the window comes out of replaces them
        freeze_began(&dir, Some(1100), 2, Some(first));
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 20 s\n").unwrap();
        let (second, _) = came_out_of_freeze(&dir, 2, 1130, 25, true);
        assert_eq!(kept(), "Freeze number: 2\nFreeze: no answer for 20 s\n");
        // answering again with no stacks saved (none could be written)
        // leaves none, not the earlier freeze's
        freeze_began(&dir, Some(1131), 3, Some(second));
        came_out_of_freeze(&dir, 3, 1140, 6, true);
        assert!(!dir.join("freeze.txt").exists() && !dir.join(FREEZE_ANSWERED).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6627: a later freeze that saves no stacks, in a
    /// viewer ended before the window answers again, kept the earlier
    /// freeze's stacks and their `answered_at`, which the report showed as
    /// the later one's. The new freeze removes them and says it began.
    #[test]
    fn a_new_freeze_drops_the_last_ones_stacks_and_says_it_began() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        freeze_began(&dir, Some(990), 1, None);
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        let (first, _) = came_out_of_freeze(&dir, 1, 1000, 12, true);
        assert!(dir.join(FREEZE_ANSWERED).exists());
        assert!(freeze_began(&dir, Some(1005), 2, Some(first)));
        assert!(!dir.join(FREEZE_ANSWERED).exists());
        // the Window row still tells the freeze the window came out of,
        // and `alive.txt` that a later one began
        assert_eq!(value("freezes").as_deref(), Some("2"));
        assert_eq!(value("answered_freeze").as_deref(), Some("1"));
        assert_eq!(value("answered_at").as_deref(), Some("1000"));
        // the stacks cannot be removed (a folder in their place): the
        // sign of life is written all the same, and tells the later freeze
        std::fs::create_dir_all(dir.join(FREEZE_ANSWERED).join("held")).unwrap();
        assert!(freeze_began(&dir, Some(1005), 3, Some(first)));
        assert_eq!(value("freezes").as_deref(), Some("3"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CodeRabbit on #6627: two freezes the window came out of in the same
    /// second (or at a time the clock stepped back to) are told apart by
    /// their numbers.
    #[test]
    fn two_freezes_answered_in_the_same_second_keep_their_own_numbers() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        freeze_began(&dir, Some(990), 1, None);
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        let (first, _) = came_out_of_freeze(&dir, 1, 1000, 7, true);
        // the second freeze's stacks are kept, but its sign of life cannot
        // be written (a folder in the way of its pending copy)
        freeze_began(&dir, Some(1000), 2, Some(first));
        std::fs::create_dir(dir.join("alive.pending")).unwrap();
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 6 s\n").unwrap();
        assert!(!came_out_of_freeze(&dir, 2, 1000, 6, true).1);
        // same second, but `alive.txt` tells freeze 1 and the stacks are
        // freeze 2's: the report shows none (summary.rs)
        assert_eq!(value("answered_at").as_deref(), Some("1000"));
        assert_eq!(value("answered_freeze").as_deref(), Some("1"));
        let kept = std::fs::read_to_string(dir.join(FREEZE_ANSWERED)).unwrap();
        assert_eq!(freeze_number(&kept), Some(2));
        assert!(!dir.join("freeze.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6627: a new freeze whose stacks could not be removed and
    /// whose sign of life stopped before its rename still tells it began,
    /// from the pending copy.
    #[test]
    fn the_last_freeze_begun_is_read_from_the_pending_copy_too() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(freezes_begun(&dir), None);
        write_alive(&dir, Some(1000), 1, None);
        assert_eq!(freezes_begun(&dir), Some(1));
        // the copy written, its rename never done
        std::fs::write(dir.join("alive.pending"), "tick=1006\nfreezes=2\n").unwrap();
        assert_eq!(freezes_begun(&dir), Some(2));
        // an older copy left by a refused rename tells nothing new
        std::fs::write(dir.join("alive.pending"), "tick=990\n").unwrap();
        assert_eq!(freezes_begun(&dir), Some(1));
        // a copy written beside, the viewer ended before its first rename
        std::fs::write(dir.join("alive-7.tmp"), "tick=1006\nfreezes=2\n").unwrap();
        assert_eq!(freezes_begun(&dir), Some(2));
        // cut short within the number: it reads lower, never higher; a
        // file of another name is no copy
        std::fs::write(dir.join("alive-7.tmp"), "tick=1006\nfreezes=1").unwrap();
        std::fs::write(dir.join("alive-8.txt"), "freezes=9\n").unwrap();
        assert_eq!(freezes_begun(&dir), Some(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Codex on #6627: a retry after a refused rename emptied the only copy
    /// telling that a later freeze began. Each attempt writes a new copy:
    /// a complete one is only ever replaced by a later complete one.
    #[test]
    fn a_complete_copy_of_the_sign_of_life_stays_until_a_later_one_replaces_it() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        write_alive(&dir, Some(990), 1, None);
        // the rename onto the pending copy refused (a folder holding a file
        // in its place): the later freeze's copy stays beside
        std::fs::create_dir_all(dir.join("alive.pending").join("held")).unwrap();
        assert!(!freeze_began(&dir, Some(1000), 2, None));
        assert_eq!(alive_copies(&dir).len(), 1);
        assert_eq!(freezes_begun(&dir), Some(2));
        // one cut short (empty: a viewer ended mid-write) takes nothing back
        std::fs::write(dir.join("alive-999999.tmp"), "").unwrap();
        assert_eq!(alive_copies(&dir).len(), 2);
        assert_eq!(freezes_begun(&dir), Some(2));
        // CodeRabbit on #6627: the next attempts, refused too, each keep a
        // copy of their own and drop the ones it supersedes, so a refusal
        // that lasts (one attempt a second) leaves one copy, not thousands
        for _ in 0..50 {
            assert!(!write_alive(&dir, Some(1000), 2, None));
            assert_eq!(alive_copies(&dir).len(), 1);
            assert_eq!(freezes_begun(&dir), Some(2));
        }
        // and the one kept tells the latest freeze begun
        assert!(!freeze_began(&dir, Some(1000), 3, None));
        assert_eq!(alive_copies(&dir).len(), 1);
        assert_eq!(freezes_begun(&dir), Some(3));
        // the rename into place refused too: the pending copy keeps it
        std::fs::remove_dir_all(dir.join("alive.pending")).unwrap();
        std::fs::remove_file(dir.join("alive.txt")).unwrap();
        std::fs::create_dir_all(dir.join("alive.txt").join("held")).unwrap();
        assert!(!write_alive(&dir, Some(1001), 3, None));
        assert!(std::fs::read_to_string(dir.join("alive.pending")).unwrap().contains("freezes=3"));
        // once a copy is pending, those left beside go: it is newer
        assert!(alive_copies(&dir).is_empty(), "{:?}", alive_copies(&dir));
        assert_eq!(freezes_begun(&dir), Some(3));
        // and once one is in place, nothing is left on the way
        std::fs::remove_dir_all(dir.join("alive.txt")).unwrap();
        assert!(write_alive(&dir, Some(1002), 3, None));
        assert!(!dir.join("alive.pending").exists() && alive_copies(&dir).is_empty());
        assert_eq!(freezes_begun(&dir), Some(3));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_freeze_that_saved_no_stacks_keeps_none_even_with_an_earlier_freeze_txt_left() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        came_out_of_freeze(&dir, 1, 1000, 12, true);
        // the first freeze's `freeze.txt` could not be removed, and the
        // second freeze could not replace it: it is not the second's
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        assert!(came_out_of_freeze(&dir, 2, 1030, 25, false).1);
        assert!(!dir.join(FREEZE_ANSWERED).exists() && !dir.join("freeze.txt").exists());
        // stacks of its own that cannot be kept (a folder in the way of the
        // pending copy) leave none, nor a live freeze
        std::fs::create_dir(dir.join("freeze-answered.pending")).unwrap();
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 9 s\n").unwrap();
        came_out_of_freeze(&dir, 3, 1060, 9, true);
        assert!(!dir.join(FREEZE_ANSWERED).exists() && !dir.join("freeze.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_well_formed_first_line_names_the_freeze() {
        assert_eq!(freeze_number("Freeze number: 3\nFreeze: no answer for 7 s\n"), Some(3));
        // no number, a damaged one, or the time an earlier version wrote
        assert_eq!(freeze_number("Freeze: no answer for 7 s\n"), None);
        assert_eq!(freeze_number("Freeze number: soon\n"), None);
        assert_eq!(freeze_number("Answered at: 1092\n"), None);
        assert_eq!(freeze_number(""), None);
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
        write_alive(&dir, None, 0, None);
        assert!(value("start_step").is_some());
        assert!(value("start_pipelines").is_some());
        // once the window answered, the start is over
        write_alive(&dir, Some(1099), 0, None);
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
