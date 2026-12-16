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

//! Raw mouse motion of the devices that give a position, not a motion.
//!
//! Remote desktops (Shadow, Remote Desktop, Parsec…), virtual machines and
//! pen tablets hand the pointer to Windows as an absolute position
//! (`MOUSE_MOVE_ABSOLUTE`, 0 to 65535 across the screen). winit 0.30 takes
//! every raw packet for a motion: its test, `has_flag(usFlags,
//! MOUSE_MOVE_RELATIVE)`, is of a flag worth 0 and always true. The position
//! came as a motion of thousands of pixels, and every camera drag (holding
//! our avatar or its name tag, Alt, mouselook, the right drag) threw the view
//! to the sky or the ground at the first touch of the touchpad.
//!
//! Like LLWindowWin32's `WM_INPUT` (indra/llwindow/llwindowwin32.cpp,
//! originally LGPL 2.1), the position is scaled to the screen and the motion
//! is its difference with the previous one. The packet is read in winit's
//! message hook, just before winit handles the same message, and the
//! `MouseMotion` winit then sends takes the motion computed here ([`motion`]).
//! Unlike the Legacy Viewer, which measures the first position from the
//! corner of the screen, the first position of a device moves nothing.
//!
//! A relative motion is scaled by the Windows pointer speed (Settings ›
//! Mouse, `SPI_GETMOUSESPEED`), as Firestorm's LLWindowWin32 `WM_INPUT`
//! does (Alchemy's code was checked: the same): raw counts ignore it, so with a high-DPI
//! mouse slowed down in Windows every camera drag and mouselook ran faster
//! than the pointer does everywhere else (issue #5096).

/// The packet gives a position (`MOUSE_MOVE_ABSOLUTE`).
#[cfg(any(windows, test))]
const ABSOLUTE: u16 = 0x01;
/// The position spans the whole virtual desktop (`MOUSE_VIRTUAL_DESKTOP`).
#[cfg(any(windows, test))]
const VIRTUAL_DESKTOP: u16 = 0x02;
/// Not in the SDK headers: the Legacy Viewer reads the position of such a
/// packet (touch screens) in pixels, not in 0 to 65535.
#[cfg(any(windows, test))]
const PIXELS: u16 = 0x10;
/// The end of the normalised range of an absolute position.
#[cfg(any(windows, test))]
const RANGE: f64 = 65535.0;

/// One raw mouse packet.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy)]
pub struct Packet {
    /// The device that sent it (`RAWINPUTHEADER::hDevice`).
    pub device: isize,
    pub flags: u16,
    pub x: i32,
    pub y: i32,
}

/// The last position of the absolute device that moved last.
#[cfg(any(windows, test))]
#[derive(Debug, Default)]
pub struct Absolute {
    last: Option<(isize, f64, f64)>,
}

#[cfg(any(windows, test))]
impl Absolute {
    /// The motion of `packet` in pixels, when it gives a position; None for
    /// a relative packet, whose motion is winit's. `screen(virtual_desktop)`:
    /// the size in pixels of the primary screen or of the virtual desktop.
    pub fn packet(&mut self, packet: Packet, screen: impl FnOnce(bool) -> (f64, f64)) -> Option<(f64, f64)> {
        if packet.flags & ABSOLUTE == 0 {
            // another device moved: the next position starts afresh
            self.last = None;
            return None;
        }
        let (x, y) = if packet.flags & PIXELS != 0 {
            (f64::from(packet.x), f64::from(packet.y))
        } else {
            let (width, height) = screen(packet.flags & VIRTUAL_DESKTOP != 0);
            (f64::from(packet.x) / RANGE * width, f64::from(packet.y) / RANGE * height)
        };
        let motion = match self.last {
            Some((device, lx, ly)) if device == packet.device => (x - lx, y - ly),
            _ => (0.0, 0.0),
        };
        self.last = Some((packet.device, x, y));
        Some(motion)
    }
}

#[cfg(windows)]
thread_local! {
    /// The motion of the absolute packet winit is handling, set by the
    /// message hook for each raw packet (None: a relative one).
    static PENDING: std::cell::Cell<Option<(f64, f64)>> = const { std::cell::Cell::new(None) };
}

/// One `MouseMotion`, as the camera reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub delta: (f64, f64),
    /// From a device that gives a position: `delta` is in screen pixels, a
    /// part of the screen, where a mouse gives counts (camera::drag_width).
    pub absolute: bool,
}

/// The motion to use for winit's `MouseMotion` of `delta`: its own for a
/// relative device, scaled by the system's pointer speed, the one computed
/// from the position for an absolute one; None when it moves nothing.
pub fn motion(delta: (f64, f64)) -> Option<Motion> {
    #[cfg(windows)]
    if let Some(motion) = PENDING.with(std::cell::Cell::take) {
        return (motion != (0.0, 0.0)).then_some(Motion {
            delta: motion,
            absolute: true,
        });
    }
    Some(Motion {
        delta: relative(delta, pointer_speed()),
        absolute: false,
    })
}

/// The pointer speed of Windows' mouse settings: 1 to 20, 10 by default.
const DEFAULT_SPEED: i32 = 10;

/// A relative motion scaled by the pointer speed `speed` (None: none to
/// apply), as LLWindowWin32's `WM_INPUT`: `lLastX * speed / DEFAULT_SPEED`.
/// Unlike it, the motion is not rounded to whole counts per packet, which
/// lost the slow motions of a low speed.
fn relative(delta: (f64, f64), speed: Option<i32>) -> (f64, f64) {
    match speed {
        Some(speed) if speed != DEFAULT_SPEED && (1..=20).contains(&speed) => {
            let k = f64::from(speed) / f64::from(DEFAULT_SPEED);
            (delta.0 * k, delta.1 * k)
        }
        _ => delta,
    }
}

/// The pointer speed of Windows' mouse settings, read at each motion like
/// LLWindowWin32 so that a change applies at once; None if the query fails.
#[cfg(windows)]
fn pointer_speed() -> Option<i32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETMOUSESPEED, SystemParametersInfoW};
    let mut speed: i32 = 0;
    // SAFETY: `speed` is a live four-byte integer, the size SPI_GETMOUSESPEED
    // writes through the pointer; uiParam and fWinIni are unused for a query.
    let read = unsafe { SystemParametersInfoW(SPI_GETMOUSESPEED, 0, (&mut speed as *mut i32).cast(), 0) };
    (read != 0).then_some(speed)
}

/// Other systems hand over their motion as it is (LLWindowSDL and
/// LLWindowMacOSX read no pointer speed).
#[cfg(not(windows))]
fn pointer_speed() -> Option<i32> {
    None
}

/// Read each raw packet before winit does: winit's message hook runs on the
/// main thread for each message taken from the queue, before its dispatch.
/// The same hook joins the surrogate halves winit drops (wide_chars.rs):
/// winit keeps one hook only.
#[cfg(windows)]
pub fn install(builder: &mut winit::event_loop::EventLoopBuilder<()>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, WM_INPUT};
    use winit::platform::windows::EventLoopBuilderExtWindows;

    let mut absolute = Absolute::default();
    builder.with_msg_hook(move |msg| {
        // SAFETY: winit gives the `MSG` it has just taken from the queue,
        // alive for the duration of the call.
        let msg = unsafe { &*msg.cast::<MSG>() };
        if msg.message == WM_INPUT {
            let motion = read(msg.lParam).and_then(|packet| absolute.packet(packet, screen));
            PENDING.with(|pending| pending.set(motion));
        }
        crate::wide_chars::hook(msg);
        // winit handles the message as usual
        false
    });
}

/// The mouse packet of a `WM_INPUT`, None for another device or an error.
/// The data stays readable until the message is handled: winit reads it again.
#[cfg(windows)]
fn read(lparam: isize) -> Option<Packet> {
    use windows_sys::Win32::UI::Input::{GetRawInputData, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE};

    let mut data = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    // SAFETY: `lparam` is the HRAWINPUT of a `WM_INPUT` not handled yet;
    // `data` is a RAWINPUT of the `size` given, which a mouse packet fits.
    let read = unsafe {
        GetRawInputData(
            lparam as _,
            RID_INPUT,
            (&raw mut data).cast(),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == 0 || read == u32::MAX || data.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    // SAFETY: a mouse packet: the union holds a RAWMOUSE.
    let mouse = unsafe { data.data.mouse };
    Some(Packet {
        device: data.header.hDevice as isize,
        flags: mouse.usFlags,
        x: mouse.lLastX,
        y: mouse.lLastY,
    })
}

/// The size of the primary screen, or of the virtual desktop, in pixels.
#[cfg(windows)]
fn screen(virtual_desktop: bool) -> (f64, f64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN};

    let (x, y) = if virtual_desktop {
        (SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN)
    } else {
        (SM_CXSCREEN, SM_CYSCREEN)
    };
    // SAFETY: `GetSystemMetrics` only reads a system value.
    unsafe { (f64::from(GetSystemMetrics(x)), f64::from(GetSystemMetrics(y))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (f64, f64) = (1920.0, 1080.0);

    fn packet(device: isize, flags: u16, x: i32, y: i32) -> Packet {
        Packet { device, flags, x, y }
    }

    #[test]
    fn a_relative_packet_keeps_the_motion_winit_reads() {
        let mut abs = Absolute::default();
        assert_eq!(abs.packet(packet(1, 0, 5, -3), |_| SCREEN), None);
    }

    #[test]
    fn a_position_becomes_its_difference_with_the_last_in_pixels() {
        let mut abs = Absolute::default();
        // the first touch, in the middle of the screen: no motion, not a
        // jump from the corner
        assert_eq!(abs.packet(packet(1, ABSOLUTE, 32768, 32768), |_| SCREEN), Some((0.0, 0.0)));
        // a tenth of the screen to the right and down
        let (dx, dy) = abs
            .packet(packet(1, ABSOLUTE, 32768 + 6554, 32768 + 6554), |_| SCREEN)
            .expect("absolute");
        assert!((dx - 192.0).abs() < 0.1, "{dx}");
        assert!((dy - 108.0).abs() < 0.1, "{dy}");
        // back up: a negative motion
        let (_, dy) = abs.packet(packet(1, ABSOLUTE, 32768 + 6554, 32768), |_| SCREEN).expect("absolute");
        assert!((dy + 108.0).abs() < 0.1, "{dy}");
    }

    #[test]
    fn the_virtual_desktop_flag_scales_to_the_virtual_desktop() {
        let mut abs = Absolute::default();
        let flags = ABSOLUTE | VIRTUAL_DESKTOP;
        let screen = |virtual_desktop: bool| if virtual_desktop { (3840.0, 1080.0) } else { SCREEN };
        abs.packet(packet(1, flags, 0, 0), screen);
        let (dx, _) = abs.packet(packet(1, flags, 65535, 0), screen).expect("absolute");
        assert!((dx - 3840.0).abs() < 0.01, "{dx}");
    }

    #[test]
    fn a_touch_position_is_already_in_pixels() {
        let mut abs = Absolute::default();
        abs.packet(packet(1, ABSOLUTE | PIXELS, 100, 100), |_| SCREEN);
        assert_eq!(abs.packet(packet(1, ABSOLUTE | PIXELS, 110, 95), |_| SCREEN), Some((10.0, -5.0)));
    }

    #[test]
    fn another_device_or_a_relative_packet_starts_afresh() {
        let mut abs = Absolute::default();
        abs.packet(packet(1, ABSOLUTE, 1000, 1000), |_| SCREEN);
        // a second absolute device far away: no jump between the two
        assert_eq!(abs.packet(packet(2, ABSOLUTE, 60000, 60000), |_| SCREEN), Some((0.0, 0.0)));
        // a relative mouse in between: the next position does not jump either
        abs.packet(packet(3, 0, 4, 4), |_| SCREEN);
        assert_eq!(abs.packet(packet(2, ABSOLUTE, 1000, 1000), |_| SCREEN), Some((0.0, 0.0)));
    }

    #[test]
    fn without_a_pointer_speed_the_motion_is_winits() {
        assert_eq!(relative((3.0, -2.0), None), (3.0, -2.0));
        assert_eq!(relative((3.0, -2.0), Some(DEFAULT_SPEED)), (3.0, -2.0));
    }

    #[test]
    fn the_pointer_speed_scales_a_relative_motion_like_the_legacy_viewer() {
        // a high-DPI mouse slowed down in Windows: 4 of 20
        assert_eq!(relative((10.0, -5.0), Some(4)), (4.0, -2.0));
        // the fastest setting doubles it
        assert_eq!(relative((10.0, -5.0), Some(20)), (20.0, -10.0));
        // a slow motion at a low speed is not rounded away
        let (dx, _) = relative((1.0, 0.0), Some(3));
        assert!((dx - 0.3).abs() < 1e-9, "{dx}");
        // a value outside Windows' range is ignored
        assert_eq!(relative((10.0, 0.0), Some(0)), (10.0, 0.0));
        assert_eq!(relative((10.0, 0.0), Some(50)), (10.0, 0.0));
    }
}
