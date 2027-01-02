//! When the main window builds egui's AccessKit tree.
//!
//! On Windows and macOS the adapter can ask for the tree without a screen
//! reader, and may never send [`AccessibilityDeactivated`]. The main app
//! therefore remembers the first request and only enables the tree while a
//! reader is present (or the Preferences setting says Always). Linux still
//! follows enable / deactivate events. Splash and crash keep enabling as
//! soon as they are asked: they are short-lived, use their own egui
//! contexts, and do not follow the Preferences setting.

use crate::settings::ScreenReader;
use std::time::{Duration, Instant};

/// How often Automatic mode re-checks for a running screen reader.
pub(crate) const POLL: Duration = Duration::from_secs(2);

/// Remembers the first AccessKit tree request and whether the tree is on.
pub(crate) struct Tree {
    /// A screen reader (or Always) asked for the tree at least once.
    requested: bool,
    /// Whether we last called `enable_accesskit` (for log lines).
    active: bool,
    last_poll: Instant,
    /// Last live reader check while Automatic is polling (VoiceOver or the
    /// Windows detector). Returned between [`POLL`] intervals.
    reader_cached: bool,
    /// Windows: SPI + Narrator walk runs off the main thread.
    #[cfg(windows)]
    detector: Option<WinReader>,
    /// Windows: we already logged that the detector thread failed to start.
    #[cfg(windows)]
    detector_spawn_warned: bool,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            requested: false,
            active: false,
            // Primed so the first Automatic check after a request runs at once.
            last_poll: Instant::now().checked_sub(POLL).unwrap_or_else(Instant::now),
            reader_cached: false,
            #[cfg(windows)]
            detector: None,
            #[cfg(windows)]
            detector_spawn_warned: false,
        }
    }
}

impl Tree {
    /// Whether the tree should be built for this setting and request state.
    ///
    /// `detect` is true on Windows and macOS Automatic mode, where a live
    /// reader must be present. On Linux Automatic, `detect` is false: the
    /// request alone is enough until the platform deactivates.
    pub(crate) fn should_build(mode: ScreenReader, requested: bool, reader_running: bool, detect: bool) -> bool {
        match mode {
            ScreenReader::Never => false,
            ScreenReader::Always => true,
            ScreenReader::Automatic => {
                if !requested {
                    return false;
                }
                if detect { reader_running } else { true }
            }
        }
    }

    /// Platforms that need a poll because deactivate is unreliable.
    pub(crate) fn uses_detection() -> bool {
        cfg!(any(windows, target_os = "macos"))
    }

    /// Whether Automatic mode should re-check for a live screen reader.
    ///
    /// No check before a request, and none in Always or Never.
    pub(crate) fn needs_reader_poll(mode: ScreenReader, requested: bool) -> bool {
        mode == ScreenReader::Automatic && requested && Self::uses_detection()
    }

    /// Remember that AccessKit asked for the tree (before reading whether a
    /// reader is running, so the Windows detector can start).
    pub(crate) fn mark_requested(&mut self) {
        self.requested = true;
    }

    /// `InitialTreeRequested`: remember it, then sync to the setting.
    ///
    /// `reader_running` is injected so tests behave the same on every OS.
    pub(crate) fn on_requested(&mut self, mode: ScreenReader, ctx: &egui::Context, reader_running: bool) -> bool {
        self.requested = true;
        if Self::needs_reader_poll(mode, true) {
            self.ensure_detector();
        }
        self.apply(mode, ctx, reader_running)
    }

    /// `AccessibilityDeactivated` from the platform.
    ///
    /// On Linux, a deactivate while Never or Always also forgets the
    /// remembered request. Merely choosing Never or Always in Preferences
    /// does not: Automatic can bring the tree back without a new request.
    pub(crate) fn on_deactivated(&mut self, mode: ScreenReader, ctx: &egui::Context) -> bool {
        match mode {
            ScreenReader::Always => {
                // keep the tree on; on Linux forget the request so Automatic
                // later does not turn on with no reader
                if !Self::uses_detection() {
                    self.requested = false;
                }
                false
            }
            ScreenReader::Never => {
                if !Self::uses_detection() {
                    self.requested = false;
                }
                self.set_active(ctx, false)
            }
            ScreenReader::Automatic => {
                if Self::uses_detection() {
                    // keep the request: the poll re-enables when a reader returns
                    self.set_active(ctx, false)
                } else {
                    self.requested = false;
                    self.set_active(ctx, false)
                }
            }
        }
    }

    /// Sync Always / Never, and on detect platforms re-check about every two
    /// seconds while Automatic has a remembered request.
    ///
    /// `reader_running` is only used when [`needs_reader_poll`] is true; pass
    /// the cached Windows result or the macOS VoiceOver flag from the caller.
    pub(crate) fn poll(&mut self, mode: ScreenReader, ctx: &egui::Context, now: Instant, reader_running: bool) -> bool {
        match mode {
            ScreenReader::Always => {
                self.idle_detector();
                self.apply(mode, ctx, reader_running)
            }
            ScreenReader::Never => {
                self.idle_detector();
                // keep the remembered request: only a deactivate forgets it
                self.apply(mode, ctx, reader_running)
            }
            ScreenReader::Automatic => {
                if !self.requested {
                    self.idle_detector();
                    // was Always: turn the tree off until a request returns
                    return self.set_active(ctx, false);
                }
                if !Self::uses_detection() {
                    // Linux: re-apply so Automatic after Never restores the tree
                    return self.apply(mode, ctx, reader_running);
                }
                if now.duration_since(self.last_poll) < POLL {
                    return false;
                }
                self.last_poll = now;
                self.ensure_detector();
                self.apply(mode, ctx, reader_running)
            }
        }
    }

    /// Latest Windows detector result, or a direct macOS VoiceOver check.
    ///
    /// Starts the Windows background thread when Automatic has a request.
    /// Live work (VoiceOver, failed spawn retries) follows the same [`POLL`]
    /// cadence as [`poll`]: the first check is immediate, then cached results
    /// are returned until the interval elapses. Returns false when no reader
    /// poll is needed.
    pub(crate) fn refresh_reader(&mut self, mode: ScreenReader, now: Instant) -> bool {
        if !Self::needs_reader_poll(mode, self.requested) {
            self.idle_detector();
            return false;
        }
        // Share `last_poll` with `poll`: do not advance it here, or the apply
        // step in the same frame would skip. Between due checks, reuse cache.
        if !reader_check_due(self.last_poll, now) {
            return self.reader_cached;
        }
        self.ensure_detector();
        self.reader_cached = self.live_reader();
        self.reader_cached
    }

    fn live_reader(&self) -> bool {
        #[cfg(windows)]
        {
            self.detector.as_ref().is_some_and(|d| d.running())
        }
        #[cfg(target_os = "macos")]
        {
            voice_over_enabled()
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            false
        }
    }

    /// After a GPU recovery: the new adapter has not been asked yet, but the
    /// shared egui context can keep the tree on.
    pub(crate) fn after_gpu_recovery(&mut self, ctx: &egui::Context) {
        self.requested = false;
        self.idle_detector();
        let _ = self.set_active(ctx, false);
        // egui may still think the tree is on if our flag was already false
        ctx.disable_accesskit();
    }

    fn apply(&mut self, mode: ScreenReader, ctx: &egui::Context, reader: bool) -> bool {
        let want = Self::should_build(mode, self.requested, reader, Self::uses_detection());
        self.set_active(ctx, want)
    }

    fn set_active(&mut self, ctx: &egui::Context, on: bool) -> bool {
        if self.active == on {
            return false;
        }
        self.active = on;
        if on {
            ctx.enable_accesskit();
            log::info!("AccessKit tree on");
        } else {
            ctx.disable_accesskit();
            log::info!("AccessKit tree off");
        }
        true
    }

    fn ensure_detector(&mut self) {
        #[cfg(windows)]
        {
            let already_warned = self.detector_spawn_warned;
            let installed = install_detector_slot(&mut self.detector, &mut self.detector_spawn_warned, WinReader::try_start);
            if installed {
                if let Some(d) = &self.detector {
                    d.set_needed(true);
                }
            } else if !already_warned {
                log::warn!("AccessKit screen reader checker thread failed to start; will retry");
            }
        }
    }

    fn idle_detector(&mut self) {
        #[cfg(windows)]
        if let Some(d) = &self.detector {
            d.set_needed(false);
        }
    }
}

/// Narrator / SPI check on a background thread (main thread must not walk
/// processes or call SystemParametersInfo every poll).
#[cfg(windows)]
struct WinReader {
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    needed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(windows)]
impl WinReader {
    /// `None` when the thread could not be spawned; the caller retries later.
    fn try_start() -> Option<Self> {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let running = Arc::new(AtomicBool::new(false));
        let needed = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let (running_t, needed_t, stop_t) = (Arc::clone(&running), Arc::clone(&needed), Arc::clone(&stop));
        match std::thread::Builder::new().name("aurora-screen-reader".into()).spawn(move || {
            while !stop_t.load(Ordering::Relaxed) {
                if needed_t.load(Ordering::Relaxed) {
                    running_t.store(spi_screen_reader() || narrator_running(), Ordering::Relaxed);
                }
                std::thread::sleep(POLL);
            }
        }) {
            Ok(_) => Some(Self { running, needed, stop }),
            Err(_) => None,
        }
    }

    fn set_needed(&self, on: bool) {
        self.needed.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn running(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(windows)]
impl Drop for WinReader {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(windows)]
fn spi_screen_reader() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETSCREENREADER, SystemParametersInfoW};
    let mut on: i32 = 0;
    // SAFETY: `on` is a live four-byte BOOL, the size SPI_GETSCREENREADER
    // writes through the pointer; uiParam and fWinIni are unused for a query.
    let read = unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&mut on as *mut i32).cast(), 0) };
    read != 0 && on != 0
}

/// Narrator does not set SPI_GETSCREENREADER (Microsoft's note on that flag).
/// Only a Narrator process in this Windows session counts: another signed-in
/// session's Narrator must not enable the tree for this viewer.
#[cfg(windows)]
fn narrator_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    // SAFETY: a valid pointer to a u32 the call fills; on failure we keep None.
    let our_session = unsafe {
        let mut session = 0u32;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) != 0 {
            Some(session)
        } else {
            None
        }
    };
    // SAFETY: the snapshot is checked and closed; the entry is sized as the
    // Tool Help calls expect.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        let mut found = false;
        while more {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            let mut process_session = 0u32;
            let process_session = if ProcessIdToSessionId(entry.th32ProcessID, &mut process_session) != 0 {
                Some(process_session)
            } else {
                None
            };
            if narrator_same_session(&name, process_session, our_session) {
                found = true;
                break;
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        found
    }
}

/// Whether a process name and session pair counts as Narrator in our session.
/// A failed session lookup (`None`) never matches.
fn narrator_same_session(exe_name: &str, process_session: Option<u32>, our_session: Option<u32>) -> bool {
    exe_name.eq_ignore_ascii_case("Narrator.exe") && matches!((process_session, our_session), (Some(a), Some(b)) if a == b)
}

#[cfg(target_os = "macos")]
fn voice_over_enabled() -> bool {
    use objc2_app_kit::NSWorkspace;
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

/// Whether a live reader check should run at `now`.
///
/// `last_poll` is primed to about `now - POLL` on a new tree, so the first
/// check after a request is due immediately; later checks wait for [`POLL`].
fn reader_check_due(last_poll: Instant, now: Instant) -> bool {
    now.duration_since(last_poll) >= POLL
}

/// Pure helper for the Windows detector slot: start, or keep retrying after a
/// failed spawn. Returns whether a detector is installed.
#[cfg(any(test, windows))]
fn install_detector_slot<T>(slot: &mut Option<T>, warned: &mut bool, try_spawn: impl FnOnce() -> Option<T>) -> bool {
    if slot.is_some() {
        return true;
    }
    match try_spawn() {
        Some(d) => {
            *slot = Some(d);
            *warned = false;
            true
        }
        None => {
            *warned = true;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_builds_no_tree() {
        assert!(!Tree::should_build(ScreenReader::Never, true, true, true));
        assert!(!Tree::should_build(ScreenReader::Never, false, true, false));
    }

    #[test]
    fn always_builds_without_request() {
        assert!(Tree::should_build(ScreenReader::Always, false, false, true));
        assert!(Tree::should_build(ScreenReader::Always, true, false, false));
    }

    #[test]
    fn automatic_waits_for_request() {
        assert!(!Tree::should_build(ScreenReader::Automatic, false, true, true));
        assert!(!Tree::should_build(ScreenReader::Automatic, false, true, false));
    }

    #[test]
    fn automatic_with_request_and_reader_turns_on() {
        assert!(Tree::should_build(ScreenReader::Automatic, true, true, true));
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        assert!(tree.on_requested(ScreenReader::Automatic, &ctx, true));
        assert!(tree.requested);
        assert!(tree.active);
    }

    #[test]
    fn automatic_with_request_and_no_reader_stays_off() {
        assert!(!Tree::should_build(ScreenReader::Automatic, true, false, true));
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        // detect platforms: request alone is not enough
        let changed = tree.on_requested(ScreenReader::Automatic, &ctx, false);
        assert!(tree.requested);
        if Tree::uses_detection() {
            assert!(!changed);
            assert!(!tree.active);
        } else {
            // Linux: request alone turns the tree on
            assert!(changed);
            assert!(tree.active);
        }
    }

    #[test]
    fn no_request_means_no_polling() {
        assert!(!Tree::needs_reader_poll(ScreenReader::Automatic, false));
        assert!(!Tree::needs_reader_poll(ScreenReader::Always, true));
        assert!(!Tree::needs_reader_poll(ScreenReader::Never, true));
        assert_eq!(Tree::needs_reader_poll(ScreenReader::Automatic, true), Tree::uses_detection());
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        let now = Instant::now();
        // Automatic without a request must not look for a reader; it only
        // turns the tree off if Always had left it on.
        assert!(!tree.poll(ScreenReader::Automatic, &ctx, now, true));
        assert!(!tree.active);
    }

    #[test]
    fn automatic_without_detection_follows_the_request() {
        assert!(Tree::should_build(ScreenReader::Automatic, true, false, false));
    }

    #[test]
    fn request_then_deactivate_on_event_platforms() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        assert!(tree.on_requested(ScreenReader::Automatic, &ctx, true));
        assert!(tree.requested);
        assert!(tree.active);
        // simulate Linux: no detection, deactivate clears the request
        if !Tree::uses_detection() {
            assert!(tree.on_deactivated(ScreenReader::Automatic, &ctx));
            assert!(!tree.requested);
            assert!(!tree.active);
        }
    }

    fn tree_on() -> Tree {
        Tree {
            requested: true,
            active: true,
            ..Default::default()
        }
    }

    #[test]
    fn linux_deactivate_while_never_or_always_forgets_the_request() {
        if Tree::uses_detection() {
            return;
        }
        let ctx = egui::Context::default();
        let mut never = tree_on();
        ctx.enable_accesskit();
        assert!(never.on_deactivated(ScreenReader::Never, &ctx));
        assert!(!never.requested);
        assert!(!never.active);

        let mut always = tree_on();
        ctx.enable_accesskit();
        // Always keeps the tree on, but forgets the request
        assert!(!always.on_deactivated(ScreenReader::Always, &ctx));
        assert!(!always.requested);
        assert!(always.active);
    }

    #[test]
    fn linux_automatic_never_automatic_keeps_the_request() {
        if Tree::uses_detection() {
            return;
        }
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        let now = Instant::now();
        assert!(tree.on_requested(ScreenReader::Automatic, &ctx, true));
        assert!(tree.requested);
        assert!(tree.active);
        // choosing Never only turns the tree off; the request stays
        assert!(tree.poll(ScreenReader::Never, &ctx, now, false));
        assert!(!tree.active);
        assert!(tree.requested);
        // Automatic again restores the tree without a new request
        assert!(tree.poll(ScreenReader::Automatic, &ctx, now, false));
        assert!(tree.active);
        assert!(tree.requested);
    }

    #[test]
    fn gpu_recovery_forgets_the_request() {
        let mut tree = tree_on();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        tree.after_gpu_recovery(&ctx);
        assert!(!tree.requested);
        assert!(!tree.active);
    }

    #[test]
    fn always_ignores_deactivate_on_detect_platforms() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        assert!(tree.on_requested(ScreenReader::Always, &ctx, false));
        assert!(tree.active);
        assert!(!tree.on_deactivated(ScreenReader::Always, &ctx));
        assert!(tree.active);
        if Tree::uses_detection() {
            assert!(tree.requested);
        }
    }

    #[test]
    fn detect_deactivate_keeps_the_request() {
        if !Tree::uses_detection() {
            return;
        }
        let mut tree = tree_on();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        assert!(tree.on_deactivated(ScreenReader::Automatic, &ctx));
        assert!(tree.requested);
        assert!(!tree.active);
    }

    #[test]
    fn never_turns_the_tree_off() {
        let mut tree = tree_on();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        assert!(tree.on_deactivated(ScreenReader::Never, &ctx));
        assert!(!tree.active);
    }

    #[test]
    fn reader_check_is_immediate_then_throttled() {
        let start = Instant::now();
        // Just polled: not due again until POLL.
        assert!(!reader_check_due(start, start));
        assert!(!reader_check_due(start, start + POLL - Duration::from_millis(1)));
        assert!(reader_check_due(start, start + POLL));
        // Default tree primes last_poll to about now - POLL.
        let primed = start.checked_sub(POLL).expect("POLL fits under Instant");
        assert!(reader_check_due(primed, start));
    }

    #[test]
    fn refresh_reader_returns_cache_between_polls() {
        if !Tree::uses_detection() {
            return;
        }
        let start = Instant::now();
        // Pretend we just applied a poll: live work must not run; cache wins.
        let mut tree = Tree {
            requested: true,
            reader_cached: true,
            last_poll: start,
            ..Default::default()
        };
        assert!(tree.refresh_reader(ScreenReader::Automatic, start));
        assert!(tree.refresh_reader(ScreenReader::Automatic, start + Duration::from_millis(500)));
        // Still the cache, not a cleared value.
        tree.reader_cached = false;
        assert!(!tree.refresh_reader(ScreenReader::Automatic, start + Duration::from_secs(1)));
    }

    #[test]
    fn detector_slot_retries_after_a_failed_spawn() {
        let mut slot = None;
        let mut warned = false;
        let mut attempts = 0;
        assert!(!install_detector_slot(&mut slot, &mut warned, || {
            attempts += 1;
            None
        }));
        assert!(warned);
        assert_eq!(attempts, 1);
        assert!(install_detector_slot(&mut slot, &mut warned, || {
            attempts += 1;
            Some(7)
        }));
        assert_eq!(slot, Some(7));
        assert!(!warned);
        assert_eq!(attempts, 2);
        // already installed: spawn is not called again
        assert!(install_detector_slot(&mut slot, &mut warned, || {
            attempts += 1;
            panic!("must not spawn again");
        }));
        assert_eq!(attempts, 2);
    }

    #[test]
    fn narrator_counts_only_in_our_session() {
        assert!(narrator_same_session("Narrator.exe", Some(2), Some(2)));
        assert!(narrator_same_session("narrator.exe", Some(0), Some(0)));
        assert!(!narrator_same_session("Narrator.exe", Some(1), Some(2)));
        assert!(!narrator_same_session("Narrator.exe", None, Some(1)));
        assert!(!narrator_same_session("Narrator.exe", Some(1), None));
        assert!(!narrator_same_session("Narrator.exe", None, None));
        assert!(!narrator_same_session("nvda.exe", Some(1), Some(1)));
        assert!(!narrator_same_session("chrome.exe", Some(1), Some(1)));
    }
}
