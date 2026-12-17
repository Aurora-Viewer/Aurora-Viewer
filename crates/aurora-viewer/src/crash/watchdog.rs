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
//! (`FREEZE_ANSWERED`, under the time it answered), and that freeze's length and the time the window
//! answered again go into `alive.txt`, written at once, so a session ended
//! seconds later still tells it, with the stacks of what held the window.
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

static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// Linux: the main loop's last pass, in milliseconds since [`EPOCH`].
#[cfg(target_os = "linux")]
static PUMPED: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "linux")]
static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static STATE: Mutex<Option<State>> = Mutex::new(None);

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
            WINDOW.store(handle.hwnd.get() as usize, Ordering::Relaxed);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        pumped();
        WINDOW.store(1, Ordering::Relaxed);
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
    // whether this freeze's stacks were saved once: a `freeze.txt` left
    // by an earlier one (its removal failed) is not this freeze's
    let mut freeze_saved = false;
    loop {
        std::thread::sleep(TICK);
        // A graphics driver gives a fatal signal its own handler when it
        // first compiles a shader, at any time in the session.
        #[cfg(target_os = "linux")]
        super::native::reclaim_lasting();
        let window = WINDOW.load(Ordering::Relaxed);
        if window != 0 {
            if window_hung(window) {
                let since = *hung_since.get_or_insert_with(Instant::now);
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
                    let (out, told) = came_out_of_freeze(dir, now, after_s, freeze_saved);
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
            written = write_alive(dir, responsive, answered).then(Instant::now);
        }
    }
}

/// The stacks of the last freeze the window came out of: no longer a
/// freeze at the end (`freeze.txt` is that), but what held the window when
/// Windows ends it seconds after it answered again (0xCFFFFFFF, #5718),
/// which the report shows then only (`summary.rs`, `LATE_FREEZE`). Its
/// first line ([`ANSWERED_AT`]) names that freeze by the time the window
/// answered again, the `answered_at` of `alive.txt`.
pub const FREEZE_ANSWERED: &str = "freeze-answered.txt";

/// The first line of [`FREEZE_ANSWERED`], before the time.
const ANSWERED_AT: &str = "Answered at: ";

/// The time [`FREEZE_ANSWERED`]'s stacks were taken out of a freeze at:
/// the report shows them only for the freeze `alive.txt` tells, so a
/// viewer ended between the two files, or a file that could not be
/// written, replaced or removed, never gives a freeze another's stacks.
pub fn answered_at(text: &str) -> Option<u64> {
    text.lines().next()?.strip_prefix(ANSWERED_AT)?.trim().parse().ok()
}

/// The window answered again at `now` after `after_s` s: the sign of life
/// tells it at once, not at its next 5 s note, as Windows may end a window
/// it took for hung seconds after it answers again (0xCFFFFFFF, #5278) and
/// the report would then read "answering until the end". Written before
/// the freeze's stacks move and before the log line, which can block on a
/// logger the main thread holds: a viewer ended in between keeps the
/// freeze told one way or the other. The stacks are then kept under that
/// time ([`answered_at`]), when this freeze saved some (`saved`): a
/// `freeze.txt` left by an earlier freeze is never kept as this one's. The
/// second value says whether the sign of life was written.
fn came_out_of_freeze(dir: &Path, now: u64, after_s: u64, saved: bool) -> (Answered, bool) {
    let answered = Answered { at: now, after_s };
    let told = write_alive(dir, Some(now), Some(answered));
    let kept = saved
        && std::fs::read(dir.join("freeze.txt")).is_ok_and(|stacks| {
            let mut text = format!("{ANSWERED_AT}{now}\n").into_bytes();
            text.extend_from_slice(&stacks);
            let pending = dir.join("freeze-answered.pending");
            std::fs::write(&pending, text).is_ok() && std::fs::rename(pending, dir.join(FREEZE_ANSWERED)).is_ok()
        });
    if !kept {
        // an earlier freeze's would not be shown (another time), but has
        // nothing more to tell
        let _ = std::fs::remove_file(dir.join(FREEZE_ANSWERED));
    }
    // never a live freeze left behind, whatever stopped the copy
    let _ = std::fs::remove_file(dir.join("freeze.txt"));
    (answered, told)
}

/// The last freeze the window came out of: when it answered again (Unix
/// seconds) and how long it had not answered, as the log line gives it.
#[derive(Clone, Copy)]
struct Answered {
    at: u64,
    after_s: u64,
}

/// Written apart then renamed: a session stopped midway leaves the last
/// complete one. Returns whether `alive.txt` now holds this one.
fn write_alive(dir: &Path, responsive: Option<u64>, answered: Option<Answered>) -> bool {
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
    let pending = dir.join("alive.pending");
    std::fs::write(&pending, text).is_ok() && std::fs::rename(pending, dir.join("alive.txt")).is_ok()
}

#[cfg(any(windows, target_os = "linux"))]
/// Returns whether `freeze.txt` now holds them.
fn save_freeze(dir: &Path, main: Option<&super::native::Thread>, seconds: u64) -> bool {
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
    fn a_window_that_answers_again_is_told_at_once_and_its_freeze_stacks_kept_apart() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        let kept = || std::fs::read_to_string(dir.join(FREEZE_ANSWERED)).unwrap();
        // the 5 s note before the freeze, then the freeze's stacks
        write_alive(&dir, Some(1080), None);
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        assert!(came_out_of_freeze(&dir, 1092, 12, true).1);
        // no 5 s note in between: the viewer may be ended right after
        assert_eq!(value("responsive").as_deref(), Some("1092"));
        assert_eq!(value("answered_at").as_deref(), Some("1092"));
        assert_eq!(value("answered_after_s").as_deref(), Some("12"));
        // no live freeze, its stacks kept for a window Windows ends next,
        // under the time `alive.txt` tells
        assert!(!dir.join("freeze.txt").exists());
        assert_eq!(kept(), "Answered at: 1092\nFreeze: no answer for 7 s\n");
        assert_eq!(answered_at(&kept()), Some(1092));
        // a later freeze the window comes out of replaces them
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 20 s\n").unwrap();
        came_out_of_freeze(&dir, 1130, 25, true);
        assert_eq!(kept(), "Answered at: 1130\nFreeze: no answer for 20 s\n");
        // answering again with no stacks saved (none could be written)
        // leaves none, not the earlier freeze's
        came_out_of_freeze(&dir, 1140, 6, true);
        assert!(!dir.join("freeze.txt").exists() && !dir.join(FREEZE_ANSWERED).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stacks_kept_while_the_sign_of_life_cannot_be_written_name_their_own_freeze() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let value = |key: &str| read_alive(&dir).into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        came_out_of_freeze(&dir, 1000, 12, true);
        // `alive.txt` can no longer be written (a folder in the way of its
        // pending copy)
        std::fs::create_dir(dir.join("alive.pending")).unwrap();
        assert!(!write_alive(&dir, Some(1010), None));
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 20 s\n").unwrap();
        assert!(!came_out_of_freeze(&dir, 1030, 25, true).1);
        // the sign of life still tells the first freeze, the stacks the
        // second: the times differ, the report shows none
        assert_eq!(value("answered_at").as_deref(), Some("1000"));
        let kept = std::fs::read_to_string(dir.join(FREEZE_ANSWERED)).unwrap();
        assert_eq!(answered_at(&kept), Some(1030));
        assert!(!dir.join("freeze.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_freeze_that_saved_no_stacks_keeps_none_even_with_an_earlier_freeze_txt_left() {
        let dir = std::env::temp_dir().join(format!("aurora-watchdog-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        came_out_of_freeze(&dir, 1000, 12, true);
        // the first freeze's `freeze.txt` could not be removed, and the
        // second freeze could not replace it: it is not the second's
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 7 s\n").unwrap();
        assert!(came_out_of_freeze(&dir, 1030, 25, false).1);
        assert!(!dir.join(FREEZE_ANSWERED).exists() && !dir.join("freeze.txt").exists());
        // stacks of its own that cannot be kept (a folder in the way of the
        // pending copy) leave none, nor a live freeze
        std::fs::create_dir(dir.join("freeze-answered.pending")).unwrap();
        std::fs::write(dir.join("freeze.txt"), "Freeze: no answer for 9 s\n").unwrap();
        came_out_of_freeze(&dir, 1060, 9, true);
        assert!(!dir.join(FREEZE_ANSWERED).exists() && !dir.join("freeze.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_well_formed_first_line_names_the_freeze() {
        assert_eq!(answered_at("Answered at: 1092\nFreeze: no answer for 7 s\n"), Some(1092));
        // no time, or a damaged one
        assert_eq!(answered_at("Freeze: no answer for 7 s\n"), None);
        assert_eq!(answered_at("Answered at: soon\n"), None);
        assert_eq!(answered_at(""), None);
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
