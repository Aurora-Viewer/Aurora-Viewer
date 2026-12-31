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
//! A launch nobody waits for leaves the front and the keyboard to the user
//! ([`leaves_front`]): on Windows its windows open behind every other one,
//! not maximized, and neither rise nor move the cursor by themselves
//! ([`stays_behind`]). Once the user has brought one in front, they are
//! windows like any other ([`came_in_front`]).
//!
//! On macOS a window off the screen gets nothing to draw into: Metal gives
//! an image to a window AppKit counts as visible alone. The window is on
//! the screen from its creation there, but wholly transparent, which
//! AppKit counts as visible, and takes its full screen, a Space of its own,
//! once it is shown. Where AppKit does not count it so, it is seen before
//! its first frame rather than never ([`still_unseen`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use winit::error::{ExternalError, OsError};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, Window, WindowAttributes};

/// `AURORA_NO_FOCUS=1|0`: this launch leaves the front to the user, or takes
/// it whatever it is.
pub const NO_FOCUS: &str = "AURORA_NO_FOCUS";

/// Whether a launch leaves the front to the user, by its variable
/// [`NO_FOCUS`], whether it is a capture and whether its title is that of an
/// automated test.
fn left_by(variable: Option<&str>, capture: bool, automated: bool) -> bool {
    match variable.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => capture || automated,
    }
}

/// Whether a launch that `leaves` the front to the user still does, one of its
/// windows having come there (`came`) or not.
fn still_left(leaves: bool, came: bool) -> bool {
    leaves && !came
}

/// One of this launch's windows has had the focus.
static CAME_IN_FRONT: AtomicBool = AtomicBool::new(false);

/// One of this launch's windows has the focus: the user brought it in front,
/// and its windows are from now on like any other.
pub fn came_in_front() {
    CAME_IN_FRONT.store(true, Ordering::Relaxed);
}

/// Whether this launch [`leaves_front`] and none of its windows has been in
/// front since it started.
pub fn left_behind() -> bool {
    still_left(leaves_front(), CAME_IN_FRONT.load(Ordering::Relaxed))
}

/// Whether this launch leaves the front and the keyboard to the user: an
/// automated capture, a title with the automation tag, or [`NO_FOCUS`].
/// Windows only: elsewhere the window manager places the windows, and a
/// covered window of a Mac gets nothing to draw into.
pub fn leaves_front() -> bool {
    static LEAVES: OnceLock<bool> = OnceLock::new();
    *LEAVES.get_or_init(|| {
        cfg!(windows)
            && left_by(
                std::env::var(NO_FOCUS).ok().as_deref(),
                std::env::var_os("AURORA_CAPTURE").is_some(),
                crate::cli::get().title.as_deref().is_some_and(crate::cli::automation_title),
            )
    })
}

/// Whether a window that opens or rises now stays behind the others: this
/// launch is [`left_behind`], with no dialog of its own in front either.
pub fn stays_behind() -> bool {
    #[cfg(windows)]
    {
        left_behind() && !imp::ours_in_front()
    }
    #[cfg(not(windows))]
    false
}

/// Shows a window opened hidden and `with_active(false)` behind every other
/// one, without the keyboard.
pub fn show_behind(window: &Window) {
    #[cfg(windows)]
    imp::put_behind(window);
    window.set_visible(true);
    // (winit shows it again for its own state, which may bring it back up)
    #[cfg(windows)]
    imp::put_behind(window);
}

/// Opens a window that shows at once: behind when it [`stays_behind`].
pub fn create(event_loop: &ActiveEventLoop, attributes: WindowAttributes) -> Result<Window, OsError> {
    if !stays_behind() {
        return event_loop.create_window(attributes);
    }
    let window = event_loop.create_window(attributes.with_visible(false).with_active(false))?;
    show_behind(&window);
    Ok(window)
}

/// Brings a window in front, back from the taskbar; one that
/// [`stays_behind`] only comes back from it.
pub fn raise(window: &Window) {
    #[cfg(windows)]
    if stays_behind() {
        imp::put_behind(window);
        return;
    }
    window.set_minimized(false);
    window.focus_window();
}

/// Brings `windows` in front of the other programs' without taking the
/// keyboard, keeping their order among themselves; a minimized one stays so.
/// None becomes topmost, so another program covers them again. Not through
/// owned windows (Windows' own way to keep a window above another): those
/// are hidden when the viewer is minimized. Windows only.
pub fn raise_together(windows: &[&Window]) {
    #[cfg(windows)]
    imp::raise_together(windows);
    #[cfg(not(windows))]
    let _ = windows;
}

/// Moves the cursor within `window`; not while it [`stays_behind`], where the
/// cursor is the user's, in another program.
pub fn move_cursor(window: &Window, to: impl Into<winit::dpi::Position>) -> Result<(), ExternalError> {
    if stays_behind() {
        return Ok(());
    }
    window.set_cursor_position(to)
}

/// Whether the full screen waits for [`show`].
pub const FULLSCREEN_ON_SHOW: bool = cfg!(target_os = "macos");

/// Show the startup window, maximized when `maximized`, in that full screen;
/// behind the others and neither of those when it [`stays_behind`].
pub fn show(window: &Window, maximized: bool, fullscreen: Option<Fullscreen>) {
    if stays_behind() {
        log::info!("startup window opened behind the others: this launch leaves the front to the user ({NO_FOCUS}=0 takes it)");
        show_behind(window);
        return;
    }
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
            WindowsAndMessaging::{
                EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, HWND_BOTTOM, HWND_TOP, IsIconic, SHOW_WINDOW_CMD, SW_SHOW,
                SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
                SetWindowPos, ShowWindow,
            },
        },
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The `ShowWindow` command of the startup window: maximized in one
    /// step, never maximized while hidden.
    pub fn show_command(maximized: bool) -> SHOW_WINDOW_CMD {
        if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW }
    }

    fn hwnd(window: &winit::window::Window) -> Option<HWND> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    pub fn show_native(window: &winit::window::Window, maximized: bool) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        // SAFETY: plain window manager calls on the window this thread
        // created; a refused foreground request returns false and nothing
        // else happens.
        unsafe {
            ShowWindow(hwnd, show_command(maximized));
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }
    }

    /// Whether the window in front is one of this process.
    pub fn ours_in_front() -> bool {
        let mut process = 0;
        // SAFETY: two read-only queries, with a valid out pointer; with no
        // window in front the process stays 0, which is not ours.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
        process == std::process::id()
    }

    unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
        // SAFETY: EnumWindows is synchronous; data is `raise_together`'s live
        // pair, uniquely borrowed by this callback until it returns.
        let (wanted, order) = unsafe { &mut *(data as *mut (Vec<HWND>, Vec<HWND>)) };
        if wanted.contains(&hwnd) {
            order.push(hwnd);
        }
        1
    }

    pub fn raise_together(windows: &[&winit::window::Window]) {
        let mut wanted: Vec<HWND> = windows.iter().filter_map(|window| hwnd(window)).collect();
        // SAFETY: a read-only query on a window of this thread.
        wanted.retain(|&hwnd| unsafe { IsIconic(hwnd) } == 0);
        // their order now, front to back, each once: the system lists the
        // windows for EnumWindows, where a walk with GetWindow can skip or
        // repeat one that another program moves meanwhile
        let mut found = (wanted, Vec::new());
        // SAFETY: `visit` receives this live pair only during EnumWindows.
        unsafe { EnumWindows(Some(visit), (&raw mut found) as isize) };
        let order = found.1;
        let mut after = HWND_TOP;
        for hwnd in order {
            // SAFETY: a window of this thread, restacked only: not moved,
            // sized or activated.
            unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
            after = hwnd;
        }
    }

    pub fn put_behind(window: &winit::window::Window) {
        if let Some(hwnd) = hwnd(window) {
            show_hwnd_behind(hwnd);
        }
    }

    /// Shows a window, or brings it back from the taskbar, behind every
    /// other one and without the keyboard.
    pub fn show_hwnd_behind(hwnd: HWND) {
        // SAFETY: plain window manager calls on a window of this thread;
        // neither activates it.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

#[cfg(test)]
mod rule_tests {
    use super::{left_by, still_left};

    #[test]
    fn a_launch_brought_in_front_once_is_one_like_any_other() {
        assert!(still_left(true, false), "nobody has looked at it");
        assert!(!still_left(true, true), "the user brought it in front");
        assert!(!still_left(false, false), "a launch for the user");
    }

    #[test]
    fn captures_and_automated_tests_leave_the_front_to_the_user() {
        assert!(left_by(None, true, false), "AURORA_CAPTURE");
        assert!(left_by(None, false, true), "a title with the automation tag");
        assert!(!left_by(None, false, false), "a launch for the user");
    }

    #[test]
    fn the_variable_decides_over_the_kind_of_launch() {
        assert!(left_by(Some("1"), false, false));
        assert!(left_by(Some(" 1 "), false, false));
        assert!(!left_by(Some("0"), true, true));
        // anything else says nothing
        assert!(left_by(Some(""), true, false));
        assert!(!left_by(Some(""), false, false));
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

/// The tests on real windows. They need a desktop: in a service's session
/// Windows leaves every window hidden. The merge queue's French pass, which
/// may run on such a runner, leaves out the modules of this name (ci.yml).
#[cfg(all(test, windows))]
mod desktop_tests {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_HWNDNEXT, GetWindow, IsIconic, IsWindowVisible, SW_SHOWMINNOACTIVE, SW_SHOWNA, ShowWindow,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    /// A hidden window of this thread, off every screen.
    fn window() -> HWND {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: a system class, NUL-terminated names that outlive the
        // call, no parent, menu or parameter.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                -32000,
                -32000,
                8,
                8,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        hwnd
    }

    /// Whether `below` comes after `above` from front to back.
    fn is_below(below: HWND, above: HWND) -> bool {
        let mut at = above;
        while !at.is_null() {
            // SAFETY: a read-only query on a window handle; a window gone
            // meanwhile gives none, which ends the walk.
            at = unsafe { GetWindow(at, GW_HWNDNEXT) };
            if at == below {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_window_shown_behind_is_under_the_others_and_not_active() {
        let other = window();
        // SAFETY: shown where it is, without the focus.
        unsafe { ShowWindow(other, SW_SHOWNA) };
        // (made after: in front of the other until it is put behind)
        let shown = window();
        assert!(is_below(other, shown));
        super::imp::show_hwnd_behind(shown);
        // SAFETY: read-only queries on windows of this thread.
        let (visible, active) = unsafe { (IsWindowVisible(shown) != 0, GetActiveWindow()) };
        let below = is_below(shown, other);
        // SAFETY: windows this thread created.
        unsafe {
            DestroyWindow(shown);
            DestroyWindow(other);
        }
        assert!(visible, "shown");
        assert!(active != shown, "it took the keyboard");
        assert!(below, "it came in front");
    }

    #[test]
    fn a_window_back_from_the_taskbar_is_under_the_others_and_not_active() {
        let (other, back) = (window(), window());
        // SAFETY: shown where they are, one of them minimized, without the
        // focus.
        unsafe {
            ShowWindow(other, SW_SHOWNA);
            ShowWindow(back, SW_SHOWMINNOACTIVE);
        }
        // SAFETY: a read-only query on a window of this thread.
        let was_minimized = unsafe { IsIconic(back) != 0 };
        super::imp::show_hwnd_behind(back);
        // SAFETY: read-only queries on windows of this thread.
        let (minimized, active) = unsafe { (IsIconic(back) != 0, GetActiveWindow()) };
        let below = is_below(back, other);
        // SAFETY: windows this thread created.
        unsafe {
            DestroyWindow(back);
            DestroyWindow(other);
        }
        assert!(was_minimized && !minimized, "back on the screen");
        assert!(active != back, "it took the keyboard");
        assert!(below, "it came in front");
    }
}
