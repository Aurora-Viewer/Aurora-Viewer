//! "Widen the view with speed" (Aurora's own; no reference viewer has it):
//! the avatar's camera opens its viewing angle a little as the avatar or
//! the vehicle it sits on goes fast, and closes it again as it slows down.
//! Off by default (a changing angle can make some people motion sick).
//!
//! Only the picture widens. The level of detail, the textures' priority and
//! the angle sent to the region (AgentFOV) keep the steady angle
//! (`Camera::steady_fov`): an object must not drop to a lower LOD, nor the
//! region be told of a new angle, each time the avatar speeds up.

use std::sync::OnceLock;
use std::time::Instant;

use glam::DVec3;
use glam::Vec3;

use crate::vehicle_hud::Motion;

/// Under this speed (m/s) nothing widens: walking (3.2) and running (5.1)
/// leave the view alone.
const START: f32 = 6.0;
/// The full widening is reached at this speed (m/s): flying (about 16) gets
/// about three quarters of it, most vehicles all of it. (40 at first: the
/// human found flying barely widened, 2026-12-16.)
const FULL: f32 = 25.0;
/// Half-lives (s) of the angle going to its goal: it opens a little quicker
/// than it closes, so a stop does not snap the view shut.
const OPEN_HALF_LIFE: f32 = 0.25;
const CLOSE_HALF_LIFE: f32 = 0.4;
/// The strongest widening the setting allows, in degrees of vertical angle.
pub const MAX_DEGREES: f32 = 25.0;

/// What `SpeedFov::advance` needs to know of the frame.
pub struct Frame {
    pub now: Instant,
    pub dt: f32,
    /// Our global position, metres (`World::agent_global`).
    pub global: Option<DVec3>,
    /// The velocity the simulator reports: our avatar's standing, the
    /// vehicle's (its root) seated; none or zero, the speed comes from
    /// where we are drawn.
    pub reported: Option<Vec3>,
    /// Seated this frame: sitting down or standing up snaps the avatar a few
    /// metres, which is not speed.
    pub seated: bool,
    /// The widening the user chose, degrees (0: off).
    pub degrees: f32,
    /// Whether this view may widen at all this frame.
    pub allowed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SpeedFov {
    motion: Motion,
    /// The widening now, radians, easing towards its goal.
    current: f32,
    /// When the test log (`AURORA_SPEED_FOV`) last wrote.
    logged: Option<Instant>,
    /// Seated as of the last frame.
    seated: Option<bool>,
}

/// `AURORA_SPEED_FOV=<degrees>`: the setting forced for this launch, so a
/// test leaves the shared settings alone (docs/TESTING.md); it also logs
/// the speed and the widening once a second.
pub fn forced_degrees() -> Option<f32> {
    static FORCED: OnceLock<Option<f32>> = OnceLock::new();
    *FORCED.get_or_init(|| {
        let degrees = std::env::var("AURORA_SPEED_FOV").ok()?.trim().parse::<f32>().ok()?;
        degrees.is_finite().then(|| degrees.clamp(0.0, MAX_DEGREES))
    })
}

impl SpeedFov {
    /// One frame: reads the speed and eases the widening; returns it in
    /// radians. The speed keeps being measured while the effect is not
    /// allowed, so that it starts from the right value when it is again.
    pub fn advance(&mut self, f: &Frame) -> f32 {
        if self.seated.is_some_and(|was| was != f.seated) {
            self.motion = Motion::default();
        }
        self.seated = Some(f.seated);
        let speed = match f.global {
            Some(global) => {
                // (positions are global: a region crossing is no jump;
                // Motion drops a long teleport's, `restart` a short one's)
                self.motion.advance(f.now, global, f.reported.filter(|v| *v != Vec3::ZERO));
                self.motion.velocity.length()
            }
            None => 0.0,
        };
        let degrees = forced_degrees().unwrap_or(f.degrees);
        let goal = if f.allowed { goal(speed, degrees) } else { 0.0 };
        let half_life = if goal > self.current { OPEN_HALF_LIFE } else { CLOSE_HALF_LIFE };
        self.current += (goal - self.current) * super::interpolant(half_life, f.dt.max(0.0));
        if !self.current.is_finite() || self.current < 1e-5 {
            self.current = 0.0;
        }
        if forced_degrees().is_some() && self.logged.is_none_or(|t| f.now.saturating_duration_since(t).as_secs_f32() >= 1.0) {
            self.logged = Some(f.now);
            log::info!(
                "speed fov: {speed:.1} m/s, widened {:.2}° (goal {:.2}°, allowed {})",
                self.current.to_degrees(),
                goal.to_degrees(),
                f.allowed
            );
        }
        self.current
    }

    /// The widening dropped at once (a camera of its own taking the view,
    /// the mouselook zoom): it starts again from nothing.
    pub fn reset(&mut self) {
        self.current = 0.0;
    }

    /// A teleport: the widening dropped and the speed measured afresh, so
    /// that a short hop (a double click on the ground) is not read as one
    /// frame of a very fast move.
    pub fn restart(&mut self) {
        self.current = 0.0;
        self.motion = Motion::default();
    }
}

/// The widening (radians) wanted at `speed` (m/s) for a setting of
/// `degrees`: nothing under `START`, all of it from `FULL`, easing out in
/// between so that the first speeds above a run already show.
pub fn goal(speed: f32, degrees: f32) -> f32 {
    let degrees = if degrees.is_finite() {
        degrees.clamp(0.0, MAX_DEGREES)
    } else {
        0.0
    };
    if degrees <= 0.0 || !speed.is_finite() {
        return 0.0;
    }
    let t = ((speed - START) / (FULL - START)).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t) * (1.0 - t);
    (degrees * eased).to_radians()
}

/// `steady` widened by `widen`, never past `max` (the widest view, or an
/// RLVa limit) nor narrower than it was.
pub fn widened(steady: f32, widen: f32, max: f32) -> f32 {
    (steady + widen.max(0.0)).min(max).max(steady)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn frame(now: Instant, x: f64, degrees: f32, allowed: bool) -> Frame {
        Frame {
            now,
            dt: 1.0 / 60.0,
            global: Some(DVec3::new(x, 0.0, 20.0)),
            reported: None,
            seated: false,
            degrees,
            allowed,
        }
    }

    /// Runs `seconds` at `speed` m/s; returns the last widening (radians).
    fn run(fov: &mut SpeedFov, start: Instant, x: &mut f64, speed: f64, seconds: f32, degrees: f32, allowed: bool) -> f32 {
        let mut last = 0.0;
        let frames = (seconds * 60.0) as u32;
        for i in 1..=frames {
            *x += speed / 60.0;
            let now = start + Duration::from_secs_f64(f64::from(i) / 60.0);
            last = fov.advance(&frame(now, *x, degrees, allowed));
        }
        last
    }

    #[test]
    fn walking_and_running_leave_the_view_alone() {
        assert_eq!(goal(3.2, 10.0), 0.0);
        assert_eq!(goal(5.1, 10.0), 0.0);
        assert_eq!(goal(START, 10.0), 0.0);
    }

    #[test]
    fn the_widening_grows_with_speed_up_to_the_setting() {
        let flying = goal(16.0, 10.0);
        let fast = goal(30.0, 10.0);
        assert!(flying > 0.0 && flying < fast);
        assert!((goal(FULL, 10.0) - 10f32.to_radians()).abs() < 1e-6);
        assert!((goal(200.0, 10.0) - 10f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn off_or_broken_settings_widen_nothing() {
        assert_eq!(goal(30.0, 0.0), 0.0);
        assert_eq!(goal(30.0, -5.0), 0.0);
        assert_eq!(goal(30.0, f32::NAN), 0.0);
        assert_eq!(goal(f32::NAN, 10.0), 0.0);
        // an edited file past the slider is held to its end
        assert!((goal(FULL, 90.0) - MAX_DEGREES.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn the_view_eases_open_and_closed() {
        let start = Instant::now();
        let mut fov = SpeedFov::default();
        let mut x = 0.0;
        // (the speed read from where we are drawn settles in about 0.8 s,
        // `vehicle_hud::Motion`, and the angle eases after it)
        let early = run(&mut fov, start, &mut x, 40.0, 0.5, 10.0, true);
        assert!(early > 0.0 && early < goal(40.0, 10.0) * 0.6, "no jump at once: {early}");
        let open = run(&mut fov, start + Duration::from_millis(500), &mut x, 40.0, 6.0, 10.0, true);
        assert!((open - goal(40.0, 10.0)).abs() < 0.01, "{open}");
        // (stopped, the speed read takes a moment to fall under `FULL`)
        let closing = run(&mut fov, start + Duration::from_millis(6500), &mut x, 0.0, 1.0, 10.0, true);
        assert!(closing > 0.0 && closing < open, "{closing}");
        let closed = run(&mut fov, start + Duration::from_millis(7500), &mut x, 0.0, 10.0, 10.0, true);
        assert_eq!(closed, 0.0);
    }

    #[test]
    fn a_view_that_may_not_widen_closes() {
        let start = Instant::now();
        let mut fov = SpeedFov::default();
        let mut x = 0.0;
        let open = run(&mut fov, start, &mut x, 40.0, 3.0, 10.0, true);
        assert!(open > 0.0);
        let closed = run(&mut fov, start + Duration::from_secs(3), &mut x, 40.0, 6.0, 10.0, false);
        assert_eq!(closed, 0.0);
    }

    #[test]
    fn a_teleport_is_not_speed() {
        let start = Instant::now();
        let mut fov = SpeedFov::default();
        fov.advance(&frame(start, 0.0, 10.0, true));
        // 2 km in a frame, then standing there
        let mut x = 2000.0;
        let after = run(&mut fov, start, &mut x, 0.0, 1.0, 10.0, true);
        assert_eq!(after, 0.0);
    }

    #[test]
    fn a_short_teleport_after_a_restart_is_not_speed() {
        let start = Instant::now();
        let mut fov = SpeedFov::default();
        fov.advance(&frame(start, 0.0, 10.0, true));
        // 15 m in a frame at 25 fps: 375 m/s, under Motion's jump limit
        fov.restart();
        let mut x = 15.0;
        let after = run(&mut fov, start + Duration::from_millis(40), &mut x, 0.0, 1.0, 10.0, true);
        assert_eq!(after, 0.0);
    }

    #[test]
    fn sitting_down_is_not_speed() {
        let start = Instant::now();
        let mut fov = SpeedFov::default();
        fov.advance(&frame(start, 0.0, 10.0, true));
        // the avatar snaps 3 m onto the seat on the frame it sits
        let mut sat = frame(start + Duration::from_millis(16), 3.0, 10.0, true);
        sat.seated = true;
        fov.advance(&sat);
        assert_eq!(fov.motion.velocity, Vec3::ZERO);
    }

    #[test]
    fn the_widened_angle_keeps_to_its_limits() {
        let steady = 60f32.to_radians();
        assert_eq!(widened(steady, 0.1, 3.0), steady + 0.1);
        assert_eq!(widened(steady, 1.0, steady + 0.2), steady + 0.2);
        // a limit under the steady angle never narrows it here (RLVa clamps
        // the steady angle itself)
        assert_eq!(widened(steady, 0.1, steady - 0.1), steady);
        assert_eq!(widened(steady, -1.0, 3.0), steady);
    }
}
