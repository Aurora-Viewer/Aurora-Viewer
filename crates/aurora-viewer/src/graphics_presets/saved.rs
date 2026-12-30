// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/app_settings/graphic_preset_controls.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (the preset controls list)
//   newview/llpresetsmanager.cpp, newview/llpresetsmanager.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Jonathan Yap (STORM-2082, graphics presets) and
//     Ansariel Hiller (FS:Ansariel, preset controls apart from the XUI)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Named quality snapshots, following LLPresetsManager::savePreset/loadPreset
//! (indra/newview/llpresetsmanager.cpp). Only an explicit set of rendering
//! controls is stored: never account data, environment, hardware selection,
//! frame pacing or other preferences. The library lives in settings.json.

use crate::settings::Settings;

macro_rules! quality_fields {
    ($($field:ident: $ty:ty = $default:expr),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(default)]
        pub struct Saved {
            pub quality: super::Values,
            $(pub $field: $ty,)+
        }

        impl Default for Saved {
            fn default() -> Self {
                // Build defaults directly instead of calling Settings::default(),
                // which constructs a full Settings + KeyBindings on the stack
                // while serde is already deserializing the outer Settings.
                Self {
                    quality: super::Values::default(),
                    $($field: $default,)+
                }
            }
        }

        impl Saved {
            #[allow(clippy::clone_on_copy)] // The allowlist mixes scalar and structured settings.
            pub fn read(s: &Settings) -> Self {
                Self { quality: super::Values::read(s), $($field: s.$field.clone(),)+ }
            }

            #[allow(clippy::clone_on_copy)]
            pub(crate) fn write(&self, s: &mut Settings) {
                self.quality.write(s);
                $(s.$field = self.$field.clone();)+
            }
        }
    };
}

quality_fields! {
    max_attachment_area: f32 = 1000.0,
    avatar_physics: bool = true,
    shadows: bool = true,
    exposure: f32 = 1.0,
    water_effects: crate::settings::WaterEffectsSettings = crate::settings::WaterEffectsSettings::default(),
    specular_aa: bool = true,
    colored_sky_ambient: bool = false,
    tonemapper: u8 = 1,
    tonemap_mix: f32 = crate::settings::TONEMAP_MIX,
    dof: crate::dof::Settings = crate::dof::Settings::default(),
    motion_blur: crate::motion_blur::Settings = crate::motion_blur::Settings::default(),
    occlusion_culling: bool = true,
    // FSR's mode and sharpening, with the anti-aliasing of `quality`: the
    // levels never choose FSR, a saved profile can
    fsr_quality: u8 = 1,
    fsr_sharpness: u32 = 80,
}

impl Saved {
    /// Photo quality temporarily raises rendering controls. Save the user's
    /// controls, just as Settings::save does, rather than those temporary ones.
    pub fn capture(s: &Settings) -> Self {
        let mut saved = Self::read(s);
        if let Some(held) = &s.photo_held {
            (saved.quality, saved.shadows) = held.user_values(s);
        }
        saved
    }

    /// What a profile saved now holds: the user's own values, never a test
    /// variable's, which are this launch's alone, nor the draw distance steps'.
    pub fn capture_own(s: &Settings) -> Self {
        Self::capture(&s.own())
    }

    pub fn apply(&self, s: &mut Settings) {
        // Treat persisted values as external data. Sanitize in an isolated
        // settings object, then copy only our allowlist into the live one.
        let mut quality = Settings::default();
        self.write(&mut quality);
        quality.shadows = quality.shadow_quality > 0;
        let values = Self::read(&quality.sanitized());
        s.choose(|s| {
            values.write(s);
            crate::settings::autotune::Hold::chosen(s);
        });
    }
}

/// Names are labels, never file paths. Keep them compact and single-line.
pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// Selection is an identity, not a comparison: identical profiles stay distinct.
pub fn selected(s: &Settings) -> Option<&str> {
    s.graphics_saved_active
        .as_deref()
        .filter(|name| s.graphics_saved.contains_key(*name))
}

pub fn select(s: &mut Settings, name: &str) -> bool {
    let Some(saved) = s.graphics_saved.get(name).cloned() else {
        return false;
    };
    saved.apply(s);
    s.graphics_saved_active = Some(name.to_owned());
    true
}

/// Whether the selected profile holds other values than Save would write
/// (`Settings::own_profile`).
pub fn modified(s: &Settings) -> bool {
    selected(s).is_some_and(|name| s.graphics_saved[name] != s.own_profile())
}

pub fn save_selected(s: &mut Settings) -> bool {
    let Some(name) = selected(s).map(str::to_owned) else {
        return false;
    };
    let saved = s.own_profile();
    // (chosen: also where a demo's profile took the place of the user's own)
    s.choose(|s| {
        s.graphics_saved.insert(name.clone(), saved.clone());
    });
    true
}

pub fn choices(s: &Settings) -> Vec<(String, bool)> {
    let selected = selected(s);
    s.graphics_saved
        .keys()
        .map(|name| (name.clone(), selected == Some(name.as_str())))
        .collect()
}

pub fn demo(s: &mut Settings) {
    use super::Preset;
    let mut sample = Settings::default();
    Preset::Potato.apply(&mut sample);
    s.graphics_saved.insert("My fast profile".into(), Saved::read(&sample));
    Preset::High.apply(&mut sample);
    sample.draw_distance = 160.0;
    let photo = Saved::read(&sample);
    s.graphics_saved.insert("My photo profile".into(), photo.clone());
    s.graphics_saved.insert("My photo profile (copy)".into(), photo);
    select(s, "My photo profile");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics_presets::Preset;

    #[test]
    fn graphics_saved_default_matches_settings_default() {
        assert_eq!(Saved::default(), Saved::read(&Settings::default()));
    }

    #[test]
    fn graphics_saved_demo_profile_is_modified_only_by_hand() {
        let mut s = Settings::default();
        s.hold_over(demo);
        assert_eq!(selected(&s), Some("My photo profile"));
        assert!(!modified(&s), "as the demo made it");
        s.draw_distance += 32.0;
        assert!(modified(&s));
        assert!(save_selected(&mut s) && !modified(&s), "Save clears it");
    }

    /// `AURORA_DEMO_BARS=profiles` beside `AURORA_SHADOWS=0`, whatever the
    /// user's own shadows are.
    #[test]
    fn graphics_saved_demo_profile_never_takes_another_variables_value() {
        for user in [0, 1, 2] {
            let mut s = Settings {
                shadows: user > 0,
                shadow_quality: user,
                ..Settings::default()
            };
            s.hold_over(|s| {
                demo(s);
                (s.shadows, s.shadow_quality) = (false, 0);
            });
            let name = "My photo profile";
            let mut photo = s.graphics_saved[name].clone();
            assert!(photo.shadows && photo.quality.shadow_quality > 0);
            assert!(!modified(&s), "nothing changed by hand, user {user}");
            s.draw_distance += 32.0;
            photo.quality.draw_distance += 32.0;
            assert!(modified(&s) && save_selected(&mut s));
            assert!(s.graphics_saved[name] == photo, "the draw distance alone, user {user}");
            assert!(s.to_saved().graphics_saved[name] == photo, "in the file too, user {user}");
            assert!(!modified(&s));
            (s.shadows, s.shadow_quality) = (true, 3);
            assert!(modified(&s) && save_selected(&mut s) && !modified(&s));
            assert_eq!(s.graphics_saved[name].quality.shadow_quality, 3, "chosen by hand, user {user}");
        }
    }

    #[test]
    fn graphics_saved_roundtrip_restores_quality_without_other_preferences() {
        let mut s = Settings::default();
        Preset::Deluxe.apply(&mut s);
        s.draw_distance = 224.0;
        s.dof.enabled = true;
        s.water_effects.enabled = true;
        let saved = Saved::capture(&s);
        s.graphics_saved.insert("Photo / nuit 🌙".into(), saved.clone());
        let json = serde_json::to_string(&s).expect("serialize settings");
        let mut loaded: Settings = serde_json::from_str(&json).expect("load settings");
        Preset::Potato.apply(&mut loaded);
        loaded.fps_cap = false;
        loaded.fps_limit = 144;
        loaded.vsync = false;
        loaded.background_fps_limit = 7;
        loaded.time_of_day = 2;
        loaded.ui_scale = 1.5;
        loaded.graphics_saved["Photo / nuit 🌙"].clone().apply(&mut loaded);
        assert_eq!(Saved::read(&loaded), saved);
        assert_eq!((loaded.fps_cap, loaded.fps_limit, loaded.vsync), (false, 144, false));
        assert_eq!((loaded.background_fps_limit, loaded.time_of_day, loaded.ui_scale), (7, 2, 1.5));
        let snapshot = serde_json::to_value(&saved).expect("serialize quality snapshot");
        for unrelated in ["username", "camera", "time_of_day", "fps_cap", "ui_scale", "graphics_saved"] {
            assert!(snapshot.get(unrelated).is_none(), "profile excludes {unrelated}");
        }
        select(&mut loaded, "Photo / nuit 🌙");
        assert_eq!(choices(&loaded), vec![("Photo / nuit 🌙".into(), true)]);
        loaded.draw_distance += 1.0;
        assert!(choices(&loaded)[0].1, "editing keeps the selected identity");
        assert_eq!(loaded.graphics_saved.len(), 1);
        loaded.reset_keeping_account();
        assert_eq!(loaded.graphics_saved.len(), 1, "resetting preferences keeps the saved library");
        assert!(selected(&loaded).is_none(), "resetting preferences clears the selected identity");
    }

    #[test]
    fn graphics_saved_selection_distinguishes_identical_profiles_and_save_updates_only_the_selected_name() {
        let mut s = Settings::default();
        let original = Saved::capture(&s);
        s.graphics_saved.insert("Test".into(), original.clone());
        s.graphics_saved.insert("Test 2".into(), original.clone());
        assert!(
            choices(&s).iter().all(|(_, active)| !active),
            "equal values do not select a profile"
        );
        assert!(!save_selected(&mut s), "no implicit overwrite target");
        for name in ["Test", "Test 2", "Test"] {
            assert!(select(&mut s, name));
            assert_eq!(choices(&s).iter().filter(|(_, active)| *active).count(), 1);
            assert_eq!(selected(&s), Some(name));
        }
        s.draw_distance = 224.0;
        assert_eq!(selected(&s), Some("Test"));
        assert!(save_selected(&mut s));
        assert_eq!(s.graphics_saved["Test"].quality.draw_distance, 224.0);
        assert_eq!(s.graphics_saved["Test 2"], original);
        let json = serde_json::to_string(&s).expect("serialize selected identity");
        let mut restored: Settings = serde_json::from_str(&json).expect("restore selected identity");
        assert_eq!(selected(&restored), Some("Test"));
        assert!(!select(&mut restored, "Missing"));
        assert_eq!(selected(&restored), Some("Test"));
        Preset::High.apply(&mut restored);
        assert!(selected(&restored).is_none(), "choosing a built-in level leaves the saved profile");
        restored.graphics_saved_active = Some("Missing".into());
        assert!(restored.sanitized().graphics_saved_active.is_none());
    }

    #[test]
    fn graphics_saved_sanitizes_external_values_and_supports_older_entries() {
        let mut saved: Saved = serde_json::from_str("{}").expect("partial saved quality");
        saved.quality.draw_distance = crate::settings::DRAW_DISTANCE_MAX;
        let mut s = Settings::default();
        saved.apply(&mut s);
        assert_eq!(s.draw_distance, crate::settings::DRAW_DISTANCE_MAX);
        saved.quality.draw_distance = 99_999.0;
        saved.quality.shadow_quality = 255;
        saved.quality.antialiasing = 255;
        saved.dof.f_number = f32::NAN;
        saved.apply(&mut s);
        assert_eq!(s.draw_distance, crate::settings::DRAW_DISTANCE_MAX);
        assert!(s.shadow_quality <= 4);
        assert!(s.antialiasing <= 7);
        assert!(s.dof.f_number.is_finite());
        assert_eq!(s.graphics_saved.len(), 0);
        assert!(valid_name(" Photo / nuit 🌙 "));
        assert!(!valid_name("  "));
        assert!(!valid_name("two\nlines"));
        assert!(!valid_name(&"a".repeat(65)));
    }

    #[test]
    fn graphics_saved_keeps_the_fsr_mode_and_older_entries_take_the_defaults() {
        let mut s = Settings {
            antialiasing: 7,
            fsr_quality: 3,
            fsr_sharpness: 25,
            ..Settings::default()
        };
        let saved = Saved::capture(&s);
        let json = serde_json::to_value(&saved).expect("serialize the profile");
        s.antialiasing = 6;
        s.fsr_quality = 0;
        s.fsr_sharpness = 100;
        saved.apply(&mut s);
        assert_eq!((s.antialiasing, s.fsr_quality, s.fsr_sharpness), (7, 3, 25));
        let mut old = json;
        let fields = old.as_object_mut().expect("profile object");
        fields.remove("fsr_quality");
        fields.remove("fsr_sharpness");
        let old: Saved = serde_json::from_value(old).expect("profile saved before FSR");
        old.apply(&mut s);
        let d = Settings::default();
        assert_eq!(
            (s.antialiasing, s.fsr_quality, s.fsr_sharpness),
            (7, d.fsr_quality, d.fsr_sharpness)
        );
        let mut bad: Saved = serde_json::from_str("{}").expect("partial profile");
        bad.fsr_quality = 200;
        bad.fsr_sharpness = 9_999;
        bad.apply(&mut s);
        assert!(s.fsr_quality <= 4 && s.fsr_sharpness <= 100);
    }

    /// LLPresetsManager saves RenderGlow with a graphics preset
    /// (app_settings/graphic_preset_controls.xml) and loading it puts it back,
    /// where a level leaves it alone (#2388).
    #[test]
    fn graphics_saved_restores_the_glow_it_was_saved_with() {
        let mut s = Settings::default();
        Preset::High.apply(&mut s);
        s.glow = false;
        s.graphics_saved.insert("No glow".into(), Saved::capture(&s));
        s.glow = true;
        s.graphics_saved.insert("Glow".into(), Saved::capture(&s));
        assert!(select(&mut s, "No glow"));
        assert!(!s.glow);
        Preset::Deluxe.apply(&mut s);
        assert!(!s.glow, "a level after the profile keeps its glow");
        assert!(select(&mut s, "Glow"));
        assert!(s.glow);
    }

    #[test]
    fn graphics_saved_captures_user_quality_while_photo_boost_is_active() {
        let mut s = Settings::default();
        Preset::Low.apply(&mut s);
        let user = Saved::read(&s);
        s.photo_held = Some(crate::snapshot::quality::boost(&mut s));
        assert_ne!(Saved::read(&s), user);
        assert_eq!(Saved::capture(&s), user);
        s.graphics_saved.insert("My quality".into(), user);
        s.graphics_saved_active = Some("My quality".into());
        assert!(choices(&s)[0].1);
    }

    #[test]
    fn graphics_saved_captures_the_users_draw_distance_during_its_steps() {
        use std::time::{Duration, Instant};
        let mut s = Settings {
            draw_distance: 256.0,
            ..Settings::default()
        };
        let user = Saved::read(&s);
        let (steps, first) = crate::settings::draw_stepping::start(None, s.draw_distance, Duration::from_secs(20), Instant::now());
        (s.draw_stepping, s.draw_distance) = (Some(steps), first);
        assert_ne!(Saved::read(&s), user);
        assert_eq!(Saved::capture_own(&s), user);
    }

    /// 256 m chosen by the user, the draw distance steps under way at `step`,
    /// with or without an Autotune that brought it down to 100 m.
    fn stepping_at(step: f32, tuned: bool) -> Settings {
        use crate::settings::autotune::{Hold, Tuned};
        use std::time::{Duration, Instant};
        let mut s = Settings {
            draw_distance: 256.0,
            ..Settings::default()
        };
        if tuned {
            let mut hold = Hold::new(&s);
            let to = Tuned {
                draw_distance: 100.0,
                max_avatars: s.max_avatars,
            };
            hold.write(&mut s, to);
            s.autotune_hold = Some(hold);
        }
        let (mut steps, _) = crate::settings::draw_stepping::start(None, s.draw_distance, Duration::from_secs(20), Instant::now());
        steps.step = step;
        (s.draw_stepping, s.draw_distance) = (Some(steps), step);
        s
    }

    /// "Save as…" then "Save" while the draw distance climbs: both have the
    /// user's distance, and the profile shows no change of theirs.
    #[test]
    fn graphics_saved_save_during_the_steps_keeps_the_users_draw_distance() {
        for tuned in [false, true] {
            let mut s = stepping_at(64.0, tuned);
            s.graphics_saved.insert("Mine".into(), Saved::capture_own(&s));
            s.graphics_saved_active = Some("Mine".into());
            assert!(!modified(&s), "just saved, tuned {tuned}");
            s.max_complexity += 1_000;
            assert!(modified(&s), "changed by hand, tuned {tuned}");
            assert!(save_selected(&mut s) && !modified(&s), "Save clears it, tuned {tuned}");
            assert_eq!(s.graphics_saved["Mine"].quality.draw_distance, 256.0, "tuned {tuned}");
            assert!(
                s.draw_stepping.is_some() && s.draw_distance == 64.0,
                "still climbing, tuned {tuned}"
            );
        }
    }

    /// A distance chosen while the draw distance climbs is the user's, also
    /// where it is the very distance of the step: the steps end on it. One
    /// set on the slider can only differ from the step, which shows there.
    #[test]
    fn a_draw_distance_chosen_at_the_step_ends_the_steps() {
        let near = Saved::read(&Settings {
            draw_distance: 64.0,
            ..Settings::default()
        });
        let choices: [(&str, fn(&mut Settings)); 3] = [
            ("a level", |s| Preset::Potato.apply(s)),
            ("a saved profile", |s| assert!(select(s, "Near"))),
            ("Debug Settings", |s| {
                crate::settings::registry::set(s, "draw_distance", serde_json::json!(64.0)).expect("set");
            }),
        ];
        for tuned in [false, true] {
            for (what, choose) in choices {
                let mut s = stepping_at(64.0, tuned);
                s.graphics_saved.insert("Near".into(), near.clone());
                choose(&mut s);
                assert_eq!(s.draw_stepping, None, "{what}, tuned {tuned}");
                assert_eq!(s.draw_distance, 64.0, "{what}, tuned {tuned}");
                assert_eq!(s.to_saved().draw_distance, 64.0, "{what} in the file, tuned {tuned}");
            }
            let mut s = stepping_at(64.0, tuned);
            s.draw_distance = 80.0;
            assert_eq!(s.to_saved().draw_distance, 80.0, "the slider, tuned {tuned}");
        }
    }
}
