//! Objects at the edge of the draw distance in the offline demo
//! (`AURORA_DEMO_EDGE_FADE=<seconds>[,<near m>,<far m>]`): rows of boxes,
//! cylinders, panes of glass and glowing lamps across the region, and a draw
//! distance that goes from `near` to `far` and back every `seconds` (4; 48
//! and 120 m), so that they keep coming and going where they stand.
//! `AURORA_OBJECT_FADE=1` fades them, `=0` is the before.

use glam::Vec3;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Box,
    Round,
    Glass,
    Lamp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Scenario {
    every: f32,
    near: f32,
    far: f32,
}

fn scenario() -> Option<Scenario> {
    static S: OnceLock<Option<Scenario>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_EDGE_FADE").ok()?)
    })
}

fn parse(value: &str) -> Option<Scenario> {
    let mut s = Scenario {
        every: 4.0,
        near: 48.0,
        far: 120.0,
    };
    let mut parts = value
        .split(',')
        .map(|p| p.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0));
    s.every = parts.next()??.clamp(0.5, 600.0);
    if let Some(near) = parts.next().flatten() {
        s.near = near.clamp(32.0, 1024.0);
    }
    if let Some(far) = parts.next().flatten() {
        s.far = far.clamp(s.near, 1024.0);
    }
    Some(s)
}

/// The draw distance of the moment.
pub fn distance(setting: f32) -> f32 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    scenario().map_or(setting, |s| at(s, STARTED.get_or_init(Instant::now).elapsed().as_secs_f32()))
}

fn at(s: Scenario, secs: f32) -> f32 {
    // there and back
    let t = (secs / s.every).rem_euclid(2.0);
    let share = if t < 1.0 { t } else { 2.0 - t };
    s.near + (s.far - s.near) * share
}

/// What stands across the region: place, size, kind.
pub fn objects(ground: impl Fn(f32, f32) -> f32) -> Vec<(Vec3, Vec3, Kind)> {
    if scenario().is_none() {
        return Vec::new();
    }
    const KINDS: [Kind; 4] = [Kind::Box, Kind::Round, Kind::Glass, Kind::Lamp];
    (0..14 * 14)
        .map(|k| {
            let (i, j) = (k % 14, k / 14);
            let (x, y) = (16.0 + i as f32 * 17.0, 16.0 + j as f32 * 17.0);
            let kind = KINDS[(i + j * 3) % 4];
            let high = if kind == Kind::Lamp {
                1.5
            } else {
                3.0 + ((i * 5 + j * 7) % 6) as f32
            };
            let wide = if kind == Kind::Lamp { 1.5 } else { 3.0 };
            (
                Vec3::new(x, y, ground(x, y) + high * 0.5),
                Vec3::new(wide, if kind == Kind::Glass { 0.3 } else { wide }, high),
                kind,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distance_goes_there_and_back() {
        let s = parse("2,50,100").expect("scenario");
        assert_eq!(
            (at(s, 0.0), at(s, 1.0), at(s, 2.0), at(s, 3.0), at(s, 4.0)),
            (50.0, 75.0, 100.0, 75.0, 50.0)
        );
        assert_eq!(parse("4").map(|s| (s.near, s.far)), Some((48.0, 120.0)));
        assert_eq!(parse("1,200,100").map(|s| (s.near, s.far)), Some((200.0, 200.0)));
        assert_eq!(parse("soon"), None);
        assert_eq!(parse("-1"), None);
    }
}
