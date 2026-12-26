// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Presentation mode of the swapchain: one rule for the creation of the
//! surface and for every later change of the vertical synchronization, so a
//! session presents the same way whether the setting was read at launch or
//! switched in the preferences.
//!
//! Firestorm only has `RenderVSyncEnable` (`LLWindowWin32::toggleVSync`,
//! indra/llwindow/llwindowwin32.cpp: `wglSwapIntervalEXT(1)` or `(0)`). On
//! Vulkan the unsynchronized side has two modes; the one in use is written to
//! the log and to the bug reports, since what the driver and the compositor
//! do with it depends on the screen under the window (variable refresh rate,
//! screens of different rates). Every configuration of the surface goes
//! through [`configure`], which counts the swapchain recreations for the
//! crash reports.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use wgpu::PresentMode;

use crate::outside::{NoImage, NoImages};

/// Mode to configure the surface with, among those the surface supports.
///
/// - vsync on: `FifoRelaxed` (a late frame is shown at once instead of
///   waiting one more refresh), else `Fifo`, which every surface has;
/// - vsync off: `Mailbox` (never waits for the screen, no tearing), else
///   `Immediate` (never waits, tears), else `Fifo`; `Immediate` first while
///   NVIDIA's Streamline hooks the swapchains ([`unpaced_order`]), and for
///   direct presentation ([`choose_for`]).
///
/// `forced` (AURORA_PRESENT_MODE) wins when the surface supports it.
pub(crate) fn choose(supported: &[PresentMode], vsync: bool, forced: Option<PresentMode>) -> PresentMode {
    choose_for(supported, vsync, false, forced)
}

/// [`choose`] for the viewer's window: `Immediate` first for direct
/// presentation too (`direct`, [`VsyncFirst`]).
pub(crate) fn choose_for(supported: &[PresentMode], vsync: bool, direct: bool, forced: Option<PresentMode>) -> PresentMode {
    choose_with(supported, vsync, forced, direct || crate::dlss::hooks_swapchains())
}

/// [`choose`], with `Immediate` before `Mailbox` or not (`immediate`:
/// Streamline's hooks on the swapchains, or direct presentation).
fn choose_with(supported: &[PresentMode], vsync: bool, forced: Option<PresentMode>, immediate: bool) -> PresentMode {
    let has = |m: PresentMode| supported.contains(&m);
    if let Some(mode) = forced.filter(|m| has(*m)) {
        return mode;
    }
    let wanted: &[PresentMode] = if vsync {
        &[PresentMode::FifoRelaxed]
    } else {
        unpaced_order(immediate)
    };
    wanted.iter().copied().find(|m| has(*m)).unwrap_or(PresentMode::Fifo)
}

/// The modes that never wait for the screen, in the order vsync off takes
/// them: `Mailbox` first, unless `immediate` is asked: direct presentation
/// ([`VsyncFirst`]), or Streamline's hooks on the swapchains (Windows builds
/// with the `dlss` feature and NVIDIA's files).
///
/// Streamline's frame generation plugin (`sl.dlss_g`, 2.14.16) makes every
/// swapchain itself once it is loaded at its start, and paces a `Mailbox`
/// one as vsync on ("VSync interval 1" in its log), frame generation on or
/// off: the present waited for the screen, 60 FPS at most on a 60 Hz screen
/// under SMAA with the frame rate limit off, against about 770 under
/// `Immediate` (RTX 4080 SUPER, demo). Without that plugin, its interposer
/// still held each `Mailbox` acquire (120 FPS, against 600 under
/// `Immediate`). `Immediate` is the mode it takes as vsync off, as
/// Firestorm's vsync off (`wglSwapIntervalEXT(0)`) is: it may tear.
fn unpaced_order(immediate: bool) -> &'static [PresentMode] {
    if immediate {
        &[PresentMode::Immediate, PresentMode::Mailbox]
    } else {
        &[PresentMode::Mailbox, PresentMode::Immediate]
    }
}

/// The mode the window is really presented in, for the frame limiter, Help ›
/// About and the bug reports: Fifo while sl-ngx's presenter has the window
/// (`presenter`; Linux: DLSS frame generation, or Reflex alone), the only mode
/// its swapchain has, else `configured`, the renderer's own. While the
/// presenter runs for Reflex alone, `configured` stays the vsync setting's:
/// the window gets it back when the presenter stops.
pub(crate) fn presented(configured: PresentMode, presenter: bool) -> PresentMode {
    if presenter { PresentMode::Fifo } else { configured }
}

/// AURORA_PRESENT_MODE value (diagnostics): `immediate`, `mailbox`, `fifo`
/// or `fifo-relaxed`, whatever the case.
pub(crate) fn parse(value: &str) -> Option<PresentMode> {
    match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "immediate" => Some(PresentMode::Immediate),
        "mailbox" => Some(PresentMode::Mailbox),
        "fifo" => Some(PresentMode::Fifo),
        "fifo-relaxed" | "fiforelaxed" => Some(PresentMode::FifoRelaxed),
        _ => None,
    }
}

/// The mode forced for this process, read once.
pub(crate) fn forced() -> Option<PresentMode> {
    static FORCED: std::sync::OnceLock<Option<PresentMode>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let value = std::env::var("AURORA_PRESENT_MODE").ok()?;
        let mode = parse(&value);
        if mode.is_none() {
            log::warn!("AURORA_PRESENT_MODE={value}: unknown mode (immediate, mailbox, fifo, fifo-relaxed)");
        }
        mode
    })
}

/// What the settings ask of the viewer's window (Preferences › Graphics ›
/// Smoothness).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presentation {
    /// Vertical synchronization.
    pub vsync: bool,
    /// Direct presentation ([`VsyncFirst`]): means nothing with vsync, nor on
    /// a card it is not offered on ([`direct_offered`]).
    pub direct: bool,
}

/// NVIDIA's PCI vendor id.
const NVIDIA: u32 = 0x10de;

/// Whether the settings offer direct presentation on a card of `vendor`: on
/// Windows with an NVIDIA one, whose driver has the slow path it leaves
/// ([`VsyncFirst`]). Not while Streamline hooks the swapchains: it makes them
/// its own way, in `Immediate` already ([`unpaced_order`]).
pub(crate) fn direct_offered(vendor: u32) -> bool {
    direct_offered_with(cfg!(windows), vendor, crate::dlss::hooks_swapchains())
}

fn direct_offered_with(windows: bool, vendor: u32, hooked: bool) -> bool {
    windows && vendor == NVIDIA && !hooked
}

/// Whether the window presents directly: the setting where it is `offered`,
/// or `AURORA_DIRECT_PRESENT` for this launch, whatever the setting and the
/// card. Never with vsync, under Streamline's hooks, nor in a mode
/// `AURORA_PRESENT_MODE` forces, which is then the one to measure.
pub(crate) fn direct(asked: Presentation, offered: bool) -> bool {
    let barred = forced().is_some() || crate::dlss::hooks_swapchains();
    direct_with(asked, offered, direct_forced(), barred)
}

fn direct_with(asked: Presentation, offered: bool, launch: Option<bool>, barred: bool) -> bool {
    !asked.vsync && !barred && launch.unwrap_or(asked.direct && offered)
}

/// AURORA_DIRECT_PRESENT value: `1` or `0`.
fn parse_direct(value: &str) -> Option<bool> {
    match value.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// Direct presentation forced on or off for this process, read once.
fn direct_forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let value = std::env::var("AURORA_DIRECT_PRESENT").ok()?;
        let on = parse_direct(&value);
        if on.is_none() {
            log::warn!("AURORA_DIRECT_PRESENT={value}: neither 0 nor 1, ignored");
        }
        on
    })
}

/// How many frames are shown with vsync first. One was enough where the slow
/// path was found; frame generation's pacing thread may still hold the three
/// it has room for when the swapchain is made again (frame_gen_present.rs
/// `SLOTS`), so one more makes sure that the window showed one.
const VSYNC_FIRST_FRAMES: u32 = 4;

/// Direct presentation: a window's first frames shown with vsync, before its
/// swapchain is made again in `Immediate`.
///
/// NVIDIA's Windows driver ("Vulkan/OpenGL present method" on Auto) can keep
/// a window on a slow path, where each image is copied through GDI, until one
/// of its swapchains was made with vsync. Measured on an RTX 4070 Ti SUPER
/// (621.47, one 60 Hz screen, PresentMon):
///
/// | Start | FPS | Latency | Path |
/// |---|---|---|---|
/// | `Mailbox` | 160 | 30.8 ms | `Composed: Copy with GPU GDI` |
/// | `Immediate` | 160 | 30.6 ms | `Composed: Copy with GPU GDI` |
/// | one frame with vsync, then `Immediate` | 275 | 13.3 ms | `Hardware: Independent Flip` |
///
/// Those are of an empty region; in a busy one, the same three starts gave
/// 99, 103 and 173 FPS.
///
/// `Mailbox` after vsync leaves that path too, but holds at twice the
/// screen's rate (120 FPS there), so `Immediate` it is, which tore there. Not
/// every NVIDIA card has the slow path, and one without it gains nothing from
/// the tearing: hence a setting, off by default. The Second Life viewer,
/// Firestorm and Alchemy draw with OpenGL and have no such choice.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct VsyncFirst {
    mode: PresentMode,
    left: u32,
}

impl VsyncFirst {
    /// The frames to show before `chosen`, on a window that presents in `now`
    /// (None: it has no swapchain yet). None when there are none to show:
    /// direct presentation off (`direct`), no `Immediate` on this surface, or
    /// a window that has vsync now.
    pub(crate) fn before(supported: &[PresentMode], now: Option<PresentMode>, chosen: PresentMode, direct: bool) -> Option<Self> {
        let has_vsync = matches!(now, Some(PresentMode::Fifo | PresentMode::FifoRelaxed));
        (direct && chosen == PresentMode::Immediate && !has_vsync).then(|| Self {
            // the mode the vsync setting takes
            mode: choose_with(supported, true, None, false),
            left: VSYNC_FIRST_FRAMES,
        })
    }

    /// The mode of these frames.
    pub(crate) fn mode(&self) -> PresentMode {
        self.mode
    }

    /// One more frame reached the window.
    pub(crate) fn presented(&mut self) {
        self.left = self.left.saturating_sub(1);
    }

    /// They were all shown: the chosen mode is due.
    pub(crate) fn done(&self) -> bool {
        self.left == 0
    }
}

/// Whether the window's surface is made again before a switch from `old` to
/// `new`, for DLSS frame generation (`fg`): from a mode that never waits for
/// the screen to Fifo, on Wayland ([`WindowHandles`]).
///
/// NVIDIA's Vulkan driver (620.73.04) paces Fifo through the compositor's
/// commit timing (`wp_commit_timer_v1`, one for each Vulkan surface, which
/// lives as long as the surface, not the swapchain). Mailbox sends it no
/// times, so after a while without frame generation its first targets are
/// as old as that while, then one is as far ahead, which the compositor
/// obeys: no swapchain image comes back for that long (seen at 15 s, the
/// time frame generation had been off). A new surface starts a new timer
/// (8 switches out of 8 without a stall, against 6 stalls in 14 switches
/// without).
pub(crate) fn renews_surface(old: PresentMode, new: PresentMode, fg: bool) -> bool {
    fg && new == PresentMode::Fifo && matches!(old, PresentMode::Mailbox | PresentMode::Immediate)
}

/// What the window's surface is made from again ([`renews_surface`]): the
/// instance and the window's raw handles, kept by the window's renderer
/// alone. Wayland only: the driver's commit timer is a Wayland object.
#[derive(Clone)]
pub(crate) struct WindowHandles {
    instance: wgpu::Instance,
    display: wgpu::rwh::RawDisplayHandle,
    window: wgpu::rwh::RawWindowHandle,
}

// SAFETY: the handles are plain pointers to the window's `wl_display` and
// `wl_surface`. They are only used on the render thread, by the window's
// renderer, to make the window's surface again; the host keeps the window
// until that renderer is dropped (`Renderer::new`'s surface, main_thread.rs),
// as for the surface first made from them.
unsafe impl Send for WindowHandles {}
// SAFETY: as above; nothing is written through them.
unsafe impl Sync for WindowHandles {}

impl WindowHandles {
    /// None off Wayland, or without the handles.
    pub(crate) fn wayland(
        instance: &wgpu::Instance,
        window: &(impl wgpu::rwh::HasWindowHandle + wgpu::rwh::HasDisplayHandle),
    ) -> Option<Self> {
        let window_handle = window.window_handle().ok()?.as_raw();
        let display = window.display_handle().ok()?.as_raw();
        matches!(window_handle, wgpu::rwh::RawWindowHandle::Wayland(_)).then(|| Self {
            instance: instance.clone(),
            display,
            window: window_handle,
        })
    }

    /// A new surface on the window. The old one must be gone first: the
    /// driver's `wp_fifo_v1` and `wp_commit_timer_v1` exist once for each
    /// `wl_surface`, and a second of either is a protocol error.
    ///
    /// # Safety
    /// The window must still be alive (the caller is its renderer).
    pub(crate) unsafe fn surface(&self) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError> {
        // SAFETY: the caller's promise, and the handles are the window's own.
        unsafe {
            self.instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(self.display),
                raw_window_handle: self.window,
            })
        }
    }
}

/// Swapchain recreations since the start (every `configure` below).
static RECREATIONS: AtomicU64 = AtomicU64::new(0);

/// The main window's images that did not come ([`main_no_image`]): for the
/// log, and the timeouts among them for the crash reports.
static MAIN_NO_IMAGE: LazyLock<Mutex<(NoImages, Timeouts)>> = LazyLock::new(Default::default);

/// The span the crash reports count the recent timeouts over.
const TIMEOUTS_SPAN: Duration = Duration::from_secs(10);

/// Images that timed out: how many since the start, and when the recent ones
/// did. Each held its thread for a second or more, so a span holds few.
#[derive(Debug, Default)]
struct Timeouts {
    total: u64,
    recent: VecDeque<Instant>,
}

impl Timeouts {
    fn add(&mut self, now: Instant) {
        self.total += 1;
        self.recent.push_back(now);
        self.count(now);
    }

    /// In the last [`TIMEOUTS_SPAN`], and since the start.
    fn count(&mut self, now: Instant) -> (u64, u64) {
        while self
            .recent
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) > TIMEOUTS_SPAN)
        {
            self.recent.pop_front();
        }
        (self.recent.len() as u64, self.total)
    }
}

/// The main window's surface gave no image: the frame is not shown, and a
/// timeout held its thread for wgpu's 1 s first (#6989, a viewer at 0.4 fps
/// whose log said nothing of its own window). wgpu gives the same timeout for
/// two waits, up to 1 s each: for the GPU to finish the earlier frame that
/// used this image's semaphore, then for the driver to give an image
/// (wgpu-hal vulkan/swapchain/native.rs `acquire`). Counted for the crash report
/// ([`main_timeouts`]) and logged as a window outside's (outside.rs
/// `NoImages`): at once, then at most a line every 10 s. Called by the render
/// thread and by frame generation's pacing thread, only when no image came.
/// A window resized or hidden is not logged: every resize gives one.
pub(crate) fn main_no_image(why: NoImage) {
    if why.routine() {
        return;
    }
    let now = Instant::now();
    let line = {
        let mut missed = MAIN_NO_IMAGE.lock().unwrap_or_else(|e| e.into_inner());
        if why == NoImage::Timeout {
            missed.1.add(now);
        }
        missed.0.count(why, now)
    };
    if let Some((level, line)) = line {
        log::log!(level, "the viewer's window: {line}");
    }
}

/// The main window's images that timed out, in the last 10 s and since the
/// start, for the crash reports.
pub fn main_timeouts() -> (u64, u64) {
    MAIN_NO_IMAGE.lock().unwrap_or_else(|e| e.into_inner()).1.count(Instant::now())
}

/// Configures the surface, counted. wgpu first waits for the GPU to finish
/// its work, then destroys and recreates the swapchain (wgpu-core
/// `Device::configure_surface`): a window resized by its edge does it on
/// almost every frame, 33 ms each in demo at 3200 x 1800 (RTX 3060 Laptop). The
/// crash reports say how many there were just before the end (#1701, a
/// device lost while the window was being resized).
///
/// sl-ngx's presenter, if one runs, is paused through it (dlss.rs
/// `pause_presenter`): wgpu waits for the whole device when it makes a
/// swapchain again, which no queue may be used beside.
pub(crate) fn configure(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    lost: &crate::device_lost::DeviceLost,
    config: &wgpu::SurfaceConfiguration,
) {
    let _swapchain = SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
    configure_locked(surface, device, lost, config);
}

/// [`configure`]'s work, `SWAPCHAIN` held: the count, sl-ngx's presenter and
/// the geometry's own queue paused, the surface configured (also
/// [`configure_main`]'s).
fn configure_locked(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    lost: &crate::device_lost::DeviceLost,
    config: &wgpu::SurfaceConfiguration,
) {
    RECREATIONS.fetch_add(1, Ordering::Relaxed);
    #[cfg(all(feature = "dlss", target_os = "linux"))]
    let _paused = crate::dlss::pause_presenter();
    let _still = crate::geometry_memory::paused();
    settled(device, lost, || surface.configure(device, config));
}

/// `configure` between two reads of the GPU's progress into the loss
/// record. wgpu waits for the whole device inside a configuration, and its
/// news never reaches the record: a refused swapchain drops the work-done
/// callbacks that wait made due, and a device lost while the swapchain is
/// made is written up before `configure` returns (wgpu-core 30
/// `Device::configure_surface`). Work the GPU had finished would read as
/// unfinished, and the loss as a GPU that had finished nothing
/// (`device_lost.rs`, `hang_or_fault`). So the record waits for the device
/// first ([`DeviceLost::wait`](crate::device_lost::DeviceLost::wait)):
/// the same wait wgpu makes for a configuration it goes on with, which then
/// finds nothing left, so it costs no GPU time. A poll after it, without waiting, finishes in the record what
/// another thread submitted in between when wgpu's wait emptied the queue
/// (a refusal for that work, `GpuWaitTimeout`, leaves it unfinished until
/// later news). Neither reads a device already lost, and a device lost
/// before or during the wait (which marks it) is not configured: the
/// device-lost flag stops every draw, and the surface is left to the
/// recovery, as [`try_configure`] leaves it.
pub(crate) fn settled(device: &wgpu::Device, lost: &crate::device_lost::DeviceLost, configure: impl FnOnce()) {
    let _ = lost.wait(device);
    if lost.get() {
        return;
    }
    configure();
    lost.poll(device);
}

/// [`configure`], and whether wgpu took the configuration. A surface whose
/// first configuration failed must never be drawn: wgpu gives it no error
/// handler, and `get_current_texture` on it then panics instead of returning
/// an error (wgpu `CoreSurface::configure` sets the surface's error sink only
/// on success; #5341, #5343). Only a refusal on a working device is an error
/// here: wgpu-core's `ConfigureSurfaceError` gives a validation error for a
/// swapchain the surface will not take (`InvalidSurface`, its format, view
/// formats, colour space, size, presentation or alpha mode, usage, queue
/// family) and for `GpuWaitTimeout`, work another thread submitted during
/// its wait, which a later try could pass: the window goes back inside all
/// the same. Every other refusal, out-of-memory included, loses the device
/// (wgpu-core `handle_hal_error`) and gives `Ok`:
/// the device-lost flag then stops every draw, and the recovery leaves the
/// surface to the process (`Surfaces::leak`). That surface must not be
/// dropped here, as a swapchain made before the refusal may still hold it.
///
/// wgpu waits for the device inside `configure`, and when it then refuses
/// the swapchain, it drops the buffer-map and work-done callbacks that wait
/// made due instead of calling them (wgpu-core `configure_surface`): a
/// readback the viewer goes on with would wait for ever. The same wait made
/// first calls them, and leaves `configure`'s own only what another thread
/// submits in between (the whole fix is in wgpu). That wait goes through
/// [`DeviceLost::poll_with`](crate::device_lost::DeviceLost::poll_with), as
/// wgpu panics in `poll` on a lost device: a device lost before or during it
/// gives `Ok` without a configuration, left to the recovery as above.
pub(crate) fn try_configure(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    lost: &crate::device_lost::DeviceLost,
    config: &wgpu::SurfaceConfiguration,
) -> Result<(), String> {
    checked(device, lost, || configure(surface, device, lost, config))
}

/// [`try_configure`] for the main window's surface, through
/// [`configure_main`], when its renderer is made (renderer.rs `Backend::new`):
/// the first configuration of a new window at the start and after each
/// device-lost recovery, and again when the renderer is made again on the
/// same window (`remake_refused`); and the first one of a surface DLSS frame
/// generation made again (`Backend::configure_window`, [`FirstConfiguration`]).
/// Its resizes are not checked here: once a configuration succeeded, wgpu
/// reports a refusal to the device's error handler instead of panicking.
pub(crate) fn try_configure_main(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    lost: &crate::device_lost::DeviceLost,
    config: &wgpu::SurfaceConfiguration,
) -> Result<(), String> {
    checked(device, lost, || configure_main(surface, device, lost, config))
}

/// [`try_configure`]'s wait and error scope around `configure`.
fn checked(device: &wgpu::Device, lost: &crate::device_lost::DeviceLost, configure: impl FnOnce()) -> Result<(), String> {
    match lost.poll_with(device, wgpu::PollType::wait_indefinitely()) {
        None => return Ok(()),
        Some(Err(e)) => log::warn!("the wait before a swapchain: {e}"),
        Some(Ok(_)) => {}
    }
    let refused = device.push_error_scope(wgpu::ErrorFilter::Validation);
    configure();
    match pollster::block_on(refused.pop()) {
        None => Ok(()),
        Some(e) => Err(format!("its swapchain could not be made: {e}")),
    }
}

/// [`configure`] for the main window's surface (the renderer's own; not the
/// interface windows shown outside it nor the VR mirror): its size and
/// recreations are what frame generation's pacing thread checks before
/// presenting on that swapchain (frame_gen_present.rs).
pub(crate) fn configure_main(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    lost: &crate::device_lost::DeviceLost,
    config: &wgpu::SurfaceConfiguration,
) {
    let _swapchain = SWAPCHAIN.lock().unwrap_or_else(|e| e.into_inner());
    MAIN_RECREATIONS.fetch_add(1, Ordering::Relaxed);
    MAIN_SIZE.store((u64::from(config.width) << 32) | u64::from(config.height), Ordering::Relaxed);
    MAIN_OUTDATED.store(false, Ordering::Relaxed);
    configure_locked(surface, device, lost, config);
}

/// Whether wgpu took a first configuration of the main window's surface, and
/// the refusals since it last did. DLSS frame generation makes that surface
/// again (renderer.rs `remake_surface`), and one whose first configuration
/// wgpu refused must never be drawn ([`try_configure`]): no image is asked
/// of it, and the configuration is tried again at the next frame, then every
/// [`REFUSED_RETRY`], until [`FirstConfiguration::given_up`].
#[derive(Debug, Default)]
pub(crate) struct FirstConfiguration {
    configured: bool,
    refused: Option<Refused>,
}

/// The refusals in a row: how many, the first and the last.
#[derive(Debug)]
struct Refused {
    tries: u32,
    first: Instant,
    last: Instant,
}

/// Between two tries of a refused first configuration, after the one at the
/// next frame: each waits for the whole device.
const REFUSED_RETRY: Duration = Duration::from_millis(500);

/// The refusals in a row, and the time since the first, after which the
/// window is given up: both, as a window behind others draws few frames and
/// one being resized tries at each.
const REFUSED_TRIES: u32 = 20;
const REFUSED_FOR: Duration = Duration::from_secs(10);

impl FirstConfiguration {
    /// The surface was made again, or its window given to sl-ngx's presenter.
    pub(crate) fn made_again(&mut self) {
        self.configured = false;
    }

    /// wgpu took a configuration: how many it had refused before it.
    pub(crate) fn taken(&mut self) -> u32 {
        self.configured = true;
        self.refused.take().map_or(0, |r| r.tries)
    }

    /// wgpu refused it at `now`: how many in a row.
    pub(crate) fn refused(&mut self, now: Instant) -> u32 {
        let r = self.refused.get_or_insert(Refused {
            tries: 0,
            first: now,
            last: now,
        });
        r.tries += 1;
        r.last = now;
        r.tries
    }

    /// The surface may be asked for an image.
    pub(crate) fn configured(&self) -> bool {
        self.configured
    }

    /// A refused configuration is to be tried again at `now`.
    pub(crate) fn retry_due(&self, now: Instant) -> bool {
        !self.configured
            && self
                .refused
                .as_ref()
                .is_some_and(|r| r.tries < 2 || now.saturating_duration_since(r.last) >= REFUSED_RETRY)
    }

    /// wgpu refuses the window for good: the viewer closes. Final, as the
    /// main thread reads it a frame later: the renderer neither configures
    /// such a window nor gives it to sl-ngx's presenter.
    pub(crate) fn given_up(&self) -> bool {
        !self.configured
            && self
                .refused
                .as_ref()
                .is_some_and(|r| r.tries >= REFUSED_TRIES && r.last.saturating_duration_since(r.first) >= REFUSED_FOR)
    }
}

/// Debug: `AURORA_SURFACE_REFUSE=<from>[-<to>]` has wgpu refuse those first
/// configurations of a window surface DLSS frame generation made again,
/// counted from the first (`docs/TESTING.md`), with a size no device takes.
pub(crate) fn refuse_for_test(config: &mut wgpu::SurfaceConfiguration) {
    static AT: std::sync::OnceLock<Option<std::ops::RangeInclusive<u64>>> = std::sync::OnceLock::new();
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let Some(at) = AT.get_or_init(|| crate::dlss::fg_fail_range(&std::env::var("AURORA_SURFACE_REFUSE").ok()?)) else {
        return;
    };
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if at.contains(&n) {
        log::warn!("AURORA_SURFACE_REFUSE: first configuration {n} made to be refused");
        config.width = 1 << 20;
    }
}

/// Held while a surface is configured, and by frame generation's pacing
/// thread while it presents on the main window's swapchain itself
/// (frame_gen_present.rs): the swapchain is never replaced under it.
pub(crate) static SWAPCHAIN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The main window's size as last configured (width << 32 | height).
static MAIN_SIZE: AtomicU64 = AtomicU64::new(0);

/// The main window's swapchain recreations.
static MAIN_RECREATIONS: AtomicU64 = AtomicU64::new(0);

/// The main window's swapchain said it is out of date to a present the
/// render thread does not make (frame generation's pacing thread): the
/// render thread configures it again (`take_main_outdated`).
static MAIN_OUTDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The main window is wholly covered or on no screen, as its own thread
/// last read it (`set_main_covered`).
static MAIN_COVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says whether the main window is wholly covered or on no screen: the
/// window's thread reads it (on a Mac AppKit's `occlusionState`, which is
/// to be read on the main thread) for the presents made on another thread.
pub fn set_main_covered(covered: bool) {
    MAIN_COVERED.store(covered, Ordering::Relaxed);
}

/// Whether the main window was last said covered: a Mac gives back no
/// drawable of such a window, and the next one would be waited for (frame
/// generation's pacing thread presents none then, as wgpu-hal's acquire
/// skips the frame, gfx-rs/wgpu#8309).
pub fn main_covered() -> bool {
    MAIN_COVERED.load(Ordering::Relaxed)
}

/// The main window's size as last configured.
pub(crate) fn main_size() -> (u32, u32) {
    let v = MAIN_SIZE.load(Ordering::Relaxed);
    ((v >> 32) as u32, v as u32)
}

/// The main window's swapchain recreations since the start.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn main_recreations() -> u64 {
    MAIN_RECREATIONS.load(Ordering::Relaxed)
}

/// The main window's swapchain is out of date (a present elsewhere saw it).
pub(crate) fn main_outdated() {
    MAIN_OUTDATED.store(true, Ordering::Relaxed);
}

/// Whether the main window's swapchain was said out of date since its last
/// configuration (and the flag taken).
pub(crate) fn take_main_outdated() -> bool {
    MAIN_OUTDATED.swap(false, Ordering::Relaxed)
}

/// Swapchain recreations since the start.
pub fn recreations() -> u64 {
    RECREATIONS.load(Ordering::Relaxed)
}

/// Stable name of a mode for the log, the profile and the bug reports.
pub fn name(mode: PresentMode) -> &'static str {
    match mode {
        PresentMode::Immediate => "Immediate",
        PresentMode::Mailbox => "Mailbox",
        PresentMode::Fifo => "Fifo",
        PresentMode::FifoRelaxed => "FifoRelaxed",
        PresentMode::AutoVsync => "AutoVsync",
        PresentMode::AutoNoVsync => "AutoNoVsync",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_windows_cover_is_what_its_thread_last_said() {
        assert!(!main_covered(), "a window is taken as seen until said otherwise");
        set_main_covered(true);
        assert!(main_covered());
        set_main_covered(false);
        assert!(!main_covered());
    }
    use PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};

    const ALL: [PresentMode; 4] = [Fifo, FifoRelaxed, Mailbox, Immediate];

    #[test]
    fn vsync_off_never_waits_for_the_screen_when_the_surface_allows_it() {
        assert_eq!(choose(&ALL, false, None), Mailbox);
        assert_eq!(choose(&[Fifo, Immediate], false, None), Immediate);
        assert_eq!(choose(&[Fifo, FifoRelaxed, Immediate], false, None), Immediate);
        // nothing but synchronized modes: the one every surface has
        assert_eq!(choose(&[Fifo, FifoRelaxed], false, None), Fifo);
        assert_eq!(choose(&[], false, None), Fifo);
    }

    #[test]
    fn streamline_hooks_take_immediate_for_vsync_off() {
        assert_eq!(choose_with(&ALL, false, None, true), Immediate);
        // a surface without it: the other mode that never waits
        assert_eq!(choose_with(&[Fifo, Mailbox], false, None, true), Mailbox);
        assert_eq!(choose_with(&[Fifo], false, None, true), Fifo);
        // vsync on and AURORA_PRESENT_MODE are left as they are
        assert_eq!(choose_with(&ALL, true, None, true), FifoRelaxed);
        assert_eq!(choose_with(&ALL, false, Some(Mailbox), true), Mailbox);
        // without the hooks, Mailbox as before
        assert_eq!(choose_with(&ALL, false, None, false), Mailbox);
    }

    #[test]
    fn vsync_on_is_always_synchronized() {
        assert_eq!(choose(&ALL, true, None), FifoRelaxed);
        assert_eq!(choose(&[Fifo, Mailbox, Immediate], true, None), Fifo);
        assert_eq!(choose(&[], true, None), Fifo);
    }

    #[test]
    fn chosen_mode_is_always_one_the_surface_has() {
        for supported in [&ALL[..], &[Fifo, Immediate], &[Fifo, Mailbox], &[Fifo, FifoRelaxed], &[Fifo]] {
            for vsync in [false, true] {
                for forced in [None, Some(Immediate), Some(Mailbox), Some(Fifo), Some(FifoRelaxed)] {
                    let mode = choose(supported, vsync, forced);
                    assert!(supported.contains(&mode), "{supported:?} vsync={vsync} forced={forced:?}: {mode:?}");
                }
            }
        }
    }

    #[test]
    fn forced_mode_only_when_supported() {
        assert_eq!(choose(&ALL, false, Some(Immediate)), Immediate);
        assert_eq!(choose(&ALL, true, Some(Immediate)), Immediate);
        assert_eq!(choose(&ALL, false, Some(Fifo)), Fifo);
        // not offered by the surface: the usual rule
        assert_eq!(choose(&[Fifo, Mailbox], false, Some(Immediate)), Mailbox);
        assert_eq!(choose(&[Fifo], true, Some(Mailbox)), Fifo);
    }

    /// `direct_with` on a setting asked where it is offered.
    const DIRECT: Presentation = Presentation {
        vsync: false,
        direct: true,
    };

    #[test]
    fn direct_presentation_is_offered_on_windows_with_an_nvidia_card() {
        const AMD: u32 = 0x1002;
        const INTEL: u32 = 0x8086;
        assert!(direct_offered_with(true, NVIDIA, false));
        for vendor in [AMD, INTEL, 0] {
            assert!(!direct_offered_with(true, vendor, false), "{vendor:#x}");
        }
        assert!(!direct_offered_with(false, NVIDIA, false), "Linux and macOS");
        assert!(!direct_offered_with(true, NVIDIA, true), "Streamline makes the swapchains");
    }

    #[test]
    fn direct_presentation_follows_the_setting_where_it_is_offered() {
        assert!(direct_with(DIRECT, true, None, false));
        assert!(!direct_with(Presentation::default(), true, None, false), "off by default");
        // settings brought from another PC
        assert!(!direct_with(DIRECT, false, None, false));
        let synced = Presentation { vsync: true, ..DIRECT };
        assert!(!direct_with(synced, true, None, false), "vsync wins");
    }

    #[test]
    fn a_launch_forces_direct_presentation_but_not_over_vsync_nor_a_forced_mode() {
        assert!(direct_with(Presentation::default(), false, Some(true), false));
        assert!(!direct_with(DIRECT, true, Some(false), false));
        let synced = Presentation { vsync: true, ..DIRECT };
        assert!(!direct_with(synced, true, Some(true), false));
        assert!(!direct_with(DIRECT, true, Some(true), true));
        assert_eq!(parse_direct("1"), Some(true));
        assert_eq!(parse_direct(" 0 "), Some(false));
        for bad in ["", "on", "2", "-1"] {
            assert_eq!(parse_direct(bad), None, "{bad}");
        }
    }

    #[test]
    fn direct_presentation_is_immediate_with_vsync_off() {
        assert_eq!(choose_with(&ALL, false, None, true), Immediate);
        assert_eq!(choose_for(&ALL, false, true, None), Immediate);
        assert_eq!(choose_for(&ALL, false, false, None), choose(&ALL, false, None));
        // vsync turned on in the session: synchronized again (`direct_with`
        // turns direct presentation off with it)
        assert_eq!(choose_for(&ALL, true, false, None), FifoRelaxed);
        // a mode forced for the launch, or for Linux's frame generation
        assert_eq!(choose_for(&ALL, false, true, Some(Fifo)), Fifo);
    }

    #[test]
    fn vsync_first_shows_its_frames_then_gives_way() {
        let mut first = VsyncFirst::before(&ALL, None, Immediate, true).expect("a new window");
        assert_eq!(first.mode(), FifoRelaxed);
        for shown in 0..VSYNC_FIRST_FRAMES {
            assert!(!first.done(), "after {shown} frames");
            first.presented();
        }
        assert!(first.done());
        // (a frame more, before the swapchain is made again)
        first.presented();
        assert!(first.done());
        // without the relaxed mode, the one every surface has
        let first = VsyncFirst::before(&[Fifo, Immediate], None, Immediate, true);
        assert_eq!(first.map(|f| f.mode()), Some(Fifo));
    }

    #[test]
    fn vsync_first_only_where_the_window_had_none_and_goes_to_immediate() {
        // the setting turned on in a session, from the other vsync-off modes
        for now in [Mailbox, Immediate] {
            assert!(VsyncFirst::before(&ALL, Some(now), Immediate, true).is_some(), "{now:?}");
        }
        // vsync turned off in a session: the window has it now
        for now in [Fifo, FifoRelaxed] {
            assert_eq!(VsyncFirst::before(&ALL, Some(now), Immediate, true), None, "{now:?}");
        }
        assert_eq!(VsyncFirst::before(&ALL, None, Immediate, false), None, "the setting off");
        // (Mailbox after vsync is held at twice the screen's rate)
        for chosen in [Mailbox, Fifo, FifoRelaxed] {
            assert_eq!(VsyncFirst::before(&ALL, None, chosen, true), None, "{chosen:?}");
        }
    }

    #[test]
    fn surface_made_again_only_for_frame_generation_from_an_unpaced_mode() {
        assert!(renews_surface(Mailbox, Fifo, true));
        assert!(renews_surface(Immediate, Fifo, true));
        // the timer was kept fed: vsync on, or Fifo already
        assert!(!renews_surface(FifoRelaxed, Fifo, true));
        assert!(!renews_surface(Fifo, Fifo, true));
        // frame generation off, or AURORA_PRESENT_MODE keeping another mode
        assert!(!renews_surface(Mailbox, Fifo, false));
        assert!(!renews_surface(Fifo, Mailbox, false));
        assert!(!renews_surface(Mailbox, Immediate, true));
    }

    #[test]
    fn refused_first_configuration_is_tried_again_then_given_up() {
        let t0 = Instant::now();
        let mut first = FirstConfiguration::default();
        // nothing tried yet: not configured, but no retry of its own
        assert!(!first.configured() && !first.retry_due(t0) && !first.given_up());
        assert_eq!(first.taken(), 0);
        assert!(first.configured() && !first.retry_due(t0));

        first.made_again();
        assert!(!first.configured() && !first.retry_due(t0));
        // the second try at the next frame, then one every half second
        assert_eq!(first.refused(t0), 1);
        assert!(first.retry_due(t0));
        assert_eq!(first.refused(t0), 2);
        assert!(!first.retry_due(t0) && !first.retry_due(t0 + REFUSED_RETRY / 2));
        assert!(first.retry_due(t0 + REFUSED_RETRY));
        // a resize's tries do not give it up early, nor a slow window's time
        for _ in 2..REFUSED_TRIES * 2 {
            first.refused(t0 + REFUSED_FOR / 2);
        }
        assert!(!first.given_up());

        // taken at last: the refusals are forgotten
        assert_eq!(first.taken(), REFUSED_TRIES * 2);
        assert!(first.configured() && !first.given_up());
        first.made_again();
        for i in 1..REFUSED_TRIES {
            first.refused(t0 + REFUSED_FOR * i);
        }
        assert!(!first.given_up());
        first.refused(t0 + REFUSED_FOR * REFUSED_TRIES);
        assert!(first.given_up());
        // and stays so, its surface made once more
        first.made_again();
        assert!(first.given_up());
    }

    /// The only test to call [`main_no_image`]: its counts are the process's.
    #[test]
    fn only_the_main_windows_timeouts_are_counted_and_resizes_say_nothing() {
        let missed = || MAIN_NO_IMAGE.lock().unwrap_or_else(|e| e.into_inner()).0.missed();
        main_no_image(NoImage::Outdated);
        main_no_image(NoImage::Occluded);
        assert_eq!((main_timeouts(), missed()), ((0, 0), 0));
        for _ in 0..3 {
            main_no_image(NoImage::Timeout);
        }
        main_no_image(NoImage::Lost);
        assert_eq!((main_timeouts(), missed()), ((3, 3), 4));
    }

    /// The recent ones are those of the last 10 s, however long it was since
    /// the count was last read: a frozen viewer reads it late.
    #[test]
    fn a_timeout_is_recent_for_ten_seconds() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut timeouts = Timeouts::default();
        assert_eq!(timeouts.count(at(0)), (0, 0));
        timeouts.add(at(1));
        timeouts.add(at(8));
        assert_eq!(timeouts.count(at(9)), (2, 2));
        assert_eq!(timeouts.count(at(12)), (1, 2));
        assert_eq!(timeouts.count(at(40)), (0, 2));
        // one a second for an hour: nothing older is kept
        for s in 100..3700 {
            timeouts.add(at(s));
        }
        assert_eq!(timeouts.count(at(3699)), (11, 3602));
        assert!(timeouts.recent.len() <= 11);
    }

    /// Linux, Reflex without frame generation: the window waits for the screen
    /// whatever the vsync setting, and is the setting's again afterwards.
    #[test]
    fn the_mode_reported_is_fifo_while_the_presenter_has_the_window() {
        for configured in [
            PresentMode::Mailbox,
            PresentMode::Immediate,
            PresentMode::FifoRelaxed,
            PresentMode::Fifo,
        ] {
            assert_eq!(presented(configured, true), PresentMode::Fifo, "{configured:?}");
            assert_eq!(presented(configured, false), configured);
        }
    }

    #[test]
    fn present_mode_names() {
        assert_eq!(parse("immediate"), Some(Immediate));
        assert_eq!(parse(" Mailbox "), Some(Mailbox));
        assert_eq!(parse("FIFO"), Some(Fifo));
        assert_eq!(parse("fifo-relaxed"), Some(FifoRelaxed));
        assert_eq!(parse("fifo_relaxed"), Some(FifoRelaxed));
        assert_eq!(parse("FifoRelaxed"), Some(FifoRelaxed));
        for bad in ["", "vsync", "auto", "1"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        for mode in ALL {
            assert_eq!(parse(name(mode)), Some(mode));
        }
    }
}
