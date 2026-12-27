//! The viewer's window without the system's title bar: the top bar takes its
//! place, as in a web browser (`Settings::integrated_title_bar`, off by
//! default; Windows only for now). Aurora's own: the Second Life viewer,
//! Firestorm and Alchemy keep the system's title bar.
//!
//! winit's undecorated window keeps the styles of a normal one (caption,
//! sizing border, minimize and maximize boxes), so Aero Snap, the system
//! menu (Alt+Space), the shadow and the taskbar work as before, and the
//! sizes it is asked for and reports stay those of the client area. What is
//! left to do here is what the frame answered:
//! - `WM_NCHITTEST`: the edges resize the window, and the maximize button is
//!   named as such, which is what opens the snap layouts of Windows 11;
//! - the clicks on that button, which Windows then sends as those of a
//!   frame, not to winit.
//!
//! The rest of the bar is the interface's (`ui/title_bar.rs`), which asks for
//! a move, a minimize or a close through its [`Command`]s.
//!
//! `AURORA_TITLE_BAR=1|0` turns it on or off for one launch.

use crate::settings::Settings;
use winit::window::Window;

/// Whether this system has it.
pub const SUPPORTED: bool = cfg!(windows);

/// What the bar asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The bar is dragged: Windows moves the window from here.
    Drag,
    Minimize,
    ToggleMaximize,
    Close,
}

/// A rect of the window, in physical pixels: left, top, right, bottom.
pub type PixelRect = [i32; 4];

/// The setting, or `AURORA_TITLE_BAR` for this launch.
pub fn wanted(settings: &Settings) -> bool {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let forced = *FORCED.get_or_init(|| match std::env::var("AURORA_TITLE_BAR").ok()?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    });
    SUPPORTED && forced.unwrap_or(settings.integrated_title_bar)
}

/// The attributes of a window that opens with (`on`) or without it.
pub fn attributes(attrs: winit::window::WindowAttributes, on: bool) -> winit::window::WindowAttributes {
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs.with_decorations(!on).with_undecorated_shadow(on)
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        attrs
    }
}

/// Called for every main window, after `window_hold::install`, whose
/// procedure stays behind this one.
pub fn install(window: &Window, on: bool) {
    #[cfg(windows)]
    imp::install(window, on);
    #[cfg(not(windows))]
    let _ = (window, on);
}

/// Once a frame: the window follows the setting. Whether the interface
/// draws the title bar this frame (never in full screen, which has none).
pub fn follow(window: &Window, on: bool) -> bool {
    #[cfg(windows)]
    return imp::follow(window, on);
    #[cfg(not(windows))]
    {
        let _ = (window, on);
        false
    }
}

/// Where the maximize button is drawn, None when it is not.
pub fn set_maximize_button(rect: Option<PixelRect>) {
    #[cfg(windows)]
    imp::set_maximize_button(rect);
    #[cfg(not(windows))]
    let _ = rect;
}

/// Whether the pointer is over the maximize button: Windows holds it there,
/// egui does not see it.
pub fn maximize_hovered() -> bool {
    #[cfg(windows)]
    return imp::maximize_hovered();
    #[cfg(not(windows))]
    false
}

/// Whether the maximize button was clicked since the last call.
pub fn take_maximize_click() -> bool {
    #[cfg(windows)]
    return imp::take_maximize_click();
    #[cfg(not(windows))]
    false
}

/// What of the frame is under a point of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Part {
    /// An edge or a corner: -1, 0 or 1 across and down.
    Edge(i8, i8),
    Maximize,
    Client,
}

/// The part under (`x`, `y`) of a window `width` × `height`, all in physical
/// pixels. `border` is how far the edges reach inside, 0 when the window does
/// not resize (maximized). The top edge comes before the button, as with the
/// system's.
#[cfg_attr(not(windows), allow(dead_code))]
fn part_at((x, y): (i32, i32), (width, height): (i32, i32), border: i32, maximize: Option<PixelRect>) -> Part {
    let side = |at: i32, len: i32| i8::from(at >= len - border) - i8::from(at < border);
    let (mut across, mut down) = (0, 0);
    if border > 0 {
        (across, down) = (side(x, width), side(y, height));
        // the corners reach further along the edges, easier to catch
        let corner = border * 2;
        if down != 0 && across == 0 {
            across = i8::from(x >= width - corner) - i8::from(x < corner);
        } else if across != 0 && down == 0 {
            down = i8::from(y >= height - corner) - i8::from(y < corner);
        }
    }
    if (across, down) != (0, 0) {
        return Part::Edge(across, down);
    }
    match maximize {
        Some([left, top, right, bottom]) if (left..right).contains(&x) && (top..bottom).contains(&y) => Part::Maximize,
        _ => Part::Client,
    }
}

#[cfg(windows)]
mod imp {
    use super::{Part, PixelRect, part_at};
    use std::sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        UI::WindowsAndMessaging::{
            CallWindowProcW, GWLP_WNDPROC, GetClientRect, GetCursorPos, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTMAXBUTTON,
            HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed, SetWindowLongPtrW, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
            WM_NCLBUTTONUP, WNDPROC,
        },
    };
    use winit::platform::windows::WindowExtWindows;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    /// How far the resize edges reach inside the window, in points: under
    /// the 8 of a system frame, which has them outside the picture.
    const BORDER: f64 = 5.0;

    /// The procedure in place before ours (window_hold's, or winit's).
    static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    /// The interface draws the title bar.
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    /// The shadow winit was last asked for.
    static SHADOW: AtomicBool = AtomicBool::new(false);
    static MAXIMIZE: Mutex<Option<PixelRect>> = Mutex::new(None);
    /// The last hit test answered the maximize button.
    static HOVERED: AtomicBool = AtomicBool::new(false);
    static PRESSED: AtomicBool = AtomicBool::new(false);
    static CLICKED: AtomicBool = AtomicBool::new(false);
    static BORDER_PX: AtomicIsize = AtomicIsize::new(BORDER as isize);

    fn maximize() -> Option<PixelRect> {
        *MAXIMIZE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_maximize_button(rect: Option<PixelRect>) {
        *MAXIMIZE.lock().unwrap_or_else(PoisonError::into_inner) = rect;
    }

    pub fn install(window: &Window, on: bool) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get();
        SHADOW.store(on, Ordering::Release);
        // SAFETY: `hwnd` is a live window of this thread, and `hook` has the
        // signature of a window procedure. The previous one is stored before
        // any message can reach `hook`: the messages of this window are only
        // delivered on this thread.
        unsafe {
            let hook: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT = hook;
            let previous = SetWindowLongPtrW(hwnd as HWND, GWLP_WNDPROC, hook as usize as isize);
            if previous == 0 {
                log::warn!("title bar: the window procedure could not be replaced, its edges do not resize it");
                return;
            }
            PREVIOUS.store(previous, Ordering::Release);
        }
        WINDOW.store(hwnd, Ordering::Release);
    }

    pub fn follow(window: &Window, on: bool) -> bool {
        if window.is_decorated() == on {
            window.set_decorations(!on);
        }
        // winit makes the shadow with a line of the frame left at the top,
        // which full screen must not show
        let active = on && window.fullscreen().is_none();
        if SHADOW.swap(active, Ordering::AcqRel) != active {
            window.set_undecorated_shadow(active);
        }
        BORDER_PX.store((BORDER * window.scale_factor()).round() as isize, Ordering::Release);
        ACTIVE.store(active, Ordering::Release);
        if !active {
            set_maximize_button(None);
            HOVERED.store(false, Ordering::Release);
        }
        active
    }

    /// `point` of the screen in the window's client area.
    fn client(hwnd: HWND, mut point: POINT) -> (i32, i32) {
        // SAFETY: a window handle and a point this function owns; a refusal
        // leaves the point as it was.
        unsafe { ScreenToClient(hwnd, &mut point) };
        (point.x, point.y)
    }

    pub fn maximize_hovered() -> bool {
        if !HOVERED.load(Ordering::Acquire) {
            return false;
        }
        // no message says the pointer left for another window: ask where it is
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `GetCursorPos` writes the point it is given.
        let known = unsafe { GetCursorPos(&mut point) } != 0;
        let (x, y) = client(WINDOW.load(Ordering::Acquire) as HWND, point);
        let over = known && maximize().is_some_and(|[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y));
        if !over {
            HOVERED.store(false, Ordering::Release);
        }
        over
    }

    pub fn take_maximize_click() -> bool {
        CLICKED.swap(false, Ordering::AcqRel)
    }

    /// The hit test's answer, None for what winit and Windows answer.
    fn hit(hwnd: HWND, lparam: LPARAM) -> Option<u32> {
        // the point is two signed 16-bit halves (screens left of or above
        // the main one are negative)
        let point = POINT {
            x: i32::from(lparam as u16 as i16),
            y: i32::from((lparam >> 16) as u16 as i16),
        };
        let mut size = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a window handle and a rect this function owns.
        let (known, zoomed) = unsafe { (GetClientRect(hwnd, &mut size) != 0, IsZoomed(hwnd) != 0) };
        if !known {
            return None;
        }
        let border = if zoomed { 0 } else { BORDER_PX.load(Ordering::Acquire) as i32 };
        let part = part_at(client(hwnd, point), (size.right, size.bottom), border, maximize());
        HOVERED.store(part == Part::Maximize, Ordering::Release);
        Some(match part {
            Part::Edge(-1, -1) => HTTOPLEFT,
            Part::Edge(1, -1) => HTTOPRIGHT,
            Part::Edge(_, -1) => HTTOP,
            Part::Edge(-1, 1) => HTBOTTOMLEFT,
            Part::Edge(1, 1) => HTBOTTOMRIGHT,
            Part::Edge(_, 1) => HTBOTTOM,
            Part::Edge(-1, _) => HTLEFT,
            Part::Edge(..) => HTRIGHT,
            Part::Maximize => HTMAXBUTTON,
            Part::Client => return None,
        })
    }

    unsafe extern "system" fn hook(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if ACTIVE.load(Ordering::Acquire) {
            match msg {
                WM_NCHITTEST => {
                    if let Some(part) = hit(hwnd, lparam) {
                        return part as LRESULT;
                    }
                }
                // kept from Windows, which would draw its own button there
                WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as WPARAM => {
                    PRESSED.store(true, Ordering::Release);
                    return 0;
                }
                WM_NCLBUTTONUP => {
                    let pressed = PRESSED.swap(false, Ordering::AcqRel);
                    if wparam == HTMAXBUTTON as WPARAM {
                        CLICKED.fetch_or(pressed, Ordering::AcqRel);
                        return 0;
                    }
                }
                _ => {}
            }
        }
        // SAFETY: `PREVIOUS` holds the value `SetWindowLongPtrW` returned for
        // this window, a window procedure and never 0 once the hook is
        // installed; the arguments are those Windows gave for this message.
        unsafe {
            let previous: WNDPROC = std::mem::transmute::<isize, WNDPROC>(PREVIOUS.load(Ordering::Acquire));
            CallWindowProcW(previous, hwnd, msg, wparam, lparam)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (i32, i32) = (800, 600);
    const BUTTON: Option<PixelRect> = Some([708, 0, 754, 40]);

    #[test]
    fn the_edges_and_corners_resize() {
        assert_eq!(part_at((400, 0), SIZE, 5, BUTTON), Part::Edge(0, -1));
        assert_eq!(part_at((400, 599), SIZE, 5, BUTTON), Part::Edge(0, 1));
        assert_eq!(part_at((0, 300), SIZE, 5, BUTTON), Part::Edge(-1, 0));
        assert_eq!(part_at((799, 300), SIZE, 5, BUTTON), Part::Edge(1, 0));
        assert_eq!(
            part_at((8, 1), SIZE, 5, BUTTON),
            Part::Edge(-1, -1),
            "the corner reaches along the edge"
        );
        assert_eq!(part_at((798, 592), SIZE, 5, BUTTON), Part::Edge(1, 1));
        assert_eq!(part_at((400, 5), SIZE, 5, BUTTON), Part::Client);
    }

    #[test]
    fn the_maximize_button_is_named_under_the_top_edge() {
        assert_eq!(part_at((720, 20), SIZE, 5, BUTTON), Part::Maximize);
        assert_eq!(part_at((720, 2), SIZE, 5, BUTTON), Part::Edge(0, -1));
        assert_eq!(part_at((720, 20), SIZE, 5, None), Part::Client);
        assert_eq!(part_at((754, 20), SIZE, 5, BUTTON), Part::Client, "the close button beside it");
    }

    #[test]
    fn a_maximized_window_has_no_edge() {
        assert_eq!(part_at((400, 0), SIZE, 0, BUTTON), Part::Client);
        assert_eq!(part_at((720, 0), SIZE, 0, BUTTON), Part::Maximize, "up to the screen's edge");
        assert_eq!(part_at((799, 599), SIZE, 0, BUTTON), Part::Client);
    }
}
