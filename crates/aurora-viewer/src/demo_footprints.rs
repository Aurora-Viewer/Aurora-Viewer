//! AURORA_DEMO_FOOTPRINTS_OFF=<frame>: a trail of footprints in the lying
//! snow north of the arrival (with `AURORA_SNOW` and `AURORA_SNOW_LYING`),
//! seen from above, then "Footprints" turned off at this frame, for this
//! run only (#4019). The trail must go at once: no frozen footprint map
//! left on the ground.
//!
//! AURORA_DEMO_WEATHER_OFF=<frame>: the same trail, then the Weather
//! window's main switch turned off at this frame, for this run only: the
//! trail, the lying snow and the wet ground must go at once, not melt away
//! (`weather::clean_on_switch_off`).
//!
//! AURORA_DEMO_FALLING_OFF=<frame>: the same trail, then the Falling card
//! turned off at this frame, for this run only, and `AURORA_SNOW_LYING`'s
//! floor with it: the lying snow must stay and melt slowly, not go at once.
//!
//! AURORA_DEMO_SNOW_WALKERS=<n>[,<laid>[,wide]]: n walkers going round in
//! circles in the lying snow about the arrival, a step every 0.7 m at
//! walking pace, after `laid` older prints (8,000 by default) left along
//! their paths at frame 300: the footprints of a busy place (#6118). With
//! `wide`, each print is a moving prim's widest (2 m round), as a crowd of
//! moving linksets near the ground presses.

use super::*;

/// A walker's step (m) and pace (m/s).
const WALK_STEP: f32 = 0.7;
const WALK_PACE: f32 = 1.4;

/// The walkers' count, the prints laid before them and whether their prints
/// are wide, if the scenario is on.
fn walkers() -> Option<(u32, u32, bool)> {
    static W: std::sync::OnceLock<Option<(u32, u32, bool)>> = std::sync::OnceLock::new();
    *W.get_or_init(|| {
        let v = std::env::var("AURORA_DEMO_SNOW_WALKERS").ok()?;
        let mut parts = v.split(',').map(str::trim);
        let n = parts.next()?.parse::<u32>().ok().filter(|n| *n > 0)?.min(400);
        let laid = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(8000).min(16384);
        let wide = parts.next() == Some("wide");
        Some((n, laid, wide))
    })
}

/// Walker `w`'s print at step `k` (its circle about the arrival, a foot to
/// each side of its path in turn), as `SnowTrails::press` keeps it.
fn walker_print(w: u32, k: u64, fallen: f32, wide: bool) -> [f32; 8] {
    let radius = 2.0 + (w % 12) as f32;
    let start = w as f32 * 2.399;
    let angle = start + k as f32 * WALK_STEP / radius;
    let side = if k.is_multiple_of(2) { -0.14 } else { 0.14 };
    let (s, c) = angle.sin_cos();
    let x = 128.0 + c * (radius + side);
    let y = 136.0 + s * (radius + side);
    let heading = angle + std::f32::consts::FRAC_PI_2;
    if wide {
        // (scene/snow_trail.rs `object_print`: an oval, as wide as long)
        return [x, y, heading, 2.0, floor_at(x, y), fallen, 0.7, 1.0];
    }
    [
        x,
        y,
        heading,
        0.13,
        floor_at(x, y),
        fallen,
        crate::scene::snow_trail::FOOT_PRESS,
        0.0,
    ]
}

/// From `PRESS_FRAME`, the walkers' steps of this frame (60 frames a
/// second: the demo's clock), after their older prints.
fn walk(scene: &mut crate::scene::Scene, frame: u64) {
    let Some((n, laid, wide)) = walkers() else {
        return;
    };
    if frame < PRESS_FRAME {
        return;
    }
    // (each walker's steps fall on frames of their own, as in a crowd)
    let per_frame = WALK_PACE / WALK_STEP / 60.0;
    let step = |w: u32, f: u64| ((f - PRESS_FRAME) as f32 * per_frame + (w as f32 * 0.618).fract()) as u64;
    let past = (laid / n) as u64;
    let trails = &mut scene.snow_trails;
    let fallen = trails.fallen;
    let mut pressed = Vec::new();
    for w in 0..n {
        if frame == PRESS_FRAME {
            // their paths so far
            pressed.extend((0..past).map(|k| walker_print(w, k, fallen, wide)));
        } else if step(w, frame) != step(w, frame - 1) {
            pressed.push(walker_print(w, past + step(w, frame), fallen, wide));
        }
    }
    trails.add(pressed);
    if frame == PRESS_FRAME {
        log::info!(
            "demo snow walkers: {n} walkers, {} prints laid at frame {frame}",
            trails.prints.len()
        );
    }
}

/// The frame the trail is pressed (the region's first prints are made: a
/// region change before them would clear it), and the camera set on it.
const PRESS_FRAME: u64 = 300;

/// The frame the variable `name` gives, read once.
fn frame_of(cell: &std::sync::OnceLock<Option<u64>>, name: &str) -> Option<u64> {
    *cell.get_or_init(|| std::env::var(name).ok().and_then(|v| v.trim().parse().ok()))
}

/// The frame footprints turn off, if the scenario is on.
fn off_frame() -> Option<u64> {
    static F: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    frame_of(&F, "AURORA_DEMO_FOOTPRINTS_OFF")
}

/// The frame the whole weather turns off, if that scenario is on.
fn weather_off_frame() -> Option<u64> {
    static F: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    frame_of(&F, "AURORA_DEMO_WEATHER_OFF")
}

/// The frame the Falling card turns off, if that scenario is on.
fn falling_off_frame() -> Option<u64> {
    static F: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    frame_of(&F, "AURORA_DEMO_FALLING_OFF")
}

/// The Falling card is off by that scenario: `AURORA_SNOW_LYING`'s floor is
/// dropped, or what lies would never melt.
pub fn falling_is_off(frame: u64) -> bool {
    falling_off_frame().is_some_and(|f| frame >= f)
}

/// Any of the scenarios: the trail is pressed and looked at.
fn trail_on() -> bool {
    off_frame().is_some() || weather_off_frame().is_some() || falling_off_frame().is_some()
}

/// Where the trail runs: north, 2 to 10 m from the demo's arrival.
fn step(i: u32) -> (f32, f32) {
    let side = if i.is_multiple_of(2) { -0.14 } else { 0.14 };
    (132.0 + side, 128.0 + i as f32 * 0.5)
}

/// At `PRESS_FRAME`, sixteen steps added to the region's footprints, as
/// `SnowTrails::press` keeps them (pressed now, a foot's sole heading
/// north on the ground, as hard as a foot presses).
pub fn tick(scene: &mut crate::scene::Scene, frame: u64) {
    walk(scene, frame);
    if !trail_on() || frame != PRESS_FRAME {
        return;
    }
    let trails = &mut scene.snow_trails;
    let fallen = trails.fallen;
    let pressed = (0..16)
        .map(|i| {
            let (x, y) = step(i);
            [
                x,
                y,
                std::f32::consts::FRAC_PI_2,
                0.13,
                floor_at(x, y),
                fallen,
                crate::scene::snow_trail::FOOT_PRESS,
                0.0,
            ]
        })
        .collect();
    trails.add(pressed);
    log::info!("demo footprints: a trail of 16 steps pressed at frame {frame}");
}

/// The camera on the trail at `PRESS_FRAME`, from above and south of it.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    if !trail_on() || frame != PRESS_FRAME {
        return None;
    }
    let (x, y) = step(8);
    let at = Vec3::new(x, y, floor_at(x, y));
    Some((at + Vec3::new(0.0, -6.0, 5.0), at))
}

/// From the scenario's frame, footprints off in the weather drawn (never
/// the settings, which the demo shares with the viewer's own file).
pub fn weather(frame: u64, now: &mut crate::weather::WeatherSettings) {
    if off_frame().is_some_and(|f| frame >= f) {
        if off_frame() == Some(frame) {
            log::info!("demo footprints: Footprints off at frame {frame}");
        }
        now.snow_footprints = false;
    }
    if weather_off_frame().is_some_and(|f| frame >= f) {
        if weather_off_frame() == Some(frame) {
            log::info!("demo footprints: the weather's main switch off at frame {frame}");
        }
        // as the window's switch does: the variables' weather no longer wins
        let mut off = now.clone();
        off.enabled = false;
        off.touched = true;
        *now = off.in_effect();
    }
    if falling_is_off(frame) {
        if falling_off_frame() == Some(frame) {
            log::info!("demo footprints: the Falling card off at frame {frame}");
        }
        // as the window's card does: the variables' weather no longer wins
        let mut off = now.clone();
        off.precipitation = crate::weather::Precipitation::Snow;
        off.precipitation_on = false;
        off.touched = true;
        *now = off.in_effect();
    }
}
