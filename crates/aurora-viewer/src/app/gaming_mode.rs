//! Gaming mode: a toolbar button with which the viewer steps back for a game
//! or another heavy program and stays logged in. The world stops drawing at
//! once (the pause of a window behind on a busy card, busy_pause.rs, without
//! waiting for slow frames: the user said why), the loop runs at
//! `VISIBLE_FPS` while the window can be seen and `HIDDEN_FPS` once it is
//! minimised or covered, and the in-world media stop drawing (Hidden
//! priority, media/update.rs). The weather stops with the drawing: nothing
//! falls, no lightning, no fog, debris nor volumetric clouds, no shadows,
//! and what lies on the ground holds still until the world is drawn again
//! (`FrameParams::scene_paused`, as for every pause of the drawing); its
//! rain, wind and thunder fall silent over the game. The network, the chat,
//! the world's sounds and the notifications go on: with fewer frames, each
//! one may apply more of the network's events (`event_budget`). Back in
//! front, it ends by itself (`gaming_mode_leave_on_focus`), or with the
//! button again. A window of
//! the interface outside the viewer's (outside.rs) does not end it: one
//! answers a message on another screen while the game keeps the card. The
//! world stays paused, and the loop runs at `OUTSIDE_FPS` while such a
//! window has the focus, for the typing. The same rate is used while the
//! pointer is on the interface, a field has the keyboard, or a drag of a
//! window is under way, so moving and typing in the viewer stay smooth
//! without drawing the world again. A headset that
//! presents ends it too: the OpenXR frame waiter paces VR, and a world that
//! stops drawing in front of the eyes is not a pause (busy_pause.rs leaves
//! VR alone the same way). A live recording of the Director is let finish:
//! gaming mode waits for its end, its button lit, and starts then; a message
//! says so.
//!
//! Memory goes back too, so that the game gets it: the textures' video
//! memory a second in, at the next computation of the textures' wants
//! (every 30 frames), every texture to its last level and the avatars'
//! bakes too, which a minimised window keeps (`Textures::set_stepped_back`,
//! #4155; the 3D targets already shrink with the pause; a photo taken then
//! waits for them to load again, `Textures::wants_dropped`), and
//! `RELEASE_AFTER` into it the decoded sounds nothing plays, the pages the
//! allocator holds free and the process's working set (`release_memory`).
//! Everything comes back from the disk cache once it ends, the textures
//! sharpening over a few seconds. Not in the Second Life viewer.

use super::*;
use crate::scene::texture_budget::Film;

/// Frames per second while the window is in sight: the interface over the
/// blurred world still answers a click, slowly.
const VISIBLE_FPS: f32 = 5.0;
/// Frames per second minimised or covered: enough to read the network's
/// news and raise the notifications, nothing is seen.
const HIDDEN_FPS: f32 = 2.0;
/// Frames per second while a window of the interface outside the viewer's
/// has the focus, or while the user is on the interface in the viewer:
/// what one types or moves there shows as it happens. Nothing of the world
/// is drawn: these frames are the interface's alone.
pub(super) const OUTSIDE_FPS: f32 = 30.0;
/// Time a frame may spend applying the network's events (8 ms otherwise,
/// `App::pump_network_events`). At `HIDDEN_FPS` that is 120 ms a second,
/// what the 15 fps background cap gives at 8 ms a frame: a busy region's
/// object updates do not pile up behind the slow loop.
const EVENT_BUDGET: Duration = Duration::from_millis(60);
/// Time into gaming mode before its memory goes back: the textures have
/// started to give theirs, and a press of the button by mistake, undone at
/// once, costs nothing.
const RELEASE_AFTER: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub(super) struct GamingMode {
    pub(super) on: bool,
    /// AURORA_DEMO_GAMING_MODE: the scenario turned it on once.
    demo_done: bool,
    /// AURORA_DEMO_GAMING_MODE's end frame: the scenario turned it off.
    demo_ended: bool,
    /// When the focus coming back ended it (`gaming_mode_leave_on_focus`).
    left_on_focus: Option<Instant>,
    /// When its memory goes back (`RELEASE_AFTER` after it starts), until
    /// it has.
    release_at: Option<Instant>,
}

/// A press of the button this soon after the focus came back is the click
/// that brought the window to front: the focus already ended gaming mode,
/// and the press must not turn it on again. Seen in demo: off then on 17 ms
/// later, a second click needed. The press reaches the toolbar at the next
/// frame, up to 500 ms away at `HIDDEN_FPS`.
const FOCUS_CLICK: Duration = Duration::from_secs(1);

/// Whether a press of the button at `now` is the click that brought the
/// window to front, gaming mode ended by the focus at `left`.
fn focus_click(left: Option<Instant>, now: Instant) -> bool {
    left.is_some_and(|left| now.saturating_duration_since(left) < FOCUS_CLICK)
}

/// The frame limiter's cap (0 = none) under gaming mode: `hidden` the
/// window is minimised or covered, `outside` a window of the interface
/// outside the viewer's has the focus, `ui` the user is on the interface
/// in the viewer (pointer, typing or a drag).
pub(super) fn cap(cap: f32, on: bool, hidden: bool, outside: bool, ui: bool) -> f32 {
    if !on {
        return cap;
    }
    let low = if outside || ui {
        OUTSIDE_FPS
    } else if hidden {
        HIDDEN_FPS
    } else {
        VISIBLE_FPS
    };
    if cap >= 1.0 { cap.min(low) } else { low }
}

/// The time a frame may spend applying the network's events, gaming mode
/// `on` or not; the usual one at `OUTSIDE_FPS` (`outside`, as for `cap`),
/// whose frames are frequent enough and must stay short for the typing.
pub(super) fn event_budget(on: bool, outside: bool) -> Duration {
    if on && !outside { EVENT_BUDGET } else { Duration::from_millis(8) }
}

/// Whether gaming mode, `on` or not, rests the viewer now: not while a live
/// `recording` films the world.
fn rests(on: bool, recording: bool) -> bool {
    on && !recording
}

/// Whether gaming mode, just turned `on` or off, says that it waits: only
/// what a live `recording` holds back does.
fn says_it_waits(on: bool, recording: bool) -> bool {
    on && !rests(on, recording)
}

/// Whether the memory goes back now, due at `at`.
fn due(at: Option<Instant>, now: Instant) -> bool {
    at.is_some_and(|at| now >= at)
}

/// The process's pages leave its working set (Windows `EmptyWorkingSet`):
/// the system can give them to the game, and those the viewer touches
/// again come back as it reads them. The memory stays committed. Nothing
/// elsewhere.
fn trim_working_set() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: the pseudo-handle of the current process is always
        // valid and holds the rights the call needs; it changes no memory
        // of the process, only where its pages are.
        if unsafe { K32EmptyWorkingSet(GetCurrentProcess()) } == 0 {
            log::warn!(
                "gaming mode: the working set could not be trimmed: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

/// `AURORA_DEMO_GAMING_MODE=<frame>[,<end>]`: gaming mode turns on at that
/// frame, as from its button, to see the pause, its notice and its title;
/// with `<end>`, it ends at that frame, to see the world come back.
fn demo_frames() -> Option<(u64, Option<u64>)> {
    static FRAMES: std::sync::OnceLock<Option<(u64, Option<u64>)>> = std::sync::OnceLock::new();
    *FRAMES.get_or_init(|| parse_demo_frames(&std::env::var("AURORA_DEMO_GAMING_MODE").ok()?))
}

fn parse_demo_frames(value: &str) -> Option<(u64, Option<u64>)> {
    let (from, end) = value.split_once(',').map_or((value, None), |(from, end)| (from, Some(end)));
    let from = from.trim().parse().ok()?;
    let end = match end {
        Some(end) => Some(end.trim().parse().ok().filter(|&end| end > from)?),
        None => None,
    };
    Some((from, end))
}

impl App {
    /// The toolbar's Gaming mode button.
    pub(super) fn toggle_gaming_mode(&mut self) {
        let left = self.gaming_mode.left_on_focus.take();
        if !self.gaming_mode.on && focus_click(left, Instant::now()) {
            return;
        }
        self.set_gaming_mode(!self.gaming_mode.on);
    }

    fn set_gaming_mode(&mut self, on: bool) {
        if self.gaming_mode.on == on {
            return;
        }
        self.gaming_mode.on = on;
        self.gaming_mode.release_at = on.then(|| Instant::now() + RELEASE_AFTER);
        log::info!("gaming mode {}", if on { "on" } else { "off" });
        if says_it_waits(on, self.director_film() == Film::Live) {
            self.world.system_message(aurora_i18n::tr!("gaming-mode-after-recording"));
        }
    }

    /// The memory the viewer can do without while gaming mode lasts goes
    /// back to the system, once (see the module).
    fn release_memory(&mut self) {
        let before = crate::sys_probe::process_memory();
        self.scene.sounds.release_idle();
        crate::allocator::collect();
        trim_working_set();
        let after = crate::sys_probe::process_memory();
        if let (Some(b), Some(a)) = (before, after) {
            log::info!(
                "gaming mode: memory given back, working set {} -> {} MB, private {} -> {} MB",
                b.working_set >> 20,
                a.working_set >> 20,
                b.private >> 20,
                a.private >> 20
            );
        }
    }

    /// The window has the focus again.
    pub(super) fn gaming_mode_focused(&mut self) {
        if self.settings.gaming_mode_leave_on_focus && self.gaming_mode.on {
            self.set_gaming_mode(false);
            self.gaming_mode.left_on_focus = Some(Instant::now());
        }
    }

    /// Gaming mode is on and rests the viewer, or waits for the end of a
    /// live recording.
    pub(super) fn gaming_mode_rests(&self) -> bool {
        rests(self.gaming_mode.on, self.director_film() == Film::Live)
    }

    /// The 3D drawing pauses for gaming mode; a photo being taken is
    /// drawn all the same.
    pub(super) fn gaming_mode_pauses(&self) -> bool {
        self.gaming_mode_rests() && !self.snapshots.drawing()
    }

    /// Every frame, after the render: a headset presenting ends gaming mode
    /// (`vr`), then the demo scenario.
    pub(super) fn gaming_mode_frame(&mut self, vr: bool) {
        if vr && self.gaming_mode.on {
            log::info!("gaming mode ends: a headset presents");
            self.set_gaming_mode(false);
            return;
        }
        if due(self.gaming_mode.release_at, Instant::now()) && self.gaming_mode_pauses() {
            self.gaming_mode.release_at = None;
            self.release_memory();
        }
        let Some((from, end)) = self.demo.then(demo_frames).flatten() else {
            return;
        };
        if !self.gaming_mode.demo_done && self.frame_count >= from {
            self.gaming_mode.demo_done = true;
            self.set_gaming_mode(true);
        }
        if self.gaming_mode.demo_done && !self.gaming_mode.demo_ended && end.is_some_and(|end| self.frame_count >= end) {
            self.gaming_mode.demo_ended = true;
            self.set_gaming_mode(false);
        }
    }

    /// The notice over the paused world (busy_pause.rs draws it).
    pub(super) fn gaming_mode_notice(&self) -> &'static str {
        if self.settings.gaming_mode_leave_on_focus {
            aurora_i18n::tr!("gaming-mode-notice")
        } else {
            aurora_i18n::tr!("gaming-mode-notice-button")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaming_mode_waits_for_the_end_of_a_live_recording() {
        assert!(rests(true, false));
        assert!(!rests(true, true));
        assert!(!rests(false, false) && !rests(false, true));
        // its memory goes back once the recording is over, however long ago
        // it was due
        let start = Instant::now();
        let at = Some(start + RELEASE_AFTER);
        let now = start + Duration::from_secs(60);
        assert!(!(due(at, now) && rests(true, true)));
        assert!(due(at, now) && rests(true, false));
    }

    #[test]
    fn gaming_mode_says_that_it_waits_only_when_turned_on_during_a_recording() {
        assert!(says_it_waits(true, true));
        assert!(!says_it_waits(true, false), "it starts at once");
        assert!(!says_it_waits(false, true), "turned off again");
        assert!(!says_it_waits(false, false));
    }

    #[test]
    fn the_demo_turns_it_on_then_off_at_its_frames() {
        assert_eq!(parse_demo_frames("1800"), Some((1800, None)));
        assert_eq!(parse_demo_frames(" 900 , 1400 "), Some((900, Some(1400))));
        assert_eq!(parse_demo_frames("900,900"), None, "an end before it starts is a typo");
        assert_eq!(parse_demo_frames("900,soon"), None);
        assert_eq!(parse_demo_frames("on"), None);
    }

    #[test]
    fn the_memory_goes_back_once_due() {
        let now = Instant::now();
        assert!(!due(None, now), "off, or given back already");
        assert!(!due(Some(now + RELEASE_AFTER), now));
        assert!(due(Some(now + RELEASE_AFTER), now + RELEASE_AFTER));
    }

    #[test]
    fn off_leaves_the_cap_as_it_was() {
        assert_eq!(cap(0.0, false, true, false, false), 0.0);
        assert_eq!(cap(15.0, false, false, false, false), 15.0);
        assert_eq!(cap(120.0, false, false, true, false), 120.0);
        assert_eq!(cap(15.0, false, false, false, true), 15.0, "ui alone does not change an off cap");
    }

    /// Answering a message in a window outside the viewer's, on another
    /// screen, leaves gaming mode on: the loop only runs fast enough for
    /// the typing, whether the viewer's own window is in sight or not.
    #[test]
    fn a_window_outside_with_the_focus_is_typed_in_smoothly() {
        assert_eq!(cap(0.0, true, false, true, false), OUTSIDE_FPS);
        assert_eq!(cap(120.0, true, true, true, false), OUTSIDE_FPS);
        assert_eq!(cap(10.0, true, false, true, false), 10.0, "a lower cap of the user stays");
        // short frames then, as outside gaming mode
        assert_eq!(event_budget(true, true), event_budget(false, false));
        let per_second = |budget: Duration, fps: f32| budget.as_secs_f32() * fps;
        assert!(per_second(event_budget(true, true), OUTSIDE_FPS) >= per_second(event_budget(false, false), 15.0));
    }

    /// Moving or typing in the viewer's own interface while gaming mode is
    /// on uses the same rate as a window outside: the world stays paused.
    #[test]
    fn the_interface_in_the_viewer_is_moved_smoothly() {
        assert_eq!(cap(0.0, true, false, false, true), OUTSIDE_FPS);
        assert_eq!(cap(120.0, true, true, false, true), OUTSIDE_FPS, "ui wins over hidden");
        assert_eq!(cap(10.0, true, false, false, true), 10.0, "a lower cap of the user stays");
        assert_eq!(cap(120.0, true, false, false, false), VISIBLE_FPS, "idle stays slow");
    }

    #[test]
    fn on_crawls_and_slower_out_of_sight() {
        assert_eq!(
            cap(0.0, true, false, false, false),
            VISIBLE_FPS,
            "no cap at all becomes the visible one"
        );
        assert_eq!(cap(120.0, true, false, false, false), VISIBLE_FPS);
        assert_eq!(cap(120.0, true, true, false, false), HIDDEN_FPS);
        assert_eq!(cap(1.0, true, false, false, false), 1.0, "a lower cap of the user stays");
    }

    #[test]
    fn the_click_that_brings_the_window_back_does_not_turn_it_on_again() {
        let left = Instant::now();
        assert!(focus_click(Some(left), left + Duration::from_millis(17)));
        assert!(focus_click(Some(left), left + Duration::from_millis(500)), "next frame at 2 fps");
        assert!(!focus_click(Some(left), left + FOCUS_CLICK), "a later press is the user's");
        assert!(!focus_click(None, left), "not ended by the focus");
    }

    #[test]
    fn the_slow_loop_applies_as_many_events_a_second_as_the_background_cap() {
        assert_eq!(event_budget(false, false), Duration::from_millis(8));
        let per_second = |budget: Duration, fps: f32| budget.as_secs_f32() * fps;
        let background = per_second(event_budget(false, false), 15.0);
        assert!(per_second(event_budget(true, false), HIDDEN_FPS) >= background - 1e-6);
        assert!(per_second(event_budget(true, false), VISIBLE_FPS) >= background);
    }
}
