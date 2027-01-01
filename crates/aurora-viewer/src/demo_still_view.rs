//! `AURORA_DEMO_VIEW=<x,y,z>,<x,y,z>[,<degrees>]`: the camera held at a place, looking at
//! another (metres from our avatar: east, north, up), at a view angle: two launches see
//! the same picture. Aurora's own.

use glam::Vec3;

/// Held from this frame on: the scenes have settled and the photo mode is open.
const FROM: u64 = 560;

/// Where the camera is, what it looks at (from the avatar) and its view angle (radians).
pub type StillView = (Vec3, Vec3, Option<f32>);

pub fn view(frame: u64) -> Option<StillView> {
    static VIEW: std::sync::OnceLock<Option<StillView>> = std::sync::OnceLock::new();
    let view = *VIEW.get_or_init(|| parse(&std::env::var("AURORA_DEMO_VIEW").ok()?));
    view.filter(|_| frame > FROM)
}

fn parse(text: &str) -> Option<StillView> {
    let numbers: Vec<f32> = text.split(',').map(|v| v.trim().parse().ok()).collect::<Option<_>>()?;
    let (places, angle) = numbers.split_at_checked(6)?;
    let place = |at: usize| Vec3::from_slice(&places[at..]);
    let angle = angle.first().map(|degrees| degrees.clamp(5.0, 170.0).to_radians());
    let there = numbers.iter().all(|v| v.is_finite()) && place(0) != place(3);
    there.then(|| (place(0), place(3), angle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_two_places_and_an_angle() {
        let (eye, target) = (Vec3::new(1.0, -2.0, 0.5), Vec3::new(0.0, 0.0, 0.4));
        assert_eq!(parse("1,-2,0.5, 0,0,0.4"), Some((eye, target, None)));
        assert_eq!(parse("1,-2,0.5,0,0,0.4,90"), Some((eye, target, Some(std::f32::consts::FRAC_PI_2))));
        for wrong in ["", "1,2,3", "1,2,3,1,2,3", "1,2,x,4,5,6", "1,2,NaN,4,5,6", "1,-2,0.5,0,0,0.4,NaN"] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }
}
