//! Whether the compositor still shows the viewer's main window, on
//! Wayland: winit tells nothing of it there (`Window::is_minimized` is
//! `None`, no `WindowEvent::Occluded` comes, and winit keeps xdg-shell's
//! `suspended` state to itself), and the mute when minimised
//! (`App::sync_minimized_mute`) and gaming mode's rate out of sight
//! (app/gaming_mode.rs) need it.
//!
//! A compositor does not answer the frame callback of a surface it does
//! not draw (`wl_surface.frame`). The viewer keeps one callback of its own
//! asked of the main window's surface, on a queue of its own on winit's
//! connection (wayland_queue.rs), and asks the next once the compositor
//! answers. The request is pending state of the surface: it reaches the
//! compositor with the surface's next commit, the swapchain's next
//! present; the viewer never commits the surface itself. A callback the
//! compositor has held for `UNANSWERED` makes the window hidden:
//! minimised, on another workspace, or the screens asleep. Screens asleep
//! in front of the viewer are not a hidden window: one that has the
//! keyboard counts as shown. The first answer shows it again. A loop that
//! presents nothing hands the compositor no callback, and the window keeps
//! its last state.
//!
//! A locked session hides every window: the mute waits it out
//! (session_lock.rs), and counts `UNANSWERED` again from the unlock, by
//! which time a window in sight has had its answer.
//!
//! Off Wayland nothing changes: X11, Windows and macOS keep winit's
//! `Window::is_minimized`. The value goes beside winit's
//! `WindowEvent::Occluded` (`App::occluded`), never in its place: a winit
//! that reports it on Wayland changes no consumer. xdg-shell's `suspended`
//! state, which some compositors send for a window they do not show, is
//! not read for that reason: winit keeps it private, and a winit that
//! reports it as `Occluded` (rust-windowing/winit#4709) feeds it in there
//! once released.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

/// How long the compositor may hold the callback without answering before
/// the window counts as hidden: the delay mutter waits before it suspends
/// a window it does not show (`SUSPEND_HIDDEN_TIMEOUT_S`, src/core/window.c)
/// and Chromium's for the same signal (`kFrameCallbackOcclusionTimeout`,
/// ui/ozone/platform/wayland/host/wayland_frame_manager.cc). Gaming mode's
/// slowest loop (2 frames a second) presents several times within it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const UNANSWERED: Duration = Duration::from_secs(3);

/// The renderer reports a present at most one frame late: the render
/// thread hands back the result of the frame before when it takes the next
/// (`Submitted::previous`, aurora-render render_thread.rs, pinned by its
/// test `results_come_back_in_order_one_frame_late`; `Renderer::render_output`
/// in main_thread.rs reports that result), and draws one frame at a time.
/// The first report after the request may be of the frame that left before
/// it, the second is of a frame handed after it, whose commit carried the
/// request; inline (`AURORA_RENDER_THREAD=0`) the reports come sooner, and
/// the clock only starts later than it could.
const CARRIED: u8 = 2;

/// What the frame callbacks, the presents, the keyboard and the session's
/// lock say of the main window: the decision, apart from Wayland.
#[derive(Debug, Default)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Watch {
    /// The callback asked and not answered yet.
    asked: Option<Asked>,
    /// The compositor held a callback for `UNANSWERED`: the window is not
    /// drawn, until it answers one.
    undrawn: bool,
    /// The session is locked (session_lock.rs).
    locked: bool,
    /// When the last lock of the session ended.
    unlocked: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Asked {
    /// When it was asked.
    since: Instant,
    /// The presents reported since it was asked, up to `CARRIED`.
    presents: u8,
    /// Since when the compositor surely has it.
    held: Option<Instant>,
    /// `present_stalled` said so.
    stall_told: bool,
}

/// The main window for the two that read it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct State {
    /// Not shown: gaming mode's rate out of sight.
    hidden: bool,
    /// Hidden, and not for a locked session: the mute when minimised.
    muted: bool,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Watch {
    /// A callback was asked of the window at `now`. (The window's clock
    /// starts with the present that carries it, `presented`; `now` only
    /// tells a present that never comes, `present_stalled`.)
    fn asked(&mut self, now: Instant) {
        self.asked = Some(Asked {
            since: now,
            presents: 0,
            held: None,
            stall_told: false,
        });
    }

    /// True once for a callback asked `UNANSWERED` ago that no present has
    /// carried yet: the loop, or its presents, stalled, and the window
    /// keeps its last state.
    fn present_stalled(&mut self, now: Instant) -> bool {
        match &mut self.asked {
            Some(asked) if asked.held.is_none() && !asked.stall_told && now.saturating_duration_since(asked.since) >= UNANSWERED => {
                asked.stall_told = true;
                true
            }
            _ => false,
        }
    }

    /// The compositor answered the callback: it draws the window.
    fn answered(&mut self) {
        self.asked = None;
        self.undrawn = false;
    }

    /// Another window (made again after a GPU loss): the callback asked
    /// went with the old one's surface, and nothing is known of the new.
    fn forget(&mut self) {
        self.asked = None;
        self.undrawn = false;
    }

    /// A frame reached the window (`RenderStats::presented`).
    fn presented(&mut self, now: Instant) {
        if let Some(asked) = &mut self.asked
            && asked.held.is_none()
        {
            asked.presents += 1;
            if asked.presents >= CARRIED {
                asked.held = Some(now);
            }
        }
    }

    /// Once a frame, after the compositor's answers are read: `focused`,
    /// the window has the keyboard; `locked`, the session is locked.
    fn state(&mut self, now: Instant, focused: bool, locked: bool) -> State {
        if self
            .asked
            .and_then(|asked| asked.held)
            .is_some_and(|held| now.saturating_duration_since(held) >= UNANSWERED)
        {
            self.undrawn = true;
        }
        if self.locked && !locked {
            self.unlocked = Some(now);
        }
        self.locked = locked;
        let hidden = self.undrawn && !focused;
        let after_lock = self.unlocked.is_none_or(|at| now.saturating_duration_since(at) >= UNANSWERED);
        State {
            hidden,
            muted: hidden && !locked && after_lock,
        }
    }
}

/// The main window as the compositor shows it, on Wayland.
#[derive(Default)]
pub(crate) struct WindowHidden {
    watch: Watch,
    state: State,
    /// Wayland was looked for, once.
    #[cfg(target_os = "linux")]
    started: bool,
    #[cfg(target_os = "linux")]
    wayland: Option<imp::Wayland>,
}

impl WindowHidden {
    /// Once a frame, before the window's state is read: on a Wayland
    /// session, reads the compositor's answers and asks the next callback
    /// of `window`, the main one; `focused`, it has the keyboard; `locked`,
    /// the session is locked (session_lock.rs), `None` while the lock is not
    /// read: "Mute when minimized" off, or its follower not started yet.
    pub fn frame(&mut self, event_loop: &ActiveEventLoop, window: &Window, focused: bool, locked: Option<bool>) {
        #[cfg(target_os = "linux")]
        {
            if !std::mem::replace(&mut self.started, true) {
                self.wayland = imp::Wayland::new(event_loop);
                if self.wayland.is_some() {
                    log::info!("window: shown or hidden as the compositor's frame callbacks tell (Wayland)");
                }
            }
            let Some(wayland) = &mut self.wayland else {
                return;
            };
            let undrawn = self.watch.undrawn;
            wayland.frame(window, &mut self.watch);
            let now = Instant::now();
            if self.watch.present_stalled(now) {
                log::debug!(
                    "window: a frame callback waits and fewer than two presents were reported in 3 s: the window keeps its last state"
                );
            }
            let state = self.watch.state(now, focused, locked.unwrap_or(false));
            if self.watch.undrawn != undrawn {
                if self.watch.undrawn {
                    log::info!("window: the compositor stopped drawing the main window (its frame callback unanswered for 3 s)");
                } else {
                    log::info!("window: the compositor draws the main window again");
                }
            }
            if state != self.state {
                let lock = match locked {
                    Some(locked) => format!("session locked {locked}"),
                    None => "session lock not followed".to_owned(),
                };
                log::info!(
                    "window: hidden {}, for the mute {} (keyboard {focused}, {lock})",
                    state.hidden,
                    state.muted
                );
            }
            self.state = state;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (event_loop, window, focused, locked);
    }

    /// The renderer's report of a frame (`RenderStats::presented`).
    pub fn presented(&mut self, presented: bool) {
        if presented {
            self.watch.presented(Instant::now());
        }
    }

    /// The signal is on: a Wayland session, found at the first frame.
    pub fn on_wayland(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.wayland.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// The main window minimised, as `Window::is_minimized` says it: on
    /// Wayland, not drawn by the compositor and not holding the keyboard;
    /// elsewhere winit's answer.
    pub fn minimized(&self, window: &Window) -> Option<bool> {
        if self.on_wayland() {
            Some(self.state.hidden)
        } else {
            window.is_minimized()
        }
    }

    /// `minimized` for the mute when minimised: on Wayland, never for a
    /// locked session.
    pub fn minimized_for_mute(&self, window: &Window) -> Option<bool> {
        if self.on_wayland() {
            Some(self.state.muted)
        } else {
            window.is_minimized()
        }
    }

    /// At exit, with the windows: the queue goes before winit's event loop
    /// (wayland_queue.rs).
    pub fn exit(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.wayland = None;
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use wayland_client::protocol::wl_callback;
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use winit::event_loop::ActiveEventLoop;
    use winit::window::{Window, WindowId};

    use std::time::Instant;

    use super::Watch;
    use crate::wayland_queue::{Queue, surface};

    /// What the compositor told our objects: the callbacks it answered.
    #[derive(Default)]
    struct Seen {
        answered: Vec<wl_callback::WlCallback>,
    }

    pub(super) struct Wayland {
        queue: Queue<Seen>,
        seen: Seen,
        /// The callback asked, and the window it was asked of.
        asked: Option<(WindowId, wl_callback::WlCallback)>,
    }

    impl Wayland {
        pub(super) fn new(event_loop: &ActiveEventLoop) -> Option<Self> {
            Some(Self {
                queue: Queue::new(event_loop)?,
                seen: Seen::default(),
                asked: None,
            })
        }

        pub(super) fn frame(&mut self, window: &Window, watch: &mut Watch) {
            if let Err(e) = self.queue.pump(&mut self.seen) {
                log::debug!("window: an event of the compositor was not read: {e}");
            }
            // (an answer counts only from the callback asked)
            let answered = std::mem::take(&mut self.seen.answered);
            if self.asked.as_ref().is_some_and(|(_, asked)| answered.contains(asked)) {
                self.asked = None;
                watch.answered();
            }
            if self.asked.as_ref().is_some_and(|(id, _)| *id != window.id()) {
                self.forget();
                watch.forget();
            }
            if self.asked.is_some() {
                return;
            }
            // (pending state of the surface: it leaves with the next present)
            let Some(callback) = surface(window)
                .and_then(|s| self.queue.object(s))
                .map(|target| target.frame(&self.queue.handle(), ()))
                .filter(Proxy::is_alive)
            else {
                return;
            };
            self.queue.flush();
            self.asked = Some((window.id(), callback));
            watch.asked(Instant::now());
        }

        /// The callback asked is left: one of a window gone is never
        /// answered, and its object would stay on the queue. Its `done` may
        /// still come: wayland-backend drops the events of an object whose
        /// data `destroy_object` cleared (its `dispatcher_func`), and `frame`
        /// takes an answer only from the callback it asked.
        fn forget(&mut self) {
            if let Some((_, callback)) = self.asked.take()
                && let Err(e) = self.queue.connection().backend().destroy_object(&callback.id())
            {
                log::debug!("window: the frame callback left not destroyed ({e})");
            }
        }
    }

    impl Drop for Wayland {
        fn drop(&mut self) {
            self.forget();
            // (a failed flush is logged there)
            self.queue.flush();
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for Seen {
        fn event(
            seen: &mut Self,
            callback: &wl_callback::WlCallback,
            event: wl_callback::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                seen.answered.push(callback.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// Asked at `start`, then carried by two presents 10 ms apart.
    fn held(watch: &mut Watch, start: Instant) {
        watch.asked(start);
        watch.presented(at(start, 10));
        watch.presented(at(start, 20));
    }

    #[test]
    fn a_callback_held_past_the_delay_hides_the_window_until_answered() {
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        assert!(
            !watch.state(at(start, 3000), false, false).hidden,
            "3 s from the carrying present, not the request"
        );
        let state = watch.state(at(start, 3020), false, false);
        assert!(state.hidden && state.muted);
        // the loop keeps presenting: still nothing from the compositor
        watch.presented(at(start, 3500));
        assert!(watch.state(at(start, 4000), false, false).hidden);
        watch.answered();
        assert_eq!(
            watch.state(at(start, 4010), false, false),
            State::default(),
            "the first answer shows it"
        );
        watch.asked(at(start, 4010));
        assert!(
            !watch.state(at(start, 9000), false, false).hidden,
            "a new callback starts from nothing"
        );
    }

    #[test]
    fn answered_callbacks_keep_the_window_shown() {
        let start = Instant::now();
        let mut watch = Watch::default();
        for frame in 0..1000u64 {
            watch.asked(at(start, frame * 16));
            watch.presented(at(start, frame * 16));
            watch.presented(at(start, frame * 16 + 8));
            assert!(!watch.state(at(start, frame * 16 + 10), false, false).hidden);
            watch.answered();
        }
    }

    #[test]
    fn a_loop_that_presents_nothing_keeps_the_last_state() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.asked(start);
        assert!(
            !watch.state(at(start, 60_000), false, false).hidden,
            "never handed to the compositor"
        );
        // one report: of the frame that left before the request
        watch.presented(at(start, 60_010));
        assert!(!watch.state(at(start, 120_000), false, false).hidden);
        // hidden, then the loop stops presenting: it stays hidden
        let mut watch = Watch::default();
        held(&mut watch, start);
        assert!(watch.state(at(start, 3100), false, false).hidden);
        assert!(watch.state(at(start, 60_000), false, false).hidden);
    }

    #[test]
    fn a_long_frame_is_no_hidden_window() {
        // the request, then a frame of 4 s: the present that carries it
        // comes after the delay, and the compositor has had no time
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.asked(start);
        watch.presented(at(start, 10));
        watch.presented(at(start, 4000));
        assert!(!watch.state(at(start, 4005), false, false).hidden);
        assert!(watch.state(at(start, 7000), false, false).hidden);
    }

    #[test]
    fn the_keyboard_keeps_the_window_shown() {
        // screens asleep in front of the viewer: no answer, the keyboard in it
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        assert_eq!(watch.state(at(start, 5000), true, false), State::default());
        let state = watch.state(at(start, 5010), false, false);
        assert!(state.hidden && state.muted, "another program took the keyboard");
        assert!(!watch.state(at(start, 5020), true, false).hidden, "back in it");
    }

    #[test]
    fn a_locked_session_hides_without_muting() {
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        let state = watch.state(at(start, 3100), false, true);
        assert!(state.hidden, "gaming mode's rate still follows the window");
        assert!(!state.muted, "the mute waits the lock out");
        // unlocked, the window still unanswered: the mute waits the delay
        // again, by which time a window in sight has had its answer
        let state = watch.state(at(start, 10_000), false, false);
        assert!(state.hidden && !state.muted);
        assert!(!watch.state(at(start, 12_900), false, false).muted);
        assert!(
            watch.state(at(start, 13_000), false, false).muted,
            "on another workspace after the unlock"
        );
        // the answer after an unlock: shown, never muted
        let mut watch = Watch::default();
        held(&mut watch, start);
        watch.state(at(start, 3100), false, true);
        watch.state(at(start, 10_000), false, false);
        watch.answered();
        assert_eq!(watch.state(at(start, 10_016), false, false), State::default());
    }

    #[test]
    fn a_present_that_never_comes_is_told_once() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.asked(start);
        assert!(!watch.present_stalled(at(start, 2990)));
        assert!(watch.present_stalled(at(start, 3000)), "3 s with no present");
        assert!(!watch.present_stalled(at(start, 6000)), "once for that callback");
        assert!(!watch.state(at(start, 6000), false, false).hidden, "the window keeps its state");
        // carried, then held: the window's own clock, never a stall
        let mut watch = Watch::default();
        held(&mut watch, start);
        assert!(!watch.present_stalled(at(start, 10_000)));
        assert!(watch.state(at(start, 10_000), false, false).hidden);
    }

    #[test]
    fn another_window_starts_from_nothing() {
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        assert!(watch.state(at(start, 3100), false, false).hidden);
        watch.forget();
        assert_eq!(watch.state(at(start, 3110), false, false), State::default());
        watch.asked(at(start, 3110));
        watch.presented(at(start, 3120));
        assert!(!watch.state(at(start, 9000), false, false).hidden, "one present, not yet carried");
    }
}
