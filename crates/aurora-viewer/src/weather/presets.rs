//! The user's own weather presets: the weather of the Aurora Weather window
//! kept under a name, on this computer only. Aurora's own.

use super::{WeatherPreset, WeatherSettings};
use serde::{Deserialize, Serialize};

/// The longest name of a saved preset (characters).
pub const PRESET_NAME_MAX: usize = 40;
/// The most presets saved (a settings file edited by hand keeps the first).
pub const SAVED_MAX: usize = 100;

/// A weather saved under a name. A setting added since it was saved takes
/// its default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWeather {
    pub name: String,
    pub weather: WeatherSettings,
}

/// The preset the weather is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurrentPreset {
    BuiltIn(WeatherPreset),
    /// Its place in [`WeatherSettings::saved`].
    Saved(usize),
}

impl WeatherSettings {
    /// What a preset never changes, taken from `own`: how well and how far
    /// the weather is drawn (this computer's choice, not the weather's),
    /// the textures that are not foliage, the auto mode and its limits, and
    /// the saved presets.
    fn keep_own(&mut self, own: &WeatherSettings) {
        self.auto.clone_from(&own.auto);
        self.quality = own.quality;
        self.puddle_distance = own.puddle_distance;
        self.snow_distance = own.snow_distance;
        self.snow_footprints_reach = own.snow_footprints_reach;
        self.snow_deep = own.snow_deep;
        self.snow_deep_reach = own.snow_deep_reach;
        self.fog_tier = own.fog_tier;
        self.debris_not_foliage.clone_from(&own.debris_not_foliage);
        self.saved.clone_from(&own.saved);
        self.touched = own.touched;
        self.former_region_weather = own.former_region_weather;
    }

    /// The weather a preset saves: turned on, without what a preset never
    /// changes.
    fn to_save(&self) -> WeatherSettings {
        let mut w = self.clone();
        w.keep_own(&WeatherSettings::default());
        w.enabled = true;
        w
    }

    /// Save the weather now under `name`, replacing one of the same name;
    /// false without a name, or a new one past [`SAVED_MAX`].
    pub fn save_preset(&mut self, name: &str) -> bool {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(PRESET_NAME_MAX).collect();
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let weather = self.to_save();
        let full = self.saved.len() >= SAVED_MAX;
        match self.saved.iter_mut().find(|s| s.name == name) {
            Some(s) => s.weather = weather,
            None if full => return false,
            None => self.saved.push(SavedWeather {
                name: name.to_owned(),
                weather,
            }),
        }
        true
    }

    /// Draw the `i`th saved preset (and turn the weather on).
    pub fn apply_saved(&mut self, i: usize) {
        let Some(saved) = self.saved.get(i) else { return };
        let mut w = saved.weather.clone();
        w.keep_own(self);
        w.enabled = true;
        *self = w;
    }

    /// The presets the weather is now (several when saved alike), none once
    /// a setting of it changed.
    pub fn drawn_presets(&self) -> Vec<CurrentPreset> {
        // (Aurora deciding, the weather is none of them)
        if self.auto.on {
            return Vec::new();
        }
        let now = self.to_save();
        let built_in = WeatherPreset::ALL
            .into_iter()
            .filter(|&preset| {
                // (turned off, the weather is no preset but Plain)
                let mut w = now.clone();
                w.apply_preset(preset);
                w == now && (self.enabled || preset == WeatherPreset::Clear)
            })
            .map(CurrentPreset::BuiltIn);
        let saved = self.saved.iter().enumerate();
        let saved = saved.filter(|(_, s)| self.enabled && s.weather.to_save() == now);
        built_in.chain(saved.map(|(i, _)| CurrentPreset::Saved(i))).collect()
    }

    /// The saved presets of a settings file, as they are saved here: named,
    /// on one line, no longer than the field takes, without presets of
    /// their own.
    pub fn tidy_saved(&mut self) {
        self.saved.retain_mut(|s| {
            let name: String = s.name.trim().chars().filter(|c| !c.is_control()).take(PRESET_NAME_MAX).collect();
            s.name = name.trim().to_owned();
            s.weather.saved.clear();
            !s.name.is_empty()
        });
        self.saved.truncate(SAVED_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storm() -> WeatherSettings {
        let mut w = WeatherSettings {
            quality: crate::weather::WeatherQuality::Low,
            snow_distance: 33.0,
            wind_from: 45.0,
            thunder: true,
            debris_pictures_leaves: vec!["leaf.png".into()],
            ..WeatherSettings::default()
        };
        w.apply_preset(WeatherPreset::DustStorm);
        w
    }

    #[test]
    fn a_saved_preset_brings_its_weather_back_and_keeps_the_computers_own() {
        let mut w = storm();
        assert!(w.save_preset("  My storm "));
        assert_eq!(w.saved[0].name, "My storm");
        assert!(w.drawn_presets().contains(&CurrentPreset::Saved(0)));
        w.apply_preset(WeatherPreset::BloodRain);
        w.wind_from = 200.0;
        w.thunder = false;
        w.debris_pictures_leaves.clear();
        w.quality = crate::weather::WeatherQuality::High;
        w.snow_distance = 90.0;
        w.touched = true;
        w.enabled = false;
        assert!(w.drawn_presets().is_empty());
        w.apply_saved(0);
        let was = storm();
        assert!(w.enabled && w.thunder && w.wind_from == 45.0 && w.tumbleweeds);
        assert_eq!(w.fog_colour, was.fog_colour);
        assert_eq!(w.debris_pictures_leaves, was.debris_pictures_leaves);
        assert!(w.drawn_presets().contains(&CurrentPreset::Saved(0)));
        // how it is drawn stays the computer's
        assert_eq!(w.quality, crate::weather::WeatherQuality::High);
        assert!(w.snow_distance == 90.0 && w.touched && w.saved.len() == 1);
        // a change is no preset any more; a missing one changes nothing
        w.wind_max = 0.2;
        assert!(w.drawn_presets().is_empty());
        let before = w.clone();
        w.apply_saved(7);
        assert_eq!(w, before);
    }

    #[test]
    fn a_name_is_trimmed_cut_and_replaces_its_namesake() {
        let mut w = storm();
        assert!(!w.save_preset("   ") && w.saved.is_empty());
        assert!(w.save_preset("a") && w.save_preset("b"));
        w.wind_max = 0.1;
        assert!(w.save_preset(" a "));
        assert_eq!(w.saved.len(), 2);
        assert_eq!(w.saved[0].weather.wind_max, 0.1);
        // the presets saved hold no presets themselves
        assert!(w.saved.iter().all(|s| s.weather.saved.is_empty()));
        assert!(w.save_preset(&"é".repeat(100)));
        assert_eq!(w.saved[2].name.chars().count(), PRESET_NAME_MAX);
        // no more than SAVED_MAX: a new name is refused, a namesake replaced
        for i in w.saved.len()..SAVED_MAX {
            assert!(w.save_preset(&format!("p{i}")));
        }
        assert!(!w.save_preset("one too many") && w.saved.len() == SAVED_MAX);
        assert!(w.save_preset("a"));
        let mut many = w.clone();
        many.saved.extend(w.saved.clone());
        many.tidy_saved();
        assert_eq!(many.saved.len(), SAVED_MAX);
    }

    #[test]
    fn the_built_in_presets_are_recognised() {
        for preset in WeatherPreset::ALL {
            let mut w = WeatherSettings::default();
            w.apply_preset(preset);
            assert_eq!(w.drawn_presets(), [CurrentPreset::BuiltIn(preset)], "{preset:?}");
        }
        // saved, it is both
        let mut w = WeatherSettings::default();
        w.apply_preset(WeatherPreset::Ash);
        w.save_preset("Ash fall");
        assert!(w.drawn_presets().contains(&CurrentPreset::Saved(0)));
    }

    #[test]
    fn saved_presets_survive_the_settings_file() {
        let mut w = storm();
        w.rain_opacity = 1.0 / 3.0;
        w.save_preset("Storm");
        let text = serde_json::to_string(&w).expect("written");
        let back: WeatherSettings = serde_json::from_str(&text).expect("read");
        assert_eq!(back, w);
        assert!(back.drawn_presets().contains(&CurrentPreset::Saved(0)));
        // a file from before has none, and none writes nothing
        let old: WeatherSettings = serde_json::from_str("{}").expect("read");
        assert!(old.saved.is_empty());
        assert!(!serde_json::to_string(&old).expect("written").contains("\"saved\""));
        // one saved by an older version takes the defaults of what it lacks
        let part: WeatherSettings = serde_json::from_str(r#"{"saved":[{"name":"x","weather":{"amount":0.3}}]}"#).expect("read");
        assert_eq!(part.saved[0].weather.amount, 0.3);
        assert_eq!(part.saved[0].weather.wind_from, WeatherSettings::default().wind_from);
        // a file edited by hand is put right
        let mut hand: WeatherSettings =
            serde_json::from_str(r#"{"saved":[{"name":" \n "},{"name":"a\nb","weather":{"saved":[{"name":"in"}]}}]}"#).expect("read");
        hand.tidy_saved();
        assert_eq!(hand.saved.len(), 1);
        assert!(hand.saved[0].name == "ab" && hand.saved[0].weather.saved.is_empty());
        // what is drawn carries no presets
        assert!(w.in_effect().saved.is_empty());
    }
}
