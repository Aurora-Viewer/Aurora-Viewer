//! "Light balance" of "Personal lighting": how strong sunlight, ambient light
//! and reflections are drawn, over whatever sky is shown.

/// A gain stays in this range.
pub const GAIN_RANGE: std::ops::RangeInclusive<f32> = 0.0..=3.0;

/// The gains of sunlight, ambient light and reflections as drawn: within their
/// range, and none while @setenv holds the environment (they are part of it,
/// and the window that sets them is closed then).
pub fn drawn_gains(set: [f32; 3], held: bool) -> [f32; 3] {
    if held {
        return [1.0; 3];
    }
    set.map(|gain| gain.clamp(0.0, *GAIN_RANGE.end()))
}

/// Sun against ambient in photographic stops, `None` while either is zero.
/// The viewer's exposure evens out the overall level, so these two gains
/// move the contrast between lit and shadowed surfaces.
pub fn contrast_stops(sun: f32, ambient: f32) -> Option<f32> {
    (sun > 0.0 && ambient > 0.0).then(|| (sun / ambient).log2())
}

#[cfg(test)]
mod tests {
    #[test]
    fn light_balance_is_held_with_the_environment() {
        assert_eq!(super::drawn_gains([2.0, 0.5, 9.0], false), [2.0, 0.5, *super::GAIN_RANGE.end()]);
        assert_eq!(super::drawn_gains([2.0, 0.5, 3.0], true), [1.0; 3]);
    }

    #[test]
    fn a_gain_from_the_file_is_held_at_loading() {
        let settings = crate::settings::Settings {
            sun_gain: f32::NAN,
            ambient_gain: -2.0,
            reflection_gain: 40.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(
            [settings.sun_gain, settings.ambient_gain, settings.reflection_gain],
            [1.0, 0.0, 3.0]
        );
    }

    #[test]
    fn contrast_is_the_sun_over_the_ambient_in_stops() {
        assert_eq!(super::contrast_stops(2.0, 0.5), Some(2.0));
        assert_eq!(super::contrast_stops(1.0, 1.0), Some(0.0));
        assert_eq!(super::contrast_stops(0.0, 1.0), None);
        assert_eq!(super::contrast_stops(1.0, 0.0), None);
    }
}
