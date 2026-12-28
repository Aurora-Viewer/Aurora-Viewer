// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h, llrender/llgl.cpp,
//   newview/llstartup.cpp, newview/llstartup.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora Viewer — a Second Life client in Rust (wgpu / Vulkan).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod agent;
mod allocator;
mod alt_codes;
mod ao;
mod app;
mod atomic_file;
mod autopilot;
mod autoreplace;
mod avatar_align;
mod avatar_studio;
mod blender_live;
#[cfg(any(windows, target_os = "linux"))]
mod dlss_install;
// Bug report form, disabled for now: "Report a bug" (login screen, top bar,
// crash window) opens GitHub's issue chooser in the browser instead
// (`links::NEW_ISSUE`). Its code stays in the tree, out of the build
// (`bug_report/`, `ui/bug_report.rs`, `app/bug_report.rs`,
// `crash/report.rs`): to bring it back, uncomment every line marked "Bug
// report form (disabled, see main.rs)".
// mod bug_report;
mod build;
mod cache;
mod cache_key;
mod cache_location;
mod camera;
mod cli;
mod cmdline;
mod colorblind;
mod crash;
mod creation_permissions;
mod credentials;
mod cursors;
mod deep_profile;
mod demo;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod destination_guide;
mod dev_toolbox;
mod director;
mod director_anim;
mod director_capture;
mod director_ffmpeg;
mod director_keys;
mod director_library;
mod director_montage;
mod director_render;
mod director_thumbs;
mod director_titles;
mod disable_glass;
mod disk_io;
mod dof;
mod editor_sync;
mod external_url;
mod far_terrain;
mod fast_hash;
mod file_watch;
mod film_memory;
mod film_sound;
mod frame_par;
mod frame_profile;
mod game_control;
mod gestures;
mod gif_search;
mod gpu_driver;
mod gpu_load;
mod graphics_presets;
mod grid_status;
mod grids;
mod high_contrast;
mod hover_tips;
mod ik_edit;
mod imports;
mod instances;
mod interaction;
mod interface_colors;
mod joystick;
mod keybinds;
mod keywords;
mod language_file;
mod legacy_profile;
mod link_preview;
mod link_trust;
mod links;
mod local_bakes;
mod logging;
mod login_accounts;
mod login_favorites;
mod login_places;
mod login_wait;
mod lsl_keywords;
#[cfg(target_os = "macos")]
mod mac_quit;
#[cfg(target_os = "macos")]
mod mac_window_menu;
mod machine_id;
mod media;
mod motion_blur;
mod movement;
mod natural_order;
mod net_adapters;
mod net_profile;
mod object_stage;
mod oiia;
mod omnifilter;
mod open_files;
mod open_path;
mod openxr_layers;
mod outside;
mod overlay_hooks;
mod own_motion;
mod physics_editor;
mod pose_stand;
mod power_saving;
mod power_state;
mod present_gate;
mod proxy;
mod raw_mouse;
mod recorder;
mod report_abuse;
mod save_retry;
mod saves;
mod scene;
mod screen_info;
#[cfg(any(target_os = "linux", test))]
mod screen_power;
mod screen_rate;
mod scroll_bars;
#[cfg(target_os = "linux")]
mod session_lock;
mod settings;
mod shape_editor;
mod slapp;
mod slurl;
mod slurl_handoff;
mod snapshot;
mod spelling;
mod splash;
mod stream_title;
mod sys_probe;
mod system_info;
mod system_notify;
mod text_validation;
mod theme;
mod tolerant;
mod ui;
mod ui_sound;
mod ui_steady;
mod uninstall;
mod updater;
mod url_scheme;
mod vehicle_hud;
mod voice;
#[cfg(target_os = "linux")]
mod wayland_queue;
mod wearable_editor;
mod weather;
#[cfg(any(windows, test))]
mod wide_chars;
mod window_display;
mod window_hidden;
mod window_hold;
mod window_show;
mod world;

/// Hybrid-GPU hints (#894): on a PC with an integrated and a dedicated GPU,
/// the NVIDIA (Optimus) and AMD (PowerXpress) drivers run a program that
/// exports these on the dedicated one. The Legacy Viewer exports the same
/// (llgl.cpp). Under Vulkan the NVIDIA driver may not read them; the
/// renderer's own choice (`aurora_render::adapter_choice`) does the rest.
/// build.rs adds them to the export table (MSVC).
#[cfg(all(windows, target_env = "msvc"))]
mod gpu_hints {
    #[unsafe(no_mangle)]
    #[used]
    pub static NvOptimusEnablement: u32 = 1;
    #[unsafe(no_mangle)]
    #[used]
    pub static AmdPowerXpressRequestHighPerformance: i32 = 1;
}

fn main() -> anyhow::Result<()> {
    allocator::refused::this_is_the_main_thread();
    // Preferences › Graphics › Overlays, read from the file alone: nothing
    // else of the viewer has started yet
    let allow_overlays = settings::Settings::allow_overlays_at_start();
    // SAFETY: the first lines of main, before any other thread starts (the
    // read above starts none).
    let vulkan_layers_off = unsafe { aurora_render::vulkan_layers::disable(allow_overlays) };
    // SAFETY: as above, no other thread yet.
    let dozen_off = unsafe { aurora_render::vulkan_drivers::disable() };
    // SAFETY: as above, no other thread yet.
    let openxr_layers_off = unsafe { openxr_layers::disable() };
    // the switch to a new version shows the startup splash's window
    // throughout (splash/), handed to the new viewer's own splash
    let mut update_window = splash::UpdateWindow::default();
    if aurora_updater::install::run_helper(&mut |version, stage| update_window.stage(version, stage))? {
        return Ok(());
    }
    drop(update_window);
    // a window and nothing else: before the checks of an isolated update
    // test, as the update helper runs it from outside the test installation
    if splash::helper()? {
        return Ok(());
    }
    cli::get();
    // the stochastic transparency's measurement switches that weaken it
    // (AURORA_ST_GUARDS) are read by development builds alone
    aurora_render::oit_stochastic::set_development_build(env!("AURORA_BUILD_PROFILE") != "release");
    // the network's measurement variables that ask the grid for more than
    // a Second Life viewer does (AURORA_THROTTLE_MAX_KBPS,
    // AURORA_FETCH_SLOTS): development builds alone
    aurora_net::set_development_build(env!("AURORA_BUILD_PROFILE") != "release");
    // without a window: before the crash watcher, the logs and the link
    // hand-off
    if cli::get().uninstall {
        std::process::exit(uninstall::command_line());
    }
    anyhow::ensure!(
        std::env::var_os("AURORA_UPDATE_TEST_ROOT").is_none() || aurora_updater::test_environment().is_some(),
        "invalid isolated update test installation"
    );
    anyhow::ensure!(
        !aurora_version::update_test_build() || aurora_updater::test_environment().is_some(),
        "update fixture binary requires an isolated test installation"
    );
    if crash::helper()? {
        return Ok(());
    }
    // a link opened while a viewer runs goes to it, before this one opens
    // anything (LLAppViewer::initConfiguration, SLURLPassToOtherInstance)
    if !cli::get().headless
        && let Some(url) = cli::get().url.as_deref()
        && external_url::classify(url) != external_url::Request::Ignored
        && slurl_handoff::hand_off(url)
    {
        return Ok(());
    }
    #[cfg(windows)]
    if cli::get().headless {
        // SAFETY: AttachConsole(ATTACH_PARENT_PROCESS) is a Win32 FFI call taking a
        // constant sentinel DWORD with no pointers; failure is harmless when launched
        // without a parent console.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(u32::MAX);
        }
    }
    // Linux: the menu entry and the icon the window's app_id points to,
    // before the first window (the splash) maps; logged once the log is up
    #[cfg(target_os = "linux")]
    let desktop_entry = (!cli::get().headless).then(desktop_entry::install);
    // Linux: the thread that starts every other program (the splash, the
    // media plugins, ffmpeg…), before the renderer opens the graphics card,
    // whose file it must not hold (aurora-child)
    let child_starter = aurora_child::start();
    // on screen at once, while the renderer prepares (splash/)
    if !cli::get().headless {
        splash::start();
    }
    aurora_i18n::select("default", cli::get().language.as_deref());
    crash::start();
    logging::init();
    if let Err(error) = child_starter {
        log::warn!("no thread of their own to start programs: {error}; on a busy AMD graphics card they may not start");
    }
    // the shader reload (Dev Toolbox T2, AURORA_SHADER_RELOAD) reads the
    // source checkout: development builds alone. After the log starts, so
    // that the folder it found reaches the log
    aurora_render::shader_reload::set_development_build(env!("AURORA_BUILD_PROFILE") != "release");
    // #2970: a desktop's 1024 open files run out in a busy region
    open_files::raise();
    // Preferences › Network › Proxy: before the first connection of the
    // viewer (LLStartUp::startLLProxy, at startup)
    proxy::install(&settings::Settings::load().proxy);
    // the interface language file, read with the settings before the log
    language_file::report();
    if !cli::get().headless {
        splash::settings();
        #[cfg(target_os = "linux")]
        if let Some(desktop_entry) = desktop_entry {
            desktop_entry::report(desktop_entry);
        }
        // started by an update: its helper waits while the start moves on
        splash::report_to_update();
        splash::test_slow_start();
    }
    // The loader scans the layer manifests (and may call their pre-instance
    // hooks): on a thread of its own, like the crash report's list of layers
    // (crash/mod.rs), so the window never waits for this log line
    let spawned = std::thread::Builder::new().name("aurora-vulkan-facts".into()).spawn(|| {
        let vulkan_layers = aurora_render::vulkan_layers::offered_descriptions();
        let variables = aurora_render::vulkan_layers::loader_environment();
        log::info!(
            "Vulkan startup: loader {}; layers offered: {}; process elevated: {}; loader environment: {}",
            aurora_render::vulkan_layers::loader_version(),
            if vulkan_layers.is_empty() {
                "none or unavailable".to_owned()
            } else {
                vulkan_layers.join(", ")
            },
            process_elevation(),
            if variables.is_empty() {
                "none set".to_owned()
            } else {
                variables.join(", ")
            }
        );
    });
    if let Err(error) = spawned {
        log::warn!("the Vulkan startup details are not logged: {error}");
    }
    if !vulkan_layers_off.is_empty() {
        let names: Vec<_> = vulkan_layers_off.iter().map(|l| format!("{} ({})", l.name, l.program)).collect();
        log::info!(
            "Vulkan layers kept out of the viewer (overlays: crashes and lost images, #901): {}; overlays {} in Preferences › Graphics, AURORA_VULKAN_LAYERS=keep loads them all",
            names.join(", "),
            if allow_overlays { "allowed" } else { "not allowed" }
        );
    }
    if dozen_off {
        log::info!(
            "Vulkan driver kept out of the viewer: Dozen (Vulkan on Direct3D 12, from Microsoft's compatibility pack; crashed an old Direct3D 12 driver at start), {}={}; AURORA_VULKAN_DRIVERS=keep loads it",
            aurora_render::vulkan_drivers::DISABLE_VARIABLE,
            aurora_render::vulkan_drivers::DOZEN_GLOB
        );
    }
    if !openxr_layers_off.is_empty() {
        log::info!("{}", openxr_layers::log_line(&openxr_layers_off));
    }
    // the hooks injected later (Discord's overlay…) cannot be kept out:
    // they are named in the log when they arrive
    overlay_hooks::start();

    let (result, _headless_cleanup_signal) = if cli::get().headless {
        let cleanup_done = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let signal = HeadlessCleanupSignal(cleanup_done.clone());
        (run_headless(cleanup_done), Some(signal))
    } else {
        (run_viewer(), None)
    };
    if let Err(error) = &result {
        crash::failure(&format!("Viewer startup / event loop error: {error:#}"));
    }
    // the log writer thread ends with the process: its queue first
    logging::drain(logging::DRAIN_WAIT);
    crash::finished(result.is_ok());
    // Release any Windows CTRL_CLOSE_EVENT waiter only after logs are drained
    // and the normal-exit crash marker has been written.
    drop(_headless_cleanup_signal);
    // on Linux, and on Windows after a GPU loss or stall, ended here without
    // the libraries' exit, where the NVIDIA driver crashed after the session
    // was marked closed
    crash::end_process(result)
}

#[cfg(windows)]
fn process_elevation() -> &'static str {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    let mut token = std::ptr::null_mut();
    // SAFETY: GetCurrentProcess returns a pseudo-handle; OpenProcessToken
    // writes a token handle into the valid output pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return "unknown";
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    // SAFETY: the output buffer is correctly sized for TOKEN_ELEVATION.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } != 0;
    // SAFETY: token was created by OpenProcessToken above.
    unsafe { CloseHandle(token) };
    if !ok {
        "unknown"
    } else if elevation.TokenIsElevated != 0 {
        "yes"
    } else {
        "no"
    }
}

#[cfg(not(windows))]
fn process_elevation() -> &'static str {
    "not applicable"
}

struct HeadlessCleanupSignal(std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);
impl Drop for HeadlessCleanupSignal {
    fn drop(&mut self) {
        let (lock, cv) = &*self.0;
        if let Ok(mut done) = lock.lock() {
            *done = true;
            cv.notify_all();
        }
    }
}

fn run_headless(cleanup_done: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>) -> anyhow::Result<()> {
    machine_id::start();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.saturating_sub(1).max(2))
        .thread_name(|i| format!("aurora-worker-{i}"))
        .build_global();
    // Apply any deferred update cache clear before initializing caches.
    aurora_updater::clear_deferred_cache();
    cache_location::init();

    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let console_closing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Err(e) = ctrlc_handler(running.clone(), console_closing.clone(), cleanup_done) {
        log::warn!("headless ctrl-c handler not installed: {e}");
    }

    let mut app = app::App::new()?;
    if cli::get().offscreen_gpu {
        app.init_offscreen_gfx()?;
    }
    crash::headless_started();
    // Process any startup SLURL before the first headless login tick.
    app.external_links();
    log::info!(
        "Aurora headless mode started (offscreen_gpu={}, mcp_port={})",
        cli::get().offscreen_gpu,
        cli::get().mcp_port.unwrap_or(3847)
    );
    const HEADLESS_TICK: std::time::Duration = std::time::Duration::from_millis(33);
    while running.load(std::sync::atomic::Ordering::Relaxed) && !headless_stop_requested() {
        let tick_start = std::time::Instant::now();
        if !app.tick_headless() {
            break;
        }
        let sleep_for = HEADLESS_TICK.saturating_sub(tick_start.elapsed());
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
    if app.mcp_shutdown_requested() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // On Windows CTRL_CLOSE_EVENT, share a single deadline across shutdown,
    // user-data saves, pipeline cache flush, and voice teardown so logging::drain
    // and crash::finished still fit inside Windows' ~5 s close window.
    let deadline = console_closing
        .load(std::sync::atomic::Ordering::Acquire)
        .then(|| std::time::Instant::now() + std::time::Duration::from_millis(3800));
    app.shutdown_headless(deadline);
    slurl_handoff::release();
    drop(app);
    Ok(())
}

#[cfg(unix)]
static HEADLESS_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_headless_stop(_sig: libc::c_int) {
    HEADLESS_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn headless_stop_requested() -> bool {
    #[cfg(unix)]
    {
        HEADLESS_STOP.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn ctrlc_handler(
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    console_closing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cleanup_done: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::sync::atomic::{AtomicPtr, Ordering};
        struct CtrlState {
            running: std::sync::Arc<std::sync::atomic::AtomicBool>,
            console_closing: std::sync::Arc<std::sync::atomic::AtomicBool>,
            cleanup_done: std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
        }
        static STATE: AtomicPtr<CtrlState> = AtomicPtr::new(std::ptr::null_mut());
        let boxed = Box::new(CtrlState {
            running,
            console_closing,
            cleanup_done,
        });
        STATE.store(Box::into_raw(boxed), Ordering::SeqCst);
        unsafe extern "system" fn handler(ctrl_type: u32) -> i32 {
            let ptr = STATE.load(Ordering::SeqCst);
            if !ptr.is_null() {
                // SAFETY: `STATE` holds a leaked `Box<CtrlState>` valid for the process lifetime.
                let state = unsafe { &*ptr };
                if ctrl_type == windows_sys::Win32::System::Console::CTRL_CLOSE_EVENT {
                    state.console_closing.store(true, Ordering::SeqCst);
                }
                state.running.store(false, Ordering::SeqCst);
                if ctrl_type == windows_sys::Win32::System::Console::CTRL_CLOSE_EVENT {
                    // Returning TRUE from CTRL_CLOSE_EVENT allows Windows to terminate
                    // the process immediately; wait within a bounded deadline for the
                    // main thread to finish logout, cache flush, and pending saves.
                    let (lock, cv) = &*state.cleanup_done;
                    if let Ok(guard) = lock.lock() {
                        let _ = cv.wait_timeout_while(guard, std::time::Duration::from_millis(4500), |done| !*done);
                    }
                }
            }
            1
        }
        // SAFETY: `handler` has `extern "system"` ABI matching `PHANDLER_ROUTINE`.
        unsafe {
            if windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(handler), 1) == 0 {
                return Err("SetConsoleCtrlHandler failed".into());
            }
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        let _ = (running, console_closing, cleanup_done);
        HEADLESS_STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: plain sigaction calls on zeroed structs we own; the
            // handler only writes an atomic bool.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, std::ptr::null(), &mut old) != 0 {
                    return Err(format!("sigaction read failed for signal {signal}"));
                }
                if old.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_headless_stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
                action.sa_flags = 0;
                libc::sigemptyset(&mut action.sa_mask);
                if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                    return Err(format!("sigaction install failed for signal {signal}"));
                }
            }
        }
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (running, console_closing, cleanup_done);
        Ok(())
    }
}

fn run_viewer() -> anyhow::Result<()> {
    if crash::demo() {
        return Ok(());
    }
    // the login's device ids, ready long before the first login
    machine_id::start();

    // The global pool: the workers that help the main thread in the frame's
    // parallel loops (frame_par.rs), and the UI's parallel searches. Leave a
    // core for the render thread; decoding and meshing have their own pool
    // (scene/jobs.rs).
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    // the frame's threads one step above normal (frame_priority.rs)
    use aurora_render::frame_priority::{PriorityMode, set_raised};
    set_raised(PriorityMode::from_env() != PriorityMode::Normal);
    // and the voice's, which are to be on time while the workers fill the PC
    aurora_voice::set_thread_start(aurora_render::frame_priority::apply);
    // the main and render threads on the cores kept for them on a hybrid
    // processor (sys_probe/cores.rs)
    aurora_render::frame_priority::set_frame_thread_turn(sys_probe::cores::frame_thread_turn);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.saturating_sub(1).max(2))
        .thread_name(|i| format!("aurora-worker-{i}"))
        .build_global();

    let mut event_loop = winit::event_loop::EventLoop::builder();
    // the absolute positions of remote desktops made motions (raw_mouse.rs),
    // and their emoji typed as two halves were lost (wide_chars.rs)
    #[cfg(windows)]
    raw_mouse::install(&mut event_loop);
    let event_loop = event_loop.build()?;
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
    // the cache clear an update could not do while the cache was held
    // (aurora-updater user_data.rs), before anything opens it
    aurora_updater::clear_deferred_cache();
    // the cache folder of this run, before anything uses it
    cache_location::init();
    // private browser profiles a crash left behind (search web tab)
    let private_profiles = settings::cache_dir().join(media::private_profile::ROOT);
    let _ = std::thread::Builder::new()
        .name("aurora-web-profile".into())
        .spawn(move || media::private_profile::sweep(&private_profiles));
    // the browser profiles of the earlier runs: set aside before the first
    // browser starts, deleted in the background (cef_cache.rs)
    let browser_cache = media::browser_cache(&settings::cache_dir());
    media::cef_cache::set_aside(&browser_cache);
    let _ = std::thread::Builder::new()
        .name("aurora-web-cache".into())
        .spawn(move || media::cef_cache::purge(&browser_cache));
    // the browser profiles of the earlier builds, kept in the wrong folder
    #[cfg(unix)]
    {
        let cache = settings::cache_dir();
        let _ = std::thread::Builder::new()
            .name("aurora-web-misplaced".into())
            .spawn(move || media::remove_misplaced_cache(&cache));
    }
    let mut app = app::App::new()?;
    let result = event_loop.run_app(app.as_mut());
    // a graphics card box still shown would outlive the viewer on macOS and
    // Linux (app/gpu_stall.rs)
    app::withdraw_gpu_notices(std::time::Duration::from_secs(1));
    // later launches no longer hand their link to this closing viewer
    slurl_handoff::release();
    // the pipelines compiled since the last save (made after the start:
    // another anti-aliasing, the photo passes…)
    aurora_render::pipeline_cache::flush(std::time::Duration::from_secs(2));
    // a save asked on a way out other than `shutdown` (saves.rs)
    saves::wait(std::time::Duration::from_secs(5));
    // the browsers stop with the app; their private profiles are removed
    // once the plugins have ended (no wait without a private browser)
    let restart_vr = app.requested_vr_restart();
    let restart = app.requested_restart();
    app.leak_session_at_exit();
    drop(app);
    media::private_profile::finish(std::time::Duration::from_secs(8));
    world::tphistory::finish_writes();
    result?;
    if let Some(mode) = restart_vr {
        app::restart_with_vr(mode);
    } else if restart {
        app::restart_plain();
    }
    Ok(())
}
