//! Whether the compositor still shows the viewer's main window, on
//! Wayland: winit tells nothing of it there (`Window::is_minimized` is
//! `None`, no `WindowEvent::Occluded` comes, and winit keeps xdg-shell's
//! `suspended` state to itself), and the mute when minimised
//! (`App::sync_minimized_mute`) and gaming mode's rate out of sight
//! (app/gaming_mode.rs) need it.
//!
//! A compositor does not answer the frame callback of a surface it does not
//! draw (`wl_surface.frame`). The viewer keeps one callback of its own
//! asked of the main window's surface, on a queue of its own on winit's
//! connection (wayland_queue.rs), and asks the next once the compositor
//! answers. The request is pending state of the surface: it reaches the
//! compositor with the surface's next commit, the swapchain's next present;
//! the viewer never commits the surface itself. A callback the compositor
//! has held for `UNANSWERED` makes the window not drawn: minimised, on
//! another workspace, behind a lock screen, or its screen asleep; while the
//! viewer has the focus (its window or one of its windows outside,
//! `App::in_front`) it still counts as shown. The first answer draws it
//! again. A loop that presents nothing hands the compositor no callback,
//! and the window keeps its last state; but one whose presents wait for the
//! compositor (present_gate.rs) says so, and counts as a callback held. A
//! surface never answered yet (the window being mapped, when an answer can
//! take most of a second) is not counted hidden.
//!
//! The compositor is asked nothing while no reader wants the state (the
//! mute when minimised off and gaming mode off): no frame callback, no
//! presentation feedback, no read of the screen's name or state, and the
//! window reads as shown (`WindowHidden::stop`). Started again later, the
//! watch knows nothing of the window, and nothing counts before the
//! compositor's first answer, as for a window being mapped.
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
//! show it for a moment. A compositor that leaves `PENDING` feedback
//! unresolved counts as one without it until it resolves some
//! (`presentation_read`): the answers show the window again, so that a
//! window it shows is not kept muted for want of a word on its updates.
//!
//! Not drawn is not always hidden for the mute: a locked session
//! (session_lock.rs) and a screen asleep or switched off stop the drawing
//! too, and keep the sound. The cause is decided once, when the window
//! stops being drawn (`Episode`): the session locked or the screen off, the
//! sound stays; the screen lit, the window is hidden while the viewer does
//! not have the focus; the screen's state unknown, hidden only when the
//! viewer lost the focus just before (`FOCUS_LOST`), as a minimise or a
//! workspace switch moves the focus first. The focus moving between the
//! main window and a window outside stays the viewer's: it is no loss. A
//! lock or the screen off told soon after (`LATE`) still keeps the sound;
//! once neither holds any more (the screen read lit, for `WAKE` if it read
//! off, and unlocked for `UNANSWERED`), a window still not drawn is hidden,
//! while an unknown reading keeps the sound. The cause is not checked again
//! each frame: a lock would then bring back the sound of a window hidden
//! before it. The screen is the one the window was last drawn on, its state
//! the kernel's connector state (screen_power.rs); where that cannot be
//! read, the focus alone tells.
//!
//! Off Wayland nothing changes: X11, Windows and macOS keep winit's
//! `Window::is_minimized`. The value goes beside winit's
//! `WindowEvent::Occluded` (`App::occluded`), never in its place: a winit
//! that reports it on Wayland changes no consumer. xdg-shell's `suspended`
//! state, which some compositors send for a window they do not show, is
//! not read for that reason: winit keeps it private, and a winit that
//! reports it as `Occluded` (rust-windowing/winit#4709) feeds it in there
//! once released.
//!
//! The decision is built on Linux, and in the tests on every system; off
//! Linux the window's state is winit's alone.

#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
const UNANSWERED: Duration = Duration::from_secs(1);

/// The quicker way to a hidden window, where the compositor tells what it
/// did with each content update (`wp_presentation`): `DISCARDS` updates
/// discarded and none presented since the callback was asked, while the
/// compositor has held the callback for `DISCARDED`. A shown window has its
/// callback answered within a frame; one that presents faster than its
/// screen (Mailbox) has some updates discarded too, but within that frame
/// and with others presented, which the two conditions leave aside.
#[cfg(any(target_os = "linux", test))]
const DISCARDED: Duration = Duration::from_millis(200);
#[cfg(any(target_os = "linux", test))]
const DISCARDS: u16 = 3;

/// How long before the window stops being drawn the viewer may have lost
/// the focus for a screen of unknown state to count as a hide. A hide by a
/// keyboard shortcut moves the focus first: a workspace switch on Hyprland
/// took it about 0.7 s before the window counted as not drawn. 5 s keeps a
/// wide margin over that and over the 1 s of silence of a compositor
/// without presentation feedback, while a screen that goes to sleep after
/// an idle time finds the focus where it has been for minutes.
#[cfg(any(target_os = "linux", test))]
const FOCUS_LOST: Duration = Duration::from_secs(5);

/// How long after the window counts as not drawn a lock, or its screen read
/// off, still keeps the sound. On Hyprland, after the command that turns
/// the screens off, the kernel's connector read off between 0.77 s and
/// 1.02 s and the window counted as not drawn at 1.19 s: the two come
/// within a fraction of a second, in either order on another compositor
/// (one that stops drawing before it turns the screen off), and a screen
/// locker can be told on the session bus after its lock screen is up. 2 s
/// covers several times that gap.
#[cfg(any(target_os = "linux", test))]
const LATE: Duration = Duration::from_secs(2);

/// How long the screen must read lit, after a reading said it off, before a
/// window still not drawn counts as hidden. The kernel reports a connector
/// on as soon as the commit that wakes the screen starts, before its first
/// frame is shown, and a monitor can take seconds to wake: 10 s leaves the
/// compositor that time to draw the window again.
#[cfg(any(target_os = "linux", test))]
const WAKE: Duration = Duration::from_secs(10);

/// How often the screen is read while a lock or the screen off keeps the
/// sound of a window not drawn, past `LATE`: about once a second, a tenth
/// of `WAKE`.
#[cfg(any(target_os = "linux", test))]
const REREAD: Duration = Duration::from_secs(1);

/// How often the screen is read in the `LATE` after the verdict: a screen
/// turned off is seen within 0.1 s, in about 20 reads over the 2 s, where a
/// read each frame would scan the connectors hundreds of times at a high
/// refresh rate.
#[cfg(any(target_os = "linux", test))]
const LATE_REREAD: Duration = Duration::from_millis(100);

/// The renderer reports a present at most one frame late: the render
/// thread hands back the result of the frame before when it takes the next
/// (`Submitted::previous`, aurora-render render_thread.rs, pinned by its
/// test `results_come_back_in_order_one_frame_late`; `Renderer::render_output`
/// in main_thread.rs reports that result), and draws one frame at a time.
/// The first report after the request may be of the frame that left before
/// it, the second is of a frame handed after it, whose commit carried the
/// request; inline (`AURORA_RENDER_THREAD=0`) the reports come sooner, and
/// the clock only starts later than it could.
#[cfg(any(target_os = "linux", test))]
const CARRIED: u8 = 2;

/// What the longest gap between two reports of an image kept
/// (`Watch::unshown`), or since the last one, counts for at most in the
/// clock they run. The compositor may have the callback of the last present
/// alone, not the one asked here, which leaves with the next: answered while
/// the loop stands still, it changes nothing here before the loop runs
/// again, so one stall proves nothing. The reports of a hidden window come
/// once a frame, 50 ms apart (`WAIT`, aurora-render present_gate.rs) or 67
/// at the default background limit: under 100 ms every gap counts whole, and
/// a lower limit finds the window one frame later at most, 2 s at its
/// lowest, 1 frame a second.
#[cfg(any(target_os = "linux", test))]
const STALL_COUNTED: Duration = Duration::from_millis(100);

/// Presentation feedback asked and not resolved at most: a compositor that
/// keeps them unresolved gets no more until it resolves some.
#[cfg(any(target_os = "linux", test))]
const PENDING: usize = 8;

/// Whether presentation feedback decides what shows the window
/// (`Watch::presentation`): the compositor offers it (`bound`), and fewer
/// than `PENDING` are left unresolved (`pending`). With the list full the
/// compositor counts as one without it, and its answers to the callbacks
/// show the window again: a compositor that stops resolving the feedback
/// would otherwise keep a window it shows muted.
#[cfg(any(target_os = "linux", test))]
fn presentation_read(bound: bool, pending: usize) -> bool {
    bound && pending < PENDING
}

/// What the frame callbacks, the presents, the focus and the session's lock
/// say of the main window: the decision, apart from Wayland.
#[derive(Debug, Default)]
#[cfg(any(target_os = "linux", test))]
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
    /// (`wp_presentation`, `presentation_read`): an answer no longer shows
    /// the window, an update presented does.
    presentation: bool,
    /// The viewer had the focus at the last frame: its window or one of its
    /// windows outside (`App::in_front`).
    in_front: bool,
    /// When the viewer last lost the focus.
    focus_lost: Option<Instant>,
    /// The session is locked (session_lock.rs).
    locked: bool,
    /// When the last lock of the session ended.
    unlocked: Option<Instant>,
    /// The window not drawn, since the verdict: its cause.
    episode: Option<Episode>,
    /// What the episode decided at the last frame, for the log.
    told: Option<Told>,
}

/// The window not drawn, from the verdict (the frame it counts as not
/// drawn) until it is drawn again: what it does to the sound, decided once
/// at the verdict, and what may change it.
#[derive(Debug, Clone, Copy)]
#[cfg(any(target_os = "linux", test))]
struct Episode {
    /// The verdict.
    since: Instant,
    sound: Sound,
    /// The session was locked during it.
    locked: bool,
    /// A reading of it said the screen off.
    off: bool,
    /// The last reading of the screen: lit, off or unknown.
    screen: Option<bool>,
    /// Since when the readings have said lit, without a break.
    lit_since: Option<Instant>,
    /// When the screen was last read.
    read: Instant,
}

/// What a window not drawn does to the sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "linux", test))]
enum Sound {
    /// Hidden: the mute when minimised.
    Mutes,
    /// The session locked or the screen off: the sound stays, until
    /// neither holds any more.
    Excused,
    /// The screen's state unknown and the focus not lost just before: the
    /// sound stays until the window is drawn again.
    Kept,
}

/// What an episode decided, for the log (`told_line`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "linux", test))]
enum Told {
    /// At the verdict; `focus`, how long before it the viewer lost the
    /// focus, within `FOCUS_LOST`.
    Verdict {
        sound: Sound,
        screen: Option<bool>,
        locked: bool,
        focus: Option<Duration>,
    },
    /// A lock or the screen off, `after` the verdict, within `LATE`.
    Excused {
        screen: Option<bool>,
        locked: bool,
        after: Duration,
    },
    /// Neither holds any more: hidden. `lit`, how long the screen has read
    /// lit; `unlocked`, since the unlock, after a lock in the episode.
    Rearmed {
        screen: Option<bool>,
        lit: Duration,
        unlocked: Option<Duration>,
    },
}

#[derive(Debug, Clone, Copy)]
#[cfg(any(target_os = "linux", test))]
struct Asked {
    /// When it was asked.
    since: Instant,
    /// The presents reported since it was asked, up to `CARRIED`.
    presents: u8,
    /// Since when the compositor surely has it.
    held: Option<Instant>,
    /// The renderer keeps the window's image: the compositor holds the
    /// callback of the last present.
    kept: Option<Kept>,
    /// `present_stalled` said so.
    stall_told: bool,
    /// Content updates the compositor discarded since it was asked.
    discards: u16,
    /// A content update was presented since it was asked: the window is
    /// drawn, whatever the callback.
    shown: bool,
}

/// The clock of the reports of an image kept (`Watch::unshown`).
#[derive(Debug, Clone, Copy)]
#[cfg(any(target_os = "linux", test))]
struct Kept {
    /// When the first report came, later by what `presented` leaves out.
    first: Instant,
    /// When the last one came, or the present after it.
    last: Instant,
    /// The longest gap between two.
    longest: Duration,
}

#[cfg(any(target_os = "linux", test))]
impl Kept {
    fn longest(&self, now: Instant) -> Duration {
        self.longest.max(now.saturating_duration_since(self.last))
    }

    /// The time counted at `now`: since the first report, the longest gap
    /// for `STALL_COUNTED` at most.
    fn counted(&self, now: Instant) -> Duration {
        let stall = self.longest(now).saturating_sub(STALL_COUNTED);
        now.saturating_duration_since(self.first).saturating_sub(stall)
    }

    /// The image went to the compositor at `now`, which had answered the
    /// present before it: the time since the last report counts for
    /// `STALL_COUNTED` at most, beside the longest gap, as the frame after a
    /// stall can be slow too. The clock goes on: some compositors answer a
    /// hidden window about once a second.
    fn presented(&mut self, now: Instant) {
        self.first += now.saturating_duration_since(self.last).saturating_sub(STALL_COUNTED);
        self.last = now;
    }
}

#[cfg(any(target_os = "linux", test))]
impl Asked {
    /// How long the compositor has left the window's callback unanswered,
    /// at `now`: this one, or the last present's while the renderer keeps
    /// the image.
    fn waited(&self, now: Instant) -> Duration {
        let held = self.held.map_or(Duration::ZERO, |held| now.saturating_duration_since(held));
        held.max(self.kept.map_or(Duration::ZERO, |kept| kept.counted(now)))
    }
}

/// The main window for the two that read it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "linux", test))]
struct State {
    /// Not shown: gaming mode's rate out of sight.
    hidden: bool,
    /// Hidden, from a cause that mutes (`Sound::Mutes`): the mute when
    /// minimised.
    muted: bool,
}

#[cfg(any(target_os = "linux", test))]
impl Episode {
    /// The window stopped being drawn at `now`: `locked`, the session is
    /// locked; `screen`, the window's screen lit, off or unknown;
    /// `focus_lost`, when the viewer last lost the focus.
    fn start(now: Instant, locked: bool, screen: Option<bool>, focus_lost: Option<Instant>) -> (Self, Told) {
        let focus = focus_lost
            .map(|at| now.saturating_duration_since(at))
            .filter(|ago| *ago <= FOCUS_LOST);
        let sound = if locked || screen == Some(false) {
            Sound::Excused
        } else if screen == Some(true) || focus.is_some() {
            Sound::Mutes
        } else {
            Sound::Kept
        };
        let episode = Self {
            since: now,
            sound,
            locked,
            off: screen == Some(false),
            screen,
            lit_since: (screen == Some(true)).then_some(now),
            read: now,
        };
        let told = Told::Verdict {
            sound,
            screen,
            locked,
            focus,
        };
        (episode, told)
    }

    /// Whether the screen is to be read at `now`: once every `LATE_REREAD`
    /// in the `LATE` after the verdict, then once every `REREAD` while the
    /// sound is kept for an excuse that may end; never once the window
    /// mutes past `LATE`, nor for an episode that keeps the sound until the
    /// window is drawn.
    fn wants_screen(&self, now: Instant) -> bool {
        let since_read = now.saturating_duration_since(self.read);
        match self.sound {
            Sound::Kept => false,
            _ if now.saturating_duration_since(self.since) <= LATE => since_read >= LATE_REREAD,
            Sound::Excused => since_read >= REREAD,
            Sound::Mutes => false,
        }
    }

    /// A frame of the episode: `locked`, the session is locked; `unlocked`,
    /// when the last lock ended; `reading`, the screen read this frame.
    fn step(&mut self, now: Instant, locked: bool, unlocked: Option<Instant>, reading: Option<Option<bool>>) -> Option<Told> {
        self.locked |= locked;
        if let Some(screen) = reading {
            self.read = now;
            self.screen = screen;
            self.off |= screen == Some(false);
            if screen == Some(true) {
                self.lit_since.get_or_insert(now);
            } else {
                self.lit_since = None;
            }
        }
        let after = now.saturating_duration_since(self.since);
        match self.sound {
            Sound::Mutes if after <= LATE && (locked || self.screen == Some(false)) => {
                self.sound = Sound::Excused;
                Some(Told::Excused {
                    screen: self.screen,
                    locked,
                    after,
                })
            }
            Sound::Excused if !locked => {
                // (the screen read lit, an unknown reading keeping the sound;
                // after a lock, the time a window in sight takes to be drawn
                // again; after the screen read off, a wake)
                let lit = self.lit_since.map(|since| now.saturating_duration_since(since))?;
                let unlocked = unlocked.map(|at| now.saturating_duration_since(at));
                if (self.locked && unlocked.is_none_or(|since| since < UNANSWERED)) || (self.off && lit < WAKE) {
                    return None;
                }
                self.sound = Sound::Mutes;
                Some(Told::Rearmed {
                    screen: self.screen,
                    lit,
                    unlocked: unlocked.filter(|_| self.locked),
                })
            }
            _ => None,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
impl Watch {
    /// A callback was asked of the window at `now`. (The window's clock
    /// starts with the present that carries it, `presented`; `now` only
    /// tells a present that never comes, `present_stalled`.)
    fn asked(&mut self, now: Instant) {
        self.asked = Some(Asked {
            since: now,
            presents: 0,
            held: None,
            kept: None,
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
            Some(asked)
                if asked.held.is_none()
                    && asked.kept.is_none()
                    && !asked.stall_told
                    && now.saturating_duration_since(asked.since) >= UNANSWERED =>
            {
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
            self.drawn();
        }
        self.drawn_once = true;
    }

    /// The window is drawn: the episode ends.
    fn drawn(&mut self) {
        self.undrawn = false;
        self.episode = None;
    }

    /// Another window (made again after a GPU loss): the callback asked
    /// went with the old one's surface, and nothing is known of the new.
    fn forget(&mut self) {
        self.asked = None;
        self.drawn();
        self.drawn_once = false;
    }

    /// The compositor's word on a content update
    /// (`wp_presentation_feedback`): `presented` to the user, or discarded,
    /// never shown; `current`, the update was sent since the callback now
    /// waiting was asked. An update presented shows the window whichever
    /// callback it followed: its word can come after the answer to that
    /// callback, once the next is asked, and an update older than the
    /// callback waiting was presented before the presents that carry that
    /// callback, so before any verdict on it. Discards count only for the
    /// callback waiting.
    fn feedback(&mut self, presented: bool, current: bool) {
        if presented {
            self.drawn();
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
        if let Some(asked) = &mut self.asked {
            if let Some(kept) = &mut asked.kept {
                kept.presented(now);
            }
            if asked.held.is_none() {
                asked.presents += 1;
                if asked.presents >= CARRIED {
                    asked.held = Some(now);
                }
            }
        }
    }

    /// The renderer keeps the window's image, the compositor holding the
    /// frame callback of the last present (`RenderStats::unshown`,
    /// present_gate.rs): nothing more is presented until it answers, so the
    /// presents that start the clock (`CARRIED`) may never come. These reports
    /// run a clock of their own, from the first one; a stall of the loop
    /// counts for little in it (`STALL_COUNTED`).
    fn unshown(&mut self, now: Instant) {
        if let Some(asked) = &mut self.asked {
            asked.kept = Some(Kept {
                first: asked.kept.map_or(now, |kept| kept.first),
                last: now,
                longest: asked.kept.map_or(Duration::ZERO, |kept| kept.longest(now)),
            });
        }
    }

    /// Once a frame, after the compositor's answers are read: `in_front`,
    /// the viewer has the focus (`App::in_front`: its window or one of its
    /// windows outside); `locked`, the session is locked; `screen`, the
    /// window's screen lit, off or unknown, read only when the episode
    /// needs it (`Episode::wants_screen`).
    fn state(&mut self, now: Instant, in_front: bool, locked: bool, screen: impl FnOnce() -> Option<bool>) -> State {
        if self.drawn_once
            && let Some(asked) = self.asked
            && !asked.shown
        {
            let waited = asked.waited(now);
            if waited >= UNANSWERED || (waited >= DISCARDED && asked.discards >= DISCARDS) {
                self.undrawn = true;
            }
        }
        if self.in_front && !in_front {
            self.focus_lost = Some(now);
        }
        self.in_front = in_front;
        if self.locked && !locked {
            self.unlocked = Some(now);
        }
        self.locked = locked;
        self.told = None;
        if !self.undrawn {
            self.episode = None;
        } else if let Some(episode) = &mut self.episode {
            let reading = episode.wants_screen(now).then(screen);
            self.told = episode.step(now, locked, self.unlocked, reading);
        } else {
            let (episode, told) = Episode::start(now, locked, screen(), self.focus_lost);
            self.episode = Some(episode);
            self.told = Some(told);
        }
        let hidden = self.undrawn && !in_front;
        State {
            hidden,
            muted: hidden && self.episode.is_some_and(|episode| episode.sound == Sound::Mutes),
        }
    }
}

/// The log line of an episode's decision; `output`, the name of the screen
/// the window was last drawn on.
#[cfg(any(target_os = "linux", test))]
fn told_line(told: Told, output: Option<&str>) -> String {
    let output = output.unwrap_or("(unnamed)");
    let screen = |screen: Option<bool>| match screen {
        Some(true) => format!("screen {output} lit (kernel connector state)"),
        Some(false) => format!("screen {output} off (kernel connector state)"),
        None => format!("screen {output} state unknown"),
    };
    let seconds = |duration: Duration| format!("{:.1} s", duration.as_secs_f32());
    match told {
        Told::Verdict {
            sound,
            screen: reading,
            locked,
            focus,
        } => {
            let screen = screen(reading);
            match sound {
                Sound::Excused if locked => format!("window: not drawn; {screen}, session locked: the sound stays"),
                Sound::Excused => format!("window: not drawn; {screen}: the sound stays"),
                Sound::Mutes => match focus.filter(|_| reading.is_none()) {
                    Some(ago) => format!(
                        "window: not drawn; {screen}, the viewer lost the focus {} before: hidden for the mute",
                        seconds(ago)
                    ),
                    None => format!("window: not drawn; {screen}: hidden for the mute"),
                },
                Sound::Kept => format!(
                    "window: not drawn; {screen}, the viewer did not lose the focus in the {} before: the sound stays until the window is drawn again",
                    seconds(FOCUS_LOST)
                ),
            }
        }
        Told::Excused {
            screen: reading,
            locked,
            after,
        } => {
            let cause = if locked { ", session locked" } else { "" };
            format!(
                "window: not drawn; {}{cause} {} later: not hidden for the mute, the sound stays",
                screen(reading),
                seconds(after)
            )
        }
        Told::Rearmed {
            screen: reading,
            lit,
            unlocked,
        } => {
            let unlocked = unlocked.map_or_else(String::new, |since| format!(", unlocked {} ago", seconds(since)));
            format!(
                "window: still not drawn; {} for {}{unlocked}: hidden for the mute",
                screen(reading),
                seconds(lit)
            )
        }
    }
}

/// The main window as the compositor shows it, on Wayland.
#[derive(Default)]
pub(crate) struct WindowHidden {
    #[cfg(target_os = "linux")]
    watch: Watch,
    #[cfg(target_os = "linux")]
    state: State,
    /// A Wayland session, found the first time a reader wanted the state
    /// (`None` before): from then on the state is the compositor's, read as
    /// shown while no reader wants it.
    #[cfg(target_os = "linux")]
    session: Option<bool>,
    /// The compositor's answers, read while a reader wants them.
    #[cfg(target_os = "linux")]
    wayland: Option<imp::Wayland>,
    /// A present was reported since the last feedback was asked.
    #[cfg(target_os = "linux")]
    presented_since: bool,
    /// The name of the screen the window was last drawn on (winit's
    /// `MonitorHandle::name`, the Wayland output's): kept while the window
    /// is not drawn, when the compositor may take it off every screen.
    #[cfg(target_os = "linux")]
    output: Option<String>,
}

impl WindowHidden {
    /// Once a frame, before the window's state is read: on a Wayland
    /// session, while `wanted` (a reader wants the state: the mute when
    /// minimised or gaming mode is on), reads the compositor's answers and
    /// asks the next callback of `window`, the main one; `in_front`, the
    /// viewer has the focus: its window or one of its windows outside
    /// (`App::in_front`); `locked`, the session is locked (session_lock.rs),
    /// `None` while the lock is not read: "Mute when minimized" off, or its
    /// follower not started yet.
    pub fn frame(&mut self, event_loop: &ActiveEventLoop, window: &Window, wanted: bool, in_front: bool, locked: Option<bool>) {
        #[cfg(target_os = "linux")]
        {
            if !wanted {
                if self.wayland.is_some() {
                    self.stop();
                    log::info!(
                        "window: the compositor's frame callbacks no longer read, neither the mute when minimized nor gaming mode is on: shown"
                    );
                }
                return;
            }
            if self.wayland.is_none() && self.session != Some(false) {
                self.wayland = imp::Wayland::new(event_loop);
                self.session = Some(self.wayland.is_some());
                if self.wayland.is_some() {
                    log::info!("window: shown or hidden as the compositor's frame callbacks tell (Wayland)");
                }
            }
            let Some(wayland) = &mut self.wayland else {
                return;
            };
            let undrawn = self.watch.undrawn;
            wayland.frame(window, &mut self.watch, std::mem::take(&mut self.presented_since));
            // (each frame: winit answers from what the compositor already
            // told of the surface and its outputs, two locks and two
            // copies, with no request)
            if !self.watch.undrawn
                && let Some(name) = window.current_monitor().and_then(|monitor| monitor.name())
            {
                self.output = Some(name);
            }
            let now = Instant::now();
            if self.watch.present_stalled(now) {
                log::debug!(
                    "window: a frame callback waits and fewer than two presents were reported in {UNANSWERED:?}: the window keeps its last state"
                );
            }
            let output = self.output.as_deref();
            let state = self
                .watch
                .state(now, in_front, locked.unwrap_or(false), || output.and_then(crate::screen_power::lit));
            if self.watch.undrawn != undrawn {
                if self.watch.undrawn {
                    let (waited, discards) = self
                        .watch
                        .asked
                        .map_or((Duration::ZERO, 0), |asked| (asked.waited(now), asked.discards));
                    log::info!(
                        "window: the compositor stopped drawing the main window (its frame callback unanswered for {waited:?}, {discards} content updates discarded and none presented)"
                    );
                } else {
                    log::info!("window: the compositor draws the main window again");
                }
            }
            if let Some(told) = self.watch.told {
                log::info!("{}", told_line(told, self.output.as_deref()));
            }
            if state != self.state {
                let lock = match locked {
                    Some(locked) => format!("session locked {locked}"),
                    None => "session lock not followed".to_owned(),
                };
                log::info!(
                    "window: hidden {}, for the mute {} (viewer focused {in_front}, {lock})",
                    state.hidden,
                    state.muted
                );
            }
            self.state = state;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (event_loop, window, wanted, in_front, locked);
    }

    /// No reader wants the state any more: the compositor's answers stop
    /// being read (the callback and the feedback asked go with the queue,
    /// `imp::Wayland`'s drop), no screen is named or read, and the window
    /// reads as shown. Started again, the watch knows nothing of the
    /// window: nothing counts before the compositor's first answer.
    #[cfg(target_os = "linux")]
    fn stop(&mut self) {
        self.wayland = None;
        self.watch = Watch::default();
        self.state = State::default();
        self.presented_since = false;
        self.output = None;
    }

    /// The renderer's report of a frame (`RenderStats::presented`): counted
    /// only while the compositor's answers are read.
    pub fn presented(&mut self, presented: bool) {
        #[cfg(target_os = "linux")]
        if presented && self.wayland.is_some() {
            self.watch.presented(Instant::now());
            self.presented_since = true;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = presented;
    }

    /// The renderer's report that it keeps the window's image
    /// (`RenderStats::unshown`): as `presented`, only while the
    /// compositor's answers are read.
    pub fn unshown(&mut self, unshown: bool) {
        #[cfg(target_os = "linux")]
        if unshown && self.wayland.is_some() {
            self.watch.unshown(Instant::now());
        }
        #[cfg(not(target_os = "linux"))]
        let _ = unshown;
    }

    /// A Wayland session, found the first time a reader wanted the state:
    /// the state is the compositor's, shown while no reader wants it.
    #[cfg(target_os = "linux")]
    pub fn on_wayland(&self) -> bool {
        self.session == Some(true)
    }

    /// The main window minimised, as `Window::is_minimized` says it: on
    /// Wayland, not drawn by the compositor while the viewer does not have
    /// the focus; elsewhere winit's answer.
    pub fn minimized(&self, window: &Window) -> Option<bool> {
        #[cfg(target_os = "linux")]
        if self.on_wayland() {
            return Some(self.state.hidden);
        }
        window.is_minimized()
    }

    /// `minimized` for the mute when minimised: on Wayland, only for a
    /// window not drawn from a cause that mutes (`Episode`), not for a
    /// locked session or a screen off at the time.
    pub fn minimized_for_mute(&self, window: &Window) -> Option<bool> {
        #[cfg(target_os = "linux")]
        if self.on_wayland() {
            return Some(self.state.muted);
        }
        window.is_minimized()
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

    use super::{PENDING, Watch, presentation_read};
    use crate::wayland_queue::{Queue, surface};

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
            let presentation = presentation_read(self.seen.presentation.is_some(), self.seen.pending.len());
            if watch.presentation && !presentation {
                log::debug!(
                    "window: {PENDING} presentation feedback left unresolved: the frame callbacks' answers show the window again until the compositor resolves some"
                );
            }
            watch.presentation = presentation;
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

    /// A fixed reading of the window's screen for the tests, in place of
    /// screen_power.rs: lit.
    const LIT: fn() -> Option<bool> = || Some(true);
    /// A fixed reading for the tests: off (asleep, switched off or
    /// unplugged).
    const OFF: fn() -> Option<bool> = || Some(false);
    /// A fixed reading for the tests: unknown (the state could not be read).
    const UNKNOWN: fn() -> Option<bool> = || None;

    /// A window held from `start`, that counts as not drawn at `start` +
    /// `U` + 20 ms, the verdict this returns.
    fn verdict(watch: &mut Watch, start: Instant) -> Instant {
        held(watch, start);
        at(start, U + 20)
    }

    #[test]
    fn a_callback_held_past_the_delay_hides_the_window_until_answered() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(
            !watch.state(at(start, U), false, false, LIT).hidden,
            "the delay counts from the carrying present, not the request"
        );
        let state = watch.state(at(start, U + 20), false, false, LIT);
        assert!(state.hidden && state.muted);
        // the loop keeps presenting: still nothing from the compositor
        watch.presented(at(start, U + 500));
        assert!(watch.state(at(start, U + 1000), false, false, LIT).hidden);
        watch.answered();
        assert_eq!(
            watch.state(at(start, U + 1010), false, false, LIT),
            State::default(),
            "the first answer shows it"
        );
        watch.asked(at(start, U + 1010));
        assert!(
            !watch.state(at(start, 10 * U), false, false, LIT).hidden,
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
            assert!(!watch.state(at(start, frame * 16 + 10), false, false, LIT).hidden);
            watch.answered();
        }
    }

    /// The present gate lets one present go after the last the compositor
    /// showed, then keeps the image: the second report never comes.
    #[test]
    fn an_image_kept_unshown_hides_the_window_whatever_was_presented() {
        let start = Instant::now();
        for presents in 0..=CARRIED {
            let mut watch = drawn();
            watch.asked(start);
            for _ in 0..presents {
                watch.presented(at(start, 10));
            }
            // (a report each frame, 50 ms apart: the clock counts from the
            // first)
            for ms in (60..60 + U).step_by(50) {
                watch.unshown(at(start, ms));
                if presents < CARRIED {
                    assert!(
                        !watch.state(at(start, ms), false, false, LIT).hidden,
                        "{presents} presents, {ms} ms"
                    );
                }
            }
            let state = watch.state(at(start, 60 + U), false, false, LIT);
            assert!(state.hidden && state.muted, "{presents} presents");
            // shown again; the report of the frame before comes after it
            watch.answered();
            watch.asked(at(start, 70 + U));
            watch.unshown(at(start, 70 + U));
            assert!(!watch.state(at(start, 80 + U), false, false, LIT).hidden);
            watch.answered();
            watch.asked(at(start, 90 + U));
            assert!(!watch.state(at(start, 10 * U), false, false, LIT).hidden);
        }
    }

    /// The compositor shows the last present late, by `late` reports of an
    /// image kept, then the loop stands still: the compositor answers that
    /// present meanwhile, but the callback asked here waits for the next.
    /// The frame that carries it may be slow too.
    #[test]
    fn a_stall_after_a_late_present_does_not_hide_the_window() {
        let start = Instant::now();
        for (presents, late, stall, slow) in (0..CARRIED).flat_map(|presents| {
            (1..=5).flat_map(move |late| {
                [U, 2 * U, 60 * U]
                    .into_iter()
                    .flat_map(move |stall| [16, U, 5 * U].map(|slow| (presents, late, stall, slow)))
            })
        }) {
            let mut watch = drawn();
            let shown = |watch: &mut Watch, ms: u64| {
                assert!(
                    !watch.state(at(start, ms), false, false, LIT).hidden,
                    "{presents} presents, {late} reports, stalled {stall} ms, then a frame of {slow} ms: at {ms} ms"
                );
            };
            watch.asked(start);
            for _ in 0..presents {
                watch.presented(at(start, 10));
            }
            let mut now = 10;
            for _ in 0..late {
                now += 50;
                watch.unshown(at(start, now));
                shown(&mut watch, now);
            }
            now += stall;
            shown(&mut watch, now);
            // the report of the frame before the stall, one late
            watch.unshown(at(start, now + 1));
            shown(&mut watch, now + 17);
            // the image goes, with the callback asked here
            now += 17 + slow;
            watch.presented(at(start, now));
            shown(&mut watch, now + 5);
            watch.answered();
            watch.asked(at(start, now + 16));
            shown(&mut watch, now + 16);
        }
    }

    /// Hidden under a low frame limit, one report a frame, each a frame
    /// late: found one frame later at most than where every gap counts
    /// whole, never by one gap between these reports, which may be a stall,
    /// and soon enough after the focus was lost (`FOCUS_LOST`) to mute.
    #[test]
    fn a_hidden_window_is_found_under_a_low_frame_limit() {
        let start = Instant::now();
        for fps in 1..=20 {
            // hidden before the frame that asks is shown, or after
            for presents in [1, 2] {
                let gap = 1010 / fps;
                let mut watch = drawn();
                watch.state(start, true, false, UNKNOWN);
                let found = (0..=40).find_map(|frame| {
                    let now = at(start, 10 + frame * gap);
                    let state = watch.state(now, false, false, UNKNOWN);
                    if frame == presents - 1 {
                        watch.asked(now);
                    }
                    if (1..=presents).contains(&frame) {
                        watch.presented(now);
                    } else if frame > presents {
                        watch.unshown(now);
                    }
                    state.hidden.then_some((frame, state.muted))
                });
                let (frame, muted) = found.expect("hidden");
                let gaps = frame - (presents + 1);
                // (two presents run their own clock, `CARRIED`)
                let least = if presents == 1 { 2 } else { 0 };
                assert!(
                    (least..=U.div_ceil(gap) + 1).contains(&gaps),
                    "{fps} fps, {presents} presents: after {gaps} gaps"
                );
                assert!(muted, "{fps} fps, {presents} presents: the focus lost just before");
            }
        }
    }

    /// Hidden on a compositor that answers about once a second all the same
    /// and lets one present go each time: the answer and the present before
    /// the next callback is asked, which then waits for the present after.
    #[test]
    fn a_hidden_window_let_through_once_a_second_is_found() {
        let start = Instant::now();
        let mut watch = drawn();
        watch.presentation = true;
        watch.asked(start);
        watch.presented(at(start, 10));
        let hidden = (1..=40).map(|report| 10 + report * 50).find(|&ms| {
            let hidden = watch.state(at(start, ms), false, false, LIT).hidden;
            if ms == 1010 {
                watch.presented(at(start, ms));
            } else {
                watch.unshown(at(start, ms));
            }
            hidden
        });
        assert_eq!(hidden, Some(60 + U));
    }

    #[test]
    fn an_image_kept_while_the_window_is_mapped_does_not_hide_it() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.asked(start);
        watch.unshown(at(start, 60));
        assert!(!watch.state(at(start, 2 * U), false, false, LIT).hidden);
    }

    #[test]
    fn a_loop_that_presents_nothing_keeps_the_last_state() {
        let start = Instant::now();
        let mut watch = drawn();
        watch.asked(start);
        assert!(
            !watch.state(at(start, 60 * U), false, false, LIT).hidden,
            "never handed to the compositor"
        );
        // one report: of the frame that left before the request
        watch.presented(at(start, 60 * U + 10));
        assert!(!watch.state(at(start, 120 * U), false, false, LIT).hidden);
        // hidden, then the loop stops presenting: it stays hidden
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(watch.state(at(start, U + 100), false, false, LIT).hidden);
        assert!(watch.state(at(start, 60 * U), false, false, LIT).hidden);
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
        assert!(!watch.state(at(start, U + 1005), false, false, LIT).hidden);
        assert!(watch.state(at(start, 2 * U + 1000), false, false, LIT).hidden);
    }

    #[test]
    fn the_focus_keeps_the_window_shown() {
        // not drawn on a lit screen, the focus in the viewer
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert_eq!(watch.state(at(start, U + 2000), true, false, LIT), State::default());
        let state = watch.state(at(start, U + 2010), false, false, LIT);
        assert!(state.hidden && state.muted, "another program took the focus");
        assert!(!watch.state(at(start, U + 2020), true, false, LIT).hidden, "back in it");
    }

    #[test]
    fn a_window_outside_with_the_focus_is_the_viewer_in_front() {
        // the focus moves from the main window to a window outside
        // (`App::in_front`), then the main window is not drawn (that
        // window covers it): neither hidden nor a focus loss
        let front = crate::outside::in_front;
        let start = Instant::now();
        let mut watch = drawn();
        watch.state(start, front(true, false), false, UNKNOWN);
        watch.state(at(start, 100), front(false, true), false, UNKNOWN);
        let t0 = verdict(&mut watch, at(start, 200));
        assert_eq!(watch.state(t0, front(false, true), false, UNKNOWN), State::default());
        // another program takes the focus: hidden, and the screen's state
        // unknown, the sound stays (the viewer had not lost the focus
        // before the verdict)
        let state = watch.state(at(t0, 1000), front(false, false), false, UNKNOWN);
        assert!(state.hidden && !state.muted);
        // the window outside loses the focus to another program just before
        // the verdict: that is the viewer's loss, and it mutes
        let mut watch = drawn();
        watch.state(start, front(false, true), false, UNKNOWN);
        watch.state(at(start, 100), front(false, false), false, UNKNOWN);
        let t0 = verdict(&mut watch, at(start, 200));
        let state = watch.state(t0, front(false, false), false, UNKNOWN);
        assert!(state.hidden && state.muted);
    }

    #[test]
    fn a_locked_session_hides_without_muting() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        let state = watch.state(at(start, U + 100), false, true, LIT);
        assert!(state.hidden, "gaming mode's rate still follows the window");
        assert!(!state.muted, "the mute waits the lock out");
        // unlocked, the window still unanswered: the mute waits the delay
        // again, by which time a window in sight has had its answer
        let state = watch.state(at(start, 3 * U), false, false, LIT);
        assert!(state.hidden && !state.muted);
        assert!(!watch.state(at(start, 4 * U - 100), false, false, LIT).muted);
        assert!(
            watch.state(at(start, 4 * U), false, false, LIT).muted,
            "on another workspace after the unlock"
        );
        // the answer after an unlock: shown, never muted
        let mut watch = drawn();
        held(&mut watch, start);
        watch.state(at(start, U + 100), false, true, LIT);
        watch.state(at(start, 3 * U), false, false, LIT);
        watch.answered();
        assert_eq!(watch.state(at(start, 3 * U + 16), false, false, LIT), State::default());
        // unlocked with the screen's state unknown: the sound stays
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        watch.state(t0, false, true, UNKNOWN);
        watch.state(at(t0, 500), false, false, UNKNOWN);
        for ms in (600..30_000).step_by(100) {
            assert!(!watch.state(at(t0, ms), false, false, UNKNOWN).muted);
        }
    }

    #[test]
    fn hidden_then_locked_stays_muted() {
        // on another workspace, then the session locks: a lock does not
        // bring the sound back
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        for ms in (100..2000).step_by(100) {
            assert!(watch.state(at(t0, ms), false, false, LIT).muted);
        }
        for ms in (2100..60_000).step_by(100) {
            let state = watch.state(at(t0, ms), false, true, LIT);
            assert!(state.hidden && state.muted, "locked {ms} ms later");
        }
        assert!(watch.state(at(t0, 60_100), false, false, LIT).muted, "and unlocked");
    }

    #[test]
    fn hidden_then_screen_off_stays_muted() {
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        for ms in (100..=2000).step_by(100) {
            assert!(watch.state(at(t0, ms), false, false, LIT).muted);
        }
        for ms in (2100..60_000).step_by(100) {
            assert!(watch.state(at(t0, ms), false, false, OFF).muted, "the screen off {ms} ms later");
        }
    }

    #[test]
    fn a_screen_off_or_unplugged_at_onset_never_mutes() {
        // the screens asleep, the focus lost as they went (another program
        // took it); an unplugged screen reads off too
        let start = Instant::now();
        let mut watch = drawn();
        watch.state(start, true, false, OFF);
        let t0 = verdict(&mut watch, start);
        for ms in (0..120_000).step_by(100) {
            let state = watch.state(at(t0, ms), false, false, OFF);
            assert!(state.hidden && !state.muted, "{ms} ms after");
        }
        // drawn again, then hidden on a lit screen: a new episode mutes
        watch.answered();
        assert_eq!(watch.state(at(t0, 120_000), false, false, LIT), State::default());
        let t1 = verdict(&mut watch, at(t0, 120_000));
        assert!(watch.state(t1, false, false, LIT).muted);
    }

    #[test]
    fn a_late_excuse_unmutes_within_two_seconds_only() {
        let late = LATE.as_millis() as u64;
        let start = Instant::now();
        // the screen read off soon after the verdict
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        assert!(watch.state(at(t0, late - 500), false, false, LIT).muted);
        assert!(!watch.state(at(t0, late - 400), false, false, OFF).muted);
        assert!(!watch.state(at(t0, 30_000), false, false, OFF).muted);
        // a lock told soon after
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        assert!(!watch.state(at(t0, late), false, true, LIT).muted);
        assert!(!watch.state(at(t0, 30_000), false, true, LIT).muted);
        // either, past `LATE`: still muted
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        assert!(watch.state(at(t0, late + 1), false, false, OFF).muted);
        assert!(watch.state(at(t0, late + 2), false, true, OFF).muted);
    }

    #[test]
    fn lit_for_the_wake_after_an_off_episode_mutes() {
        let wake = WAKE.as_millis() as u64;
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        // off for 5 s, then lit: muted once the readings have said lit for
        // `WAKE`, read about once a second
        let mut first = None;
        for ms in (0..40_000).step_by(50) {
            let screen = if ms < 5000 { OFF } else { LIT };
            if watch.state(at(t0, ms), false, false, screen).muted {
                first = Some(ms);
                break;
            }
        }
        let first = first.expect("muted after the wake");
        assert!((5000 + wake..5000 + wake + 1000).contains(&first), "muted at {first} ms");
        // an unknown reading on the way starts the wait again
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        let mut first = None;
        for ms in (0..40_000).step_by(50) {
            let screen = match ms {
                0..5000 => OFF,
                9000..10_000 => UNKNOWN,
                _ => LIT,
            };
            if watch.state(at(t0, ms), false, false, screen).muted {
                first = Some(ms);
                break;
            }
        }
        let first = first.expect("muted after the wake");
        assert!((10_000 + wake..10_000 + wake + 1000).contains(&first), "muted at {first} ms");
    }

    #[test]
    fn an_unknown_screen_mutes_only_after_a_focus_loss() {
        let start = Instant::now();
        let lost = FOCUS_LOST.as_millis() as u64;
        for (before, mutes) in [(700, true), (lost - 100, true), (lost + 100, false)] {
            let mut watch = drawn();
            watch.state(start, true, false, UNKNOWN);
            // the verdict at 10 s, the focus lost `before` ms earlier
            let t0 = verdict(&mut watch, at(start, 10_000 - U - 20));
            assert_eq!(t0, at(start, 10_000));
            watch.state(at(start, 10_000 - before), false, false, UNKNOWN);
            assert_eq!(
                watch.state(t0, false, false, UNKNOWN).muted,
                mutes,
                "the focus lost {before} ms before"
            );
        }
        // never had the focus
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(!watch.state(t0, false, false, UNKNOWN).muted);
    }

    #[test]
    fn an_unknown_episode_never_upgrades() {
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        let state = watch.state(t0, false, false, UNKNOWN);
        assert!(state.hidden && !state.muted);
        // lit, locked and unlocked, the focus lost: the sound stays
        for ms in (100..60_000).step_by(100) {
            let locked = (10_000..20_000).contains(&ms);
            let focused = (30_000..31_000).contains(&ms);
            assert!(!watch.state(at(t0, ms), focused, locked, LIT).muted, "{ms} ms after");
        }
        // until the window is drawn again
        watch.answered();
        watch.state(at(t0, 60_000), false, false, LIT);
        let t1 = verdict(&mut watch, at(t0, 60_000));
        assert!(watch.state(t1, false, false, LIT).muted);
    }

    #[test]
    fn a_lock_episode_rearms_after_the_unlock() {
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(!watch.state(t0, false, true, LIT).muted);
        for ms in (100..5000).step_by(100) {
            assert!(!watch.state(at(t0, ms), false, true, LIT).muted);
        }
        // unlocked at 5 s, still not drawn
        assert!(!watch.state(at(t0, 5000), false, false, LIT).muted);
        assert!(!watch.state(at(t0, 5000 + U - 1), false, false, LIT).muted);
        assert!(watch.state(at(t0, 5000 + U), false, false, LIT).muted, "hidden behind the lock");
        // settled: a lock or the screen off now changes nothing
        assert!(watch.state(at(t0, 30_000), false, true, OFF).muted);
    }

    #[test]
    fn the_screen_is_read_only_while_it_can_change_the_sound() {
        let start = Instant::now();
        let reads = std::cell::Cell::new(0);
        let read = |screen: Option<bool>| {
            let reads = &reads;
            move || {
                reads.set(reads.get() + 1);
                screen
            }
        };
        let late = LATE.as_millis() as u64;
        let quick = LATE_REREAD.as_millis() as u64;
        // muted: once every `LATE_REREAD` in `LATE` (frames every 10 ms),
        // then never
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        for ms in (0..=late).step_by(10) {
            watch.state(at(t0, ms), false, false, read(Some(true)));
        }
        assert_eq!(reads.get(), late / quick + 1);
        for ms in (late + 10..60_000).step_by(10) {
            watch.state(at(t0, ms), false, false, read(Some(true)));
        }
        assert_eq!(reads.get(), late / quick + 1, "none once settled");
        // a screen turned off in `LATE` is seen within `LATE_REREAD`
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        assert!(watch.state(t0, false, false, LIT).muted);
        for ms in (10..1050).step_by(10) {
            assert!(watch.state(at(t0, ms), false, false, LIT).muted);
        }
        let mut seen = None;
        for ms in (1050..=late).step_by(10) {
            if !watch.state(at(t0, ms), false, false, OFF).muted {
                seen = Some(ms);
                break;
            }
        }
        assert_eq!(seen, Some(1100), "off from 1050 ms, read at 1100 ms");
        // excused: about once a second past `LATE`
        reads.set(0);
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        for ms in (0..=late).step_by(10) {
            watch.state(at(t0, ms), false, false, read(Some(false)));
        }
        reads.set(0);
        for ms in (late + 10..late + 10_010).step_by(10) {
            watch.state(at(t0, ms), false, false, read(Some(false)));
        }
        assert_eq!(reads.get(), 10);
        // kept until drawn: read once, at the verdict
        reads.set(0);
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        for ms in (0..60_000).step_by(10) {
            watch.state(at(t0, ms), false, false, read(None));
        }
        assert_eq!(reads.get(), 1);
        // drawn: never
        reads.set(0);
        let mut watch = drawn();
        for frame in 0..1000u64 {
            watch.asked(at(start, frame * 16));
            watch.presented(at(start, frame * 16));
            watch.presented(at(start, frame * 16 + 8));
            watch.state(at(start, frame * 16 + 10), false, false, read(Some(true)));
            watch.answered();
        }
        assert_eq!(reads.get(), 0);
    }

    #[test]
    fn the_log_names_the_screen_and_the_cause() {
        let off = Told::Verdict {
            sound: Sound::Excused,
            screen: Some(false),
            locked: false,
            focus: None,
        };
        assert_eq!(
            told_line(off, Some("DP-3")),
            "window: not drawn; screen DP-3 off (kernel connector state): the sound stays"
        );
        let lit = Told::Verdict {
            sound: Sound::Mutes,
            screen: Some(true),
            locked: false,
            focus: Some(Duration::from_millis(700)),
        };
        assert_eq!(
            told_line(lit, Some("DP-3")),
            "window: not drawn; screen DP-3 lit (kernel connector state): hidden for the mute"
        );
        let focus = Told::Verdict {
            sound: Sound::Mutes,
            screen: None,
            locked: false,
            focus: Some(Duration::from_millis(700)),
        };
        assert_eq!(
            told_line(focus, None),
            "window: not drawn; screen (unnamed) state unknown, the viewer lost the focus 0.7 s before: hidden for the mute"
        );
    }

    #[test]
    fn each_decision_is_told_once() {
        // the frame that decides it, for the log, and none after
        let start = Instant::now();
        let mut watch = drawn();
        let t0 = verdict(&mut watch, start);
        watch.state(t0, false, false, LIT);
        assert!(matches!(watch.told, Some(Told::Verdict { sound: Sound::Mutes, .. })));
        watch.state(at(t0, 100), false, false, LIT);
        assert_eq!(watch.told, None);
        watch.state(at(t0, 200), false, false, OFF);
        assert!(matches!(watch.told, Some(Told::Excused { .. })), "the screen read off");
        watch.state(at(t0, 300), false, false, OFF);
        assert_eq!(watch.told, None);
    }

    #[test]
    fn a_present_that_never_comes_is_told_once() {
        let start = Instant::now();
        let mut watch = drawn();
        watch.asked(start);
        assert!(!watch.present_stalled(at(start, U - 10)));
        assert!(watch.present_stalled(at(start, U)), "the delay with no present");
        assert!(!watch.present_stalled(at(start, 2 * U)), "once for that callback");
        assert!(
            !watch.state(at(start, 2 * U), false, false, LIT).hidden,
            "the window keeps its state"
        );
        // carried, then held: the window's own clock, never a stall
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(!watch.present_stalled(at(start, 10 * U)));
        assert!(watch.state(at(start, 10 * U), false, false, LIT).hidden);
    }

    /// `n` content updates discarded since the callback was asked.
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
        assert!(!watch.state(at(start, 30), false, false, LIT).hidden);
        watch.answered();
        assert_eq!(watch.state(at(start, 36), false, false, LIT), State::default());
    }

    #[test]
    fn discards_over_the_short_delay_hide() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, 3);
        let short = DISCARDED.as_millis() as u64;
        assert!(!watch.state(at(start, 20 + short - 1), false, false, LIT).hidden);
        let state = watch.state(at(start, 20 + short), false, false, LIT);
        assert!(state.hidden && state.muted, "long before the 1 s of silence");
        // the focus and the lock still say no
        assert!(!watch.state(at(start, 20 + short), true, false, LIT).hidden);
        assert!(!watch.state(at(start, 20 + short + 1), false, true, LIT).muted);
    }

    #[test]
    fn one_update_presented_shows_the_window() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, 5);
        assert!(watch.state(at(start, 500), false, false, LIT).hidden);
        watch.feedback(true, true);
        assert_eq!(watch.state(at(start, 501), false, false, LIT), State::default());
        // drawn since the request: neither rule hides it
        discarded(&mut watch, 5);
        assert!(!watch.state(at(start, 5 * U), false, false, LIT).hidden);
    }

    #[test]
    fn a_throttled_answer_does_not_show_the_window() {
        // a window out of sight whose callback the compositor still answers
        // about once a second, every update discarded (Smithay's throttle)
        let start = Instant::now();
        let mut watch = drawn_with_feedback();
        held(&mut watch, start);
        discarded(&mut watch, DISCARDS);
        assert!(watch.state(at(start, 20 + DISCARDED.as_millis() as u64), false, false, LIT).hidden);
        for second in 1..5u64 {
            watch.answered();
            assert!(watch.state(at(start, second * 1000), false, false, LIT).hidden, "an answer alone");
            held(&mut watch, at(start, second * 1000));
            discarded(&mut watch, DISCARDS);
            assert!(watch.state(at(start, second * 1000 + 500), false, false, LIT).hidden);
        }
        // back in sight: the answer, then the word on an update sent before
        // it, once the next callback is asked
        watch.answered();
        assert!(watch.state(at(start, 5000), false, false, LIT).hidden);
        held(&mut watch, at(start, 5000));
        watch.feedback(true, false);
        assert_eq!(watch.state(at(start, 5030), false, false, LIT), State::default());
        // an earlier update discarded counts for nothing
        let mut watch = drawn_with_feedback();
        held(&mut watch, start);
        for _ in 0..10 {
            watch.feedback(false, false);
        }
        assert!(!watch.state(at(start, 500), false, false, LIT).hidden);
    }

    #[test]
    fn feedback_left_unresolved_lets_the_answers_show_the_window() {
        assert!(presentation_read(true, 0));
        assert!(presentation_read(true, PENDING - 1));
        assert!(!presentation_read(true, PENDING), "the list full: as without it");
        assert!(!presentation_read(false, 0));
        // hidden, with feedback: an answer alone keeps it hidden
        let start = Instant::now();
        let mut watch = drawn_with_feedback();
        held(&mut watch, start);
        assert!(watch.state(at(start, U + 20), false, false, LIT).hidden);
        watch.answered();
        assert!(watch.state(at(start, U + 30), false, false, LIT).hidden);
        // back in sight, the compositor resolving none of the feedback: once
        // the list is full, the next answer shows the window
        held(&mut watch, at(start, U + 30));
        watch.presentation = presentation_read(true, PENDING);
        watch.answered();
        assert_eq!(watch.state(at(start, U + 60), false, false, LIT), State::default());
        // some resolved: only a presented update shows it again
        watch.presentation = presentation_read(true, PENDING - 1);
        held(&mut watch, at(start, U + 60));
        assert!(watch.state(at(start, 2 * U + 80), false, false, LIT).hidden);
        watch.answered();
        assert!(watch.state(at(start, 2 * U + 90), false, false, LIT).hidden);
    }

    #[test]
    fn without_presentation_feedback_the_silence_alone_counts() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(!watch.state(at(start, 500), false, false, LIT).hidden);
        assert!(watch.state(at(start, U + 20), false, false, LIT).hidden);
        // fewer discards than needed: the same
        let mut watch = drawn();
        held(&mut watch, start);
        discarded(&mut watch, DISCARDS - 1);
        assert!(!watch.state(at(start, 500), false, false, LIT).hidden);
        assert!(watch.state(at(start, U + 20), false, false, LIT).hidden);
    }

    #[test]
    fn a_window_never_drawn_is_not_hidden() {
        // the window being mapped: the first answer can take most of a
        // second, and none means nothing yet
        let start = Instant::now();
        let mut watch = Watch::default();
        held(&mut watch, start);
        discarded(&mut watch, 10);
        assert!(!watch.state(at(start, 10 * U), false, false, LIT).hidden);
        watch.answered();
        held(&mut watch, at(start, 10 * U));
        assert!(
            watch.state(at(start, 11 * U + 20), false, false, LIT).hidden,
            "drawn once, then not"
        );
        // a new surface starts again
        watch.forget();
        held(&mut watch, at(start, 12 * U));
        assert!(!watch.state(at(start, 20 * U), false, false, LIT).hidden);
    }

    #[test]
    fn another_window_starts_from_nothing() {
        let start = Instant::now();
        let mut watch = drawn();
        held(&mut watch, start);
        assert!(watch.state(at(start, U + 100), false, false, LIT).hidden);
        watch.forget();
        assert_eq!(watch.state(at(start, U + 110), false, false, LIT), State::default());
        watch.asked(at(start, U + 110));
        watch.presented(at(start, U + 120));
        assert!(
            !watch.state(at(start, 10 * U), false, false, LIT).hidden,
            "one present, not yet carried"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stopped_watch_reads_shown_and_starts_again_from_nothing() {
        let start = Instant::now();
        let mut hidden = WindowHidden {
            session: Some(true),
            watch: drawn(),
            ..WindowHidden::default()
        };
        held(&mut hidden.watch, start);
        hidden.state = hidden.watch.state(at(start, U + 20), false, false, LIT);
        assert!(hidden.state.muted);
        // neither the mute nor gaming mode wants it any more
        hidden.stop();
        assert!(hidden.on_wayland(), "still the compositor's view");
        assert_eq!(hidden.state, State::default(), "read as shown");
        hidden.presented(true);
        assert!(!hidden.presented_since, "no present counted while stopped");
        // started again while the window is hidden: no answer comes, and
        // nothing counts before the first
        held(&mut hidden.watch, at(start, 10 * U));
        assert!(!hidden.watch.state(at(start, 20 * U), false, false, LIT).hidden);
        hidden.watch.answered();
        held(&mut hidden.watch, at(start, 20 * U));
        assert!(
            hidden.watch.state(at(start, 21 * U + 20), false, false, LIT).hidden,
            "drawn once since the start, then not"
        );
    }
}
