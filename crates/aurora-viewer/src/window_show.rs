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

//! Showing the startup window, maximized or not, with the keyboard focus.
//!
//! The window is created hidden and shown once its first frame is drawn
//! (`App::frame`). winit maximizes a window with `ShowWindow(SW_MAXIMIZE)`,
//! which also shows and activates it, and then hides it again while its own
//! flags still say hidden: the window ended "active" in its thread while it
//! was hidden, Windows sent no focus when it was shown, and the keyboard
//! went nowhere until the user clicked another window and came back.
//!
//! On Windows the window is now shown once, already maximized when it has
//! to be, then asked to come to the foreground and take the focus, as
//! LLWindowWin32::show does (indra/llwindow/llwindowwin32.cpp: `ShowWindow`,
//! `SetForegroundWindow`, `SetFocus`). `SetForegroundWindow` follows the
//! rules of Windows: a user who went to another application during the
//! start keeps it, and the taskbar button flashes instead. winit's flags
//! are set after, visible first, so they never hide it again.
//!
//! On macOS a window off the screen gets nothing to draw into: Metal gives
//! an image to a window AppKit counts as visible alone. The window is on
//! the screen from its creation there, but wholly transparent, which
//! AppKit counts as visible, and takes its full screen, a Space of its own,
//! once it is shown. Where AppKit does not count it so, it is seen before
//! its first frame rather than never ([`still_unseen`]).

use std::time::Instant;
use winit::window::{Fullscreen, Window};

/// Whether the full screen waits for [`show`].
pub const FULLSCREEN_ON_SHOW: bool = cfg!(target_os = "macos");

/// Show the startup window, maximized when `maximized`, in that full screen.
pub fn show(window: &Window, maximized: bool, fullscreen: Option<Fullscreen>) {
    #[cfg(windows)]
    imp::show_native(window, maximized);
    #[cfg(target_os = "macos")]
    imp::set_seen(window, true);
    // winit's own state: visible first (a maximize on a window it thinks
    // hidden shows it, then hides it again)
    window.set_visible(true);
    if maximized {
        window.set_maximized(true);
    }
    if fullscreen.is_some() {
        window.set_fullscreen(fullscreen);
    }
}

/// A window that has drawn since `since` with nothing reaching the screen.
pub fn still_unseen(window: &Window, since: Instant) {
    #[cfg(target_os = "macos")]
    if since.elapsed() >= imp::UNSEEN {
        imp::uncover(window);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, since);
}

/// Tells the renderer whether `window`, the main one, is wholly covered or
/// on no screen, for the presents it makes off this thread (frame
/// generation's pacing thread on a Mac, which would wait for a drawable such
/// a window does not give back). Read here, on the main thread, where AppKit
/// wants its windows read; called at each turn of the loop, the state at a
/// start under a cover coming with no event.
pub fn tell_cover(window: &Window) {
    #[cfg(target_os = "macos")]
    if let Some(native) = imp::native(window) {
        aurora_render::present::set_main_covered(!imp::counts_as_visible(&native));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

#[cfg(target_os = "macos")]
pub use imp::{counts_as_visible, native, open_unseen};

#[cfg(target_os = "macos")]
mod imp {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSView, NSWindow, NSWindowOcclusionState, NSWindowTabbingMode};
    use std::time::Duration;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    /// The longest a window waits unseen for a frame it cannot draw.
    pub const UNSEEN: Duration = Duration::from_secs(2);

    /// Whether AppKit counts `window` as on the screen and not wholly
    /// covered.
    pub fn counts_as_visible(window: &NSWindow) -> bool {
        window.occlusionState().contains(NSWindowOcclusionState::Visible)
    }

    /// The AppKit window of `window`, on the main thread.
    pub fn native(window: &Window) -> Option<Retained<NSWindow>> {
        objc2::MainThreadMarker::new()?;
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit hands out the pointer of the live NSView it draws
        // into, and we are on the main thread.
        unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() }.window()
    }

    /// Puts a window made hidden on the screen without showing it, until
    /// [`super::show`]; at its maximized size from here when `maximized`,
    /// so that its first frame is drawn at that size.
    pub fn open_unseen(window: &Window, active: bool, maximized: bool) {
        set_seen(window, false);
        let native = native(window);
        // the window that follows a lost device opens over the full screen
        // of the one it replaces: not as a tab of it, macOS' default there,
        // which left the tabs' bar over the viewer
        if let Some(native) = &native {
            native.setTabbingMode(NSWindowTabbingMode::Disallowed);
        }
        if maximized {
            window.set_maximized(true);
        }
        match native {
            Some(native) if !active => native.orderFront(None),
            _ => window.set_visible(true),
        }
    }

    /// Shows an unseen window AppKit does not count as visible, which has
    /// no frame to wait for: covered by others, or not counted while
    /// transparent.
    pub fn uncover(window: &Window) {
        if native(window).is_some_and(|native| native.alphaValue() == 0.0 && !counts_as_visible(&native)) {
            log::warn!("startup window shown before its first frame: macOS does not count it as visible");
            set_seen(window, true);
        }
    }

    /// A window not seen lets the clicks through to what is.
    pub fn set_seen(window: &Window, seen: bool) {
        if let Some(native) = native(window) {
            native.setAlphaValue(if seen { 1.0 } else { 0.0 });
            native.setIgnoresMouseEvents(!seen);
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::{
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::{SHOW_WINDOW_CMD, SW_SHOW, SW_SHOWMAXIMIZED, SetForegroundWindow, ShowWindow},
        },
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The `ShowWindow` command of the startup window: maximized in one
    /// step, never maximized while hidden.
    pub fn show_command(maximized: bool) -> SHOW_WINDOW_CMD {
        if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW }
    }

    pub fn show_native(window: &winit::window::Window, maximized: bool) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as HWND;
        // SAFETY: plain window manager calls on the window this thread
        // created; a refused foreground request returns false and nothing
        // else happens.
        unsafe {
            ShowWindow(hwnd, show_command(maximized));
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOW, SW_SHOWMAXIMIZED};

    #[test]
    fn the_startup_window_is_shown_maximized_in_one_step() {
        assert_eq!(super::imp::show_command(true), SW_SHOWMAXIMIZED);
        assert_eq!(super::imp::show_command(false), SW_SHOW);
    }
}
