//! Aurora Weather's light pillars in the offline demo
//! (`AURORA_DEMO_LIGHT_PILLARS=street|day|walk`): a street of houses and lamps
//! running east, more lamps on the hill behind, under a fixed sky; the
//! pillars on (`AURORA_LIGHT_PILLARS` sets them, `off` for the same view
//! without) and the camera placed for captures. `AURORA_SNOW=0` with
//! `AURORA_SNOW_LYING=1` puts snow on it.
//!
//! - `street`: a clear night. A pillar over every street lamp under its
//!   small cap, over the two glass lanterns among them (the second and the
//!   eighth), over the houses' porch lights and over the far lamps, as tall
//!   in the view; none over the fourth lamp, shut in a metal box, nor over the
//!   lamp in the bus shelter on the right (under its roof) nor over the pink
//!   sign on the left (it glows, and gives no light).
//! - `day`: the same street in the afternoon: no pillar.
//! - `walk`: the street at night to walk in: the camera, the interface and
//!   the weather are left to the user, who turns the pillars on.

use super::{HANDLE, height, prim, shape, te};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::NetEvent;
use aurora_net::objects::ObjectUpdate;
use aurora_prim::params::{LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, LightParams};
use glam::{Quat, Vec3};
use std::sync::{Arc, OnceLock};

/// Frame of the region answer (as the fog's scenario, never both).
const REGION_FRAME: u64 = 40;
/// The props' first local id.
const FIRST_ID: u32 = 13_200;
/// The middle of the street (y); it runs along x.
const STREET: f32 = 90.0;

/// The scenario asked for, `None` when it is off or unknown, or outside demo
/// mode (the variable left set never turns the pillars on in a grid session).
pub fn scenario() -> Option<&'static str> {
    static S: OnceLock<Option<&'static str>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_LIGHT_PILLARS").ok()?)
    })
}

/// Whether the scenario turns the pillars on and holds the camera, for
/// captures.
pub fn staged() -> bool {
    scenario().is_some_and(|name| name != "walk")
}

fn parse(value: &str) -> Option<&'static str> {
    ["street", "day", "walk"].into_iter().find(|name| *name == value.trim())
}

/// Toward the sun: well under the horizon, or high in the afternoon.
fn sun_of(name: &str) -> Vec3 {
    let (azimuth, elevation) = match name {
        "day" => (230.0f32, 40.0f32),
        _ => (200.0, -25.0),
    };
    let (a, e) = (azimuth.to_radians(), elevation.to_radians());
    Vec3::new(e.cos() * a.cos(), e.cos() * a.sin(), e.sin())
}

/// The direction to the sun for the lighting and shadows (demo.rs
/// `sun_override`), the sky's own.
pub fn sun() -> Option<Vec3> {
    scenario().map(sun_of)
}

fn sky(name: &str) -> Llsd {
    let arr = |v: &[f32]| Llsd::Array(v.iter().map(|x| Llsd::Real(f64::from(*x))).collect());
    let sun = sun_of(name);
    let q = Quat::from_rotation_arc(Vec3::X, sun);
    let m = Quat::from_rotation_arc(Vec3::X, -sun);
    let (sunlight, horizon, ambient, stars) = match name {
        "day" => ([0.73, 0.78, 0.9], [0.4954, 0.4954, 0.6399], [0.25, 0.25, 0.25], 0.0),
        _ => ([0.18, 0.2, 0.3], [0.08, 0.09, 0.16], [0.05, 0.05, 0.09], 1.0),
    };
    llsd_map! {
        "type" => "sky",
        "sun_rotation" => arr(&[q.x, q.y, q.z, q.w]),
        "moon_rotation" => arr(&[m.x, m.y, m.z, m.w]),
        "sunlight_color" => arr(&sunlight),
        "star_brightness" => stars,
        "cloud_shadow" => 0.0,
        "legacy_haze" => llsd_map! {
            "blue_horizon" => arr(&horizon),
            "blue_density" => arr(&[0.2447, 0.4487, 0.7599]),
            "ambient" => arr(&ambient),
            "haze_density" => 0.7,
            "haze_horizon" => 0.19,
            "density_multiplier" => 0.00018,
            "distance_multiplier" => 0.8,
        },
    }
}

/// Events of this frame for the scenario: the ExtEnvironment capability,
/// then the region's fixed day.
pub fn events(frame: u64) -> Vec<NetEvent> {
    let Some(name) = scenario() else {
        return Vec::new();
    };
    match frame {
        1 => vec![NetEvent::Capabilities {
            handle: HANDLE,
            // (it takes the place of the demo's own: kept, for its names)
            caps: Arc::new(
                super::caps()
                    .into_iter()
                    .chain([("ExtEnvironment".to_owned(), "demo://environment".to_owned())])
                    .collect(),
            ),
        }],
        REGION_FRAME => {
            log::info!("demo light pillars ({name}): region answer");
            vec![NetEvent::Environment {
                handle: HANDLE,
                parcel_id: -1,
                environment: super::clouds::environment(sky(name)),
            }]
        }
        _ => Vec::new(),
    }
}

/// Where the camera stands and what it looks at: down the street, east.
pub fn camera() -> Option<(Vec3, Vec3)> {
    if !staged() {
        return None;
    }
    let at = |x: f32, y: f32, up: f32| Vec3::new(x, y, height(x, y) + up);
    let eye = at(96.0, STREET - 1.0, 1.9);
    Some((eye, Vec3::new(190.0, STREET + 12.0, eye.z + 17.0)))
}

/// The street, from local id `FIRST_ID` on.
pub fn objects() -> Vec<ObjectUpdate> {
    if scenario().is_none() {
        return Vec::new();
    }
    street()
}

fn street() -> Vec<ObjectUpdate> {
    const SODIUM: [f32; 3] = [1.0, 0.5, 0.17];
    const WARM: [f32; 3] = [1.0, 0.75, 0.45];
    const WHITE: [f32; 3] = [0.78, 0.88, 1.0];
    const GREEN: [f32; 3] = [0.5, 1.0, 0.65];
    let mut out: Vec<ObjectUpdate> = Vec::new();
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    // a box at `pos`: a solid one, or a full bright one that glows, with its
    // light if it is a lamp (`light`: its radius)
    let mut put = |pos: Vec3, scale: Vec3, [r, g, b]: [f32; 3], lit: bool, light: Option<f32>| {
        let id = FIRST_ID + out.len() as u32;
        let extra = ExtraParams {
            light: light.map(|radius| LightParams {
                color: [r, g, b, 1.0],
                radius,
                cutoff: 0.0,
                falloff: 0.6,
            }),
            ..Default::default()
        };
        let face = te([r, g, b, 1.0], 0, lit, if lit { 0.25 } else { 0.0 });
        out.push(prim(id, pos, Quat::IDENTITY, scale, boxp, face, extra, ""));
    };
    const POST: [f32; 3] = [0.12, 0.12, 0.13];
    // the glass panes of the lanterns, added once the rest is up
    let mut panes: Vec<(Vec3, Vec3)> = Vec::new();
    // the street's lamps: a post, the lamp at its top under a small cap; two
    // are lanterns, with glass around the lamp, and one is shut in a box
    for k in 0..9u8 {
        let side = if k % 2 == 0 { -1.0 } else { 1.0 };
        let (x, y) = (108.0 + f32::from(k) * 15.0, STREET + side * 6.0);
        let g = height(x, y);
        put(Vec3::new(x, y, g + 2.5), Vec3::new(0.14, 0.14, 5.0), POST, false, None);
        let color = [SODIUM, WHITE, WARM, GREEN][usize::from(k) % 4];
        put(Vec3::new(x, y, g + 5.15), Vec3::new(0.35, 0.35, 0.3), color, true, Some(12.0));
        let shut = k == 3;
        let lantern = shut || k == 1 || k == 7;
        let top = g + if lantern { 5.75 } else { 5.35 };
        put(Vec3::new(x, y, top), Vec3::new(0.9, 0.9, 0.06), POST, false, None);
        if lantern {
            put(Vec3::new(x, y, g + 4.95), Vec3::new(0.8, 0.8, 0.06), POST, false, None);
            for (dx, dy) in [(-0.36, -0.36), (-0.36, 0.36), (0.36, -0.36), (0.36, 0.36)] {
                put(Vec3::new(x + dx, y + dy, g + 5.35), Vec3::new(0.05, 0.05, 0.8), POST, false, None);
            }
            let middle = Vec3::new(x, y, g + 5.35);
            for side in [-0.36, 0.36] {
                for (pos, scale) in [
                    (middle + Vec3::X * side, Vec3::new(0.02, 0.7, 0.74)),
                    (middle + Vec3::Y * side, Vec3::new(0.7, 0.02, 0.74)),
                ] {
                    if shut {
                        put(pos, scale, POST, false, None);
                    } else {
                        panes.push((pos, scale));
                    }
                }
            }
        }
    }
    // houses on both sides, a porch light on their front
    for k in 0..5u8 {
        for side in [-1.0f32, 1.0] {
            let (x, y) = (116.0 + f32::from(k) * 25.0, STREET + side * 17.0);
            let g = height(x, y);
            put(Vec3::new(x, y, g + 2.0), Vec3::new(9.0, 8.0, 6.0), [0.3, 0.24, 0.2], false, None);
            let front = Vec3::new(x + 2.0, y - side * 4.15, g + 2.4);
            put(front, Vec3::new(0.25, 0.2, 0.3), WARM, true, Some(6.0));
        }
    }
    // a bus shelter: a roof on two posts, a lamp under it
    let (x, y) = (110.0, STREET - 9.5);
    let g = height(x, y);
    put(Vec3::new(x, y, g + 3.0), Vec3::new(5.0, 3.5, 0.15), POST, false, None);
    for dx in [-2.3, 2.3] {
        put(Vec3::new(x + dx, y, g + 1.5), Vec3::new(0.15, 0.15, 3.0), POST, false, None);
    }
    put(Vec3::new(x, y, g + 2.75), Vec3::new(1.2, 0.3, 0.1), WHITE, true, Some(8.0));
    // a sign that glows and gives no light
    let (x, y) = (112.0, STREET + 5.5);
    let g = height(x, y);
    put(Vec3::new(x, y, g + 3.4), Vec3::new(0.2, 3.0, 0.8), [1.0, 0.15, 0.6], true, None);
    put(Vec3::new(x, y, g + 1.5), Vec3::new(0.15, 0.15, 3.0), POST, false, None);
    // lamps far off, on the hill and past it
    for k in 0..14u8 {
        let t = f32::from(k);
        let (x, y) = (165.0 + (t * 23.0) % 82.0, 112.0 + (t * 37.0) % 118.0);
        let g = height(x, y);
        put(Vec3::new(x, y, g + 2.0), Vec3::new(0.12, 0.12, 4.0), POST, false, None);
        let color = [WARM, SODIUM, WHITE][usize::from(k) % 3];
        put(Vec3::new(x, y, g + 4.2), Vec3::splat(0.4), color, true, Some(10.0));
    }
    for (pos, scale) in panes {
        let glass = te([0.8, 0.85, 0.9, 0.2], 0, false, 0.0);
        let id = FIRST_ID + out.len() as u32;
        out.push(prim(id, pos, Quat::IDENTITY, scale, boxp, glass, ExtraParams::default(), ""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scenario_is_found_by_its_name_only() {
        assert_eq!(parse(" street "), Some("street"));
        assert_eq!(parse("day"), Some("day"));
        assert_eq!(parse("walk"), Some("walk"));
        assert_eq!(parse("1"), None);
    }

    #[test]
    fn the_street_is_at_night_and_its_day_is_not() {
        assert_eq!(aurora_render::night(sun_of("street")), 1.0);
        assert_eq!(aurora_render::night(sun_of("walk")), 1.0);
        assert_eq!(aurora_render::night(sun_of("day")), 0.0);
    }

    #[test]
    fn the_street_has_lamps_and_a_sign_that_gives_no_light() {
        let props = street();
        assert_eq!(props.iter().filter(|o| o.extra.light.is_some()).count(), 9 + 10 + 1 + 14);
        let ids: std::collections::HashSet<u32> = props.iter().map(|o| o.local_id).collect();
        assert_eq!(ids.len(), props.len());
        // in the region
        assert!(props.iter().all(|o| o.position.x < 256.0 && o.position.y < 256.0));
    }
}
