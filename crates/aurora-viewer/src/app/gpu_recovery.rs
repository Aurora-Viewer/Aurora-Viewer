//! The window, the renderer and egui's input state, made the same way at
//! start and when the viewer recovers from a GPU device loss on a new window
//! and device (the window of a lost device cannot present again: its
//! swapchain is abandoned with the device).

use super::*;

/// How the main window opens.
pub(super) struct WindowPlan {
    pub size: winit::dpi::Size,
    pub position: Option<winit::dpi::PhysicalPosition<i32>>,
    /// Automated captures must not steal the user's keyboard focus.
    pub active: bool,
    pub maximized: bool,
    pub fullscreen: Option<winit::window::Fullscreen>,
}

impl App {
    pub(super) fn open_window(&mut self, event_loop: &ActiveEventLoop, plan: &WindowPlan) -> Result<Arc<Window>, winit::error::OsError> {
        let inputs = self.main_title_inputs();
        let title = self.attention.title.text(inputs).to_owned();
        let mut attrs = crate::cli::with_desktop_id(Window::default_attributes())
            .with_title(title.as_str())
            // unpainted yet: not to be seen before its first frame
            // (window_show.rs). iPadOS's window is the system's, on the
            // screen from the start: Metal draws into a visible layer only
            .with_visible(cfg!(target_os = "ios"))
            .with_active(plan.active)
            // (a test's phone, `AURORA_DEVICE=phone`, takes a phone's size)
            .with_min_inner_size(if super::touch::device() == crate::touch::Device::Phone {
                winit::dpi::LogicalSize::new(320, 320)
            } else {
                winit::dpi::LogicalSize::new(800, 560)
            })
            // none yet at start (it is decoded in the background)
            .with_window_icon(self.window_icon.clone());
        // iPadOS gives the app its window, the screen or its share of it:
        // a size or a place asked for there is taken as the window's frame,
        // and a computer's would put the bars off the screen
        if cfg!(not(target_os = "ios")) {
            attrs = attrs
                .with_inner_size(plan.size)
                .with_fullscreen(plan.fullscreen.clone().filter(|_| !crate::window_show::FULLSCREEN_ON_SHOW));
            if let Some(position) = plan.position {
                attrs = attrs.with_position(position);
            }
        }
        // a phone is held sideways: its interface is laid out for a wide
        // screen (Info.plist says the same to the system). The system's
        // status bar would lie over the top bar: the view controller decides
        // it (UIViewControllerBasedStatusBarAppearance), so it is told here
        #[cfg(target_os = "ios")]
        let attrs = {
            use winit::platform::ios::{ValidOrientations, WindowAttributesExtIOS};
            let attrs = attrs.with_prefers_status_bar_hidden(true);
            if super::touch::device() == crate::touch::Device::Phone {
                attrs.with_valid_orientations(ValidOrientations::Landscape)
            } else {
                attrs
            }
        };
        let window = Arc::new(event_loop.create_window(attrs)?);
        self.attention.title.applied(window.id(), title);
        self.current_window = Arc::downgrade(&window);
        crate::window_hold::install(&window);
        crate::slurl_handoff::window_ready(&window);
        #[cfg(target_os = "ios")]
        crate::ios::attach(&window);
        #[cfg(target_os = "macos")]
        {
            crate::window_show::open_unseen(&window, plan.active, plan.maximized);
            crate::splash::mac::over(&window);
        }
        Ok(window)
    }

    /// The renderer for `window`, the user's settings applied once the
    /// caller has settled them.
    pub(super) fn open_renderer(&mut self, window: &Arc<Window>) -> Result<Renderer, aurora_render::RenderError> {
        let size = window.view_size();
        if std::env::var_os("AURORA_NOVSYNC").is_some() {
            self.settings.for_this_launch(|s| s.vsync = false);
        }
        // the GPU of Preferences › Graphics; AURORA_GPU=<number|name|auto>
        // overrides it for this launch (adapter_choice.rs)
        let gpu = std::env::var("AURORA_GPU").unwrap_or_else(|_| self.settings.gpu_adapter.clone());
        // the pipelines the driver compiled at the earlier starts, kept in
        // the cache folder (aurora-render's pipeline_cache.rs)
        aurora_render::pipeline_cache::configure(crate::settings::cache_dir().join("pipelines"), aurora_version::version());
        // AURORA_GPU_START_FAIL=1: as if no card could draw, to see the
        // message the user gets then (graphics_start.rs); `unlisted`: as if
        // Vulkan listed none while Windows shows one; `lacks`, `dozen`
        // and `dozen-beside`: as if the card lacked a feature Aurora needs,
        // with its own driver, only through Dozen, or through Dozen beside
        // another driver; `lost` is read by the renderer, which gets as far
        // as a real device loss does
        if let Ok(mode) = std::env::var("AURORA_GPU_START_FAIL")
            && mode != "lost"
        {
            return Err(super::graphics_start::demo_lacks(mode.trim())
                .unwrap_or_else(|| aurora_render::RenderError::NoAdapter("AURORA_GPU_START_FAIL".into())));
        }
        // the VR runtime only when VR is wanted from the start: `--vr` (the
        // restart the VR button offers) or Preferences › Camera › VR (#2309);
        // never again in a run whose runtime closed (`reopen_without_vr`)
        self.vr_set_up = !self.vr_runtime_gone && (crate::cli::get().vr || self.settings.camera.vr_at_start);
        // DLSS frame generation and Reflex as the settings are now: on
        // Windows, Streamline loads them with the instance or not at all
        aurora_render::dlss_fg_at_start(self.settings.dlss_fg);
        aurora_render::dlss_reflex_at_start(aurora_render::DlssReflex::from_index(self.settings.dlss_reflex));
        // (the device takes a second queue for frame generation's presents
        // only while it is on)
        aurora_render::set_fsr_fg_wanted(self.settings.fsr_fg);
        let (presentation, vr) = (self.settings.presentation(), self.vr_set_up);
        // AURORA_DEMO_CRASH=start-hang: a start that never shows its window
        crate::crash::demo_start_hang();
        let renderer = Renderer::new(window.clone(), size.width, size.height, presentation, &gpu, vr, |info| {
            self.first_graphics_level(info);
            self.photo_render_settings()
        })?;
        log::info!(
            "renderer ready: {} via {} ({} texture slots in {} pages at most, GPU timers: {})",
            renderer.info.name,
            renderer.info.backend,
            renderer.textures.capacity(),
            renderer.info.max_textures,
            renderer.info.timestamps
        );
        Ok(renderer)
    }

    /// A first launch: the graphics level from the card, like Firestorm's
    /// recommended settings; the test overrides still win.
    fn first_graphics_level(&mut self, info: &aurora_render::GpuInfo) {
        let system_mb = {
            use sysinfo::{MemoryRefreshKind, RefreshKind, System};
            let system = System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()));
            Some(system.total_memory() / 1024 / 1024).filter(|&mb| mb > 0)
        };
        self.modest_texture_hardware =
            crate::scene::texture_loading::modest_hardware(info.integrated && info.vendor_id != 0x106b, info.vram_mb, system_mb);
        if !std::mem::take(&mut self.settings.new_profile) {
            return;
        }
        if crate::cli::get().safe {
            // `--safe` chose the level already (safe_graphics.rs)
            log::info!("new profile: the safe graphics of --safe kept");
            self.settings.save();
            return;
        }
        let level = crate::graphics_presets::Preset::for_machine(info.integrated, info.vram_mb, system_mb);
        log::info!(
            "new profile: graphics level {level:?} (integrated {}, video memory {}, system memory {:?} MB)",
            info.integrated,
            info.memory_label(),
            system_mb
        );
        level.apply(&mut self.settings);
        if cfg!(target_os = "macos") && level == crate::graphics_presets::Preset::Medium {
            // a Mac starts where the Second Life viewer's Mac table puts
            // Apple GPUs (GPU class 3, MidHigh)
            crate::graphics_presets::mac_mid_high::apply(&mut self.settings);
            log::info!("new profile: the Mac MidHigh values (featuretable_mac.txt)");
        }
        if cfg!(target_os = "ios")
            && level == crate::graphics_presets::Preset::Medium
            && aurora_render::metalfx_support() == aurora_render::MetalFxSupport::Ready
        {
            // an iPad draws Medium through MetalFX: faster than its FXAA
            // at full size, for the same picture (graphics_presets.rs)
            crate::graphics_presets::ipad::apply(&mut self.settings);
            log::info!("new profile: the iPad default, Medium drawn by MetalFX");
        }
        self.settings.for_this_launch(super::apply_test_overrides);
        self.settings.save();
    }

    /// What Preferences › Graphics shows of the GPUs, from the renderer's
    /// own list: here, not with the world's frames, so the login screen has
    /// it too (#894: only "Automatic" was offered before login).
    pub(super) fn note_gpus(&mut self, renderer: &Renderer) {
        self.options_ui.vram = (renderer.info.dedicated_mb, renderer.info.shared_mb, renderer.info.integrated);
        self.options_ui.gpus = renderer.info.adapters.clone();
        self.options_ui.gpu_in_use = renderer.info.name.clone();
        self.options_ui.gpu_notice = renderer.info.notice;
        // a reset that reopened the renderer on another kind of adapter
        // changes the login card too (#3740)
        self.login_form.software_notice = crate::ui::login::software_notice::after_reset(
            &self.options_ui.gpu_software,
            &renderer.info.software,
            self.login_form.software_notice.take(),
        );
        self.options_ui.gpu_software.clone_from(&renderer.info.software);
        self.options_ui.ray_tracing = renderer.info.ray_tracing;
        self.options_ui.dlss = renderer.info.dlss;
        self.options_ui.dlss_folder = renderer.info.dlss_folder.clone();
        self.options_ui.metalfx = renderer.info.metalfx;
        self.options_ui.metalfx_fg = renderer.info.metalfx_fg;
        self.options_ui.direct_present = renderer.info.direct_present;
    }

    pub(super) fn egui_state_for(&self, window: &Window, renderer: &Renderer) -> egui_winit::State {
        let max_tex = renderer.device.limits().max_texture_dimension_2d as usize;
        egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            None,
            Some(max_tex),
        )
    }
}

/// Losses closer than this count together.
const LOSS_SPAN: Duration = Duration::from_secs(crate::crash::LOSS_CHAIN_S as u64);

/// Starts of the renderer after a loss whose device is lost again while it
/// starts, or refused (`start_retried`), and the wait between them: time
/// for the driver to finish resetting the card (#4508).
const RESTART_ATTEMPTS: u32 = 2;
const RESTART_WAIT: Duration = Duration::from_secs(2);

/// What a device loss leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LossStep {
    /// A new window and device, the settings as they are.
    Recover,
    /// Again within a few minutes: recovered with the safe graphics level.
    RecoverSafe,
    /// A third time: closed as before, with the crash report.
    Close,
}

/// The human's rule of 2026-11-03: of the losses of the last few minutes,
/// the first recovers as it was, the second with the safe graphics level
/// (the cause, a pass or the video memory, is likely still there), the
/// third closes. `history` keeps their times.
pub(super) fn loss_step(history: &mut std::collections::VecDeque<Instant>, now: Instant) -> LossStep {
    while history.front().is_some_and(|at| now.duration_since(*at) > LOSS_SPAN) {
        history.pop_front();
    }
    history.push_back(now);
    match history.len() {
        1 => LossStep::Recover,
        2 => LossStep::RecoverSafe,
        _ => LossStep::Close,
    }
}

/// Until when one more loss closes the viewer ([`loss_step`]'s third): the
/// oldest loss `history` counts, plus [`LOSS_SPAN`], once it holds two.
/// Preferences asks before raising the graphics level until then (#6169), and
/// Photo quality before it goes on.
pub(super) fn close_risk_until(history: &std::collections::VecDeque<Instant>) -> Option<Instant> {
    (history.len() >= 2)
        .then(|| history.front().map(|first| *first + LOSS_SPAN))
        .flatten()
}

/// Whether a loss at `now` begins a run of losses: none in the last
/// [`LOSS_SPAN`], as [`loss_step`] counts them (before it notes this one).
/// The crash report names the state at that loss (`crash::STATE_AT_LOSS`).
pub(super) fn begins_run(history: &std::collections::VecDeque<Instant>, now: Instant) -> bool {
    history.back().is_none_or(|at| now.duration_since(*at) > LOSS_SPAN)
}

/// Whether a device loss recovers instead of closing: Preferences › Graphics
/// (`gpu_recovery`, on by default), unless `AURORA_GPU_RECOVERY` forces it
/// for the launch. Most losses of a card shared with another program are a
/// driver reset of the whole card, which the other programs survive by
/// making their device again (#2237).
pub(super) fn enabled(setting: bool) -> bool {
    forced().unwrap_or(setting)
}

/// egui's CPU copy (egui_shadow.rs) is kept unless the recovery is forced
/// off: the setting can be turned on during the session, and a copy begun
/// then would miss the textures egui sent before.
pub(super) fn shadow_kept() -> bool {
    forced() != Some(false)
}

/// What the crash report says of a renderer that did not start again: the
/// kind of error, never its text.
fn restart_failure(error: &aurora_render::RenderError) -> crate::crash::RestartFailure {
    use crate::crash::RestartFailure;
    use aurora_render::RenderError;
    match error {
        RenderError::NoAdapter(_) => RestartFailure::NoAdapter,
        RenderError::Device(_) => RestartFailure::Device,
        RenderError::Surface(_) => RestartFailure::Surface,
        RenderError::DeviceLost => RestartFailure::DeviceLost,
        RenderError::VideoMemoryFull => RestartFailure::VideoMemoryFull,
        RenderError::Lacks { .. } => RestartFailure::Lacks,
    }
}

/// Whether a start of the renderer after a loss that failed with `error` is
/// made again, after `RESTART_WAIT`: the new device was lost while it
/// started (#4508), or the card refused it (`RenderError::Device`: the
/// device request failed, or the new device refused a small buffer for
/// another reason than its memory), as a card still resetting may. A crash
/// report had the card refuse the device about a second after the loss, and
/// the viewer closed at once (#6916). Every other failure closes at once.
/// A card that refuses a device for good (a feature it lacks) is refused
/// again: the viewer closes `RESTART_WAIT` later than it did.
fn start_retried(error: &aurora_render::RenderError) -> bool {
    matches!(
        error,
        aurora_render::RenderError::DeviceLost | aurora_render::RenderError::Device(_)
    )
}

/// `AURORA_DEMO_GPU_RESTART_FAIL` (docs/TESTING.md): which starts of the
/// renderer after a simulated loss fail, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DemoRestartFail {
    /// The card refuses the device (`RenderError::Device`), instead of
    /// wgpu's panic on a device lost while the renderer starts.
    refused: bool,
    /// Every start fails, not only the first: the recovery gives up.
    every: bool,
}

/// `1` (or any other value): the first start panics; `all`: every start;
/// `device`: the first start is refused; `device-all`: every start.
fn parse_demo_restart_fail(value: &str) -> DemoRestartFail {
    match value.trim() {
        "all" => DemoRestartFail {
            refused: false,
            every: true,
        },
        "device" => DemoRestartFail {
            refused: true,
            every: false,
        },
        "device-all" => DemoRestartFail {
            refused: true,
            every: true,
        },
        _ => DemoRestartFail {
            refused: false,
            every: false,
        },
    }
}

/// `AURORA_GPU_RECOVERY`: `1` on, `0` off, whatever the setting.
fn forced() -> Option<bool> {
    // read every frame: once per run
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| parse_forced(std::env::var("AURORA_GPU_RECOVERY").ok().as_deref()))
}

fn parse_forced(value: Option<&str>) -> Option<bool> {
    match value.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

impl App {
    /// Before the lost renderer goes: what the scene and the app hold on it.
    fn forget_gpu_scene(&mut self, old: &mut Renderer) {
        self.scene.forget_gpu(old);
        self.blender_live.forget_gpu();
        self.director_cards_forget_gpu();
        self.probes.reset();
        self.forget_gpu_requests();
    }

    /// Answers the lost renderer will never give: a click's picks, the
    /// viewfinder's and the photo isolation's, a grab's hover, a photo under
    /// way. The new renderer numbers its tickets from the start again, so an
    /// old ticket could be answered with another request's result.
    fn forget_gpu_requests(&mut self) {
        self.clicks.forget_pending();
        self.snapshots.vf.pick = None;
        self.snapshots.isolate_picks.clear();
        if let Some(held) = self.interactions.held.as_mut() {
            held.drawn = None;
        }
        self.snapshots.gpu_lost();
        self.director_films_lost();
        // an item's picture under way: failed, or the world would stay drawn
        // bare (`photo_pending`) with no answer to come
        if let Some(request) = self.inventory_images.capturing.take() {
            self.inventory_images.staged = false;
            self.finish_inventory_image(request, Some(aurora_i18n::tr!("app-inventory-thumbnail-invalid-capture").into()));
        }
        // the loading backdrop's capture: asked again of the new renderer,
        // or every later item's picture would wait behind it
        if self.scene_capture_pending {
            self.scene_capture_pending = false;
            self.want_scene_capture = true;
        }
        // the same for an AURORA_CAPTURE frame (its files are still listed,
        // so the next frame asks again) and the abuse report's screenshot
        self.inventory_images.auto_capture_pending = false;
        if self.report_abuse.capture_pending {
            self.report_abuse.capture_pending = false;
            self.report_abuse.capture_at = Some(std::time::Instant::now());
        }
    }

    /// On the new renderer: the textures get its slots, and what `clear`
    /// emptied that the world does not send again comes back.
    fn adopt_gpu_scene(&mut self, new: &mut Renderer) {
        self.scene.adopt_gpu(new);
        // what `clear` emptied that the world does not send again
        self.world.objects.particles_again();
        for region in self.world.regions.values_mut() {
            region.terrain_surface.gpu_reset();
        }
        self.media.gpu_reset();
        self.lost_textures.clear();
        // Blender Live's images first, while the new pool is empty: they are
        // staged here, and no chunk comes back before the next frame
        self.blender_live.gpu_reset(self.scene.textures.staging.clone());
        // the local images of the imports and the wearable editor
        self.republish_local_imports();
        self.wearable_ui.preview.gpu_reset();
        // AURORA_DEMO_STREAM's textures arrive decoded, with no data the
        // streamer could load them again from
        if let Some(demo) = &mut self.stream_demo {
            demo.gpu_reset();
        }
    }

    /// After a GPU device loss: a new window and renderer, the session and
    /// the world kept, the scene reloaded on the new device. The old window
    /// stays on screen until the new one has presented (`retired_window`).
    /// False when no new renderer could be made: the caller closes as before.
    pub(super) fn recover_from_gpu_loss(&mut self, event_loop: &ActiveEventLoop, safe: bool) -> bool {
        let photo_quality = self.settings.snapshot.quality;
        let Some(started) = self.replace_renderer(event_loop, safe) else {
            return false;
        };
        crate::crash::gpu_recovered(started.elapsed().as_millis(), safe);
        // a third loss within minutes closes: Preferences asks before the
        // level goes up until then (`ui::options::preset_choice`)
        self.options_ui.gpu_close_risk_until = close_risk_until(&self.gpu_losses);
        log::warn!(
            "GPU recovery: new window and renderer in {} ms{}",
            started.elapsed().as_millis(),
            if safe { ", with the safe graphics level" } else { "" }
        );
        let mut text = if safe {
            aurora_i18n::tr!("app-gpu-recovered-safe")
        } else {
            aurora_i18n::tr!("app-gpu-recovered")
        }
        .to_owned();
        // (`safe_graphics_after_losses`)
        if photo_quality && !self.settings.snapshot.quality {
            let off = aurora_i18n::tr!("app-gpu-recovered-photo-quality-off");
            text.push('\n');
            text.push_str(off);
            // the viewfinder hides the notices: on its own line too
            // (egui's clock goes on in the new window)
            if self.viewfinder_on() {
                let now = self.egui_ctx.input(|i| i.time);
                self.snapshots.vf.note(off, now, 15.0);
            }
        }
        self.world.notifications.push(
            crate::world::notifications::Kind::Alert,
            aurora_i18n::tr!("app-gpu-recovered-title"),
            text,
            crate::world::notifications::Data::None,
        );
        true
    }

    /// The VR runtime is closing (SteamVR quit by the user,
    /// `Renderer::vr_runtime_lost`): the GPU device was opened through it,
    /// and SteamVR ends the process a few seconds later while it is open.
    /// The renderer is made again without the runtime, as after a device
    /// loss, and the world goes on without VR until the next start. False
    /// when no new renderer could be made: the caller closes.
    pub(super) fn reopen_without_vr(&mut self, event_loop: &ActiveEventLoop) -> bool {
        self.vr_runtime_gone = true;
        let Some(started) = self.replace_renderer(event_loop, false) else {
            return false;
        };
        log::warn!(
            "VR runtime closed: new window and renderer without it in {} ms",
            started.elapsed().as_millis()
        );
        self.world.notifications.push(
            crate::world::notifications::Kind::Alert,
            aurora_i18n::tr!("app-vr-runtime-closed-title"),
            if self.settings.camera.vr_at_start {
                aurora_i18n::tr!("app-vr-runtime-closed-at-start")
            } else {
                aurora_i18n::tr!("app-vr-runtime-closed")
            }
            .to_owned(),
            crate::world::notifications::Data::None,
        );
        true
    }

    /// The renderer after a loss. The card may still be resetting, and its
    /// new device lost again while the renderer starts (#4508: "loss 2:
    /// nothing submitted yet"): wgpu answers that with a panic in the first
    /// buffer made (`aurora_render::start_guarded`), or the renderer finds
    /// the device lost once its objects are made (`RenderError::DeviceLost`).
    /// The card may also refuse the new device (`RenderError::Device`,
    /// #6916). Each of them is made again once, after `RESTART_WAIT`
    /// (`start_retried`), on a window of its own: the failed start may have left its configured surface to the
    /// process (`lost_at_start` in aurora-render renderer.rs, #1650), and a
    /// window keeps one swapchain (the reason the recovery opens a new
    /// window at all). The failed window was never seen.
    /// None when no renderer could be made: the caller closes as before, and
    /// reports the loss (`crash::gpu_lost`; for the VR reopen, when the new
    /// device was lost).
    ///
    /// The wait holds the event loop, as the whole recovery does (it made
    /// the new renderer in up to 11 s in the crash reports): on this path
    /// the viewer used to end. Making the recovery wait in the event loop
    /// instead is noted in the AV plan.
    fn open_renderer_after_loss(&mut self, event_loop: &ActiveEventLoop, plan: &WindowPlan) -> Option<(Arc<Window>, Renderer)> {
        // AURORA_DEMO_GPU_RESTART_FAIL=1: the first start fails as on a
        // device lost while it starts, with wgpu's panic; =device: the card
        // refuses the first device; =all, =device-all: every start fails,
        // and the recovery gives up (docs/TESTING.md)
        let demo_fail = std::env::var_os("AURORA_DEMO_GPU_RESTART_FAIL")
            .filter(|_| self.demo)
            .map(|value| parse_demo_restart_fail(&value.to_string_lossy()));
        for attempt in 1..=RESTART_ATTEMPTS {
            let window = match self.open_window(event_loop, plan) {
                Ok(w) => w,
                Err(e) => {
                    log::error!("GPU recovery: cannot create a window: {e}");
                    crate::crash::gpu_restart_failed(crate::crash::RestartFailure::Window, true);
                    return None;
                }
            };
            match aurora_render::start_guarded(|| {
                if let Some(fail) = demo_fail.filter(|fail| attempt == 1 || fail.every) {
                    if fail.refused {
                        return Err(aurora_render::RenderError::Device(
                            "the card refused the device (AURORA_DEMO_GPU_RESTART_FAIL)".to_owned(),
                        ));
                    }
                    panic!(
                        "Failed to get mapped range for buffer created with mapped_at_creation: Buffer with '' label is invalid (AURORA_DEMO_GPU_RESTART_FAIL)"
                    );
                }
                self.open_renderer(&window)
            }) {
                Ok(Ok(renderer)) => return Some((window, renderer)),
                Ok(Err(e)) if start_retried(&e) => {
                    if matches!(e, aurora_render::RenderError::DeviceLost) {
                        log::error!("GPU recovery: the new device was lost while the renderer started (attempt {attempt})");
                    } else {
                        log::error!("GPU recovery: the card refused the new device (attempt {attempt}): {e}");
                    }
                    crate::crash::gpu_restart_failed(restart_failure(&e), attempt == RESTART_ATTEMPTS);
                }
                Ok(Err(e)) => {
                    log::error!("GPU recovery: no new renderer: {e}");
                    crate::crash::gpu_restart_failed(restart_failure(&e), true);
                    return None;
                }
                Err(panic) => {
                    log::error!("GPU recovery: the new device failed while the renderer started (attempt {attempt}): {panic}");
                    crate::crash::gpu_restart_failed(crate::crash::RestartFailure::Panicked, attempt == RESTART_ATTEMPTS);
                }
            }
            // a start that panicked may have no loss on record, and a reopen
            // without the VR runtime that then succeeds records no recovery
            crate::crash::new_device_lost();
            if attempt < RESTART_ATTEMPTS {
                std::thread::sleep(RESTART_WAIT);
                // the next start begins: until this line the report says
                // the session ended before it
                crate::crash::gpu_restart_retried();
            }
        }
        None
    }

    /// A new window and renderer in place of the current ones, the session
    /// and the world kept, the scene reloaded on the new device; with the
    /// safe graphics level when `safe`. When it began, or None when no new
    /// renderer could be made.
    fn replace_renderer(&mut self, event_loop: &ActiveEventLoop, safe: bool) -> Option<Instant> {
        let old = self.gfx.take()?;
        let started = Instant::now();
        // Windows gives a minimized window no size and a place off every
        // screen: the ones it had before, as the settings keep them
        // (`record_window_geometry`)
        let minimized = old.window.is_minimized().unwrap_or(false);
        // (AURORA_WINDOW_SIZE is this run's size, never kept)
        let (width, height) = forced_window_size().unwrap_or((self.settings.window_width.max(800), self.settings.window_height.max(600)));
        let plan = WindowPlan {
            size: if minimized {
                winit::dpi::LogicalSize::new(width, height).into()
            } else {
                old.window.view_size().into()
            },
            position: if minimized {
                // (as at the start: its screen may be gone since)
                self.kept_placement(event_loop, (width, height)).map(|(position, _)| position)
            } else {
                old.window.outer_position().ok()
            },
            active: old.window.has_focus(),
            maximized: old.window.is_maximized(),
            // (borderless again only on a screen the system still
            // describes, screen_info.rs: winit would panic sizing it; a
            // kept screen it no longer describes gives way to the one the
            // window is on now)
            fullscreen: match old.window.fullscreen() {
                Some(winit::window::Fullscreen::Borderless(monitor)) => crate::screen_info::borderless(
                    monitor
                        .filter(|monitor| crate::screen_info::size(monitor).is_some())
                        .or_else(|| old.window.current_monitor()),
                ),
                other => other,
            },
        };
        // a full screen the new window could not take is not applied: the
        // setting asks for it again once the window is there
        // (apply_fullscreen_setting, which leaves the window windowed while
        // no screen under it is described)
        if plan.fullscreen.is_none() && old.window.fullscreen().is_some() {
            self.fullscreen_applied = false;
        }
        // the layout watch is the connection's keyboard, not the window's:
        // it carries over
        let Gfx {
            mut renderer,
            window,
            layout_watch,
            ..
        } = old;
        let released = Instant::now();
        self.forget_gpu_scene(&mut renderer);
        // (#2997: a scene paged out to the disk once took over 10 s here)
        log::info!(
            "GPU recovery: the scene let go of the lost device in {} ms",
            released.elapsed().as_millis()
        );
        // a job started before the loss may still hold its staging memory
        // (App::exiting)
        self.retired_staging.retain(|pool| pool.strong_count() > 0);
        self.retired_staging.push(Arc::downgrade(&renderer.staging_pool()));
        // the lost renderer first: its surface is made from this window's
        // handles (Renderer::new's contract); its present gate, on the
        // window's surface, before it
        self.present_gate.close();
        drop(renderer);
        self.retired_window = Some(window);
        if safe {
            self.safe_graphics_after_losses();
        }
        let (window, mut renderer) = self.open_renderer_after_loss(event_loop, &plan)?;
        self.present_gate.open(event_loop, &window, &mut renderer);
        renderer.apply_settings(self.photo_render_settings());
        self.adopt_gpu_scene(&mut renderer);
        self.note_gpus(&renderer);
        self.screen_rate.poll(&window, Instant::now());
        let egui_state = self.egui_state_for(&window, &renderer);
        self.cursor_shown.forget();
        self.gfx = Some(Gfx {
            renderer,
            egui_state,
            window,
            shown: false,
            maximize_on_show: plan.maximized,
            fullscreen_on_show: plan.fullscreen.filter(|_| crate::window_show::FULLSCREEN_ON_SHOW),
            unpresented: None,
            layout_watch,
        });
        self.gpu_stall = Default::default();
        // the crash report's state froze at the loss; it follows the session
        // again, and a report that comes later counts this recovery
        self.crash_kept = Default::default();
        self.crash_swapchain = Default::default();
        self.crash_recent = Default::default();
        // the new egui renderer has none of egui's textures
        self.egui_replay = true;
        // nor a surface for a window outside the viewer's
        self.outside
            .renderer_replaced(&self.egui_ctx, &mut self.settings.outside_window_placements);
        Some(started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_loss_recovers_the_second_with_safe_graphics_the_third_closes() {
        let mut history = std::collections::VecDeque::new();
        let t = Instant::now();
        let m = |n: u64| Duration::from_secs(n * 60);
        assert_eq!(loss_step(&mut history, t), LossStep::Recover);
        assert_eq!(close_risk_until(&history), None);
        assert_eq!(loss_step(&mut history, t + m(2)), LossStep::RecoverSafe);
        // one more loss closes until the first is five minutes old
        assert_eq!(close_risk_until(&history), Some(t + LOSS_SPAN));
        assert_eq!(loss_step(&mut history, t + m(4)), LossStep::Close);
        // losses far apart each recover as the first
        let mut history = std::collections::VecDeque::new();
        assert_eq!(loss_step(&mut history, t), LossStep::Recover);
        assert_eq!(loss_step(&mut history, t + m(6)), LossStep::Recover);
        assert_eq!(loss_step(&mut history, t + m(12)), LossStep::Recover);
        // the first of three counts out after its five minutes
        let mut history = std::collections::VecDeque::new();
        assert_eq!(loss_step(&mut history, t), LossStep::Recover);
        assert_eq!(loss_step(&mut history, t + m(4)), LossStep::RecoverSafe);
        assert_eq!(loss_step(&mut history, t + m(6)), LossStep::RecoverSafe);
    }

    #[test]
    fn a_loss_begins_a_run_when_none_came_in_the_last_five_minutes() {
        let t = Instant::now();
        let m = |n: u64| Duration::from_secs(n * 60);
        let mut history = std::collections::VecDeque::new();
        assert!(begins_run(&history, t));
        loss_step(&mut history, t);
        // the second and third of a run: the first loss's state stands
        assert!(!begins_run(&history, t + m(2)));
        loss_step(&mut history, t + m(2));
        assert!(!begins_run(&history, t + m(6)));
        // far from the last loss: a new run
        assert!(begins_run(&history, t + m(8)));
    }

    #[test]
    fn a_start_lost_or_refused_is_made_again_and_any_other_failure_closes() {
        use aurora_render::RenderError;
        assert!(start_retried(&RenderError::DeviceLost));
        assert!(start_retried(&RenderError::Device("ERROR_INITIALIZATION_FAILED".to_owned())));
        assert!(!start_retried(&RenderError::NoAdapter(String::new())));
        assert!(!start_retried(&RenderError::Surface(String::new())));
        assert!(!start_retried(&RenderError::VideoMemoryFull));
        assert!(!start_retried(&RenderError::Lacks {
            gpu: String::new(),
            lack: aurora_render::adapter_choice::Lack::DescriptorIndexing,
            driver: aurora_render::adapter_choice::Driver::Own,
        }));
    }

    #[test]
    fn the_demo_fails_the_first_start_or_every_one_with_a_panic_or_a_refusal() {
        let fail = |refused, every| DemoRestartFail { refused, every };
        assert_eq!(parse_demo_restart_fail("1"), fail(false, false));
        assert_eq!(parse_demo_restart_fail("yes"), fail(false, false));
        assert_eq!(parse_demo_restart_fail("all"), fail(false, true));
        assert_eq!(parse_demo_restart_fail(" device "), fail(true, false));
        assert_eq!(parse_demo_restart_fail("device-all"), fail(true, true));
    }

    #[test]
    fn the_variable_forces_the_recovery_either_way_and_anything_else_leaves_the_setting() {
        assert_eq!(parse_forced(Some("1")), Some(true));
        assert_eq!(parse_forced(Some(" 0 ")), Some(false));
        assert_eq!(parse_forced(Some("")), None);
        assert_eq!(parse_forced(Some("yes")), None);
        assert_eq!(parse_forced(None), None);
    }
}
