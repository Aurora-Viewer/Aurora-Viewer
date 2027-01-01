//! "Light balance" of "Personal lighting": how strong sunlight, ambient light
//! and reflections are drawn, over whatever sky is shown.

/// How far a gain goes (0 to `top`) and where a value lies on its slider:
/// gain 1, the sky as it is, is in the handle's middle, and the handle is
/// finer toward 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainScale {
    /// The gain at the right end of the slider, above 2.
    pub top: f32,
}

/// Sunlight goes far enough that sunlit surfaces blow out.
pub const SUN_SCALE: GainScale = GainScale { top: 8.0 };
/// Ambient light and reflections.
pub const FILL_SCALE: GainScale = GainScale { top: 3.0 };

/// The handle stays at gain 1 this far either side of the middle (a share of
/// its travel, about two points), so that a drag does not skip it.
const CATCH: f32 = 0.015;

/// A gain set with the slider or its number has two decimals, as shown.
pub fn hundredths(gain: f32) -> f32 {
    (gain * 100.0).round() / 100.0
}

impl GainScale {
    /// `gain` within 0 to `top`.
    pub fn clamp(self, gain: f32) -> f32 {
        gain.clamp(0.0, self.top)
    }

    /// The gain with the handle at `at` of its travel (0 to 1):
    /// `((top - 1)^(2p) - 1) / (top - 2)`, which is 0, 1 and `top` at
    /// p = 0, 0.5 and 1, where p is `at` without the catch around the middle.
    pub fn gain_at(self, at: f32) -> f32 {
        let off = at.clamp(0.0, 1.0) - 0.5;
        let p = 0.5 + ((off.abs() - CATCH).max(0.0) * 0.5 / (0.5 - CATCH)).copysign(off);
        hundredths(((self.top - 1.0).powf(2.0 * p) - 1.0) / (self.top - 2.0))
    }

    /// Where the handle stands for `gain`, the inverse of [`Self::gain_at`].
    pub fn at(self, gain: f32) -> f32 {
        let p = (self.clamp(gain) * (self.top - 2.0)).ln_1p() / (2.0 * (self.top - 1.0).ln());
        let off = p - 0.5;
        // (rounding in the logarithms must not move gain 1 out of the middle)
        if off.abs() < 1e-4 {
            return 0.5;
        }
        0.5 + (off.abs() * (0.5 - CATCH) / 0.5 + CATCH).copysign(off)
    }

    /// `gain` after `presses` of an arrow key toward the right (negative:
    /// toward the left), a hundredth each.
    pub fn stepped(self, gain: f32, presses: i32) -> f32 {
        self.clamp(hundredths(gain + presses as f32 * 0.01))
    }
}

/// The gains of sunlight, ambient light and reflections as drawn: within their
/// range, and none while @setenv holds the environment (they are part of it,
/// and the window that sets them is closed then).
pub fn drawn_gains(set: [f32; 3], held: bool) -> [f32; 3] {
    if held {
        return [1.0; 3];
    }
    let [sun, ambient, reflection] = set;
    [SUN_SCALE.clamp(sun), FILL_SCALE.clamp(ambient), FILL_SCALE.clamp(reflection)]
}

/// Sun against ambient in photographic stops, `None` while either is zero.
/// The viewer's exposure evens out the overall level, so these two gains
/// move the contrast between lit and shadowed surfaces.
pub fn contrast_stops(sun: f32, ambient: f32) -> Option<f32> {
    (sun > 0.0 && ambient > 0.0).then(|| (sun / ambient).log2())
}

#[cfg(test)]
mod tests {
    use super::{CATCH, FILL_SCALE, SUN_SCALE, drawn_gains};

    #[test]
    fn a_gain_slider_has_zero_one_and_its_top_at_its_ends_and_middle() {
        assert_eq!((SUN_SCALE.top, FILL_SCALE.top), (8.0, 3.0));
        for scale in [SUN_SCALE, FILL_SCALE] {
            assert_eq!([0.0, 0.5, 1.0].map(|at| scale.gain_at(at)), [0.0, 1.0, scale.top]);
            assert_eq!([0.0, 1.0].map(|gain| scale.at(gain)), [0.0, 0.5]);
            assert!((scale.at(scale.top) - 1.0).abs() < 1e-5);
            // a drag that comes near the middle stays at 1
            for at in [0.5 - CATCH * 0.99, 0.5 + CATCH * 0.99] {
                assert_eq!(scale.gain_at(at), 1.0);
            }
            assert!(scale.gain_at(0.5 - CATCH - 0.01) < 1.0);
            assert!(scale.gain_at(0.5 + CATCH + 0.01) > 1.0);
        }
    }

    #[test]
    fn a_gain_goes_to_the_handle_and_back_unchanged() {
        for scale in [SUN_SCALE, FILL_SCALE] {
            for step in 0..=(scale.top * 100.0) as i32 {
                let gain = step as f32 / 100.0;
                assert_eq!(scale.gain_at(scale.at(gain)), gain, "top {}", scale.top);
            }
        }
    }

    #[test]
    fn a_gain_slider_rises_all_the_way_and_is_finer_toward_zero() {
        for scale in [SUN_SCALE, FILL_SCALE] {
            let gains: Vec<f32> = (0..=1000).map(|i| scale.gain_at(i as f32 / 1000.0)).collect();
            assert!(gains.windows(2).all(|pair| pair[0] <= pair[1]), "top {}", scale.top);
            let rise = |from: f32| scale.gain_at(from + 0.1) - scale.gain_at(from);
            assert!(rise(0.0) < rise(0.3) && rise(0.3) < rise(0.6) && rise(0.6) < rise(0.9));
        }
    }

    #[test]
    fn an_arrow_key_steps_a_gain_by_a_hundredth() {
        for scale in [SUN_SCALE, FILL_SCALE] {
            assert_eq!(scale.stepped(0.0, 1), 0.01);
            assert_eq!(scale.stepped(0.01, -1), 0.0);
            assert_eq!(scale.stepped(0.0, -1), 0.0);
            assert_eq!(scale.stepped(0.99, 1), 1.0);
            assert_eq!(scale.stepped(1.0, 1), 1.01);
            assert_eq!(scale.stepped(1.0, -1), 0.99);
            assert_eq!(scale.stepped(1.01, -1), 1.0);
            assert_eq!(scale.stepped(scale.top, 1), scale.top);
        }
    }

    #[test]
    fn light_balance_is_held_with_the_environment() {
        assert_eq!(drawn_gains([2.0, 0.5, 9.0], false), [2.0, 0.5, 3.0]);
        assert_eq!(drawn_gains([9.0, 9.0, -1.0], false), [8.0, 3.0, 0.0]);
        assert_eq!(drawn_gains([2.0, 0.5, 3.0], true), [1.0; 3]);
    }

    #[test]
    fn a_gain_from_the_file_is_held_at_loading() {
        let load = |[sun_gain, ambient_gain, reflection_gain]: [f32; 3]| {
            let settings = crate::settings::Settings {
                sun_gain,
                ambient_gain,
                reflection_gain,
                ..Default::default()
            }
            .sanitized();
            [settings.sun_gain, settings.ambient_gain, settings.reflection_gain]
        };
        assert_eq!(load([f32::NAN, -2.0, 40.0]), [1.0, 0.0, 3.0]);
        assert_eq!(load([40.0, 7.0, f32::INFINITY]), [8.0, 3.0, 1.0]);
        // what a file saved under the narrower sun range holds stays as it is
        assert_eq!(load([3.0, 0.37, 1.234]), [3.0, 0.37, 1.234]);
        assert_eq!(load([0.0, 3.0, 1.0]), [0.0, 3.0, 1.0]);
    }

    #[test]
    fn contrast_is_the_sun_over_the_ambient_in_stops() {
        assert_eq!(super::contrast_stops(2.0, 0.5), Some(2.0));
        assert_eq!(super::contrast_stops(1.0, 1.0), Some(0.0));
        assert_eq!(super::contrast_stops(0.0, 1.0), None);
        assert_eq!(super::contrast_stops(1.0, 0.0), None);
    }
}
