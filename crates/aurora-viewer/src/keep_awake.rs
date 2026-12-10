// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] llwindow/llwindowwin32.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llwindow/llwindowwin32.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llwindow/llwindowsdl.cpp, llwindow/llsdl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The display stays awake while a viewer window is in front (#5698).
//!
//! The Second Life viewer and Firestorm eat the screen saver and monitor
//! power commands in their window procedure (LLWindowWin32::mainWindowProc,
//! WM_SYSCOMMAND with SC_SCREENSAVE or SC_MONITORPOWER, llwindowwin32.cpp),
//! which Windows sends to the foreground window only; Alchemy does the same
//! with SDL on Linux and macOS, SDL_DisableScreenSaver when its window gains
//! the focus and SDL_EnableScreenSaver when it loses it
//! (LLWindowSDL::handleEvent, llwindowsdl.cpp), with a reason the desktop
//! shows (SDL_HINT_SCREENSAVER_INHIBIT_ACTIVITY_NAME, llsdl.cpp). Aurora
//! follows that rule, the focus, on every system, with each system's own
//! request: a display-required execution state on Windows, a
//! PreventUserIdleDisplaySleep assertion on macOS, an
//! org.freedesktop.ScreenSaver inhibit on Linux. With another application
//! in front, the display sleeps as usual.
//!
//! Not the same means as theirs: winit owns the window procedure, so the
//! system commands are not eaten. Microsoft documents that the execution
//! state keeps the display on but may not stop a screen saver; an X11
//! session with no ScreenSaver service on the bus (SDL resets the X screen
//! saver there) is not covered either. Both are left to the testers.

/// A system's way of keeping the display awake.
pub(crate) trait Hold {
    /// Keep the display awake (`true`), or let it sleep again.
    fn set(&mut self, awake: bool);
}

/// Follows whether a viewer window is in front, and asks the system only
/// when that changes.
pub(crate) struct KeepAwake<H: Hold = imp::System> {
    held: bool,
    hold: H,
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::with(imp::system())
    }
}

impl<H: Hold> KeepAwake<H> {
    fn with(hold: H) -> Self {
        Self { held: false, hold }
    }

    /// Called between frames: `in_front` is a viewer window (the main one or
    /// one taken out of it) having the focus.
    pub(crate) fn update(&mut self, in_front: bool) {
        if let Some(awake) = change(self.held, in_front) {
            self.held = awake;
            self.hold.set(awake);
        }
    }
}

/// What to ask the system: `Some(true)` to keep the display awake,
/// `Some(false)` to let it sleep, `None` when it already does what is wanted.
fn change(held: bool, in_front: bool) -> Option<bool> {
    (held != in_front).then_some(in_front)
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState};

    /// The execution state belongs to the thread that sets it: the event
    /// loop's, which every update comes from.
    pub(crate) struct System;

    pub(crate) fn system() -> System {
        System
    }

    impl super::Hold for System {
        fn set(&mut self, awake: bool) {
            let state = if awake {
                ES_CONTINUOUS | ES_DISPLAY_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            // SAFETY: SetThreadExecutionState takes flags only and changes
            // the calling thread's execution state, nothing in our memory.
            if unsafe { SetThreadExecutionState(state) } == 0 {
                log::warn!("keep awake: SetThreadExecutionState({state:#x}) refused");
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2_core_foundation::CFString;

    /// kIOPMAssertionLevelOn (IOKit/pwr_mgt/IOPMLib.h).
    const LEVEL_ON: u32 = 255;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: &CFString, level: u32, name: &CFString, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// The assertion held, released when the window leaves the front.
    pub(crate) struct System {
        id: Option<u32>,
    }

    pub(crate) fn system() -> System {
        System { id: None }
    }

    impl super::Hold for System {
        fn set(&mut self, awake: bool) {
            if let Some(id) = self.id.take() {
                // SAFETY: `id` is an assertion this process created and has
                // not released yet.
                unsafe { IOPMAssertionRelease(id) };
            }
            if !awake {
                return;
            }
            let kind = CFString::from_static_str("PreventUserIdleDisplaySleep");
            let name = CFString::from_str(aurora_i18n::tr!("keep-awake-reason"));
            let mut id = 0u32;
            // SAFETY: both strings live through the call, and `id` is a
            // valid place for the identifier it writes.
            let result = unsafe { IOPMAssertionCreateWithName(&kind, LEVEL_ON, &name, &mut id) };
            if result == 0 {
                self.id = Some(id);
            } else {
                log::warn!("keep awake: IOPMAssertionCreateWithName refused ({result:#x})");
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::mpsc::{Receiver, Sender, channel};

    const DEST: &str = "org.freedesktop.ScreenSaver";
    const PATH: &str = "/org/freedesktop/ScreenSaver";

    /// The inhibit goes through the session bus on a thread of its own: a
    /// slow bus never holds a frame. The service ends an inhibit when the
    /// connection that asked closes, so the thread keeps it.
    pub(crate) struct System {
        tx: Option<Sender<bool>>,
    }

    pub(crate) fn system() -> System {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("keep-awake".into()).spawn(move || run(rx));
        if let Err(e) = &spawned {
            log::warn!("keep awake: no thread ({e})");
        }
        System {
            tx: spawned.is_ok().then_some(tx),
        }
    }

    impl super::Hold for System {
        fn set(&mut self, awake: bool) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(awake);
            }
        }
    }

    fn run(rx: Receiver<bool>) {
        let mut bus: Option<zbus::blocking::Proxy<'static>> = None;
        let mut cookie: Option<u32> = None;
        for awake in rx {
            if bus.is_none() {
                match zbus::blocking::Connection::session().and_then(|c| zbus::blocking::Proxy::new_owned(c, DEST, PATH, DEST)) {
                    Ok(p) => bus = Some(p),
                    Err(e) => {
                        log::warn!("keep awake: no session bus ({e})");
                        return;
                    }
                }
            }
            let Some(proxy) = &bus else { return };
            if let Some(c) = cookie.take()
                && let Err(e) = proxy.call::<_, _, ()>("UnInhibit", &(c,))
            {
                log::warn!("keep awake: UnInhibit failed ({e})");
            }
            if awake {
                match proxy.call::<_, _, u32>("Inhibit", &("Aurora Viewer", aurora_i18n::tr!("keep-awake-reason"))) {
                    Ok(c) => cookie = Some(c),
                    Err(e) => log::warn!("keep awake: no screen saver service to inhibit ({e})"),
                }
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod imp {
    pub(crate) struct System;

    pub(crate) fn system() -> System {
        System
    }

    impl super::Hold for System {
        fn set(&mut self, _awake: bool) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Calls(Vec<bool>);
    impl Hold for Calls {
        fn set(&mut self, awake: bool) {
            self.0.push(awake);
        }
    }

    #[test]
    fn the_system_is_asked_only_when_the_front_changes() {
        let mut k = KeepAwake::with(Calls::default());
        for in_front in [false, true, true, true, false, false, true] {
            k.update(in_front);
        }
        assert_eq!(k.hold.0, [true, false, true], "once per change, nothing while it stays");
        assert!(k.held);
    }

    #[test]
    fn a_window_never_in_front_never_holds_the_display() {
        let mut k = KeepAwake::with(Calls::default());
        k.update(false);
        k.update(false);
        assert!(k.hold.0.is_empty() && !k.held);
    }

    #[test]
    fn change_is_the_wanted_state_when_it_differs() {
        assert_eq!(change(false, true), Some(true));
        assert_eq!(change(true, false), Some(false));
        assert_eq!(change(true, true), None);
        assert_eq!(change(false, false), None);
    }
}
