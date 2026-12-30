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

//! The display stays awake while a viewer window is in front (#5698), when
//! Preferences › Graphics › "Keep the screen awake" is on. It is on by
//! default, as the reference viewers always do it; unlike them, it can be
//! turned off, since a screen that never sleeps costs power.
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

use std::time::{Duration, Instant};
use winit::window::WindowId;

/// A system's way of keeping the display awake.
pub(crate) trait Hold {
    /// Ask to keep the display awake (`true`), or let it sleep again.
    fn set(&mut self, awake: bool);
    /// The system holds the display awake now: its refusal, or a service
    /// that answers later (the Linux bus), leaves it `false`.
    fn holding(&self) -> bool;
}

/// Follows whether a viewer window is in front, and asks the system when
/// that changes, and again, spaced out, while it refuses: a hold wanted and
/// not held, or a release wanted while the display is still held.
pub(crate) struct KeepAwake<H: Hold = imp::System> {
    /// Preferences › Graphics › "Keep the screen awake"
    /// (`Settings::keep_display_awake`): off, nothing is held, and what
    /// was held is let go of at the next update.
    pub(crate) enabled: bool,
    /// The display was last asked to stay awake (`true`) or to sleep.
    asked: bool,
    retry: Retry,
    hold: H,
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::with(imp::system())
    }
}

impl<H: Hold> KeepAwake<H> {
    fn with(hold: H) -> Self {
        Self {
            enabled: false,
            asked: false,
            retry: Retry::default(),
            hold,
        }
    }

    /// Called between frames: `in_front` is a viewer window (the main one or
    /// one taken out of it) having the focus.
    pub(crate) fn update(&mut self, in_front: bool, now: Instant) {
        let Some(awake) = ask(self.enabled && in_front, self.asked, self.hold.holding(), self.retry.due(now)) else {
            return;
        };
        // (a new wish starts its spacing over; the same one asked again
        // waits longer each time)
        if awake != self.asked {
            self.asked = awake;
            self.retry = Retry::default();
        }
        self.retry.tried(now);
        self.hold.set(awake);
    }
}

/// Whether the display is to be kept awake: a viewer window in front (the
/// main one or one taken out of it), and none hidden by Quit for the
/// logout and shutdown waits. `App::focused` starts `true` before any focus
/// event (the first focus at the start is not a return), and Windows sends
/// no `Focused(false)` to a window that opens behind another, so the main
/// window counts only with a focus it was told of (`focus_heard`).
pub(crate) fn wanted(quit_hidden: bool, focus_heard: bool, focused: bool, outside_focused: bool) -> bool {
    !quit_hidden && ((focus_heard && focused) || outside_focused)
}

/// Focus flags after a main-window replacement or a retired window's event.
/// The retired window's events are discarded except focus, so both flags
/// come from the actual focus of the new window or the retired one.
pub(crate) fn focus_after_window_event(new_focused: bool, retired_focused: bool) -> (bool, bool) {
    let focused = new_focused || retired_focused;
    (focused, focused)
}

/// Focus flags and the display request after a retired window's focus event.
/// `current_focused` is the replacement window's actual focus; `retired_focused`
/// is the aggregate focus of the retired windows.
pub(crate) fn retired_focus_update(
    current_focused: bool,
    retired_focused: bool,
    quit_hidden: bool,
    outside_focused: bool,
) -> (bool, bool, bool) {
    let (focused, focus_heard) = focus_after_window_event(current_focused, retired_focused);
    (focused, focus_heard, wanted(quit_hidden, focus_heard, focused, outside_focused))
}

/// Whether an event belongs to a retired window rather than a live one. A live
/// window gets precedence when a native ID has been reused.
pub(crate) fn retired_event_is_filtered(retired_ids: &[WindowId], id: WindowId, live: bool) -> bool {
    !live && retired_ids.contains(&id)
}

/// The same update only while the retired window still exists. Late events of
/// a hidden retired window are a no-op.
pub(crate) fn retired_focus_update_if_present(
    retired_present: bool,
    current_focused: bool,
    retired_focused: bool,
    quit_hidden: bool,
    outside_focused: bool,
) -> Option<(bool, bool, bool)> {
    retired_present.then(|| retired_focus_update(current_focused, retired_focused, quit_hidden, outside_focused))
}

/// What to ask the system: `Some(true)` to keep the display awake,
/// `Some(false)` to let it sleep, `None` when nothing is to ask. What was
/// asked and not done (a hold not held, a release with the display still
/// held) is asked again once its retry is `due`; a change of front asks the
/// other way at once.
fn ask(in_front: bool, asked: bool, holding: bool, due: bool) -> Option<bool> {
    match (in_front, asked) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        (true, true) if !holding && due => Some(true),
        (false, false) if holding && due => Some(false),
        _ => None,
    }
}

/// Whether the display is held after an ask: as asked when the system
/// accepts it, as before when it refuses (a refused release still holds).
#[cfg(any(windows, test))]
fn held_after(was: bool, awake: bool, accepted: bool) -> bool {
    if accepted { awake } else { was }
}

/// The assertion kept after a release that returned `result`: none once
/// released (0, kIOReturnSuccess), the same one when refused, to be
/// released again.
#[cfg(any(target_os = "macos", test))]
fn kept_after_release(id: u32, result: i32) -> Option<u32> {
    (result != 0).then_some(id)
}

/// The ask that counts among those waiting: the latest. Asks spaced out
/// while a slow bus call is pending (Linux) queue up behind it.
#[cfg(any(target_os = "linux", test))]
fn latest_ask(first: bool, queued: impl Iterator<Item = bool>) -> bool {
    queued.last().unwrap_or(first)
}

/// A held inhibit is gone: the service has no owner now, or the check
/// failed (`now` is `None`), or another process owns it than the one that
/// gave the cookie (`known`). A cookie whose giver is not known (a reply
/// without a sender) cannot be checked, and counts as gone: asked again.
#[cfg(any(target_os = "linux", test))]
fn service_lost(known: Option<&str>, now: Option<&str>) -> bool {
    known.is_none() || now.is_none() || known != now
}

/// The spacing of the asks while the system refuses: 5 s, doubled at each
/// refusal, up to 5 minutes.
#[derive(Default)]
struct Retry {
    next: Option<Instant>,
    tries: u32,
}

impl Retry {
    const FIRST: Duration = Duration::from_secs(5);
    const MOST: Duration = Duration::from_secs(300);

    fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    fn tried(&mut self, now: Instant) {
        self.next = Some(now + retry_delay(self.tries));
        self.tries = self.tries.saturating_add(1);
    }
}

/// The wait before the ask after `tries` asks.
fn retry_delay(tries: u32) -> Duration {
    Retry::FIRST.saturating_mul(1 << tries.min(16)).min(Retry::MOST)
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState};

    /// The execution state belongs to the thread that sets it: the event
    /// loop's, which every update comes from.
    pub(crate) struct System {
        held: bool,
    }

    pub(crate) fn system() -> System {
        System { held: false }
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
            let accepted = unsafe { SetThreadExecutionState(state) } != 0;
            if !accepted {
                log::warn!("keep awake: SetThreadExecutionState({state:#x}) refused");
            }
            self.held = super::held_after(self.held, awake, accepted);
        }

        fn holding(&self) -> bool {
            self.held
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
            if let Some(id) = self.id {
                if awake {
                    // (a release refused earlier: it still holds)
                    return;
                }
                // SAFETY: `id` is an assertion this process created and has
                // not released yet (a refused release keeps it unreleased).
                let result = unsafe { IOPMAssertionRelease(id) };
                self.id = super::kept_after_release(id, result);
                if self.id.is_some() {
                    log::warn!("keep awake: IOPMAssertionRelease refused ({result:#x}); asked again later");
                }
                return;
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

        fn holding(&self) -> bool {
            self.id.is_some()
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::Duration;

    const DEST: &str = "org.freedesktop.ScreenSaver";
    const PATH: &str = "/org/freedesktop/ScreenSaver";
    /// How often a held inhibit is checked: one GetNameOwner on the bus.
    const CHECK: Duration = Duration::from_secs(30);
    /// The longest a bus call waits for its reply: one that never comes
    /// fails like any other, and does not hold the thread for good.
    const CALL_TIMEOUT: Duration = Duration::from_secs(5);

    /// The inhibit goes through the session bus on a thread of its own: a
    /// slow bus never holds a frame. The service ends an inhibit when the
    /// connection that asked closes, so the thread keeps it, and tells
    /// whether it holds one (`held`), which the asks spaced out after a
    /// refusal read.
    pub(crate) struct System {
        tx: Option<Sender<bool>>,
        held: Arc<AtomicBool>,
    }

    pub(crate) fn system() -> System {
        let (tx, rx) = channel();
        let held = Arc::new(AtomicBool::new(false));
        let thread_held = held.clone();
        let spawned = std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || run(rx, &thread_held));
        if let Err(e) = &spawned {
            log::warn!("keep awake: no thread ({e})");
        }
        System {
            tx: spawned.is_ok().then_some(tx),
            held,
        }
    }

    impl super::Hold for System {
        fn set(&mut self, awake: bool) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(awake);
            }
        }

        fn holding(&self) -> bool {
            self.held.load(Ordering::Relaxed)
        }
    }

    /// The latest ask only (`super::latest_ask`): those queued behind a
    /// slow bus call are stale. A bus or a service that is not there, or a
    /// connection whose Inhibit fails, is looked for again at the next ask.
    ///
    /// The service forgets an inhibit when it restarts, and a connection
    /// that drops takes its inhibit along, with no answer to tell: while it
    /// holds one, the thread checks every `CHECK` that the service's owner
    /// is still the one that gave the cookie, the sender of the Inhibit
    /// reply (`super::service_lost`). If it
    /// is not, the hold is let go of here, and `KeepAwake`'s retry asks
    /// again. (A NameOwnerChanged watch would need a second thread or a
    /// wait on both the bus and the channel, and says nothing of a dropped
    /// connection.)
    fn run(rx: Receiver<bool>, held: &AtomicBool) {
        let mut bus: Option<zbus::blocking::Proxy<'static>> = None;
        let mut cookie: Option<u32> = None;
        // the unique name of the service that gave the cookie
        let mut owner: Option<String> = None;
        loop {
            let first = if cookie.is_some() {
                match rx.recv_timeout(CHECK) {
                    Ok(awake) => awake,
                    Err(RecvTimeoutError::Timeout) => {
                        let now = bus.as_ref().and_then(service_owner);
                        if super::service_lost(owner.as_deref(), now.as_deref()) {
                            log::info!("keep awake: the screen saver service or the bus went away; asking again");
                            held.store(false, Ordering::Relaxed);
                            // (closing the connection ends any inhibit left)
                            (cookie, owner, bus) = (None, None, None);
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(awake) => awake,
                    Err(_) => return,
                }
            };
            let awake = super::latest_ask(first, rx.try_iter());
            if awake == cookie.is_some() {
                continue;
            }
            if let Some(c) = cookie.take() {
                owner = None;
                held.store(false, Ordering::Relaxed);
                if let Some(proxy) = &bus
                    && let Err(e) = proxy.call::<_, _, ()>("UnInhibit", &(c,))
                {
                    // (closing the connection ends the inhibit instead)
                    log::warn!("keep awake: UnInhibit failed ({e}); closing the bus connection");
                    bus = None;
                }
                continue;
            }
            if bus.is_none() {
                let connection = zbus::blocking::connection::Builder::session()
                    .map(|b| b.method_timeout(CALL_TIMEOUT))
                    .and_then(|b| b.build());
                match connection.and_then(|c| zbus::blocking::Proxy::new_owned(c, DEST, PATH, DEST)) {
                    Ok(p) => bus = Some(p),
                    Err(e) => {
                        log::warn!("keep awake: no session bus ({e})");
                        continue;
                    }
                }
            }
            let Some(proxy) = &bus else { continue };
            // (the reply's sender and its cookie come together: an owner read
            // apart could already be a restarted service's)
            let reply = proxy
                .call_method("Inhibit", &("Aurora Viewer", aurora_i18n::tr!("keep-awake-reason")))
                .and_then(|m| {
                    let sender = m.header().sender().map(|name| name.to_string());
                    m.body().deserialize::<u32>().map(|c| (c, sender))
                });
            match reply {
                Ok((c, sender)) => {
                    cookie = Some(c);
                    owner = sender;
                    held.store(true, Ordering::Relaxed);
                }
                Err(e) => {
                    log::warn!("keep awake: no screen saver service to inhibit ({e})");
                    bus = None;
                }
            }
        }
    }

    /// The unique bus name that owns the service now; `None` when it has
    /// no owner or the call fails (a connection that dropped).
    fn service_owner(proxy: &zbus::blocking::Proxy<'static>) -> Option<String> {
        let dbus = zbus::blocking::fdo::DBusProxy::new(proxy.connection()).ok()?;
        let name = zbus::names::BusName::try_from(DEST).ok()?;
        dbus.get_name_owner(name).ok().map(|owner| owner.to_string())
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

        fn holding(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The asks made, and whether the system takes the next ones.
    struct Calls {
        asks: Vec<bool>,
        accepts: bool,
        held: bool,
    }
    impl Default for Calls {
        fn default() -> Self {
            Self {
                asks: Vec::new(),
                accepts: true,
                held: false,
            }
        }
    }
    impl Hold for Calls {
        fn set(&mut self, awake: bool) {
            self.asks.push(awake);
            self.held = held_after(self.held, awake, self.accepts);
        }
        fn holding(&self) -> bool {
            self.held
        }
    }

    /// The option turned on.
    fn on(hold: Calls) -> KeepAwake<Calls> {
        let mut k = KeepAwake::with(hold);
        k.enabled = true;
        k
    }

    fn secs(start: Instant, s: u64) -> Instant {
        start + Duration::from_secs(s)
    }

    #[test]
    fn the_system_is_asked_only_when_the_front_changes() {
        let mut k = on(Calls::default());
        let t = Instant::now();
        for (i, in_front) in [false, true, true, true, false, false, true].into_iter().enumerate() {
            k.update(in_front, secs(t, 60 * i as u64));
        }
        assert_eq!(k.hold.asks, [true, false, true], "once per change, nothing while it stays");
        assert!(k.asked && k.hold.held);
    }

    #[test]
    fn the_display_is_held_only_while_the_option_is_on() {
        assert!(crate::settings::Settings::default().keep_display_awake, "on by default");
        let mut k = KeepAwake::with(Calls::default());
        let t = Instant::now();
        k.update(true, t);
        assert!(k.hold.asks.is_empty(), "off: nothing is asked");
        k.enabled = true;
        k.update(true, secs(t, 1));
        assert!(k.hold.held, "turned on in front: held at once");
        k.enabled = false;
        k.update(true, secs(t, 2));
        assert_eq!(k.hold.asks, [true, false], "turned off: let go of at once");
        assert!(!k.hold.held);
    }

    #[test]
    fn a_window_never_in_front_never_holds_the_display() {
        let mut k = on(Calls::default());
        let t = Instant::now();
        k.update(false, t);
        k.update(false, secs(t, 600));
        assert!(k.hold.asks.is_empty() && !k.asked);
    }

    #[test]
    fn a_refused_hold_is_asked_again_spaced_out_while_in_front() {
        let mut k = on(Calls {
            accepts: false,
            ..Calls::default()
        });
        let t = Instant::now();
        k.update(true, t);
        k.update(true, secs(t, 4));
        assert_eq!(k.hold.asks, [true], "not before 5 s");
        k.update(true, secs(t, 5));
        k.update(true, secs(t, 14));
        assert_eq!(k.hold.asks, [true, true], "then 10 s later");
        k.hold.accepts = true;
        k.update(true, secs(t, 15));
        assert_eq!(k.hold.asks, [true, true, true]);
        assert!(k.hold.held);
        k.update(true, secs(t, 3600));
        assert_eq!(k.hold.asks.len(), 3, "held: no more asks");
    }

    #[test]
    fn going_behind_stops_the_retries_and_starts_them_over() {
        let mut k = on(Calls {
            accepts: false,
            ..Calls::default()
        });
        let t = Instant::now();
        k.update(true, t);
        k.update(true, secs(t, 5));
        k.update(false, secs(t, 6));
        for s in [20, 100, 1000] {
            k.update(false, secs(t, s));
        }
        assert_eq!(k.hold.asks, [true, true, false], "behind: let go once, no more asks");
        k.update(true, secs(t, 1001));
        k.update(true, secs(t, 1006));
        assert_eq!(k.hold.asks, [true, true, false, true, true], "back in front: 5 s again");
    }

    #[test]
    fn a_refused_release_is_asked_again_spaced_out_while_behind() {
        let mut k = on(Calls::default());
        let t = Instant::now();
        k.update(true, t);
        k.hold.accepts = false;
        k.update(false, secs(t, 100));
        k.update(false, secs(t, 104));
        assert_eq!(k.hold.asks, [true, false], "not before 5 s");
        assert!(k.hold.held, "the refused release still holds");
        k.update(false, secs(t, 105));
        k.update(false, secs(t, 114));
        assert_eq!(k.hold.asks, [true, false, false], "then 10 s later");
        k.hold.accepts = true;
        k.update(false, secs(t, 115));
        assert!(!k.hold.held);
        k.update(false, secs(t, 3600));
        assert_eq!(k.hold.asks, [true, false, false, false], "released: no more asks");
    }

    #[test]
    fn coming_back_in_front_while_a_release_was_refused_asks_for_the_hold() {
        let mut k = on(Calls::default());
        let t = Instant::now();
        k.update(true, t);
        k.hold.accepts = false;
        k.update(false, secs(t, 10));
        k.hold.accepts = true;
        k.update(true, secs(t, 11));
        assert_eq!(k.hold.asks, [true, false, true]);
        assert!(k.hold.held);
    }

    #[test]
    fn a_refused_ask_leaves_the_hold_as_it_was() {
        // (was, awake, accepted)
        assert!(held_after(false, true, true));
        assert!(!held_after(true, false, true));
        assert!(!held_after(false, true, false), "a refused hold does not hold");
        assert!(held_after(true, false, false), "a refused release still holds");
    }

    #[test]
    fn a_refused_macos_release_keeps_its_assertion() {
        assert_eq!(kept_after_release(7, 0), None);
        // kIOReturnInternalError
        assert_eq!(kept_after_release(7, 0xe00002bd_u32 as i32), Some(7));
    }

    #[test]
    fn the_retry_waits_double_up_to_five_minutes() {
        let waits: Vec<u64> = (0..9).map(|n| retry_delay(n).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(retry_delay(u32::MAX), Retry::MOST);
    }

    #[test]
    fn ask_follows_the_front_and_asks_again_what_was_refused_when_due() {
        // (in_front, asked, holding, due)
        assert_eq!(ask(true, false, false, false), Some(true));
        assert_eq!(ask(false, true, false, false), Some(false));
        assert_eq!(ask(false, true, true, true), Some(false));
        assert_eq!(ask(true, true, false, true), Some(true));
        assert_eq!(ask(true, true, false, false), None);
        assert_eq!(ask(true, true, true, true), None);
        assert_eq!(ask(false, false, false, true), None);
        assert_eq!(ask(false, false, true, true), Some(false), "a refused release, due");
        assert_eq!(ask(false, false, true, false), None);
    }

    #[test]
    fn only_the_latest_queued_ask_counts() {
        assert!(latest_ask(true, std::iter::empty()));
        assert!(!latest_ask(true, [true, false].into_iter()), "a retry then a blur: let go");
        assert!(latest_ask(false, [true].into_iter()));
    }

    #[test]
    fn a_held_inhibit_is_lost_with_its_service_or_its_bus() {
        assert!(!service_lost(Some(":1.42"), Some(":1.42")), "same owner: still held");
        assert!(service_lost(Some(":1.42"), Some(":1.97")), "the service restarted");
        assert!(service_lost(Some(":1.42"), None), "no owner, or the connection dropped");
        assert!(service_lost(None, None));
        assert!(service_lost(None, Some(":1.42")), "a cookie with no known giver is asked again");
    }

    #[test]
    fn the_main_window_is_in_front_only_once_its_focus_was_heard() {
        // (quit_hidden, focus_heard, focused, outside_focused)
        assert!(!wanted(false, false, true, false), "the start's presumed focus does not count");
        assert!(wanted(false, true, true, false));
        assert!(!wanted(false, true, false, false));
        assert!(!wanted(false, false, false, false));
        assert!(wanted(false, false, true, true), "a window taken out has its own focus");
    }

    #[test]
    fn windows_hidden_by_quit_let_the_display_sleep() {
        assert!(!wanted(true, true, true, false));
        assert!(!wanted(true, true, true, true));
    }

    #[test]
    fn replacement_focus_clears_stale_focus_only_when_neither_window_has_it() {
        assert_eq!(
            focus_after_window_event(false, false),
            (false, false),
            "both unfocused: stale focus clears"
        );
        assert_eq!(
            focus_after_window_event(true, false),
            (true, true),
            "the replacement keeps its focus when the retired window blurs"
        );
        assert_eq!(
            focus_after_window_event(false, true),
            (true, true),
            "the retired window's focus still counts"
        );
        assert_eq!(focus_after_window_event(true, true), (true, true));
    }

    #[test]
    fn retired_blur_preserves_replacement_focus_and_releases_only_when_unfocused() {
        assert_eq!(retired_focus_update(true, false, false, false), (true, true, true));
        assert_eq!(retired_focus_update(false, false, false, false), (false, false, false));
        assert_eq!(retired_focus_update(false, true, false, false), (true, true, true));
        assert_eq!(
            retired_focus_update(true, false, true, false),
            (true, true, false),
            "quit hidden releases the display"
        );
        assert_eq!(
            retired_focus_update(false, false, false, true),
            (false, false, true),
            "an outside window keeps it awake"
        );
    }

    #[test]
    fn startup_without_retired_windows_keeps_the_focus_sentinel() {
        assert_eq!(retired_focus_update_if_present(false, false, true, false, false), None);
        assert_eq!(retired_focus_update_if_present(false, true, true, false, false), None);
    }

    #[test]
    fn late_retired_events_are_ignored_after_the_window_is_gone() {
        let mut present = true;
        assert_eq!(
            retired_focus_update_if_present(present, false, true, false, false),
            Some((true, true, true))
        );
        present = false;
        assert_eq!(retired_focus_update_if_present(present, false, true, false, false), None);
        present = true;
        assert_eq!(
            retired_focus_update_if_present(present, false, false, false, false),
            Some((false, false, false))
        );
    }

    #[test]
    fn retired_ids_do_not_suppress_live_window_events() {
        let retired = [WindowId::from(1), WindowId::from(2)];
        assert!(retired_event_is_filtered(&retired, WindowId::from(1), false));
        assert!(!retired_event_is_filtered(&retired, WindowId::from(1), true));
        assert!(!retired_event_is_filtered(&retired, WindowId::from(3), false));
    }
}
