//! The time that the main thread gives a frame to what has just come: to the
//! first look at each new object, and to what the jobs have made for it.
//!
//! It is a twentieth of the frame (`textures::frame_share`): the few objects
//! that come now and then never make one longer. A place that one arrives in
//! has them by the thousand. In December 2026, on an old PC whose card takes 90 ms a
//! frame, twelve thousand objects that were known five seconds after the
//! arrival still waited forty seconds later, for 3 ms a frame, while the main
//! thread slept 30 to 65 ms of each frame for the card.
//!
//! So a crowd has three quarters of what the main thread sleeps, which makes no
//! frame longer (`Renderer::spare_time`), and for the first seconds in a place
//! three quarters of what a frame lacks to last a sixtieth of a second. (The last
//! quarter is for the frames that are not like the ones before.)
//!
//! `AURORA_ARRIVAL_SHARE=0` takes these three quarters away.

use std::time::{Duration, Instant};

/// More than this many wait: a crowd.
const CROWD: usize = 100;
/// The most that it has of a frame.
const MOST: Duration = Duration::from_millis(30);
/// How long one is said to arrive.
const ARRIVES: Duration = Duration::from_secs(5);
/// What a frame may last then, and while a loading or a teleport screen hides
/// the world.
const SMOOTH: f32 = 1.0 / 60.0;
const HIDDEN: f32 = 1.0 / 30.0;
/// The objects have at least this much while the world is hidden.
const HIDDEN_OBJECTS: Duration = Duration::from_millis(8);

/// The frame that begins.
pub struct Frame {
    /// Its twentieth.
    pub usual: Duration,
    /// How many objects wait, and how many results of the jobs.
    pub waiting: usize,
    /// A loading or a teleport screen hides the world.
    pub hidden: bool,
    /// The rate of the screen, when the frames wait for it.
    pub screen: Option<f32>,
    /// A headset asks for its frames in time.
    pub headset: bool,
    pub now: Instant,
}

pub struct ArrivalShare {
    on: bool,
    arrived: Option<Instant>,
    /// What the main thread could have given in the frame before the last one.
    before: Duration,
    usual: Duration,
    objects: Duration,
    /// What a crowd has of this frame, and what has been given of it.
    crowd: Duration,
    given: Duration,
    /// Given since the start, for the log.
    pub given_in_all: Duration,
}

impl Default for ArrivalShare {
    fn default() -> Self {
        let least = Duration::from_millis(1);
        ArrivalShare {
            on: !std::env::var("AURORA_ARRIVAL_SHARE").is_ok_and(|v| v.trim() == "0"),
            arrived: None,
            before: Duration::ZERO,
            usual: least,
            objects: least,
            crowd: Duration::ZERO,
            given: Duration::ZERO,
            given_in_all: Duration::ZERO,
        }
    }
}

/// How long a frame may last that would last `target` seconds at most. The
/// screen shows it at one of its refreshes: the last one before that.
fn longest(target: f32, screen: Option<f32>) -> Duration {
    let refreshes = |hz: &f32| (target * hz + 0.05).floor();
    let of_screen = screen.filter(|hz| refreshes(hz) >= 1.0);
    Duration::from_secs_f32(of_screen.map_or(target, |hz| refreshes(&hz) / hz))
}

impl ArrivalShare {
    /// One arrives in a place.
    pub fn arrives(&mut self, now: Instant) {
        self.arrived = Some(now);
    }

    /// A frame begins. `spare`: what the main thread could have done more in the
    /// last one had it lasted as long as this or no longer than it did, beside
    /// what it gave here (`Renderer::spare_time`).
    pub fn begin(&mut self, frame: &Frame, spare: impl FnOnce(Duration, Duration) -> Duration) {
        self.arrived = self.arrived.filter(|at| frame.now.saturating_duration_since(*at) < ARRIVES);
        let target = match (frame.hidden, self.arrived) {
            (true, _) => longest(HIDDEN, frame.screen),
            (false, Some(_)) => longest(SMOOTH, frame.screen),
            (false, None) => Duration::ZERO,
        };
        let given = std::mem::take(&mut self.given);
        let spare = spare(target, given);
        // (a single frame says too little)
        let sure = spare.min(std::mem::replace(&mut self.before, spare));
        let crowd = self.on && !frame.headset && frame.waiting > CROWD;
        self.crowd = if crowd { (sure * 3 / 4).min(MOST) } else { Duration::ZERO };
        self.usual = frame.usual;
        self.objects = if frame.hidden {
            frame.usual.max(HIDDEN_OBJECTS)
        } else {
            frame.usual
        };
    }

    /// For what the jobs have finished, `many` or not: half of what a crowd has.
    pub fn for_results(&self, many: bool) -> Duration {
        let usual = if many { self.usual * 2 } else { self.usual };
        usual.max(self.crowd / 2)
    }

    /// For the objects, that come after: what is left of it.
    pub fn for_objects(&self) -> Duration {
        self.objects.max(self.crowd.saturating_sub(self.given))
    }

    pub fn gives(&mut self, spent: Duration) {
        self.given += spent;
        self.given_in_all += spent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: f32) -> Duration {
        Duration::from_secs_f32(ms / 1000.0)
    }

    fn share() -> ArrivalShare {
        ArrivalShare {
            on: true,
            ..Default::default()
        }
    }

    fn frame(waiting: usize) -> Frame {
        Frame {
            usual: ms(1.0),
            waiting,
            hidden: false,
            screen: None,
            headset: false,
            now: Instant::now(),
        }
    }

    fn close(a: Duration, b: Duration) -> bool {
        a.abs_diff(b) < Duration::from_micros(20)
    }

    #[test]
    fn a_crowd_has_what_the_main_thread_sleeps() {
        let mut s = share();
        s.begin(&frame(5000), |_, _| ms(40.0));
        assert_eq!(s.for_objects(), ms(1.0), "one frame says too little");
        s.begin(&frame(5000), |_, _| ms(20.0));
        assert!(close(s.for_objects(), ms(15.0)));
        assert!(close(s.for_results(false), ms(7.5)));
        s.begin(&frame(5000), |_, _| ms(80.0));
        assert!(close(s.for_objects(), ms(15.0)), "the least of two frames");
        s.begin(&frame(5000), |_, _| ms(80.0));
        assert_eq!(s.for_objects(), MOST);
        // a few objects are no crowd, and one that does not sleep gives as ever
        s.begin(&frame(CROWD), |_, _| ms(80.0));
        assert_eq!(
            (s.for_objects(), s.for_results(false), s.for_results(true)),
            (ms(1.0), ms(1.0), ms(2.0))
        );
        s.begin(&frame(5000), |_, _| Duration::ZERO);
        assert_eq!(s.for_objects(), ms(1.0));
    }

    #[test]
    fn what_the_results_took_is_not_given_twice() {
        let mut s = share();
        s.begin(&frame(5000), |_, given| {
            assert_eq!(given, Duration::ZERO);
            ms(20.0)
        });
        s.begin(&frame(5000), |_, _| ms(20.0));
        s.gives(ms(5.0));
        assert!(close(s.for_objects(), ms(10.0)));
        s.gives(ms(14.5));
        assert_eq!(s.for_objects(), ms(1.0));
        // the next frame counts it as time that could be had
        s.begin(&frame(5000), |_, given| {
            assert!(close(given, ms(19.5)));
            ms(20.0)
        });
        assert!(close(s.for_objects(), ms(15.0)));
        assert!(close(s.given_in_all, ms(19.5)));
    }

    #[test]
    fn the_frames_may_last_a_sixtieth_while_one_arrives() {
        let lasts = |s: &mut ArrivalShare, frame: Frame| {
            let mut asked = None;
            s.begin(&frame, |longest, _| {
                asked = Some(longest);
                Duration::ZERO
            });
            asked.expect("asked")
        };
        let mut s = share();
        let start = Instant::now();
        let later = |at: f32, hidden: bool| Frame {
            now: start + Duration::from_secs_f32(at),
            hidden,
            ..frame(5000)
        };
        assert_eq!(lasts(&mut s, later(0.0, false)), Duration::ZERO);
        s.arrives(start);
        assert!(close(lasts(&mut s, later(0.1, false)), ms(16.667)));
        assert!(close(lasts(&mut s, later(4.9, false)), ms(16.667)));
        assert_eq!(lasts(&mut s, later(5.1, false)), Duration::ZERO);
        assert!(close(lasts(&mut s, later(5.2, true)), ms(33.333)));
        assert_eq!(s.for_objects(), HIDDEN_OBJECTS);
    }

    #[test]
    fn a_frame_ends_with_a_refresh_of_the_screen() {
        for (hz, smooth) in [
            (59.94, 16.683),
            (60.0, 16.667),
            (75.0, 13.333),
            (144.0, 13.889),
            (240.0, 16.667),
            (30.0, 16.667),
        ] {
            let lasts = longest(SMOOTH, Some(hz));
            assert!(close(lasts, ms(smooth)), "{hz} Hz: {lasts:?}");
        }
        assert!(close(longest(HIDDEN, Some(144.0)), ms(27.778)));
        assert!(close(longest(SMOOTH, None), ms(16.667)));
        for nonsense in [0.0, -1.0, f32::NAN] {
            assert!(close(longest(SMOOTH, Some(nonsense)), ms(16.667)));
        }
    }

    #[test]
    fn a_headset_and_the_switch_keep_the_usual_share() {
        let mut s = share();
        for _ in 0..3 {
            let headset = Frame {
                headset: true,
                ..frame(5000)
            };
            s.begin(&headset, |_, _| ms(40.0));
            assert_eq!(s.for_objects(), ms(1.0));
        }
        s.on = false;
        s.begin(&frame(5000), |_, _| ms(40.0));
        assert_eq!(s.for_objects(), ms(1.0));
    }
}
