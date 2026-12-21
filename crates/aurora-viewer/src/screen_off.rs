//! Whether the display is off, for the pause of the 3D drawing
//! (app/screen_pause.rs): `Some(true)` off, `Some(false)` lit, `None` when
//! the system does not say. Off only when every screen is: the viewer's
//! window may span two, windows of the interface may be on others, and any of
//! them can move to one that is lit. Anything doubtful is lit or unknown, and
//! neither pauses.
//!
//! - Windows: the power setting `GUID_CONSOLE_DISPLAY_STATE` (0 off, 1 on,
//!   2 dimmed, which is lit), heard through a callback, so that winit's
//!   window procedure is left alone; Windows gives the present value at the
//!   registration. It speaks of the console's display as a whole, off once
//!   every screen is, and says nothing of a remote desktop's, nor of one that
//!   shadows the console: there, off is unknown.
//! - macOS: `CGDisplayIsAsleep`, of the main display, the window's and every
//!   active one: all asleep, or lit.
//! - Linux, Wayland: the compositor no longer draws the main window
//!   (window_hidden.rs) and the kernel says the screen it was on, and every
//!   other, is off (screen_power.rs). Either alone is another case: a window
//!   on another workspace, or a screen whose state the kernel does not keep.
//! - Linux, X11 (XWayland too): unknown. DPMS is an extension the x11rb of
//!   the tree is not built with.
//!
//! The reference viewers have nothing of it: they log `WM_POWERBROADCAST`
//! and draw on.

use std::time::Duration;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::time::Instant;

use winit::window::Window;

use crate::window_hidden::WindowHidden;

/// How often a display that is off is asked again: how late, at most, the
/// viewer knows it is back. Far under the time a screen takes to light.
pub(crate) const WAKE_POLL: Duration = Duration::from_millis(100);

/// How often it is asked otherwise (macOS, and on Wayland while the window
/// is not drawn): the pause waits longer than that anyway.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const POLL: Duration = Duration::from_secs(1);

/// The console's display state as Windows tells it: `remote`, another
/// computer shows this session (a remote desktop) or may (one that shadows
/// the console).
#[cfg(any(windows, test))]
fn console_off(state: u32, remote: impl FnOnce() -> bool) -> Option<bool> {
    match state {
        0 if remote() => None,
        0 => Some(true),
        1 | 2 => Some(false),
        _ => None,
    }
}

/// A window on Wayland: `undrawn` by the compositor, the screens it was on
/// and every other of the compositor `lit` or not as the kernel tells them,
/// one of them unknown (no connector of the kernel: a headless or nested
/// output, seen elsewhere) leaving it all unknown; and `all_off` whether
/// every connector of the kernel is off.
#[cfg(any(target_os = "linux", test))]
fn wayland_off(undrawn: bool, lit: impl IntoIterator<Item = Option<bool>>, all_off: impl FnOnce() -> bool) -> Option<bool> {
    if !undrawn {
        return Some(false);
    }
    let lit: Option<Vec<bool>> = lit.into_iter().collect();
    let lit = lit.filter(|lit| !lit.is_empty())?;
    Some(!lit.contains(&true) && all_off())
}

/// Displays asleep or not, one by one: off when all are; unknown without one.
#[cfg(any(target_os = "macos", test))]
fn displays_off(asleep: impl IntoIterator<Item = bool>) -> Option<bool> {
    asleep.into_iter().reduce(|all, one| all && one)
}

/// The compositor's outputs, by name: the one the window was last drawn on,
/// then all it has now (`None`, one without a name).
#[cfg(target_os = "linux")]
struct Probe(Vec<Option<String>>);

#[cfg(target_os = "linux")]
impl Probe {
    fn read(&self) -> Option<bool> {
        let lit = self.0.iter().map(|name| crate::screen_power::lit(name.as_deref()?));
        wayland_off(true, lit, crate::screen_power::all_off)
    }
}

/// The displays asked, by their Core Graphics numbers.
#[cfg(target_os = "macos")]
struct Probe(Vec<u32>);

#[cfg(target_os = "macos")]
impl Probe {
    fn of(window: &Window) -> Self {
        use winit::platform::macos::MonitorHandleExtMacOS;
        // SAFETY: no argument, any thread; the number of the main display.
        let main = unsafe { CGMainDisplayID() };
        let shown = window.current_monitor().into_iter().chain(window.available_monitors());
        Self(std::iter::once(main).chain(shown.map(|monitor| monitor.native_id())).collect())
    }

    fn read(&self) -> Option<bool> {
        // SAFETY: takes a number, any thread; an unknown one reads awake.
        displays_off(self.0.iter().map(|&display| unsafe { CGDisplayIsAsleep(display) } != 0))
    }
}

// (CGDirectDisplay.h, `CGDirectDisplayID` and `boolean_t` both 32 bits)
#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

/// The display, followed while wanted.
#[derive(Default)]
pub(crate) struct ScreenOff {
    #[cfg(windows)]
    watch: Option<console::Watch>,
    /// Windows refused the notification: not asked again.
    #[cfg(windows)]
    refused: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    probe: Option<Probe>,
    /// The last reading, and when.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    last: Option<(Instant, Option<bool>)>,
}

impl ScreenOff {
    /// Once a frame, after `WindowHidden::frame`: the display is off, lit or
    /// unknown (`None`, also while not `wanted`: nothing is asked then).
    /// `window` is the main one.
    pub fn read(&mut self, wanted: bool, window: &Window, hidden: &WindowHidden) -> Option<bool> {
        if !wanted {
            *self = Self::default();
            return None;
        }
        #[cfg(windows)]
        {
            let _ = (window, hidden);
            if self.watch.is_none() && !self.refused {
                self.watch = console::Watch::new();
                self.refused = self.watch.is_none();
            }
            self.watch.as_ref()?;
            console::off()
        }
        #[cfg(target_os = "linux")]
        {
            let (undrawn, output) = hidden.undrawn()?;
            if !undrawn {
                (self.probe, self.last) = (None, None);
                return Some(false);
            }
            let output = output?;
            self.asked(Instant::now(), || {
                let now = window.available_monitors().map(|monitor| monitor.name());
                Probe(std::iter::once(Some(output.to_owned())).chain(now).collect())
            })
        }
        #[cfg(target_os = "macos")]
        {
            let _ = hidden;
            self.asked(Instant::now(), || Probe::of(window))
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        {
            let _ = (window, hidden);
            None
        }
    }

    /// The last reading, made again once it is old.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn asked(&mut self, now: Instant, probe: impl FnOnce() -> Probe) -> Option<bool> {
        if let Some((at, last)) = self.last
            && now.saturating_duration_since(at) < if last == Some(true) { WAKE_POLL } else { POLL }
        {
            return last;
        }
        let probe = probe();
        let off = probe.read();
        self.probe = Some(probe);
        self.last = Some((now, off));
        off
    }

    /// Between two frames of the pause: whether the display that read off
    /// still does. Asks the system each time; once it does not, the next
    /// frame asks again rather than take the last reading.
    pub fn still_off(&mut self) -> bool {
        #[cfg(windows)]
        return self.watch.is_some() && console::off() == Some(true);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let off = self.probe.as_ref().and_then(Probe::read) == Some(true);
            if !off {
                self.last = None;
            }
            off
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        false
    }
}

#[cfg(windows)]
mod console {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};

    use windows_sys::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, POWERBROADCAST_SETTING, PowerSettingRegisterNotification,
        PowerSettingUnregisterNotification,
    };
    use windows_sys::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, GetSystemMetrics, PBT_POWERSETTINGCHANGE, SM_REMOTECONTROL, SM_REMOTESESSION,
    };
    use windows_sys::core::GUID;

    /// `GUID_CONSOLE_DISPLAY_STATE` (winnt.h).
    const CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
    /// Nothing told yet.
    const UNTOLD: u32 = u32::MAX;
    static STATE: AtomicU32 = AtomicU32::new(UNTOLD);

    pub(super) fn off() -> Option<bool> {
        super::console_off(STATE.load(Ordering::Acquire), remote)
    }

    /// Another computer shows this session, or may: a remote desktop's, one
    /// that shadows the console, or any session that is not the console's
    /// (`SM_REMOTESESSION` leaves out some remote desktops with a virtual
    /// graphics card). In doubt, yes.
    fn remote() -> bool {
        // SAFETY: takes a number, any thread.
        if unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 || GetSystemMetrics(SM_REMOTECONTROL) != 0 } {
            return true;
        }
        let mut session = 0;
        // SAFETY: our own process, and a number written on success alone.
        let known = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } != 0;
        // SAFETY: no argument; no session at the console gives 0xFFFFFFFF.
        !known || session != unsafe { WTSGetActiveConsoleSessionId() }
    }

    /// On a thread of the system: only stores the state.
    unsafe extern "system" fn changed(_context: *const c_void, kind: u32, setting: *const c_void) -> u32 {
        let setting = setting.cast::<POWERBROADCAST_SETTING>();
        if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
            // SAFETY: for this kind of event Windows hands a
            // POWERBROADCAST_SETTING, valid for the call, followed by
            // `DataLength` bytes; the state is a DWORD, read only when it is
            // all there. No reference is made, and nothing is taken as
            // aligned.
            unsafe {
                let id = (&raw const (*setting).PowerSetting).read_unaligned();
                let length = (&raw const (*setting).DataLength).read_unaligned();
                if same(&id, &CONSOLE_DISPLAY_STATE) && length as usize >= size_of::<u32>() {
                    let state = (&raw const (*setting).Data).cast::<u32>().read_unaligned();
                    STATE.store(state, Ordering::Release);
                }
            }
        }
        0
    }

    fn same(a: &GUID, b: &GUID) -> bool {
        (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
    }

    /// The notification, for as long as this lives.
    pub(super) struct Watch {
        handle: HPOWERNOTIFY,
        /// What the registration was given, kept as long as it stands.
        _parameters: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
    }

    impl Watch {
        pub(super) fn new() -> Option<Self> {
            let mut parameters = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(changed),
                Context: std::ptr::null_mut(),
            });
            let mut handle = std::ptr::null_mut();
            // SAFETY: with DEVICE_NOTIFY_CALLBACK the recipient is a pointer
            // to these parameters, which outlive the registration; the
            // callback is a function of the program that touches only a
            // static, and `handle` is written on success alone.
            let result = unsafe {
                PowerSettingRegisterNotification(
                    &CONSOLE_DISPLAY_STATE,
                    DEVICE_NOTIFY_CALLBACK,
                    (&raw mut *parameters).cast(),
                    &mut handle,
                )
            };
            if result != 0 {
                log::warn!("screen off: Windows does not tell the display's state (error {result}), the world is always drawn");
                return None;
            }
            Some(Self {
                handle: handle as HPOWERNOTIFY,
                _parameters: parameters,
            })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: the handle of a registration that succeeded, ended once.
            let result = unsafe { PowerSettingUnregisterNotification(self.handle) };
            if result != 0 {
                log::debug!("screen off: the display's notification not ended (error {result})");
            }
            STATE.store(UNTOLD, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_dimmed_is_lit_and_a_remote_desktop_unknown() {
        assert_eq!(console_off(0, || false), Some(true));
        assert_eq!(console_off(1, || false), Some(false));
        assert_eq!(console_off(2, || false), Some(false), "dimmed");
        assert_eq!(console_off(0, || true), None, "seen on another computer");
        assert_eq!(console_off(1, || true), Some(false));
        assert_eq!(console_off(3, || false), None);
        assert_eq!(console_off(u32::MAX, || false), None, "nothing told yet");
    }

    #[test]
    fn wayland_needs_both_the_compositor_and_the_kernel() {
        let (lit, off, unknown) = ([Some(true)], [Some(false)], [None]);
        let yes = || true;
        assert_eq!(wayland_off(true, off, yes), Some(true));
        assert_eq!(wayland_off(false, off, yes), Some(false), "drawn: on a screen that is lit");
        assert_eq!(wayland_off(true, lit, yes), Some(false), "another workspace");
        assert_eq!(wayland_off(true, unknown, yes), None);
        assert_eq!(wayland_off(true, [], yes), None);
    }

    /// The window's screen off, a second one lit: a window that spans both,
    /// a window outside on the other, or one brought back there.
    #[test]
    fn a_second_screen_lit_keeps_the_world_drawn() {
        assert_eq!(wayland_off(true, [Some(false), Some(true)], || false), Some(false));
        assert_eq!(wayland_off(true, [Some(false)], || false), Some(false));
        // a headless output, streamed to another computer
        assert_eq!(wayland_off(true, [Some(false), None], || true), None);
        assert_eq!(wayland_off(true, [Some(false), Some(false)], || true), Some(true));
    }

    #[test]
    fn one_display_awake_is_enough_to_draw() {
        assert_eq!(displays_off([true, true]), Some(true));
        assert_eq!(displays_off([true, false]), Some(false));
        assert_eq!(displays_off([false]), Some(false));
        assert_eq!(displays_off([]), None);
    }
}
