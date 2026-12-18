//! Demo of the vehicle instruments without a grid nor a vehicle:
//! `AURORA_DEMO_VEHICLE=boating|flying|driving[,live]`.
//!
//! The instruments of that mode show made-up figures that move: a boat
//! heeling over a shoal with another on a collision course, a plane banking
//! towards a hill, a car drifting. With `live` they read the demo's world
//! instead: with `AURORA_DEMO_LINK=0,vehicle`, our avatar is driven about.
//! The saved choice is not changed.

use crate::vehicle_hud::{Attitude, Contact, Crossing, Mode, Reading, SeaReading, Waypoint, Wind};
use glam::{Vec2, Vec3};
use std::time::Instant;

pub struct Demo {
    pub mode: Mode,
    live: bool,
    started: Instant,
}

impl Demo {
    pub fn from_env() -> Option<Demo> {
        Demo::parse(&std::env::var("AURORA_DEMO_VEHICLE").ok()?)
    }

    fn parse(value: &str) -> Option<Demo> {
        let mut parts = value.split(',').map(str::trim);
        let name = parts.next()?;
        let mode = Mode::ALL.into_iter().find(|m| m.key() == name)?;
        Some(Demo {
            mode,
            live: parts.any(|p| p == "live"),
            started: Instant::now(),
        })
    }

    /// The figures of `mode`, for the drawing's tests.
    #[cfg(test)]
    pub fn sample(mode: Mode) -> Reading {
        reading(mode, 10.0)
    }

    /// The made-up figures; none when the world is read.
    pub fn reading(&self, now: Instant) -> Option<Reading> {
        (!self.live).then(|| reading(self.mode, now.saturating_duration_since(self.started).as_secs_f32()))
    }
}

fn reading(mode: Mode, t: f32) -> Reading {
    let sway = (t * 0.5).sin();
    let (speed, climb, pitch, roll, drift) = match mode {
        Mode::Boating => (5.6, 0.0, 2.0 * sway, 14.0 + 5.0 * sway, 3.0),
        Mode::Flying => (34.0, 2.5 * sway, 5.0 * sway, 18.0 * sway, 0.0),
        Mode::Driving => (22.0, 0.0, 0.0, 0.0, 16.0 + 8.0 * sway),
    };
    let heading: f32 = 40.0 + 10.0 * sway;
    let course = (heading + drift).to_radians();
    let velocity = Vec3::new(course.sin() * speed, course.cos() * speed, climb);
    let blowing = Vec3::new(-6.0, -3.0, 0.0);
    let ahead = velocity.truncate().normalize_or_zero();
    let contact = |forward: f32, right: f32, up: f32, velocity: Vec3, risk: bool| {
        let p = ahead * forward + Vec2::new(ahead.y, -ahead.x) * right;
        Contact {
            at: p.extend(up),
            velocity,
            risk,
        }
    };
    Reading {
        velocity,
        attitude: Attitude {
            heading: heading.rem_euclid(360.0),
            pitch,
            roll,
        },
        top_speed: speed * 1.2,
        wind: Some((Wind::of(blowing), Wind::apparent(blowing, velocity))),
        altitude: if mode == Mode::Flying { 86.0 + 5.0 * sway } else { 1.0 },
        above_ground: Some(if mode == Mode::Flying { 61.0 + 5.0 * sway } else { 1.0 }),
        terrain: (mode == Mode::Flying && sway < -0.3).then_some(6),
        // a shoal 6 s ahead
        bottom: (0..=20)
            .map(|i| 4.8 + sway - 3.4 * (-((i as f32 - 12.0) / 4.0).powi(2)).exp() + 0.2 * (i as f32 * 0.7 + t).sin())
            .collect(),
        crossing: Some(Crossing {
            distance: 120.0,
            seconds: 120.0 / speed,
            name: "Demo East".into(),
            edge: false,
        }),
        waypoint: Some(Waypoint::new("Lighthouse".into(), Vec2::new(310.0, 180.0), velocity.truncate())),
        contacts: vec![
            contact(80.0, 4.0, 2.0, velocity * -0.8, true),
            contact(30.0, -55.0, 25.0, velocity * 0.9, false),
            contact(-60.0, 35.0, -15.0, Vec3::ZERO, false),
        ],
        // a moderate sea, the swell from the west-south-west, the wind
        // rising (the Sea instrument)
        sea: (mode == Mode::Boating).then_some(SeaReading {
            swell: 1.6 + 0.1 * sway,
            period: 7.5,
            swell_from: 250.0,
            chop: 0.7,
        }),
        wind_trend: (mode == Mode::Boating).then_some(0.15),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_hud::bearing;

    #[test]
    fn each_mode_has_figures_for_its_instruments() {
        for mode in Mode::ALL {
            let demo = Demo::parse(mode.key()).expect("mode");
            let r = demo.reading(demo.started).expect("figures");
            assert!(r.course().is_some() && r.wind.is_some() && !r.contacts.is_empty());
            assert!((bearing(r.velocity.truncate()) - r.course().expect("course")).abs() < 0.01);
        }
        assert!(Demo::parse("boating,live").expect("live").reading(Instant::now()).is_none());
        assert!(Demo::parse("submarine").is_none());
    }
}
