//! The world is not drawn while the screen is off (Preferences › Graphics,
//! on by default): the pause of a window behind on a busy card
//! (busy_pause.rs: empty draw lists, small 3D targets, the textures kept),
//! with the loop at gaming mode's rate out of sight (gaming_mode.rs `cap`,
//! 2 frames a second: the network's events are applied by the frames, and a
//! slower loop would let a busy region's pile up) and its larger share of a
//! frame for them (`event_budget`). In-world media stay loaded and stop
//! drawing. Sound, voice, chat, the network and the notifications go on.
//! No notice and no word in the window title: nobody sees them.
//!
//! It starts `DELAY` after the display reads off (screen_off.rs) and ends
//! with the first reading that says otherwise, unknown included. The state is
//! read at the start of a frame, before the scene is prepared, and every
//! `WAKE_POLL` while the slow loop waits: the first frame after the screen
//! is back draws the world. Never during a photo, a film, a headset's
//! session, a capture or a timed run. None of the reference viewers has it.

use super::*;
use crate::screen_off::{ScreenOff, WAKE_POLL};

/// How long the display is off before the pause: a screen that blinks (a
/// change of mode, a cable) does not start it.
const DELAY: Duration = Duration::from_secs(2);

/// What needs the world drawn whatever the screen.
#[derive(Debug, Default, Clone, Copy)]
struct Needs {
    /// A photo, or another picture of the world, under way or asked.
    photo: bool,
    /// A film recorded or rendered by the Director, or its track playing
    /// (it takes the pictures of its keyframes on the way).
    film: bool,
    headset: bool,
    /// AURORA_CAPTURE or AURORA_PROFILE.
    timed: bool,
}

impl Needs {
    fn any(self) -> bool {
        self.photo || self.film || self.headset || self.timed
    }
}

#[derive(Default)]
pub(super) struct ScreenPause {
    screen: ScreenOff,
    /// Since when the display reads off, with nothing against the pause.
    since: Option<Instant>,
    paused: bool,
    /// AURORA_DEMO_SCREEN_OFF says the state, not the system.
    forced: bool,
    /// A picture of the world asked during a paused frame waits for the
    /// next one, which takes it before any event of the network: the answer
    /// to a logout takes the world away.
    put_off: bool,
}

impl ScreenPause {
    pub(super) fn paused(&self) -> bool {
        self.paused
    }

    /// One frame: `off` the display is off, lit or unknown, `allowed` the
    /// setting is on and nothing needs the world. Returns whether the pause
    /// began or ended.
    fn update(&mut self, now: Instant, off: Option<bool>, allowed: bool) -> bool {
        let was = self.paused;
        if off == Some(true) && allowed {
            let since = *self.since.get_or_insert(now);
            self.paused = now.saturating_duration_since(since) >= DELAY;
        } else {
            self.since = None;
            self.paused = false;
        }
        self.paused != was
    }

    /// Whether this frame leaves the network's events to the next one, for
    /// a picture put off to it. Asked once a frame, and true once.
    pub(super) fn takes_picture_first(&mut self) -> bool {
        std::mem::take(&mut self.put_off)
    }

    /// The frame limiter's wait until `until`, cut short once the display is
    /// back; none before a frame with a picture to take.
    pub(super) fn wait(&mut self, until: Instant) {
        if self.put_off {
            return;
        }
        wait_while(until, || self.forced || self.screen.still_off());
    }
}

/// Sleeps until `until`, or until `off` says no, asked every `WAKE_POLL`.
fn wait_while(until: Instant, mut off: impl FnMut() -> bool) {
    loop {
        let rest = until.saturating_duration_since(Instant::now());
        if rest.is_zero() || !off() {
            return;
        }
        std::thread::sleep(rest.min(WAKE_POLL));
    }
}

/// `AURORA_DEMO_SCREEN_OFF=<frame>[,<end>]`: the display counts as off from
/// that frame (to `<end>`), whatever the real one does.
fn demo_frames() -> Option<(u64, Option<u64>)> {
    static FRAMES: std::sync::OnceLock<Option<(u64, Option<u64>)>> = std::sync::OnceLock::new();
    *FRAMES.get_or_init(|| gaming_mode::parse_demo_frames(&std::env::var("AURORA_DEMO_SCREEN_OFF").ok()?))
}

/// Whether the scenario's display is off at `frame`.
fn demo_off((from, end): (u64, Option<u64>), frame: u64) -> bool {
    frame >= from && end.is_none_or(|end| frame < end)
}

impl App {
    /// A picture of the world is under way or asked: a photo, or the one a
    /// teleport, a logout, the inventory or an abuse report takes.
    fn world_picture_wanted(&self) -> bool {
        self.snapshots.drawing()
            || self.capture_360.capturing()
            || self.want_scene_capture
            || self.scene_capture_pending
            || self.inventory_images.capture.is_some()
            || self.inventory_images.capturing.is_some()
            || self.report_abuse.capture_pending
            || (self.report_abuse.open && self.report_abuse.capture_at.is_some())
    }

    /// Before the scene is prepared, after the network's events: a picture
    /// one of them asked for (a teleport's, of the place it leaves) is of
    /// this very frame, which draws the world, and so is the first frame of
    /// a `headset` whose session began since the frame's start.
    pub(super) fn screen_pause_yields(&mut self, headset: bool) {
        if self.screen_pause.paused && (headset || self.world_picture_wanted()) {
            self.screen_pause.update(Instant::now(), None, false);
            let what = if headset { "the headset" } else { "a picture" };
            log::info!("screen off: the world is drawn again for {what}");
        }
    }

    /// Once a frame, after the pictures of the world were asked of the
    /// renderer: whether one is left for the next frame, the pause having
    /// kept it out of this one.
    pub(super) fn screen_pause_puts_off(&mut self) {
        self.screen_pause.put_off = self.screen_pause.paused && (self.want_scene_capture || self.inventory_images.capture.is_some());
    }

    /// At the start of every frame, after the window's state on Wayland.
    pub(super) fn screen_pause_frame(&mut self) {
        let Some(gfx) = &self.gfx else {
            return;
        };
        let demo = self.demo.then(demo_frames).flatten();
        let needs = Needs {
            photo: self.world_picture_wanted(),
            film: self.director_filming() || self.director_playing(),
            headset: gfx.renderer.vr_engaged(),
            // (the scenario pauses a capture run too, to be seen in it)
            timed: demo.is_none() && (self.capture.is_some() || self.frame_profile.enabled()),
        };
        let wanted = self.settings.screen_off_pause;
        let off = match demo {
            Some(frames) => Some(demo_off(frames, self.frame_count)),
            None => self.screen_pause.screen.read(wanted, &gfx.window, &self.window_hidden),
        };
        self.screen_pause.forced = demo.is_some();
        if self.screen_pause.update(Instant::now(), off, wanted && !needs.any()) {
            if self.screen_pause.paused {
                log::info!("screen off: the world is no longer drawn");
            } else {
                log::info!("screen off: over, the world is drawn again (off {off:?}, needed {needs:?})");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paused_at(start: Instant) -> ScreenPause {
        let mut pause = ScreenPause::default();
        pause.update(start, Some(true), true);
        assert!(pause.update(start + DELAY, Some(true), true));
        assert!(pause.paused());
        pause
    }

    #[test]
    fn the_pause_waits_the_delay_and_ends_at_once() {
        let start = Instant::now();
        let mut pause = ScreenPause::default();
        assert!(!pause.update(start, Some(true), true));
        assert!(!pause.update(start + DELAY - Duration::from_millis(1), Some(true), true));
        assert!(!pause.paused());
        assert!(pause.update(start + DELAY, Some(true), true));
        assert!(pause.paused());
        assert!(pause.update(start + DELAY + Duration::from_millis(1), Some(false), true));
        assert!(!pause.paused(), "the frame that reads it lit draws the world");
    }

    #[test]
    fn a_blink_starts_the_delay_again() {
        let start = Instant::now();
        let mut pause = ScreenPause::default();
        pause.update(start, Some(true), true);
        pause.update(start + DELAY / 2, Some(false), true);
        pause.update(start + DELAY, Some(true), true);
        assert!(!pause.paused());
        pause.update(start + DELAY * 2, Some(true), true);
        assert!(pause.paused());
    }

    #[test]
    fn unknown_never_pauses_and_ends_a_pause() {
        let start = Instant::now();
        let mut pause = ScreenPause::default();
        for s in 0..60 {
            pause.update(start + Duration::from_secs(s), None, true);
            assert!(!pause.paused());
        }
        let mut pause = paused_at(start);
        assert!(pause.update(start + DELAY * 2, None, true));
        assert!(!pause.paused());
    }

    #[test]
    fn what_needs_the_world_keeps_it_drawn() {
        assert!(!Needs::default().any());
        let needs = [
            Needs {
                photo: true,
                ..Default::default()
            },
            Needs {
                film: true,
                ..Default::default()
            },
            Needs {
                headset: true,
                ..Default::default()
            },
            Needs {
                timed: true,
                ..Default::default()
            },
        ];
        let start = Instant::now();
        for need in needs {
            let mut pause = paused_at(start);
            assert!(pause.update(start + DELAY * 2, Some(true), !need.any()), "{need:?}");
            assert!(!pause.paused());
            // and the delay starts again after it
            pause.update(start + DELAY * 3, Some(true), true);
            assert!(!pause.paused());
        }
    }

    #[test]
    fn the_wait_ends_once_the_display_is_back() {
        let start = Instant::now();
        let mut asked = 0;
        wait_while(start + Duration::from_secs(60), || {
            asked += 1;
            asked < 2
        });
        assert_eq!(asked, 2);
        assert!(start.elapsed() < Duration::from_secs(30));
        let until = Instant::now() + Duration::from_millis(5);
        wait_while(until, || true);
        assert!(Instant::now() >= until);
    }

    #[test]
    fn a_picture_put_off_neither_waits_nor_lets_an_event_before_it() {
        let mut pause = ScreenPause {
            forced: true,
            put_off: true,
            ..Default::default()
        };
        let start = Instant::now();
        pause.wait(start + Duration::from_secs(60));
        assert!(start.elapsed() < Duration::from_secs(30));
        assert!(pause.takes_picture_first());
        assert!(!pause.takes_picture_first(), "one frame alone");
    }

    #[test]
    fn the_scenario_s_display_is_off_between_its_frames() {
        assert!(!demo_off((900, Some(1200)), 899));
        assert!(demo_off((900, Some(1200)), 900));
        assert!(!demo_off((900, Some(1200)), 1200));
        assert!(demo_off((900, None), 100_000));
    }
}
