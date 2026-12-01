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
//! its last state. A surface never answered yet (the window being mapped,
//! when an answer can take most of a second) is not counted hidden.
//!
//! Where the compositor offers presentation feedback (`wp_presentation`),
//! the viewer also asks it, after each present, what became of the content
//! update the next present carries: presented to the user, or discarded,
//! never shown. Updates discarded one after the other, none presented,
//! while the callback waits, hide the window sooner than the silence
//! (`DISCARDED`, `DISCARDS`). Without it, the silence alone counts. With
//! it, only an update presented shows the window again, not an answer:
//! some compositors answer the callbacks of a window they do not show about
//! once a second (Smithay's throttle for windows out of sight, in
//! cosmic-comp; the fallback timer of niri 26.04), and each answer would
//! show it for a moment.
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
/// the window counts as hidden. A frame callback is normally answered
/// within a frame of the present that carried it; 1 s stays clear of the
/// slowest answer seen for a shown window (about 0.7 s while the window
/// first appears), and the window counts as hidden about a second after it
/// leaves the screen. Gaming mode's slowest loop (2 frames a second) still
/// runs two frames within it after the present that starts the clock
/// (`CARRIED`), and each frame reads the compositor's answers first.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const UNANSWERED: Duration = Duration::from_secs(1);

/// The quicker way to a hidden window, where the compositor tells what it
/// did with each content update (`wp_presentation`): `DISCARDS` updates
/// discarded and none presented since the callback was asked, while the
/// compositor has held the callback for `DISCARDED`. A shown window has its
/// callback answered within a frame; one that presents faster than its
/// screen (Mailbox) has some updates discarded too, but within that frame
/// and with others presented, which the two conditions leave aside.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const DISCARDED: Duration = Duration::from_millis(200);
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const DISCARDS: u16 = 3;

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
    /// The compositor answered a callback of this surface once: before
    /// that, while the window is mapped, a slow answer says nothing.
    drawn_once: bool,
    /// The compositor tells what it did with each content update
    /// (`wp_presentation`): an answer no longer shows the window, an
    /// update presented does.
    presentation: bool,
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
    /// Content updates the compositor discarded since it was asked.
    discards: u16,
    /// A content update was presented since it was asked: the window is
    /// drawn, whatever the callback.
    shown: bool,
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
            discards: 0,
            shown: false,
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

    /// The compositor answered the callback: the next can be asked. It
    /// draws the window, unless it reports its content updates: then only
    /// an update presented says so (`feedback`).
    fn answered(&mut self) {
        self.asked = None;
        if !self.presentation {
            self.undrawn = false;
        }
        self.drawn_once = true;
    }

    /// Another window (made again after a GPU loss): the callback asked
    /// went with the old one's surface, and nothing is known of the new.
    fn forget(&mut self) {
        self.asked = None;
        self.undrawn = false;
        self.drawn_once = false;
    }

    /// The compositor's word on a content update
    /// (`wp_presentation_feedback`): `presented` to the user, or discarded,
    /// never shown; `current`, the update was sent since the callback asked
    /// was. An update presented shows the window whichever callback it
    /// followed: its word can come after the answer to that callback, once
    /// the next is asked, and an update older than the callback asked was
    /// presented before the presents that carry it, so before any verdict
    /// on it. Discards count only for the callback asked.
    fn feedback(&mut self, presented: bool, current: bool) {
        if presented {
            self.undrawn = false;
        }
        let Some(asked) = self.asked.as_mut().filter(|_| current) else {
            return;
        };
        if presented {
            asked.shown = true;
        } else {
            asked.discards = asked.discards.saturating_add(1);
        }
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
        if self.drawn_once
            && let Some(asked) = self.asked
            && let Some(held) = asked.held
            && !asked.shown
        {
            let waited = now.saturating_duration_since(held);
            if waited >= UNANSWERED || (waited >= DISCARDED && asked.discards >= DISCARDS) {
                self.undrawn = true;
            }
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
    /// A present was reported since the last feedback was asked.
    #[cfg(target_os = "linux")]
    presented_since: bool,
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
            wayland.frame(window, &mut self.watch, std::mem::take(&mut self.presented_since));
            let now = Instant::now();
            if self.watch.present_stalled(now) {
                log::debug!(
                    "window: a frame callback waits and fewer than two presents were reported in {UNANSWERED:?}: the window keeps its last state"
                );
            }
            let state = self.watch.state(now, focused, locked.unwrap_or(false));
            if self.watch.undrawn != undrawn {
                if self.watch.undrawn {
                    let (waited, discards) = self.watch.asked.map_or((Duration::ZERO, 0), |asked| {
                        (
                            asked.held.map_or(Duration::ZERO, |held| now.saturating_duration_since(held)),
                            asked.discards,
                        )
                    });
                    log::info!(
                        "window: the compositor stopped drawing the main window (its frame callback unanswered for {waited:?}, {discards} content updates discarded and none presented)"
                    );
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
            #[cfg(target_os = "linux")]
            {
                self.presented_since = true;
            }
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
    use wayland_client::protocol::{wl_callback, wl_registry};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
    use winit::event_loop::ActiveEventLoop;
    use winit::window::{Window, WindowId};

    use std::time::Instant;

    use super::Watch;
    use crate::wayland_queue::{Queue, surface};

    /// Feedback asked and not resolved at most: a compositor that keeps
    /// them unresolved gets no more until it resolves some.
    const PENDING: usize = 8;

    /// What the compositor told our objects.
    #[derive(Default)]
    struct Seen {
        /// The callbacks it answered.
        answered: Vec<wl_callback::WlCallback>,
        registry: Option<wl_registry::WlRegistry>,
        /// Its presentation feedback (`wp_presentation`), when it has it.
        presentation: Option<wp_presentation::WpPresentation>,
        /// The feedback asked and not resolved yet.
        pending: Vec<wp_presentation_feedback::WpPresentationFeedback>,
        /// What became of the content updates: the callback asked when
        /// their feedback was (its number), and presented or discarded.
        updates: Vec<(u64, bool)>,
    }

    pub(super) struct Wayland {
        queue: Queue<Seen>,
        seen: Seen,
        /// The callback asked, and the window it was asked of.
        asked: Option<(WindowId, wl_callback::WlCallback)>,
        /// The number of the last callback asked.
        request: u64,
    }

    impl Wayland {
        pub(super) fn new(event_loop: &ActiveEventLoop) -> Option<Self> {
            let queue = Queue::new(event_loop)?;
            let registry = queue.connection().display().get_registry(&queue.handle(), ());
            queue.flush();
            Some(Self {
                queue,
                seen: Seen {
                    registry: Some(registry),
                    ..Seen::default()
                },
                asked: None,
                request: 0,
            })
        }

        /// `feedback`: a present was reported since feedback was last
        /// asked, so the next present carries a content update of its own.
        pub(super) fn frame(&mut self, window: &Window, watch: &mut Watch, feedback: bool) {
            if let Err(e) = self.queue.pump(&mut self.seen) {
                log::debug!("window: an event of the compositor was not read: {e}");
            }
            watch.presentation = self.seen.presentation.is_some();
            // (the feedback of the callback asked counts, before its answer;
            // an earlier one only when presented)
            for (request, presented) in std::mem::take(&mut self.seen.updates) {
                watch.feedback(presented, self.asked.is_some() && request == self.request);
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
            let Some(target) = surface(window).and_then(|s| self.queue.object(s)) else {
                return;
            };
            // (pending state of the surface, both: they leave with the next
            // present)
            let mut sent = false;
            if self.asked.is_none() {
                let callback = target.frame(&self.queue.handle(), ());
                if !callback.is_alive() {
                    return;
                }
                self.asked = Some((window.id(), callback));
                self.request += 1;
                watch.asked(Instant::now());
                sent = true;
            }
            if feedback
                && self.seen.pending.len() < PENDING
                && let Some(presentation) = &self.seen.presentation
            {
                let update = presentation.feedback(&target, &self.queue.handle(), self.request);
                if update.is_alive() {
                    self.seen.pending.push(update);
                    sent = true;
                }
            }
            if sent {
                self.queue.flush();
            }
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
            // (feedback and the registry have no destructor request: they
            // leave the queue on our side)
            let backend = self.queue.connection().backend();
            let left = self.seen.pending.drain(..).map(|feedback| feedback.id());
            for id in left.chain(self.seen.registry.take().map(|registry| registry.id())) {
                if let Err(e) = backend.destroy_object(&id) {
                    log::debug!("window: a protocol object left not destroyed ({e})");
                }
            }
            if let Some(presentation) = self.seen.presentation.take() {
                presentation.destroy();
            }
            // (a failed flush is logged there)
            self.queue.flush();
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for Seen {
        fn event(
            seen: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            queue: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { name, interface, .. } = event
                && interface == wp_presentation::WpPresentation::interface().name
                && seen.presentation.is_none()
            {
                seen.presentation = Some(registry.bind(name, 1, queue, ()));
                log::info!("window: the compositor's presentation feedback is read too (wp_presentation)");
            }
        }
    }

    impl Dispatch<wp_presentation::WpPresentation, ()> for Seen {
        fn event(
            _: &mut Self,
            _: &wp_presentation::WpPresentation,
            _: wp_presentation::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            // (its clock: the timestamps are not read)
        }
    }

    impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, u64> for Seen {
        fn event(
            seen: &mut Self,
            feedback: &wp_presentation_feedback::WpPresentationFeedback,
            event: wp_presentation_feedback::Event,
            request: &u64,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let presented = match event {
                wp_presentation_feedback::Event::Presented { .. } => true,
                wp_presentation_feedback::Event::Discarded => false,
                // (the output it was synchronized to; presented follows)
                _ => return,
            };
            // (both end the object)
            seen.pending.retain(|pending| pending != feedback);
            seen.updates.push((*request, presented));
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

    /// `UNANSWERED` in milliseconds.
    const U: u64 = UNANSWERED.as_millis() as u64;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// A window the compositor has drawn once.
    fn drawn() -> Watch {
        let mut watch = Watch::default();
        watch.answered();
        watch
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
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(
            !watch.state(at(start, U), false, false).hidden,
            "the delay counts from the carrying present, not the request"
        );
        let state = watch.state(at(start, U + 20), false, false);
        assert!(state.hidden && state.muted);
        // the loop keeps presenting: still nothing from the compositor
        watch.presented(at(start, U + 500));
        assert!(watch.state(at(start, U + 1000), false, false).hidden);
        watch.answered();
        assert_eq!(
            watch.state(at(start, U + 1010), false, false),
            State::default(),
            "the first answer shows it"
        );
        watch.asked(at(start, U + 1010));
        assert!(
            !watch.state(at(start, 10 * U), false, false).hidden,
            "a new callback starts from nothing"
        );
    }

    #[test]
    fn answered_callbacks_keep_the_window_shown() {
        let start = Instant::now();
        let mut watch = drawn();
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
        let mut watch = drawn();
        watch.asked(start);
        assert!(
            !watch.state(at(start, 60 * U), false, false).hidden,
            "never handed to the compositor"
        );
        // one report: of the frame that left before the request
        watch.presented(at(start, 60 * U + 10));
        assert!(!watch.state(at(start, 120 * U), false, false).hidden);
        // hidden, then the loop stops presenting: it stays hidden
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(watch.state(at(start, U + 100), false, false).hidden);
        assert!(watch.state(at(start, 60 * U), false, false).hidden);
    }

    #[test]
    fn a_long_frame_is_no_hidden_window() {
        // the request, then a frame longer than the delay: the present that
        // carries it comes after the delay, and the compositor has had no
        // time
        let start = Instant::now();
        let mut watch = drawn();
        watch.asked(start);
        watch.presented(at(start, 10));
        watch.presented(at(start, U + 1000));
        assert!(!watch.state(at(start, U + 1005), false, false).hidden);
        assert!(watch.state(at(start, 2 * U + 1000), false, false).hidden);
    }

    #[test]
    fn the_keyboard_keeps_the_window_shown() {
        // screens asleep in front of the viewer: no answer, the keyboard in it
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert_eq!(watch.state(at(start, U + 2000), true, false), State::default());
        let state = watch.state(at(start, U + 2010), false, false);
        assert!(state.hidden && state.muted, "another program took the keyboard");
        assert!(!watch.state(at(start, U + 2020), true, false).hidden, "back in it");
    }

    #[test]
    fn a_locked_session_hides_without_muting() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        let state = watch.state(at(start, U + 100), false, true);
        assert!(state.hidden, "gaming mode's rate still follows the window");
        assert!(!state.muted, "the mute waits the lock out");
        // unlocked, the window still unanswered: the mute waits the delay
        // again, by which time a window in sight has had its answer
        let state = watch.state(at(start, 3 * U), false, false);
        assert!(state.hidden && !state.muted);
        assert!(!watch.state(at(start, 4 * U - 100), false, false).muted);
        assert!(
            watch.state(at(start, 4 * U), false, false).muted,
            "on another workspace after the unlock"
        );
        // the answer after an unlock: shown, never muted
        let mut watch = drawn();
        held(&mut watch, start);
        watch.state(at(start, U + 100), false, true);
        watch.state(at(start, 3 * U), false, false);
        watch.answered();
        assert_eq!(watch.state(at(start, 3 * U + 16), false, false), State::default());
    }

    #[test]
    fn a_present_that_never_comes_is_told_once() {
        let start = Instant::now();
        let mut watch = drawn();
        watch.asked(start);
        assert!(!watch.present_stalled(at(start, U - 10)));
        assert!(watch.present_stalled(at(start, U)), "the delay with no present");
        assert!(!watch.present_stalled(at(start, 2 * U)), "once for that callback");
        assert!(!watch.state(at(start, 2 * U), false, false).hidden, "the window keeps its state");
        // carried, then held: the window's own clock, never a stall
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(!watch.present_stalled(at(start, 10 * U)));
        assert!(watch.state(at(start, 10 * U), false, false).hidden);
    }

    /// `n` content updates discarded since the callback asked was.
    fn discarded(watch: &mut Watch, n: u16) {
        for _ in 0..n {
            watch.feedback(false, true);
        }
    }

    /// A window the compositor has drawn once, and that reports what it
    /// does with each content update (`wp_presentation`).
    fn drawn_with_feedback() -> Watch {
        let mut watch = drawn();
        watch.presentation = true;
        watch
    }

    #[test]
    fn discards_within_a_frame_do_not_hide() {
        // a shown window in Mailbox: updates discarded, the callback answered
        // within a frame
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, 3);
        assert!(!watch.state(at(start, 30), false, false).hidden);
        watch.answered();
        assert_eq!(watch.state(at(start, 36), false, false), State::default());
    }

    #[test]
    fn discards_over_the_short_delay_hide() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, 3);
        let short = DISCARDED.as_millis() as u64;
        assert!(!watch.state(at(start, 20 + short - 1), false, false).hidden);
        let state = watch.state(at(start, 20 + short), false, false);
        assert!(state.hidden && state.muted, "long before the 1 s of silence");
        // the keyboard and the lock still say no
        assert!(!watch.state(at(start, 20 + short), true, false).hidden);
        assert!(!watch.state(at(start, 20 + short + 1), false, true).muted);
    }

    #[test]
    fn one_update_presented_shows_the_window() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, 5);
        assert!(watch.state(at(start, 500), false, false).hidden);
        watch.feedback(true, true);
        assert_eq!(watch.state(at(start, 501), false, false), State::default());
        // drawn since the request: neither rule hides it
        discarded(&mut watch, 5);
        assert!(!watch.state(at(start, 5 * U), false, false).hidden);
    }

    #[test]
    fn a_throttled_answer_does_not_show_the_window() {
        // a window out of sight whose callback the compositor still answers
        // about once a second, every update discarded (Smithay's throttle)
        let start = Instant::now();
        let mut watch = drawn_with_feedback();
        held(&mut watch, start);
        discarded(&mut watch, DISCARDS);
        assert!(watch.state(at(start, 20 + DISCARDED.as_millis() as u64), false, false).hidden);
        for second in 1..5u64 {
            watch.answered();
            assert!(watch.state(at(start, second * 1000), false, false).hidden, "an answer alone");
            held(&mut watch, at(start, second * 1000));
            discarded(&mut watch, DISCARDS);
            assert!(watch.state(at(start, second * 1000 + 500), false, false).hidden);
        }
        // back in sight: the answer, then the word on an update sent before
        // it, once the next callback is asked
        watch.answered();
        assert!(watch.state(at(start, 5000), false, false).hidden);
        held(&mut watch, at(start, 5000));
        watch.feedback(true, false);
        assert_eq!(watch.state(at(start, 5030), false, false), State::default());
        // an earlier update discarded counts for nothing
        let mut watch = drawn_with_feedback();
        held(&mut watch, start);
        for _ in 0..10 {
            watch.feedback(false, false);
        }
        assert!(!watch.state(at(start, 500), false, false).hidden);
    }

    #[test]
    fn without_presentation_feedback_the_silence_alone_counts() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(!watch.state(at(start, 500), false, false).hidden);
        assert!(watch.state(at(start, U + 20), false, false).hidden);
        // fewer discards than needed: the same
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, DISCARDS - 1);
        assert!(!watch.state(at(start, 500), false, false).hidden);
        assert!(watch.state(at(start, U + 20), false, false).hidden);
    }

    #[test]
    fn a_window_never_drawn_is_not_hidden() {
        // the window being mapped: the first answer can take most of a
        // second, and none means nothing yet
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        discarded(&mut watch, 10);
        assert!(!watch.state(at(start, 10 * U), false, false).hidden);
        watch.answered();
        held(&mut watch, at(start, 10 * U));
        assert!(watch.state(at(start, 11 * U + 20), false, false).hidden, "drawn once, then not");
        // a new surface starts again
        watch.forget();
        held(&mut watch, at(start, 12 * U));
        assert!(!watch.state(at(start, 20 * U), false, false).hidden);
    }

    #[test]
    fn another_window_starts_from_nothing() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(watch.state(at(start, U + 100), false, false).hidden);
        watch.forget();
        assert_eq!(watch.state(at(start, U + 110), false, false), State::default());
        watch.asked(at(start, U + 110));
        watch.presented(at(start, U + 120));
        assert!(!watch.state(at(start, 10 * U), false, false).hidden, "one present, not yet carried");
    }
}
