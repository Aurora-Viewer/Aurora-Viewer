//! When the main window builds egui's AccessKit tree.
//!
//! On Windows and macOS the adapter can ask for the tree without a screen
//! reader, and may never send [`AccessibilityDeactivated`]. The main app
//! therefore remembers the first request and only enables the tree while a
//! reader is present (or the Preferences setting says Always). Linux still
//! follows enable / deactivate events. Splash and crash keep enabling as
//! soon as they are asked: they are short-lived and use their own egui
//! contexts.

use crate::settings::ScreenReader;
use std::time::{Duration, Instant};

/// How often Automatic mode re-checks for a running screen reader.
pub(crate) const POLL: Duration = Duration::from_secs(2);

/// Remembers the first AccessKit tree request and whether the tree is on.
#[derive(Debug)]
pub(crate) struct Tree {
    /// A screen reader (or Always) asked for the tree at least once.
    requested: bool,
    /// Whether we last called `enable_accesskit` (for log lines).
    active: bool,
    last_poll: Instant,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            requested: false,
            active: false,
            // so the first frame's poll can apply Always / Never at once
            last_poll: Instant::now().checked_sub(POLL).unwrap_or_else(Instant::now),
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

    /// `InitialTreeRequested`: remember it, then sync to the setting.
    pub(crate) fn on_requested(&mut self, mode: ScreenReader, ctx: &egui::Context) -> bool {
        self.requested = true;
        self.apply(mode, ctx, reader_running())
    }

    /// `AccessibilityDeactivated` from the platform.
    pub(crate) fn on_deactivated(&mut self, mode: ScreenReader, ctx: &egui::Context) -> bool {
        match mode {
            ScreenReader::Always => false,
            ScreenReader::Never => self.set_active(ctx, false),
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

    /// Re-check about every two seconds (and when the setting may have changed).
    pub(crate) fn poll(&mut self, mode: ScreenReader, ctx: &egui::Context, now: Instant) -> bool {
        if now.duration_since(self.last_poll) < POLL {
            return false;
        }
        self.last_poll = now;
        self.apply(mode, ctx, reader_running())
    }

    /// After a GPU recovery: the new adapter has not been asked yet, but the
    /// shared egui context can keep the tree on.
    pub(crate) fn after_gpu_recovery(&mut self, ctx: &egui::Context) {
        self.requested = false;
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
}

/// Whether a screen reader appears to be running on this system.
pub(crate) fn reader_running() -> bool {
    #[cfg(windows)]
    {
        spi_screen_reader() || narrator_running()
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
#[cfg(windows)]
fn narrator_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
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
            if exe_is_narrator(&entry.szExeFile) {
                found = true;
                break;
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        found
    }
}

#[cfg(windows)]
fn exe_is_narrator(exe: &[u16]) -> bool {
    let end = exe.iter().position(|&c| c == 0).unwrap_or(exe.len());
    let name = String::from_utf16_lossy(&exe[..end]);
    name.eq_ignore_ascii_case("Narrator.exe")
}

#[cfg(target_os = "macos")]
fn voice_over_enabled() -> bool {
    use objc2_app_kit::NSWorkspace;
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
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
    fn automatic_on_detect_platforms_needs_a_reader() {
        assert!(!Tree::should_build(ScreenReader::Automatic, true, false, true));
        assert!(Tree::should_build(ScreenReader::Automatic, true, true, true));
    }

    #[test]
    fn automatic_without_detection_follows_the_request() {
        assert!(Tree::should_build(ScreenReader::Automatic, true, false, false));
    }

    #[test]
    fn request_then_deactivate_on_event_platforms() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        assert!(tree.on_requested(ScreenReader::Automatic, &ctx));
        assert!(tree.requested);
        assert!(tree.active);
        // simulate Linux: no detection, deactivate clears the request
        if !Tree::uses_detection() {
            assert!(tree.on_deactivated(ScreenReader::Automatic, &ctx));
            assert!(!tree.requested);
            assert!(!tree.active);
        }
    }

    #[test]
    fn gpu_recovery_forgets_the_request() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        tree.requested = true;
        tree.active = true;
        ctx.enable_accesskit();
        tree.after_gpu_recovery(&ctx);
        assert!(!tree.requested);
        assert!(!tree.active);
    }

    #[test]
    fn always_ignores_deactivate() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        assert!(tree.on_requested(ScreenReader::Always, &ctx));
        assert!(tree.active);
        assert!(!tree.on_deactivated(ScreenReader::Always, &ctx));
        assert!(tree.active);
    }

    #[test]
    fn detect_deactivate_keeps_the_request() {
        if !Tree::uses_detection() {
            return;
        }
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        tree.requested = true;
        tree.active = true;
        ctx.enable_accesskit();
        assert!(tree.on_deactivated(ScreenReader::Automatic, &ctx));
        assert!(tree.requested);
        assert!(!tree.active);
    }

    #[test]
    fn never_turns_the_tree_off() {
        let mut tree = Tree::default();
        let ctx = egui::Context::default();
        tree.requested = true;
        tree.active = true;
        ctx.enable_accesskit();
        assert!(tree.on_deactivated(ScreenReader::Never, &ctx));
        assert!(!tree.active);
    }
}
