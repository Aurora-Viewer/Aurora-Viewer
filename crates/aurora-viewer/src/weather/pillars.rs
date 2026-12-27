//! Aurora Weather's light pillars (the "Light pillars" card): on very cold
//! and still nights, flat ice crystals floating in the air mirror each lamp
//! toward who looks at it, and stretch it into a tall, faint, upright beam.
//! Aurora's own (no reference viewer has it), drawn for this viewer only.
//!
//! Here, the settings made into what is drawn ([`PillarLook`]); the lamps
//! and their pillars are `scene/light_pillars.rs`.

use super::WeatherSettings;

/// The sliders' defaults (0..1).
pub const PILLARS_BRIGHTNESS_DEFAULT: f32 = 0.5;
pub const PILLARS_HEIGHT_DEFAULT: f32 = 0.5;
pub const PILLARS_VARIATION_DEFAULT: f32 = 0.5;

/// How the pillars are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillarLook {
    /// How bright they are (1 in the slider's middle).
    pub gain: f32,
    /// How high they stand in the view: the tangent of the angle from the
    /// lamp to its pillar's top. An angle, as in nature, where the tilt of
    /// the crystals sets it: a far lamp's pillar is as tall as a near one's.
    pub rise: f32,
    /// How much they differ from one lamp to another, in how high over it
    /// they hang and how wide they are: 0 all alike, 1 in the slider's
    /// middle, 2 the most.
    pub vary: f32,
    /// The most lamps that have one at once (the weather's quality); those
    /// that fade out go on beside them for a second.
    pub most: usize,
}

impl WeatherSettings {
    /// The pillars drawn (of `in_effect`'s settings), None when their
    /// switch or the main one is off.
    pub fn pillar_look(&self) -> Option<PillarLook> {
        if !(self.enabled && self.pillars) {
            return None;
        }
        let (brightness, height) = (self.pillars_brightness.clamp(0.0, 1.0), self.pillars_height.clamp(0.0, 1.0));
        Some(PillarLook {
            // from a fifth to five times the middle: even steps to the eye
            gain: 5.0f32.powf(brightness * 2.0 - 1.0),
            rise: rise_angle(height).to_radians().tan(),
            vary: self.pillars_variation.clamp(0.0, 1.0) * 2.0,
            most: [48, 96, 160][self.quality_index().min(2) as usize],
        })
    }
}

/// The angle a pillar rises to in the view (degrees), from the Height
/// slider: 6° to 40°, 18° in its middle, as most of those photographed.
fn rise_angle(height: f32) -> f32 {
    6.0 + height * (14.0 + height * 20.0)
}

/// What `AURORA_LIGHT_PILLARS` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum EnvPillars {
    Off,
    /// On at this brightness; the others keep the settings' when left out.
    On {
        brightness: f32,
        height: Option<f32>,
        variation: Option<f32>,
    },
}

/// `AURORA_LIGHT_PILLARS=off|<0..1>[,<height>[,<variation>]]`: the pillars until the
/// window is used (demo captures). Their demo street
/// (`AURORA_DEMO_LIGHT_PILLARS`) has them on, at the sliders' defaults.
pub(super) fn env_pillars() -> Option<EnvPillars> {
    static PILLARS: std::sync::OnceLock<Option<EnvPillars>> = std::sync::OnceLock::new();
    *PILLARS.get_or_init(|| match std::env::var("AURORA_LIGHT_PILLARS") {
        Ok(v) => parse(&v),
        Err(_) => crate::demo::light_pillars::staged().then_some(EnvPillars::On {
            brightness: PILLARS_BRIGHTNESS_DEFAULT,
            height: Some(PILLARS_HEIGHT_DEFAULT),
            variation: Some(PILLARS_VARIATION_DEFAULT),
        }),
    })
}

fn parse(spec: &str) -> Option<EnvPillars> {
    if spec.trim().eq_ignore_ascii_case("off") {
        return Some(EnvPillars::Off);
    }
    let mut parts = spec
        .split(',')
        .map(|v| v.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0)));
    Some(EnvPillars::On {
        brightness: parts.next()??,
        height: parts.next().flatten(),
        variation: parts.next().flatten(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pillars_are_off_by_default_and_follow_both_switches() {
        let mut w = WeatherSettings::default();
        assert!(!w.pillars);
        assert_eq!(w.pillar_look(), None);
        w.enabled = true;
        assert_eq!(w.pillar_look(), None, "their own switch is off");
        w.pillars = true;
        assert!(w.pillar_look().is_some());
        w.enabled = false;
        assert_eq!(w.pillar_look(), None, "the main switch is off");
        assert!(!w.in_effect().pillars);
        // they ask for nothing else: no snow, no fog
        w.enabled = true;
        assert!(!w.precipitation_on && !w.fog_on && w.pillar_look().is_some());
    }

    #[test]
    fn the_sliders_set_how_bright_and_how_high() {
        let look = |brightness, height| {
            WeatherSettings {
                enabled: true,
                pillars: true,
                pillars_brightness: brightness,
                pillars_height: height,
                ..Default::default()
            }
            .pillar_look()
            .expect("on")
        };
        let middle = look(0.5, 0.5);
        assert!((middle.gain - 1.0).abs() < 1e-5);
        assert!((middle.rise.atan().to_degrees() - 18.0).abs() < 1e-3);
        assert!(look(0.0, 0.5).gain < 0.21 && look(0.0, 0.5).gain > 0.0, "the faintest still shows");
        assert!(look(1.0, 0.5).gain > 4.9);
        assert!(look(0.5, 0.0).rise < middle.rise && middle.rise < look(0.5, 1.0).rise);
        // a settings file edited by hand
        assert_eq!(look(7.0, -3.0), look(1.0, 0.0));
        let vary = |pillars_variation| {
            WeatherSettings {
                enabled: true,
                pillars: true,
                pillars_variation,
                ..Default::default()
            }
            .pillar_look()
            .expect("on")
            .vary
        };
        assert_eq!([vary(-1.0), vary(0.0), vary(0.5), vary(1.0), vary(9.0)], [0.0, 0.0, 1.0, 2.0, 2.0]);
        assert_eq!(middle.vary, 1.0, "its default");
    }

    #[test]
    fn a_file_from_before_the_pillars_has_them_off() {
        let w: WeatherSettings = serde_json::from_str(r#"{"enabled":true,"amount":0.3}"#).expect("read");
        assert!(w.enabled && !w.pillars);
        assert_eq!(w.pillars_brightness, PILLARS_BRIGHTNESS_DEFAULT);
        assert_eq!(w.pillars_height, PILLARS_HEIGHT_DEFAULT);
        assert_eq!(w.pillars_variation, PILLARS_VARIATION_DEFAULT);
    }

    #[test]
    fn the_variable_parses() {
        let on = |brightness, height, variation| {
            Some(EnvPillars::On {
                brightness,
                height,
                variation,
            })
        };
        assert_eq!(parse(" OFF "), Some(EnvPillars::Off));
        assert_eq!(parse("0.7"), on(0.7, None, None));
        assert_eq!(parse("2, 0.25"), on(1.0, Some(0.25), None));
        assert_eq!(parse("0.5,0.4,1"), on(0.5, Some(0.4), Some(1.0)));
        assert_eq!(parse("0.5,,0"), on(0.5, None, Some(0.0)));
        assert_eq!(parse("0.5,high"), on(0.5, None, None));
        assert_eq!(parse("yes"), None);
        assert_eq!(parse("nan"), None);
    }
}
