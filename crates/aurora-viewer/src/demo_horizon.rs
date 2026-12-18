//! Planet curvature in the offline demo
//! (`AURORA_DEMO_HORIZON=<eye height m>[:flat|:<radius km>[:<pitch>[:<heading>]]]`):
//! the setting is turned on with the Earth's radius (or the one given; `flat`
//! keeps it off, for before / after), and the camera stands over the sea at
//! the demo region's southern edge, `height` metres above the water, looking
//! level to the south over the void water (or down by `pitch` degrees, up
//! when negative, and toward the compass `heading`). Flat, the sea runs out to the middle of the
//! picture; curved, it ends at the horizon's dip under it (0.1° from 10 m,
//! 0.56° from 300 m on the Earth), with the sky below.
//!
//! `AURORA_DEMO_PLANET=<radius km>` puts the demo on a test planet of that
//! radius, down to 1 km (the setting stops at 150 km), without touching the
//! setting (`Settings::planet_radius` gives it), and keeps the demo's own
//! view: things 100 m away are drawn 5 m low on a 1 km planet, so the
//! name tags, picks, gizmos and culling show whether they follow the bend.

use glam::Vec3;
use std::sync::OnceLock;

/// The demo region's water height (demo.rs).
const WATER: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scenario {
    /// The camera's height above the water (m).
    pub height: f32,
    /// The planet's radius (km); None: flat.
    pub radius_km: Option<f32>,
    /// How far the view looks down (degrees; negative: up).
    pub pitch: f32,
    /// Where it looks (compass degrees; 180: south).
    pub heading: f32,
}

/// The scenario asked for, None outside demo mode or when unset.
pub fn scenario() -> Option<Scenario> {
    static S: OnceLock<Option<Scenario>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_HORIZON").ok()?)
    })
}

fn parse(value: &str) -> Option<Scenario> {
    let mut parts = value.trim().split(':');
    let height = parts
        .next()?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|h| h.is_finite())?
        .clamp(1.0, 4096.0);
    let radius_km = match parts.next().map(str::trim) {
        None | Some("") => Some(crate::settings::PLANET_RADIUS_KM),
        Some("flat") => None,
        Some(r) => Some(r.parse::<f32>().ok().filter(|r| r.is_finite() && *r > 0.0)?.clamp(
            *crate::settings::PLANET_RADIUS_KM_RANGE.start(),
            *crate::settings::PLANET_RADIUS_KM_RANGE.end(),
        )),
    };
    let mut number = || parts.next().and_then(|p| p.trim().parse::<f32>().ok()).filter(|p| p.is_finite());
    let pitch = number().unwrap_or(0.0).clamp(-89.0, 89.0);
    let heading = number().unwrap_or(180.0);
    Some(Scenario {
        height,
        radius_km,
        pitch,
        heading,
    })
}

/// The test planet's radius (km), None outside demo mode or when unset.
pub fn test_planet_km() -> Option<f32> {
    static R: OnceLock<Option<f32>> = OnceLock::new();
    *R.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse_planet(&std::env::var("AURORA_DEMO_PLANET").ok()?)
    })
}

fn parse_planet(value: &str) -> Option<f32> {
    let km = value.trim().parse::<f32>().ok().filter(|r| r.is_finite() && *r > 0.0)?;
    Some(km.clamp(
        aurora_render::curvature::RADIUS_TEST_MIN / 1000.0,
        *crate::settings::PLANET_RADIUS_KM_RANGE.end(),
    ))
}

/// The setting as the scenarios want it (`apply_test_overrides`).
pub fn apply(settings: &mut crate::settings::Settings) {
    if let Some(s) = scenario() {
        settings.planet_curvature = s.radius_km.is_some();
        if let Some(r) = s.radius_km {
            settings.planet_radius_km = r;
        }
    }
    // (the test planet stays out of the settings: `Settings::planet_radius`
    // gives it, and the renderer is let draw it)
    if let Some(r) = test_planet_km() {
        aurora_render::curvature::allow_test_radius(r * 1000.0);
    }
}

/// Where the demo camera stands and looks.
pub fn view() -> Option<(Vec3, Vec3)> {
    let s = scenario()?;
    let eye = Vec3::new(128.0, 1.0, WATER + s.height);
    let (p, h) = (s.pitch.to_radians(), s.heading.to_radians());
    let look = Vec3::new(p.cos() * h.sin(), p.cos() * h.cos(), -p.sin());
    Some((eye, eye + look * 1000.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_and_planets_are_read() {
        let earth = Some(crate::settings::PLANET_RADIUS_KM);
        assert_eq!(
            parse("10"),
            Some(Scenario {
                height: 10.0,
                radius_km: earth,
                pitch: 0.0,
                heading: 180.0
            })
        );
        assert_eq!(
            parse("300:flat"),
            Some(Scenario {
                height: 300.0,
                radius_km: None,
                pitch: 0.0,
                heading: 180.0
            })
        );
        assert_eq!(
            parse(" 25 : 2000 "),
            Some(Scenario {
                height: 25.0,
                radius_km: Some(2000.0),
                pitch: 0.0,
                heading: 180.0
            })
        );
        assert_eq!(
            parse("0.1"),
            Some(Scenario {
                height: 1.0,
                radius_km: earth,
                pitch: 0.0,
                heading: 180.0
            })
        );
        // within the setting's radii, as the renderer draws them
        assert_eq!(parse("10:50").and_then(|s| s.radius_km), Some(150.0));
        // up to the build limit, with a pitch and a heading
        assert_eq!(
            parse("5000:167:-30:90").map(|s| (s.height, s.pitch, s.heading)),
            Some((4096.0, -30.0, 90.0))
        );
        assert_eq!(parse("high"), None);
        assert_eq!(parse("10:-5"), None);
    }

    #[test]
    fn the_test_planet_goes_down_to_one_kilometre() {
        assert_eq!(parse_planet("2"), Some(2.0));
        assert_eq!(parse_planet("0.1"), Some(1.0));
        assert_eq!(parse_planet("1e9"), Some(100_000.0));
        assert_eq!(parse_planet("-3"), None);
        assert_eq!(parse_planet("small"), None);
    }
}
