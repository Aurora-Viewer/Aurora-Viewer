//! `AURORA_DEMO_CLOCK=<ms>[,<frames>[,<last>]]`: the demo's world on a clock of its
//! own, the same step at every frame however long the frame took. Two
//! launches then show the same pose at the same frame, and a slow or a fast
//! PC the same movement from one frame to the next. With `<frames>` the
//! clock stops for that many frames at `PAUSE_AT`: the launch shows at frame
//! `n + frames` what one without them shows at `n`, under other random rays.
//! What differs between the two pictures is the rays' noise and nothing else.
//! With `<last>` the clock stops for good at that frame's instant: later
//! frames show its pose standing still, the light settled, which is what the
//! same frame of a launch that goes on should look like.

use std::time::{Duration, Instant};

/// The frame the clock pauses at: the scene is loaded, and what is captured
/// comes long after.
const PAUSE_AT: u64 = 400;
/// The frame every animation starts again at, on this clock: the login gave
/// them the real one's instants.
const RESTART_AT: u64 = 390;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DemoClock {
    step: Duration,
    pause: u64,
    last: Option<u64>,
}

fn parse(value: &str) -> Option<DemoClock> {
    let mut parts = value.split(',').map(str::trim);
    let ms = parts.next()?.parse::<f64>().ok().filter(|v| (1.0..=100.0).contains(v))?;
    let pause = match parts.next() {
        Some(v) => v.parse::<u64>().ok()?,
        None => 0,
    };
    let last = match parts.next() {
        Some(v) => Some(v.parse::<u64>().ok()?),
        None => None,
    };
    Some(DemoClock {
        step: Duration::from_secs_f64(ms / 1000.0),
        pause,
        last,
    })
}

impl DemoClock {
    pub fn from_env() -> Option<Self> {
        let value = std::env::var("AURORA_DEMO_CLOCK").ok()?;
        let clock = parse(&value);
        match clock {
            Some(c) => log::info!(
                "demo clock: {:.2} ms a frame, paused {} frames at {PAUSE_AT}",
                c.step.as_secs_f64() * 1e3,
                c.pause
            ),
            None => log::warn!("AURORA_DEMO_CLOCK={value}: expected <ms from 1 to 100>[,<frames>[,<last>]]"),
        }
        clock
    }

    /// The steps made by `frame`.
    fn steps(&self, frame: u64) -> u64 {
        let steps = frame - frame.saturating_sub(PAUSE_AT).min(self.pause);
        self.last.map_or(steps, |last| steps.min(last))
    }

    /// The world's instant and the shaders' clock at `frame`, `start` being
    /// the viewer's.
    pub fn hold(&self, frame: u64, start: Instant) -> crate::snapshot::Hold {
        let since = Duration::from_secs_f64(self.step.as_secs_f64() * self.steps(frame) as f64);
        crate::snapshot::Hold {
            at: start + since,
            clock: since.as_secs_f32(),
            later: false,
        }
    }

    /// Whether the animations start again at `frame`.
    pub fn restarts(&self, frame: u64) -> bool {
        frame == RESTART_AT
    }

    /// How far the clock goes at `frame` (s).
    pub fn dt(&self, frame: u64) -> f32 {
        let stepped = self.steps(frame) > self.steps(frame.saturating_sub(1));
        if stepped { self.step.as_secs_f32() } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wants_a_step_and_takes_a_pause() {
        let step = Duration::from_millis(20);
        assert_eq!(
            parse("20"),
            Some(DemoClock {
                step,
                pause: 0,
                last: None
            })
        );
        assert_eq!(
            parse(" 20 , 144 "),
            Some(DemoClock {
                step,
                pause: 144,
                last: None
            })
        );
        for bad in ["", "0", "-5", "1000", "x", "20,x", "20,0,x", "NaN"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_clock_with_a_last_frame_stands_at_it() {
        let start = Instant::now();
        let plain = parse("20").unwrap();
        let ends = parse("20,0,700").unwrap();
        assert_eq!(ends.hold(700, start), plain.hold(700, start));
        assert_eq!(ends.dt(700), 0.02);
        for frame in 701..900 {
            assert_eq!(ends.hold(frame, start), plain.hold(700, start));
            assert_eq!(ends.dt(frame), 0.0);
        }
    }

    #[test]
    fn a_paused_clock_shows_the_same_instants_that_many_frames_later() {
        let start = Instant::now();
        let plain = parse("20").unwrap();
        let paused = parse("20,144").unwrap();
        for frame in 0..=PAUSE_AT {
            assert_eq!(plain.hold(frame, start), paused.hold(frame, start));
        }
        for frame in PAUSE_AT + 1..PAUSE_AT + 400 {
            assert_eq!(plain.hold(frame, start), paused.hold(frame + 144, start), "{frame}");
            assert_eq!(plain.dt(frame), 0.02);
            assert_eq!(paused.dt(frame + 144), 0.02);
        }
        for frame in PAUSE_AT + 1..=PAUSE_AT + 144 {
            assert_eq!(paused.hold(frame, start), paused.hold(PAUSE_AT, start));
            assert_eq!(paused.dt(frame), 0.0);
        }
    }
}
