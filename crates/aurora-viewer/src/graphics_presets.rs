// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfeaturemanager.cpp, newview/llfeaturemanager.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/graphic_preset_controls.xml,
//   newview/featuretable.txt, newview/featuretable_mac.txt
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (the preset controls list)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Graphics presets of Preferences › Graphics: five levels, from a very
//! modest machine to everything a strong card can afford. Each level writes
//! the same set of quality settings; when one of them is then changed by
//! hand, no level matches any more and the row shows "Custom", like
//! Firestorm's "Quality and speed" slider once a setting moved
//! (LLFeatureManager::setGraphicsLevel, indra/newview/llfeaturemanager.cpp;
//! the values follow the Low, LowMid, Mid, High and Ultra lists of
//! indra/newview/featuretable.txt, mapped onto Aurora's settings).
//!
//! From Medium up the levels go beyond the Legacy Viewer's lists with
//! Aurora's own effects, which the Legacy Viewer has no level for (decided by
//! the human on 2026-10-17): the ambient occlusion by GTAO (gtao.rs in
//! aurora-render, its specular occlusion following it) at Low quality in
//! Medium (about 0.1 ms at 2560 x 1369 in the demo crowd), High quality in
//! High and Ultra in Deluxe; the contact shadows of the sun in High and
//! Deluxe; the screen-space indirect light, still marked experimental in the
//! page, in Deluxe only (High is the level a new profile gets on most
//! dedicated cards, and the indirect light is not measured on a mid-range
//! one yet). Deluxe also keeps the draw distance at 192 m, where the Legacy
//! Viewer's Ultra has 256. The bloom, experimental, stays off in every level.
//! Potato and Low have none of these; outside the levels they are all off by
//! default.
//!
//! Deluxe became "Deluxe (RT)" in settings version 46 (decided by the
//! human on 2026-11-22): High's values, with the shadows of the sun and of
//! the local lights and the indirect light traced by the graphics card
//! (`RayTracingSettings::DELUXE`, aurora-render's rt_*.rs), and the
//! projectors' shadows on as in the former Deluxe (a tester's report: the
//! rays skip a projector whose shadows are off). No other level
//! traces. The former Deluxe is kept as [`deluxe_v45`] for the migrations
//! and the photo's maxima; a profile still exactly on it moves to High once
//! ([`upgrade_deluxe_to_high`]). The Legacy Viewer has no traced level.
//!
//! The avatar physics detail follows the Legacy Viewer's lists too (0 in
//! Potato, 0.75 in Low, 1 above); the physics switch itself is not a level's.
//! So does the maximum texture resolution (RenderMaxTextureResolution: 512
//! in Potato, 1024 in Low, 2048 above).
//! Aurora simplifies PBR materials on objects and terrain in Potato to save
//! video memory. The Second Life viewer, Firestorm and Alchemy have a separate
//! HDR and emissive option, which remains independent here.
//!
//! What a level does not touch: the texture memory (sized from the video
//! memory), the frame rate limits and vertical sync (comfort, not quality),
//! occlusion culling (only a gain), the environment and the image tuning
//! (exposure, tone mapping), the limits of the worn surface and of the
//! complexity rule, which are choices about other people, and the Glow
//! switch: RenderGlow is in none of the Legacy Viewer's lists, so its
//! quality slider never turns it back on (#2388). A saved profile
//! (`saved.rs`) does restore the Glow it was saved with, as the Legacy
//! Viewer's graphics presets do (RenderGlow is in
//! app_settings/graphic_preset_controls.xml).
//!
//! A Mac has a sixth set of values (`mac_mid_high`), the Legacy Viewer's Mac
//! "MidHigh" table: not a level of the row (it does not rise from Medium in
//! every setting), but a new Mac profile's default where other systems start
//! on Medium, and the one-time move of a Mac profile still exactly on that
//! former default.
//!
//! An iPad has its own (`ipad`): Medium drawn by Apple MetalFX at FSR's
//! quality mode, a new iPad profile's default where its GPU has MetalFX.

use crate::settings::{MAX_TEXTURE_RESOLUTION, Settings};

pub(crate) mod saved;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Potato,
    Low,
    Medium,
    High,
    Deluxe,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::Potato, Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Potato => aurora_i18n::tr!("ui-options-preset-potato"),
            Preset::Low => aurora_i18n::tr!("ui-options-preset-low"),
            Preset::Medium => aurora_i18n::tr!("ui-options-preset-medium"),
            Preset::High => aurora_i18n::tr!("ui-options-preset-high"),
            Preset::Deluxe => aurora_i18n::tr!("ui-options-preset-deluxe"),
        }
    }

    /// The name accepted by `AURORA_GRAPHICS_PRESET`.
    pub fn from_name(name: &str) -> Option<Preset> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "potato" => Preset::Potato,
            "low" => Preset::Low,
            "medium" => Preset::Medium,
            "high" => Preset::High,
            "deluxe" => Preset::Deluxe,
            _ => return None,
        })
    }

    pub fn values(self) -> Values {
        match self {
            // featuretable "Low": 64 m, LOD 1.5, 3 full avatars at 35 k,
            // 256 particles, textures at 512 px at most, no shadows, SSAO,
            // water or probe reflections,
            // no anti-aliasing, anisotropy or sharpening, no HDR and Emissive
            // (RenderDisableVintageMode 0)
            Preset::Potato => Values {
                draw_distance: 64.0,
                lod_factor: 1.5,
                tree_lod_factor: 0.0,
                max_avatars: 3,
                max_complexity: 35_000,
                max_particles: 256,
                shadow_quality: 0,
                projector_shadows: false,
                projector_shadow_limit: 2,
                ssao: 0,
                ao_method: 0,
                gtao_quality: 2,
                water_reflections: 0,
                mirrors: 0,
                ssr: false,
                reflection_probes: 0,
                probe_count: 8,
                antialiasing: 0,
                blend_order: 0,
                anisotropy: 1,
                sharpen: 0.0,
                // never written by a level (`apply`): the default
                glow: true,
                avatar_physics_detail: 0.0,
                hdr_emissive: false,
                pbr_enabled: false,
                max_texture_resolution: 512,
                // RenderLocalLightCount 8
                local_light_count: 8,
                effects: Effects::OFF,
            },
            // "LowMid": 96 m, LOD 2, 5 avatars at 100 k, 2,048 particles,
            // textures at 1024 px at most, still nothing of the deferred effects nor HDR and Emissive
            Preset::Low => Values {
                draw_distance: 96.0,
                lod_factor: 2.0,
                tree_lod_factor: 0.5,
                max_avatars: 5,
                max_complexity: 100_000,
                max_particles: 2048,
                shadow_quality: 0,
                projector_shadows: false,
                projector_shadow_limit: 2,
                ssao: 0,
                ao_method: 0,
                gtao_quality: 2,
                water_reflections: 0,
                mirrors: 0,
                ssr: false,
                reflection_probes: 0,
                probe_count: 32,
                antialiasing: 0,
                blend_order: 0,
                anisotropy: 1,
                sharpen: 0.0,
                glow: true,
                avatar_physics_detail: 0.75,
                hdr_emissive: false,
                pbr_enabled: true,
                max_texture_resolution: 1024,
                local_light_count: ALL_LIGHTS,
                effects: Effects::OFF,
            },
            // "Mid": 128 m, 7 avatars at 200 k, 4,096 particles, FXAA,
            // anisotropy, manual reflection probes; no shadows yet; and
            // Aurora's ambient occlusion by GTAO at Low quality
            Preset::Medium => Values {
                draw_distance: 128.0,
                lod_factor: 2.0,
                tree_lod_factor: 0.5,
                max_avatars: 7,
                max_complexity: 200_000,
                max_particles: 4096,
                shadow_quality: 0,
                projector_shadows: false,
                projector_shadow_limit: 2,
                ssao: 1,
                ao_method: 1,
                gtao_quality: 0,
                water_reflections: 0,
                mirrors: 0,
                ssr: false,
                reflection_probes: 1,
                probe_count: 64,
                antialiasing: 1,
                blend_order: 4,
                anisotropy: 8,
                sharpen: 0.0,
                glow: true,
                avatar_physics_detail: 1.0,
                hdr_emissive: true,
                pbr_enabled: true,
                max_texture_resolution: MAX_TEXTURE_RESOLUTION,
                local_light_count: ALL_LIGHTS,
                effects: Effects::OFF,
            },
            // "High": 11 avatars at 300 k, sun and moon shadows (detail 1:
            // no projector shadows), ambient occlusion (by GTAO at High
            // quality, Aurora's method, where the Legacy Viewer has its SSAO),
            // water reflection, probes with the terrain, SMAA and CAS
            // sharpening at 0.4; and Aurora's contact shadows
            Preset::High => Values {
                draw_distance: 128.0,
                lod_factor: 2.0,
                tree_lod_factor: 0.5,
                max_avatars: 11,
                max_complexity: 300_000,
                max_particles: 4096,
                shadow_quality: 2,
                projector_shadows: false,
                projector_shadow_limit: 2,
                ssao: 1,
                ao_method: 1,
                gtao_quality: 2,
                water_reflections: 1,
                mirrors: 0,
                ssr: false,
                reflection_probes: 2,
                probe_count: 128,
                antialiasing: 6,
                blend_order: 4,
                anisotropy: 8,
                sharpen: 0.4,
                glow: true,
                avatar_physics_detail: 1.0,
                hdr_emissive: true,
                pbr_enabled: true,
                max_texture_resolution: MAX_TEXTURE_RESOLUTION,
                local_light_count: ALL_LIGHTS,
                effects: Effects::HIGH,
            },
            // Deluxe (RT): High, with the shadows and the indirect light
            // traced (module comment), and the projectors' shadows on as
            // the former Deluxe had them: the rays trace a projector only
            // when they are (aurora-render rt_shadows.rs `traced_lights`)
            Preset::Deluxe => Values {
                effects: Effects::DELUXE,
                projector_shadows: true,
                ..Preset::High.values()
            },
        }
    }

    /// The level of a new profile, from the graphics card, like Firestorm's
    /// first launch (LLFeatureManager::loadGPUClass then
    /// applyRecommendedSettings): Medium on an integrated GPU or a dedicated
    /// one under 2 GB of video memory (the threshold applyBaseMasks tests
    /// for its VRAMLT2GB mask, a list Firestorm's table leaves empty today:
    /// lowering the level there is Aurora's own rule), High otherwise; one
    /// level lower with less than 8 GB of system memory, as Firestorm does on
    /// Windows.
    /// Firestorm ranks the card by a memory-bandwidth benchmark; Aurora asks
    /// wgpu for the kind of adapter and its memory instead. An unknown size
    /// counts as enough.
    pub fn for_machine(integrated: bool, vram_mb: Option<u64>, system_mb: Option<u64>) -> Preset {
        const SMALL_VRAM_MB: u64 = 2048;
        const MIN_SYSTEM_MB: u64 = 8 * 1024;
        let level = if integrated || vram_mb.is_some_and(|v| v < SMALL_VRAM_MB) {
            Preset::Medium
        } else {
            Preset::High
        };
        if system_mb.is_some_and(|m| m < MIN_SYSTEM_MB) {
            level.lower()
        } else {
            level
        }
    }

    fn lower(self) -> Preset {
        match self {
            Preset::Potato | Preset::Low => Preset::Potato,
            Preset::Medium => Preset::Low,
            Preset::High => Preset::Medium,
            Preset::Deluxe => Preset::High,
        }
    }

    /// Writes the level's settings (the shadow switch follows its quality,
    /// like the slider of the page). The Glow switch stays the user's
    /// (module comment).
    pub fn apply(self, s: &mut Settings) {
        s.choose(|s| {
            Values {
                glow: s.glow,
                ..self.values()
            }
            .write(s);
            crate::settings::autotune::Hold::chosen(s);
            s.graphics_saved_active = None;
            // the weather's quality follows the level, but is not one of its
            // values: choosing it in the Weather section keeps the level shown
            s.weather.quality = self.weather_quality();
        });
    }

    /// The Weather quality a level sets.
    pub fn weather_quality(self) -> crate::weather::WeatherQuality {
        use crate::weather::WeatherQuality;
        match self {
            Preset::Potato | Preset::Low => WeatherQuality::Low,
            Preset::Medium => WeatherQuality::Medium,
            Preset::High | Preset::Deluxe => WeatherQuality::High,
        }
    }

    /// The level whose settings are exactly those of `s`, if any.
    pub fn matching(s: &Settings) -> Option<Preset> {
        let current = Values::read(s).as_shown();
        Preset::ALL.into_iter().find(|p| p.values().as_shown() == current)
    }
}

/// The iPad's default: Medium, drawn by Apple MetalFX at FSR's quality mode
/// (the world at two thirds of the screen's size). Aurora's own: neither
/// Firestorm nor Alchemy runs on an iPad. Measured on an iPad Pro 13-inch
/// (M5) in the demo, 2026-12-07: 52 to 59 fps, against 46 with Medium's FXAA
/// at full size and 34 to 38 with FSR, for the same picture. Applied on
/// iPadOS only, where MetalFX can draw, but built and tested on every system.
pub(crate) mod ipad {
    use super::{Preset, Settings, Values};

    /// FSR 3.1 in the anti-aliasing choices: MetalFX draws in its place.
    const FSR: u8 = 7;
    /// FSR's quality mode.
    const QUALITY: u8 = 1;

    pub(crate) fn values() -> Values {
        Values {
            antialiasing: FSR,
            ..Preset::Medium.values()
        }
    }

    /// Writes the iPad default: the level's values and MetalFX, which is the
    /// device's choice rather than a level's.
    pub(crate) fn apply(s: &mut Settings) {
        values().write(s);
        s.fsr_quality = QUALITY;
        s.metalfx = true;
        s.graphics_saved_active = None;
    }

    /// Whether the profile is exactly the iPad default.
    pub(crate) fn matches(s: &Settings) -> bool {
        s.metalfx && s.fsr_quality == QUALITY && Values::read(s).as_shown() == values().as_shown()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_ipad_default_is_medium_drawn_by_metalfx() {
            let mut s = Settings::default();
            apply(&mut s);
            assert!(s.metalfx);
            assert_eq!((s.antialiasing, s.fsr_quality), (FSR, QUALITY));
            assert_eq!(
                Values {
                    antialiasing: Preset::Medium.values().antialiasing,
                    ..Values::read(&s)
                }
                .as_shown(),
                Preset::Medium.values().as_shown(),
                "every other value is Medium's"
            );
        }

        #[test]
        fn the_ipad_default_is_recognized_and_is_not_a_level() {
            let mut s = Settings::default();
            apply(&mut s);
            assert!(matches(&s));
            assert_eq!(Preset::matching(&s), None, "it is the iPad default, not a row level");
            // MetalFX turned off in Preferences: FSR draws, not the default
            s.metalfx = false;
            assert!(!matches(&s));
            apply(&mut s);
            s.fsr_quality = 3;
            assert!(!matches(&s));
            apply(&mut s);
            Preset::Medium.apply(&mut s);
            assert!(!matches(&s));
        }
    }
}

/// The Legacy Viewer's Mac "MidHigh" default: indra/newview/featuretable_mac.txt,
/// the list of GPU class 3, at which `LLFeatureManager::loadGPUClass`
/// (indra/newview/llfeaturemanager.cpp) caps Apple GPUs ("high throughput,
/// low capability"). Applied on macOS only, but built and tested on every
/// system.
pub(crate) mod mac_mid_high {
    use super::{Preset, Settings, Values};

    /// The values of a new Mac profile: the Mac "MidHigh" list mapped onto
    /// Aurora's Medium level. It keeps the moderate distance, LOD and
    /// particle budget, turns the ambient occlusion off (RenderDeferredSSAO
    /// 0), uses FXAA, manual probes and no screen-space effects; the avatar
    /// budget (RenderAvatarMaxNonImpostors 9), complexity (250 000), probe
    /// count (64) and anisotropy (2) follow the Mac table. Specular AA, an
    /// Aurora improvement with no measurable cost, stays as the user has it.
    pub(crate) fn values() -> Values {
        Values {
            max_avatars: 9,
            max_complexity: 250_000,
            ssao: 0,
            ao_method: 0,
            gtao_quality: 2,
            probe_count: 64,
            anisotropy: 2,
            ..Preset::Medium.values()
        }
    }

    /// Writes the Mac default (a new Mac profile's level, and the one-time
    /// move of a Mac profile still exactly on the former Medium default).
    pub(crate) fn apply(s: &mut Settings) {
        s.choose(|s| {
            values().write(s);
            s.graphics_saved_active = None;
        });
    }

    /// Whether the profile is exactly the Mac default.
    pub(crate) fn matches(s: &Settings) -> bool {
        Values::read(s).as_shown() == values().as_shown()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::graphics_presets::Effects;

        #[test]
        fn the_mac_default_is_the_legacy_mac_mid_high_table() {
            let v = values();
            assert_eq!(v.draw_distance, 128.0);
            assert_eq!(v.lod_factor, 2.0);
            assert_eq!(v.max_avatars, 9);
            assert_eq!(v.max_complexity, 250_000);
            assert_eq!(v.max_particles, 4096);
            assert_eq!((v.shadow_quality, v.ssao), (0, 0));
            assert!(!v.projector_shadows);
            assert_eq!((v.water_reflections, v.mirrors, v.ssr), (0, 0, false));
            assert_eq!((v.reflection_probes, v.probe_count), (1, 64));
            assert_eq!((v.antialiasing, v.anisotropy), (1, 2));
            assert_eq!(v.sharpen, 0.0);
            assert!(v.glow && v.hdr_emissive);
            assert_eq!(v.effects, Effects::OFF);
        }

        #[test]
        fn the_mac_default_is_recognized_and_is_not_a_level() {
            let mut s = Settings::default();
            apply(&mut s);
            assert!(matches(&s));
            assert_eq!(Preset::matching(&s), None, "it is the Mac default, not a row level");
            Preset::Medium.apply(&mut s);
            assert!(!matches(&s));
            // a single setting moved by hand is Custom again
            apply(&mut s);
            s.draw_distance = 200.0;
            assert!(!matches(&s));
        }
    }
}

/// The Deluxe of settings version 45, before it became Deluxe (RT):
/// the Legacy Viewer's
/// "Ultra": LOD 3, 16 avatars, 8,192 particles, shadows of the
/// projectors too (detail 2), the whole scene in the probes; the
/// rest is "the most that stays reasonable": 192 m instead of
/// Ultra's 256 (a busy place costs far less), the complexity of
/// "HighUltra" (Ultra keeps the user's), the highest shadow
/// quality, ambient occlusion by GTAO at Ultra quality (Aurora's
/// method, beyond the Legacy Viewer's SSAO of Ultra), water
/// reflection at half resolution (full costs a second scene),
/// Aurora's mirrors as by default and 16x anisotropy;
/// screen-space reflections stay off, as in every Legacy Viewer
/// level; and Aurora's own effects (module comment)
pub(crate) fn deluxe_v45() -> Values {
    Values {
        draw_distance: 192.0,
        lod_factor: 3.0,
        tree_lod_factor: 1.0,
        max_avatars: 16,
        max_complexity: 350_000,
        max_particles: 8192,
        shadow_quality: 4,
        projector_shadows: true,
        projector_shadow_limit: 2,
        ssao: 2,
        ao_method: 1,
        gtao_quality: 3,
        water_reflections: 2,
        mirrors: 1,
        ssr: false,
        reflection_probes: 3,
        probe_count: 256,
        antialiasing: 6,
        blend_order: 4,
        anisotropy: 16,
        sharpen: 0.4,
        glow: true,
        avatar_physics_detail: 1.0,
        hdr_emissive: true,
        pbr_enabled: true,
        max_texture_resolution: MAX_TEXTURE_RESOLUTION,
        local_light_count: ALL_LIGHTS,
        effects: Effects::DELUXE_V45,
    }
}

/// The Deluxe of settings version 20: 256 m, GTAO at High and the contact
/// shadows only. The older Deluxes below are written from it, so that they
/// stay what those files hold whatever the levels of now become.
pub(crate) fn deluxe_v20() -> Values {
    Values {
        draw_distance: 256.0,
        gtao_quality: 2,
        // (files of then hold no tree detail: 0.5, upgrade_tree_detail)
        tree_lod_factor: 0.5,
        effects: Effects {
            contact_shadows: true,
            ..Effects::OFF
        },
        ..deluxe_v45()
    }
}

/// Settings files written before Deluxe became Deluxe (RT) (version 46),
/// once their ray tracing is off (`Settings::sanitized`): a profile still
/// exactly on the former Deluxe moves to High, the level nearest to what
/// it drew without ray tracing; any other keeps its values.
pub(crate) fn upgrade_deluxe_to_high(s: &mut Settings) {
    if Values::read(s).as_shown() == deluxe_v45().as_shown() {
        Preset::High.apply(s);
    }
}

/// The former Deluxe written as its level did (`Preset::apply`): the
/// earlier migrations moved a profile to the Deluxe of their time, which
/// the version 46 one then moves to High.
fn apply_former_deluxe(s: &mut Settings) {
    Values {
        glow: s.glow,
        ..deluxe_v45()
    }
    .write(s);
    crate::settings::autotune::Hold::chosen(s);
    s.graphics_saved_active = None;
    s.weather.quality = Preset::Deluxe.weather_quality();
}

/// The High of settings version 20: GTAO at Medium, none of the effects.
pub(crate) fn high_v20() -> Values {
    Values {
        gtao_quality: 1,
        effects: Effects::OFF,
        ..Preset::High.values()
    }
}

/// The Medium of settings version 20: no ambient occlusion.
pub(crate) fn medium_v20() -> Values {
    Values {
        ssao: 0,
        ao_method: 0,
        gtao_quality: 2,
        ..Preset::Medium.values()
    }
}

/// The Deluxe of settings version 18: GTAO at High, none of the effects
/// added since.
pub(crate) fn deluxe_v18() -> Values {
    Values {
        effects: Effects::OFF,
        ..deluxe_v20()
    }
}

/// Settings files written before Deluxe took GTAO (version 18): a profile
/// still exactly on the former Deluxe (the Legacy occlusion at its high
/// level) moves to the Deluxe of now; any other, a level or custom, keeps
/// its occlusion.
pub(crate) fn upgrade_deluxe(s: &mut Settings) {
    let former = Values {
        ao_method: 0,
        gtao_quality: 2,
        ..deluxe_v18()
    };
    if Values::read(s).as_shown() == former.as_shown() {
        apply_former_deluxe(s);
    }
}

/// The Deluxe of settings version 19: every effect on, the bloom and the
/// indirect light included.
pub(crate) fn deluxe_v19() -> Values {
    Values {
        effects: Effects {
            bloom: true,
            screen_indirect_light: true,
            ..deluxe_v20().effects
        },
        ..deluxe_v20()
    }
}

/// Settings files written before Deluxe took the bloom, the contact shadows
/// and the indirect light (version 19): a profile still exactly on the
/// Deluxe of version 18 moves to the Deluxe of now; any other keeps them as
/// they were.
pub(crate) fn upgrade_deluxe_effects(s: &mut Settings) {
    if Values::read(s).as_shown() == deluxe_v18().as_shown() {
        apply_former_deluxe(s);
    }
}

/// Settings files written while Deluxe turned on the bloom and the indirect
/// light (version 19), both experimental since: a profile still exactly on
/// that Deluxe moves to the Deluxe of now (both off); any other keeps them.
pub(crate) fn upgrade_deluxe_experimental(s: &mut Settings) {
    if Values::read(s).as_shown() == deluxe_v19().as_shown() {
        apply_former_deluxe(s);
    }
}

/// The High of settings version 19: the Legacy occlusion at its low level.
pub(crate) fn high_v19() -> Values {
    Values {
        ao_method: 0,
        gtao_quality: 2,
        ..high_v20()
    }
}

/// Settings files written before High took GTAO at Medium quality (version
/// 20): a profile still exactly on the former High follows it; any other, a
/// level or custom, keeps its occlusion.
pub(crate) fn upgrade_high_gtao(s: &mut Settings) {
    if Values::read(s).as_shown() == high_v19().as_shown() {
        Preset::High.apply(s);
    }
}

/// Settings files written before the levels of 2026-10-17 (version 21):
/// Medium took GTAO at Low quality, High GTAO at High quality and the contact
/// shadows, Deluxe GTAO at Ultra quality, the indirect light and 192 m. A
/// profile still exactly on the Medium, the High or the Deluxe of version 20
/// follows its level; any other, a level or custom, keeps its values.
pub(crate) fn upgrade_levels_v21(s: &mut Settings) {
    let current = Values::read(s).as_shown();
    for (former, preset) in [
        (medium_v20(), Preset::Medium),
        (high_v20(), Preset::High),
        (deluxe_v20(), Preset::Deluxe),
    ] {
        if current == former.as_shown() {
            if preset == Preset::Deluxe {
                apply_former_deluxe(s);
            } else {
                preset.apply(s);
            }
            return;
        }
    }
}

/// Settings files written before the levels set the avatar physics detail
/// (version 24), all at 1: a profile exactly on Potato or Low apart from it
/// takes the level's detail (0 and 0.75, the Legacy Viewer's Low and
/// LowMid); any other keeps its value.
pub(crate) fn upgrade_physics_detail(s: &mut Settings) {
    for preset in [Preset::Potato, Preset::Low] {
        let level = preset.values();
        // (files of then all have HDR and Emissive on, and no maximum
        // texture resolution: upgrade_hdr_emissive and
        // upgrade_max_texture_resolution)
        let current = Values {
            avatar_physics_detail: level.avatar_physics_detail,
            hdr_emissive: level.hdr_emissive,
            pbr_enabled: level.pbr_enabled,
            max_texture_resolution: level.max_texture_resolution,
            tree_lod_factor: level.tree_lod_factor,
            local_light_count: level.local_light_count,
            ..Values::read(s)
        };
        if current.as_shown() == level.as_shown() {
            s.avatar_physics_detail = level.avatar_physics_detail;
            return;
        }
    }
}

/// Settings files written before HDR and Emissive could be turned off
/// (version 28), all with it on: a profile exactly on Potato or Low apart
/// from it takes the level's (off, as the Legacy Viewer's Low and LowMid);
/// any other keeps it on.
pub(crate) fn upgrade_hdr_emissive(s: &mut Settings) {
    for preset in [Preset::Potato, Preset::Low] {
        let level = preset.values();
        // (files of then have no maximum texture resolution either)
        let current = Values {
            hdr_emissive: level.hdr_emissive,
            pbr_enabled: level.pbr_enabled,
            max_texture_resolution: level.max_texture_resolution,
            tree_lod_factor: level.tree_lod_factor,
            local_light_count: level.local_light_count,
            ..Values::read(s)
        };
        if current.as_shown() == level.as_shown() {
            s.hdr_emissive = level.hdr_emissive;
            return;
        }
    }
}

/// Settings files written before the levels set the maximum texture
/// resolution (version 31), all at 2048: a profile exactly on Potato or Low
/// apart from it takes the level's (512 and 1024, the Legacy Viewer's Low
/// and LowMid); any other keeps 2048.
pub(crate) fn upgrade_max_texture_resolution(s: &mut Settings) {
    for preset in [Preset::Potato, Preset::Low] {
        let level = preset.values();
        let current = Values {
            max_texture_resolution: level.max_texture_resolution,
            pbr_enabled: level.pbr_enabled,
            tree_lod_factor: level.tree_lod_factor,
            local_light_count: level.local_light_count,
            ..Values::read(s)
        };
        if current.as_shown() == level.as_shown() {
            s.max_texture_resolution = level.max_texture_resolution;
            return;
        }
    }
}

/// Settings files written before the levels set the trees' detail (version
/// 34), all at 0.5: a profile exactly on Potato or Deluxe apart from it
/// takes the level's (0 and 1, the Legacy Viewer's Low and Ultra); any
/// other keeps 0.5.
pub(crate) fn upgrade_tree_detail(s: &mut Settings) {
    // (the Deluxe of then: the former one)
    for level in [Preset::Potato.values(), deluxe_v45()] {
        let current = Values {
            tree_lod_factor: level.tree_lod_factor,
            pbr_enabled: level.pbr_enabled,
            local_light_count: level.local_light_count,
            ..Values::read(s)
        };
        if current.as_shown() == level.as_shown() {
            s.tree_lod_factor = level.tree_lod_factor;
            return;
        }
    }
}

/// Settings files written before the levels set the nearby lights (version
/// 38), all with every light: a profile exactly on Potato apart from it
/// takes its 8 (the Legacy Viewer's Low); any other keeps them all. (The
/// earlier upgrades leave the lights aside too: files of then hold none.)
pub(crate) fn upgrade_local_light_count(s: &mut Settings) {
    let level = Preset::Potato.values();
    let current = Values {
        local_light_count: level.local_light_count,
        pbr_enabled: level.pbr_enabled,
        ..Values::read(s)
    };
    if current.as_shown() == level.as_shown() {
        s.local_light_count = level.local_light_count;
    }
}

/// Settings files written before the order of the blended faces was a
/// setting (version 39), all sorted: a profile exactly on Potato or Low
/// keeps the sorted order, as these levels now say; any other takes the
/// exact order at its finest, the default.
pub(crate) fn upgrade_blend_order(s: &mut Settings) {
    let on_level = |level: Preset| {
        let level = level.values();
        let current = Values {
            blend_order: level.blend_order,
            pbr_enabled: level.pbr_enabled,
            ..Values::read(s)
        };
        current.as_shown() == level.as_shown()
    };
    s.blend_order = if on_level(Preset::Potato) || on_level(Preset::Low) {
        0
    } else {
        BLEND_ORDER_FULL
    };
}

/// Before settings version 56 all profiles had full PBR. Only an exact
/// match for the old Potato level takes the new default. Earlier upgrades
/// also ignore the missing switch when recognizing this level.
pub(crate) fn upgrade_pbr(s: &mut Settings) {
    let level = Preset::Potato.values();
    let current = Values {
        pbr_enabled: level.pbr_enabled,
        ..Values::read(s)
    };
    if current.as_shown() == level.as_shown() {
        s.pbr_enabled = level.pbr_enabled;
    }
}

/// Aurora's effects beyond the Legacy Viewer's levels, which High and
/// Deluxe turn on.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Effects {
    pub bloom: bool,
    pub bloom_strength: f32,
    pub contact_shadows: bool,
    /// Soft sun shadows, experimental: off in every level. A backup or a
    /// saved preset written before them holds none: off, the default size.
    #[serde(default)]
    pub soft_shadows: bool,
    #[serde(default = "shadow_softness")]
    pub shadow_softness: f32,
    pub screen_indirect_light: bool,
    pub screen_indirect_intensity: f32,
    /// Ray tracing: the shadows and the indirect light traced in Deluxe
    /// (RT) only, where the card can; off in the others, so the safe
    /// graphics turn it off. The reflections, experimental, in none. A
    /// backup or a saved preset written before it holds none: off, as it
    /// drew.
    #[serde(default)]
    pub ray_tracing: crate::settings::RayTracingSettings,
}

fn shadow_softness() -> f32 {
    crate::settings::SHADOW_SOFTNESS
}

impl Effects {
    /// None of them, at their default strengths.
    pub const OFF: Effects = Effects {
        bloom: false,
        bloom_strength: crate::settings::BLOOM_STRENGTH,
        contact_shadows: false,
        soft_shadows: false,
        shadow_softness: crate::settings::SHADOW_SOFTNESS,
        screen_indirect_light: false,
        screen_indirect_intensity: crate::settings::SCREEN_INDIRECT_INTENSITY,
        ray_tracing: crate::settings::RayTracingSettings::OFF,
    };
    /// High's: the contact shadows.
    pub const HIGH: Effects = Effects {
        contact_shadows: true,
        ..Effects::OFF
    };
    /// Deluxe (RT)'s: High's, with the shadows and the indirect light
    /// traced (the traced indirect light takes the screen-space one's
    /// place, which stays off).
    pub const DELUXE: Effects = Effects {
        ray_tracing: crate::settings::RayTracingSettings::DELUXE,
        ..Effects::HIGH
    };
    /// The former Deluxe's, before Deluxe (RT): the contact shadows and
    /// the screen-space indirect light at its default intensity, nothing
    /// traced (what its files hold: `Settings::sanitized` turns ray
    /// tracing off before comparing).
    pub const DELUXE_V45: Effects = Effects {
        contact_shadows: true,
        screen_indirect_light: true,
        ..Effects::OFF
    };
}

/// The settings a level writes. Saved as they are by the safe graphics
/// (`app/safe_graphics.rs`), to be put back.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Values {
    pub draw_distance: f32,
    pub lod_factor: f32,
    /// RenderTreeLODFactor: 0 in Potato, 1 in Deluxe, 0.5 between (a backup
    /// or a saved preset written before it holds none: 0.5, the default).
    #[serde(default = "tree_lod_factor")]
    pub tree_lod_factor: f32,
    pub max_avatars: u32,
    pub max_complexity: u32,
    pub max_particles: u32,
    pub shadow_quality: u8,
    pub projector_shadows: bool,
    #[serde(default = "default_projector_shadow_limit")]
    pub projector_shadow_limit: u8,
    pub ssao: u8,
    /// 0 Legacy, 1 GTAO (`Settings::ao_method`).
    pub ao_method: u8,
    pub gtao_quality: u8,
    pub water_reflections: u8,
    pub mirrors: u8,
    pub ssr: bool,
    pub reflection_probes: u8,
    pub probe_count: u32,
    pub antialiasing: u8,
    /// `Settings::blend_order`: the sorted order in Potato and Low, the exact
    /// one at its finest above (a backup or a saved preset written before
    /// it holds none: the finest, the default then).
    #[serde(default = "blend_order_full")]
    pub blend_order: u8,
    pub anisotropy: u16,
    pub sharpen: f32,
    /// RenderGlow. Kept by a saved profile and the safe graphics backup; a
    /// level neither writes it nor compares it (`Preset::apply`,
    /// `as_shown`), and the photo boost leaves it as it is.
    pub glow: bool,
    /// RenderAvatarPhysicsLODFactor: 0 in Low, 0.75 in LowMid, 1 above.
    pub avatar_physics_detail: f32,
    /// RenderDisableVintageMode: off in Low and LowMid, on above (a backup
    /// written before it holds none: on, the default then).
    #[serde(default = "enabled")]
    pub hdr_emissive: bool,
    /// Older named presets and safe graphics backups used full PBR.
    #[serde(default = "enabled")]
    pub pbr_enabled: bool,
    /// RenderMaxTextureResolution: 512 in Low, 1024 in LowMid, 2048 above
    /// (a backup or a saved preset written before it holds none: 2048, the
    /// default then).
    #[serde(default = "max_texture_resolution")]
    pub max_texture_resolution: u32,
    /// RenderLocalLightCount: 8 in Low, all the lights the renderer holds
    /// above (the Legacy Viewer's 256 to 8192 are more than its 64; a backup
    /// or a saved preset written before it holds none: all, the default).
    #[serde(default = "all_lights")]
    pub local_light_count: u32,
    pub effects: Effects,
}

/// Every local light the renderer holds: the levels above Potato.
const ALL_LIGHTS: u32 = crate::scene::lights::MAX_LIGHTS as u32;

fn all_lights() -> u32 {
    ALL_LIGHTS
}

/// `Settings::blend_order`: the exact order at its finest precision.
pub(crate) const BLEND_ORDER_FULL: u8 = 4;
/// `Settings::blend_order`: the stochastic transparency (aurora-render
/// oit_stochastic.rs), an estimate of the exact order that is also drawn
/// under MSAA.
pub(crate) const BLEND_ORDER_STOCHASTIC: u8 = 5;

fn blend_order_full() -> u8 {
    BLEND_ORDER_FULL
}

/// The method behind a `Settings::blend_order`, as the preferences show it:
/// one choice for the exact order, whose precision (1 fast to 4 full) is
/// set beside it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BlendMethod {
    Standard,
    Exact,
    Stochastic,
}

impl BlendMethod {
    pub(crate) fn of(order: u8) -> Self {
        match order {
            0 => Self::Standard,
            BLEND_ORDER_STOCHASTIC => Self::Stochastic,
            _ => Self::Exact,
        }
    }

    /// `Settings::blend_order` for this method; `precision`: the exact
    /// order's (the full one when it is none of them).
    pub(crate) fn order(self, precision: u8) -> u8 {
        match self {
            Self::Standard => 0,
            Self::Exact if (1..=BLEND_ORDER_FULL).contains(&precision) => precision,
            Self::Exact => BLEND_ORDER_FULL,
            Self::Stochastic => BLEND_ORDER_STOCHASTIC,
        }
    }
}

fn default_projector_shadow_limit() -> u8 {
    2
}

fn tree_lod_factor() -> f32 {
    0.5
}

fn enabled() -> bool {
    true
}

fn max_texture_resolution() -> u32 {
    MAX_TEXTURE_RESOLUTION
}

impl Values {
    /// The values as the page's sliders show them: a setting moved back by
    /// hand to what its level shows reads as that level again, not custom
    /// (the complexity slider only stops at its own steps, 302 k for the
    /// 300,000 of "High", like Firestorm's).
    /// The method and quality of the occlusion only count while it is on,
    /// and GTAO's quality only under GTAO (the page greys them out); the
    /// same for the effects: the contact shadows only with the shadows, the
    /// indirect light only with GTAO, a strength only while its effect is on,
    /// ray tracing only with the shadows, and its reflections only with SSR.
    /// The Glow switch never counts: no level sets it, so turning it off
    /// keeps the level lit instead of "Custom".
    fn as_shown(self) -> Values {
        use crate::scene::complexity::slider;
        let round = |v: f32, step: f32| (v / step).round() * step;
        let ao_method = if self.ssao == 0 { 0 } else { self.ao_method };
        let e = self.effects;
        let indirect = ao_method == 1 && e.screen_indirect_light;
        let traced = self.shadow_quality > 0 && e.ray_tracing.enabled;
        let effects = Effects {
            bloom: e.bloom,
            bloom_strength: if e.bloom {
                round(e.bloom_strength, 0.05)
            } else {
                Effects::OFF.bloom_strength
            },
            contact_shadows: self.shadow_quality > 0 && e.contact_shadows,
            soft_shadows: self.shadow_quality > 0 && e.soft_shadows,
            // a size only while the effect is on
            shadow_softness: if self.shadow_quality > 0 && e.soft_shadows {
                round(e.shadow_softness, 0.05)
            } else {
                Effects::OFF.shadow_softness
            },
            screen_indirect_light: indirect,
            screen_indirect_intensity: if indirect {
                round(e.screen_indirect_intensity, 0.1)
            } else {
                Effects::OFF.screen_indirect_intensity
            },
            ray_tracing: crate::settings::RayTracingSettings {
                enabled: traced,
                lights: traced && e.ray_tracing.lights,
                indirect: traced && e.ray_tracing.indirect,
                reflections: traced && self.ssr && e.ray_tracing.reflections,
            },
        };
        Values {
            draw_distance: round(self.draw_distance, 1.0),
            lod_factor: round(self.lod_factor, 0.125),
            tree_lod_factor: round(self.tree_lod_factor, 0.125),
            max_complexity: slider::to_limit(slider::from_limit(self.max_complexity)),
            sharpen: round(self.sharpen, 0.05),
            avatar_physics_detail: round(self.avatar_physics_detail, 0.05),
            projector_shadow_limit: if self.projector_shadows && self.shadow_quality > 0 {
                self.projector_shadow_limit
            } else {
                2
            },
            ao_method,
            gtao_quality: if ao_method == 1 { self.gtao_quality } else { 2 },
            glow: true,
            effects,
            ..self
        }
    }

    pub(crate) fn read(s: &Settings) -> Values {
        // while Autotune holds them, the user's draw distance and avatars:
        // the level shown, a profile saved and the photo quality's own
        // hold are the user's, not the tuned values (settings/autotune.rs)
        let tuned = s
            .autotune_hold
            .as_ref()
            .map_or_else(|| crate::settings::autotune::Tuned::read(s), |h| h.shown(s));
        Values {
            draw_distance: tuned.draw_distance,
            lod_factor: s.lod_factor,
            tree_lod_factor: s.tree_lod_factor,
            max_avatars: tuned.max_avatars,
            max_complexity: s.max_complexity,
            max_particles: s.max_particles,
            shadow_quality: s.shadow_quality,
            projector_shadows: s.projector_shadows,
            projector_shadow_limit: s.projector_shadow_limit,
            ssao: s.ssao,
            ao_method: s.ao_method,
            gtao_quality: s.gtao_quality,
            water_reflections: s.water_reflections,
            mirrors: s.mirrors,
            ssr: s.ssr,
            reflection_probes: s.reflection_probes,
            probe_count: s.probe_count,
            antialiasing: s.antialiasing,
            blend_order: s.blend_order,
            anisotropy: s.anisotropy,
            sharpen: s.sharpen,
            glow: s.glow,
            avatar_physics_detail: s.avatar_physics_detail,
            hdr_emissive: s.hdr_emissive,
            pbr_enabled: s.pbr_enabled,
            max_texture_resolution: s.max_texture_resolution,
            local_light_count: s.local_light_count,
            effects: Effects {
                bloom: s.bloom,
                bloom_strength: s.bloom_strength,
                contact_shadows: s.contact_shadows,
                soft_shadows: s.soft_shadows,
                shadow_softness: s.shadow_softness,
                screen_indirect_light: s.screen_indirect_light,
                screen_indirect_intensity: s.screen_indirect_intensity,
                ray_tracing: s.ray_tracing,
            },
        }
    }

    pub(crate) fn write(self, s: &mut Settings) {
        s.draw_distance = self.draw_distance;
        s.lod_factor = self.lod_factor;
        s.tree_lod_factor = self.tree_lod_factor;
        s.max_avatars = self.max_avatars;
        s.max_complexity = self.max_complexity;
        s.max_particles = self.max_particles;
        s.shadow_quality = self.shadow_quality;
        s.shadows = self.shadow_quality > 0;
        s.projector_shadows = self.projector_shadows;
        s.projector_shadow_limit = self
            .projector_shadow_limit
            .clamp(1, aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS as u8);
        s.ssao = self.ssao;
        s.ao_method = self.ao_method;
        s.gtao_quality = self.gtao_quality;
        s.water_reflections = self.water_reflections;
        s.mirrors = self.mirrors;
        s.ssr = self.ssr;
        s.reflection_probes = self.reflection_probes;
        s.probe_count = self.probe_count;
        s.antialiasing = self.antialiasing;
        s.blend_order = self.blend_order;
        s.anisotropy = self.anisotropy;
        s.sharpen = self.sharpen;
        s.glow = self.glow;
        s.avatar_physics_detail = self.avatar_physics_detail;
        s.hdr_emissive = self.hdr_emissive;
        s.pbr_enabled = self.pbr_enabled;
        // (a saved profile edited by hand: the nearest choice of the combo)
        s.max_texture_resolution = crate::settings::max_texture_resolution_choice(self.max_texture_resolution);
        // (a saved profile edited by hand: no more than the renderer holds)
        s.local_light_count = self.local_light_count.min(ALL_LIGHTS);
        s.bloom = self.effects.bloom;
        s.bloom_strength = self.effects.bloom_strength;
        s.contact_shadows = self.effects.contact_shadows;
        s.soft_shadows = self.effects.soft_shadows;
        s.shadow_softness = self.effects.shadow_softness;
        s.screen_indirect_light = self.effects.screen_indirect_light;
        s.screen_indirect_intensity = self.effects.screen_indirect_intensity;
        s.ray_tracing = self.effects.ray_tracing;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn saved_profiles_and_safe_graphics_restore_their_pbr_choice() {
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        let saved = saved::Saved::capture(&s);
        Preset::High.apply(&mut s);
        saved.apply(&mut s);
        assert!(!s.pbr_enabled);
        let mut old = serde_json::to_value(Values::read(&s)).expect("backup");
        old.as_object_mut().expect("fields").remove("pbr_enabled");
        serde_json::from_value::<Values>(old).expect("older backup").write(&mut s);
        assert!(s.pbr_enabled);
    }

    #[test]
    fn the_soft_shadows_are_off_in_every_level_at_the_default_size() {
        for preset in Preset::ALL {
            let e = preset.values().effects;
            assert!(!e.soft_shadows, "{preset:?}");
            assert_eq!(e.shadow_softness, crate::settings::SHADOW_SOFTNESS, "{preset:?}");
            let mut settings = Settings {
                soft_shadows: true,
                shadow_softness: 1.7,
                ..Settings::default()
            };
            preset.apply(&mut settings);
            assert!(!settings.soft_shadows && settings.shadow_softness == crate::settings::SHADOW_SOFTNESS);
        }
    }

    #[test]
    fn a_preset_saved_before_the_soft_shadows_reads_them_off_and_a_size_counts_only_while_on() {
        let mut settings = Settings::default();
        Preset::Deluxe.apply(&mut settings);
        let mut saved = serde_json::to_value(Values::read(&settings)).expect("save preset");
        let effects = saved.get_mut("effects").and_then(|e| e.as_object_mut()).expect("effects");
        effects.remove("soft_shadows");
        effects.remove("shadow_softness");
        let old: Values = serde_json::from_value(saved).expect("older preset");
        assert!(!old.effects.soft_shadows);
        assert_eq!(old.effects.shadow_softness, crate::settings::SHADOW_SOFTNESS);
        // the size shown is the default while the effect is off
        let mut v = Values::read(&settings);
        v.effects.shadow_softness = 1.7;
        v.effects.soft_shadows = false;
        assert_eq!(v.as_shown().effects.shadow_softness, crate::settings::SHADOW_SOFTNESS);
        v.effects.soft_shadows = true;
        assert!((v.as_shown().effects.shadow_softness - 1.7).abs() < 0.03);
    }

    #[test]
    fn the_shadow_softness_and_intensity_are_sanitised() {
        for (softness, intensity) in [(f32::NAN, f32::NAN), (-3.0, -1.0), (50.0, 9.0), (f32::INFINITY, f32::NEG_INFINITY)] {
            let s = Settings {
                shadow_softness: softness,
                shadow_intensity: intensity,
                ..Settings::default()
            }
            .sanitized();
            assert!(
                (0.0..=crate::settings::SHADOW_SOFTNESS_MAX).contains(&s.shadow_softness),
                "{softness}"
            );
            assert!((0.0..=1.0).contains(&s.shadow_intensity), "{intensity}");
        }
    }

    #[test]
    fn projector_shadow_budget_is_saved_with_custom_presets_and_old_presets_keep_two() {
        // (the former Deluxe: the one level that had the projectors' shadows)
        let mut settings = Settings::default();
        deluxe_v45().write(&mut settings);
        let level = Values::read(&settings).as_shown();
        settings.projector_shadow_limit = 10;
        assert_ne!(Values::read(&settings).as_shown(), level);
        let saved = serde_json::to_value(Values::read(&settings)).expect("save custom preset");
        let restored: Values = serde_json::from_value(saved.clone()).expect("restore custom preset");
        Preset::Low.apply(&mut settings);
        restored.write(&mut settings);
        assert_eq!(settings.projector_shadow_limit, 10);
        let mut old = saved;
        old.as_object_mut().expect("preset object").remove("projector_shadow_limit");
        let old: Values = serde_json::from_value(old).expect("older preset");
        assert_eq!(old.projector_shadow_limit, 2);
    }

    use super::*;

    #[test]
    fn the_exact_order_is_one_choice_that_keeps_its_precision() {
        // every saved value comes back from its method and its own precision
        for order in 0..=BLEND_ORDER_STOCHASTIC {
            assert_eq!(BlendMethod::of(order).order(order), order);
        }
        assert_eq!(BlendMethod::of(2), BlendMethod::Exact);
        // chosen again after another method: the precision it was left at
        assert_eq!(BlendMethod::Exact.order(2), 2);
        // or the full one, the default, when none was
        assert_eq!(BlendMethod::Exact.order(0), BLEND_ORDER_FULL);
        assert_eq!(BlendMethod::Exact.order(BLEND_ORDER_STOCHASTIC), BLEND_ORDER_FULL);
        assert_eq!(BlendMethod::Standard.order(3), 0);
        assert_eq!(BlendMethod::Stochastic.order(3), BLEND_ORDER_STOCHASTIC);
    }

    #[test]
    fn levels_set_the_weather_quality_and_choosing_it_keeps_the_level() {
        use crate::weather::WeatherQuality;
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        assert_eq!(s.weather.quality, WeatherQuality::Low);
        s.weather.quality = WeatherQuality::High;
        assert_eq!(Preset::matching(&s), Some(Preset::Potato));
        Preset::Medium.apply(&mut s);
        assert_eq!(s.weather.quality, WeatherQuality::Medium);
        Preset::Deluxe.apply(&mut s);
        assert_eq!(s.weather.quality, WeatherQuality::High);
    }

    #[test]
    fn each_level_matches_itself_after_applying() {
        for preset in Preset::ALL {
            let mut s = Settings::default();
            preset.apply(&mut s);
            assert_eq!(Preset::matching(&s), Some(preset), "{preset:?}");
            assert_eq!(s.shadows, s.shadow_quality > 0);
        }
    }

    #[test]
    fn a_setting_changed_by_hand_reads_as_custom() {
        let mut s = Settings::default();
        Preset::Medium.apply(&mut s);
        s.draw_distance = 200.0;
        assert_eq!(Preset::matching(&s), None);
        // moved back to the level's value: the level again
        s.draw_distance = 128.0;
        assert_eq!(Preset::matching(&s), Some(Preset::Medium));
        s.ssao = 2;
        assert_eq!(Preset::matching(&s), None);
    }

    #[test]
    fn the_complexity_slider_step_of_a_level_still_reads_as_that_level() {
        use crate::scene::complexity::slider;
        let mut s = Settings::default();
        Preset::High.apply(&mut s);
        // what the slider stores once moved onto the step it shows
        s.max_complexity = slider::to_limit(slider::from_limit(s.max_complexity));
        assert_ne!(s.max_complexity, 300_000);
        assert_eq!(Preset::matching(&s), Some(Preset::High));
    }

    #[test]
    fn levels_never_touch_what_is_not_quality() {
        let mut s = Settings {
            texture_budget_auto: false,
            texture_budget_mb: 4321,
            fps_limit: 77,
            vsync: true,
            occlusion_culling: false,
            exposure: 1.7,
            max_attachment_area: 123.0,
            ..Settings::default()
        };
        for preset in Preset::ALL {
            preset.apply(&mut s);
            assert!(!s.texture_budget_auto);
            assert_eq!(s.texture_budget_mb, 4321);
            assert_eq!(s.fps_limit, 77);
            assert!(s.vsync);
            assert!(!s.occlusion_culling);
            assert_eq!(s.exposure, 1.7);
            assert_eq!(s.max_attachment_area, 123.0);
        }
    }

    /// RenderGlow is in none of the Legacy Viewer's featuretable.txt lists
    /// (#2388).
    #[test]
    fn levels_keep_the_glow_switch_of_the_user() {
        for glow in [false, true] {
            let mut s = Settings {
                glow,
                ..Settings::default()
            };
            for preset in Preset::ALL {
                preset.apply(&mut s);
                assert_eq!(s.glow, glow, "{preset:?}");
                // the level stays lit, not "Custom"
                assert_eq!(Preset::matching(&s), Some(preset), "{preset:?}");
            }
        }
        // switched by hand on a level: still that level
        let mut s = Settings::default();
        Preset::High.apply(&mut s);
        s.glow = !s.glow;
        assert_eq!(Preset::matching(&s), Some(Preset::High));
    }

    #[test]
    fn the_low_levels_lower_the_avatar_physics_like_the_legacy_viewer() {
        let detail = |p: Preset| p.values().avatar_physics_detail;
        assert_eq!(detail(Preset::Potato), 0.0);
        assert_eq!(detail(Preset::Low), 0.75);
        for p in [Preset::Medium, Preset::High, Preset::Deluxe] {
            assert_eq!(detail(p), 1.0, "{p:?}");
        }
        // a hand-moved detail reads as custom
        let mut s = Settings::default();
        Preset::Low.apply(&mut s);
        s.avatar_physics_detail = 0.5;
        assert_eq!(Preset::matching(&s), None);
        // an older file exactly on Potato or Low (detail 1 then) takes the
        // level's detail; a custom profile keeps 1
        for preset in [Preset::Potato, Preset::Low] {
            let mut s = Settings::default();
            preset.apply(&mut s);
            s.avatar_physics_detail = 1.0;
            upgrade_physics_detail(&mut s);
            assert_eq!(Preset::matching(&s), Some(preset));
        }
        let mut s = Settings::default();
        Preset::Low.apply(&mut s);
        s.avatar_physics_detail = 1.0;
        s.draw_distance = 300.0;
        upgrade_physics_detail(&mut s);
        assert_eq!(s.avatar_physics_detail, 1.0);
        Preset::High.apply(&mut s);
        upgrade_physics_detail(&mut s);
        assert_eq!(s.avatar_physics_detail, 1.0);
    }

    /// RenderDisableVintageMode 0 in the Legacy Viewer's Low and LowMid
    /// (featuretable.txt), 1 above.
    #[test]
    fn the_low_levels_turn_hdr_off_like_the_legacy_viewer() {
        let hdr = |p: Preset| p.values().hdr_emissive;
        assert!(!hdr(Preset::Potato) && !hdr(Preset::Low));
        for p in [Preset::Medium, Preset::High, Preset::Deluxe] {
            assert!(hdr(p), "{p:?}");
        }
        // an older file exactly on Potato or Low (HDR on then, and before
        // version 24 the physics detail at 1 too) takes the level's
        for preset in [Preset::Potato, Preset::Low] {
            let mut s = Settings::default();
            preset.apply(&mut s);
            s.hdr_emissive = true;
            s.avatar_physics_detail = 1.0;
            upgrade_physics_detail(&mut s);
            upgrade_hdr_emissive(&mut s);
            assert_eq!(Preset::matching(&s), Some(preset));
            assert!(!s.hdr_emissive);
        }
        // a custom profile and the higher levels keep it on
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        s.hdr_emissive = true;
        s.draw_distance = 300.0;
        upgrade_hdr_emissive(&mut s);
        assert!(s.hdr_emissive);
        Preset::Medium.apply(&mut s);
        upgrade_hdr_emissive(&mut s);
        assert!(s.hdr_emissive);
        // a safe graphics backup written before it holds none: on
        let mut json = serde_json::to_value(Preset::Low.values()).expect("values serialize");
        json.as_object_mut().expect("an object").remove("hdr_emissive");
        let read: Values = serde_json::from_value(json).expect("backup without the field");
        assert!(read.hdr_emissive);
    }

    /// RenderMaxTextureResolution 512 in the Legacy Viewer's Low, 1024 in
    /// LowMid (featuretable.txt), 2048 above.
    #[test]
    fn the_low_levels_cap_the_textures_like_the_legacy_viewer() {
        let cap = |p: Preset| p.values().max_texture_resolution;
        assert_eq!(cap(Preset::Potato), 512);
        assert_eq!(cap(Preset::Low), 1024);
        for p in [Preset::Medium, Preset::High, Preset::Deluxe] {
            assert_eq!(cap(p), 2048, "{p:?}");
        }
        // changed by hand: custom
        let mut s = Settings::default();
        Preset::High.apply(&mut s);
        s.max_texture_resolution = 1024;
        assert_eq!(Preset::matching(&s), None);
        // an older file exactly on Potato or Low (2048 then, and before
        // versions 24 and 28 the physics detail at 1 and HDR on too) takes
        // the level's
        for preset in [Preset::Potato, Preset::Low] {
            let mut s = Settings::default();
            preset.apply(&mut s);
            s.max_texture_resolution = 2048;
            s.hdr_emissive = true;
            s.avatar_physics_detail = 1.0;
            upgrade_physics_detail(&mut s);
            upgrade_hdr_emissive(&mut s);
            upgrade_max_texture_resolution(&mut s);
            assert_eq!(Preset::matching(&s), Some(preset));
        }
        // a custom profile and the higher levels keep 2048
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        s.max_texture_resolution = 2048;
        s.draw_distance = 300.0;
        upgrade_max_texture_resolution(&mut s);
        assert_eq!(s.max_texture_resolution, 2048);
        Preset::Medium.apply(&mut s);
        upgrade_max_texture_resolution(&mut s);
        assert_eq!(s.max_texture_resolution, 2048);
        // a safe graphics backup or a saved preset written before it holds
        // none: 2048
        let mut json = serde_json::to_value(Preset::Potato.values()).expect("values serialize");
        json.as_object_mut().expect("an object").remove("max_texture_resolution");
        let read: Values = serde_json::from_value(json).expect("backup without the field");
        assert_eq!(read.max_texture_resolution, 2048);
        // an odd value in a saved profile: one of the choices once applied
        let mut odd = Preset::Medium.values();
        odd.max_texture_resolution = 700;
        odd.write(&mut s);
        assert_eq!(s.max_texture_resolution, 512);
    }

    #[test]
    fn levels_rise_from_potato_to_deluxe() {
        let v: Vec<Values> = Preset::ALL.iter().map(|p| p.values()).collect();
        for w in v.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert!(a.draw_distance <= b.draw_distance);
            assert!(a.lod_factor <= b.lod_factor);
            assert!(a.max_avatars <= b.max_avatars);
            assert!(a.max_complexity <= b.max_complexity);
            assert!(a.max_particles <= b.max_particles);
            assert!(a.shadow_quality <= b.shadow_quality);
            assert!(a.ssao <= b.ssao);
            assert!(a.reflection_probes <= b.reflection_probes);
            assert!(a.probe_count <= b.probe_count);
            assert!(a.anisotropy <= b.anisotropy);
            assert!(a.avatar_physics_detail <= b.avatar_physics_detail);
            assert!(a.max_texture_resolution <= b.max_texture_resolution);
            assert!(a.local_light_count <= b.local_light_count);
        }
    }

    /// RenderLocalLightCount 8 in the Legacy Viewer's Low (featuretable.txt);
    /// 256 to 8192 above, more than the 64 the renderer holds: all of them.
    #[test]
    fn potato_draws_eight_nearby_lights_like_the_legacy_viewer_low() {
        let lights = |p: Preset| p.values().local_light_count;
        assert_eq!(lights(Preset::Potato), 8);
        for p in [Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe] {
            assert_eq!(lights(p), ALL_LIGHTS, "{p:?}");
        }
        assert_eq!(Settings::default().local_light_count, ALL_LIGHTS);
        // changed by hand: custom
        let mut s = Settings::default();
        Preset::High.apply(&mut s);
        s.local_light_count = 20;
        assert_eq!(Preset::matching(&s), None);
        // a file of version 37 exactly on Potato (all the lights then)
        // takes its 8; one from before version 24 too, through the earlier
        // upgrades, which leave the lights aside
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        s.local_light_count = ALL_LIGHTS;
        assert_eq!(Preset::matching(&s), None);
        upgrade_local_light_count(&mut s);
        assert_eq!(s.local_light_count, 8);
        assert_eq!(Preset::matching(&s), Some(Preset::Potato));
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        s.local_light_count = ALL_LIGHTS;
        s.max_texture_resolution = 2048;
        s.hdr_emissive = true;
        s.avatar_physics_detail = 1.0;
        s.tree_lod_factor = 0.5;
        upgrade_physics_detail(&mut s);
        upgrade_hdr_emissive(&mut s);
        upgrade_max_texture_resolution(&mut s);
        upgrade_tree_detail(&mut s);
        upgrade_local_light_count(&mut s);
        assert_eq!(Preset::matching(&s), Some(Preset::Potato));
        // a custom profile and the other levels keep every light
        let mut s = Settings::default();
        Preset::Potato.apply(&mut s);
        s.local_light_count = ALL_LIGHTS;
        s.draw_distance = 300.0;
        upgrade_local_light_count(&mut s);
        assert_eq!(s.local_light_count, ALL_LIGHTS);
        for p in [Preset::Low, Preset::Medium, Preset::High, Preset::Deluxe] {
            p.apply(&mut s);
            upgrade_local_light_count(&mut s);
            assert_eq!(s.local_light_count, ALL_LIGHTS, "{p:?}");
            assert_eq!(Preset::matching(&s), Some(p));
        }
        // a safe graphics backup or a saved preset written before it holds
        // none: every light
        let mut json = serde_json::to_value(Preset::Potato.values()).expect("values serialize");
        json.as_object_mut().expect("an object").remove("local_light_count");
        let read: Values = serde_json::from_value(json).expect("backup without the field");
        assert_eq!(read.local_light_count, ALL_LIGHTS);
        // a saved profile edited by hand: no more than the renderer holds
        let mut odd = Preset::Medium.values();
        odd.local_light_count = 256;
        odd.write(&mut s);
        assert_eq!(s.local_light_count, ALL_LIGHTS);
    }

    #[test]
    fn values_stay_inside_what_the_page_offers() {
        for preset in Preset::ALL {
            let v = preset.values();
            assert!((crate::settings::DRAW_DISTANCE_MIN..=crate::settings::DRAW_DISTANCE_MAX).contains(&v.draw_distance));
            assert!((0.5..=4.0).contains(&v.lod_factor));
            assert!((1..=100).contains(&v.max_avatars));
            assert!(v.max_particles <= 8192);
            assert!(v.shadow_quality <= 4 && v.ssao <= 2 && v.reflection_probes <= 3);
            assert!(v.ao_method <= 1 && v.gtao_quality <= 3);
            assert!(v.water_reflections <= 4 && v.mirrors <= 4);
            assert!((8..=256).contains(&v.probe_count) && v.probe_count % 8 == 0);
            assert!(v.antialiasing <= 6);
            assert!([1, 2, 4, 8, 16].contains(&v.anisotropy));
            assert!(crate::settings::MAX_TEXTURE_RESOLUTIONS.contains(&v.max_texture_resolution));
            assert!((0.0..=1.0).contains(&v.sharpen));
        }
    }

    #[test]
    fn a_new_profile_takes_its_level_from_the_graphics_card() {
        const GB: u64 = 1024;
        // a dedicated card with enough of everything
        assert_eq!(Preset::for_machine(false, Some(24 * GB), Some(32 * GB)), Preset::High);
        assert_eq!(Preset::for_machine(false, Some(2 * GB), Some(16 * GB)), Preset::High);
        // integrated, or a small dedicated card
        assert_eq!(Preset::for_machine(true, Some(4 * GB), Some(16 * GB)), Preset::Medium);
        assert_eq!(Preset::for_machine(false, Some(1536), Some(16 * GB)), Preset::Medium);
        // less than 8 GB of system memory: one level lower
        assert_eq!(Preset::for_machine(false, Some(8 * GB), Some(7900)), Preset::Medium);
        assert_eq!(Preset::for_machine(true, None, Some(4 * GB)), Preset::Low);
        // what could not be read does not lower the level
        assert_eq!(Preset::for_machine(false, None, None), Preset::High);
        assert_eq!(Preset::for_machine(true, None, None), Preset::Medium);
    }

    #[test]
    fn gtao_from_medium_up_and_the_levels_below_none() {
        let ao = |p: Preset| (p.values().ssao, p.values().ao_method, p.values().gtao_quality);
        assert_eq!(ao(Preset::Deluxe), (1, 1, 2), "Deluxe (RT) is High's");
        let former = deluxe_v45();
        assert_eq!((former.ssao, former.ao_method, former.gtao_quality), (2, 1, 3));
        assert_eq!(ao(Preset::High), (1, 1, 2));
        assert_eq!(ao(Preset::Medium), (1, 1, 0));
        for p in [Preset::Potato, Preset::Low] {
            assert_eq!(p.values().ssao, 0, "{p:?}");
        }
        assert_eq!(Preset::Deluxe.values().draw_distance, 128.0);
        assert_eq!(deluxe_v45().draw_distance, 192.0);
        // the default method outside the levels stays Legacy
        assert_eq!(Settings::default().ao_method, 0);
    }

    #[test]
    fn the_occlusion_method_only_counts_while_it_is_on() {
        let mut s = Settings::default();
        Preset::Low.apply(&mut s);
        // occlusion off: a method chosen earlier does not make it custom
        s.ao_method = 1;
        s.gtao_quality = 0;
        assert_eq!(Preset::matching(&s), Some(Preset::Low));
        // Legacy method: the quality of GTAO does not count either
        high_v19().write(&mut s);
        let shown = Values::read(&s).as_shown();
        s.gtao_quality = 3;
        assert_eq!(Values::read(&s).as_shown(), shown);
        // Medium or High with another GTAO quality is custom
        Preset::Medium.apply(&mut s);
        s.gtao_quality = 1;
        assert_eq!(Preset::matching(&s), None);
        Preset::High.apply(&mut s);
        s.gtao_quality = 1;
        assert_eq!(Preset::matching(&s), None);
        // Deluxe with another GTAO quality, or the Legacy method, is custom
        Preset::Deluxe.apply(&mut s);
        s.gtao_quality = 1;
        assert_eq!(Preset::matching(&s), None);
        Preset::Deluxe.apply(&mut s);
        s.ao_method = 0;
        assert_eq!(Preset::matching(&s), None);
    }

    #[test]
    fn a_profile_on_the_former_deluxe_moves_to_gtao_and_no_other() {
        // the former Deluxe: the Legacy occlusion at its high level, none of
        // the effects added later
        let mut s = Settings::default();
        deluxe_v18().write(&mut s);
        s.ao_method = 0;
        upgrade_deluxe(&mut s);
        assert_eq!((s.ao_method, s.gtao_quality), (1, 3));
        // to the Deluxe of then, which version 46 moves to High
        assert_eq!(Values::read(&s).as_shown(), deluxe_v45().as_shown());
        // a custom profile close to it keeps its occlusion
        let mut custom = Settings::default();
        deluxe_v18().write(&mut custom);
        custom.ao_method = 0;
        custom.draw_distance = 300.0;
        upgrade_deluxe(&mut custom);
        assert_eq!(custom.ao_method, 0);
        // the other levels are untouched
        for p in [Preset::Potato, Preset::Low, Preset::Medium, Preset::High] {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_deluxe(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn high_and_deluxe_turn_on_their_effects_and_no_other_level_does() {
        let mut s = Settings::default();
        Preset::Deluxe.apply(&mut s);
        // High's contact shadows, the shadows and the indirect light traced
        // in the screen-space light's place; the experimental bloom off
        assert!(s.contact_shadows && !s.bloom && !s.screen_indirect_light);
        assert_eq!(s.ray_tracing, crate::settings::RayTracingSettings::DELUXE);
        assert_eq!(
            Preset::Deluxe.values(),
            Values {
                effects: Effects::DELUXE,
                projector_shadows: true,
                ..Preset::High.values()
            }
        );
        // the projectors cast, as in the former Deluxe: the rays trace a
        // projector only with its shadows on
        assert!(s.projector_shadows && s.shadow_quality > 0);
        assert!(deluxe_v45().projector_shadows && !Preset::High.values().projector_shadows);
        // the former Deluxe: contact shadows and the screen-space indirect light
        deluxe_v45().write(&mut s);
        assert!(s.contact_shadows && !s.bloom && s.screen_indirect_light);
        assert_eq!(s.bloom_strength, crate::settings::BLOOM_STRENGTH);
        assert_eq!(s.screen_indirect_intensity, crate::settings::SCREEN_INDIRECT_INTENSITY);
        Preset::High.apply(&mut s);
        assert!(s.contact_shadows && !s.bloom && !s.screen_indirect_light);
        for p in [Preset::Potato, Preset::Low, Preset::Medium] {
            p.apply(&mut s);
            assert_eq!(p.values().effects, Effects::OFF, "{p:?}");
            assert!(!s.bloom && !s.contact_shadows && !s.screen_indirect_light, "{p:?}");
        }
        // outside the levels, all off, nothing traced
        let d = Settings::default();
        assert!(!d.bloom && !d.contact_shadows && !d.screen_indirect_light);
        assert_eq!(d.ray_tracing, crate::settings::RayTracingSettings::OFF);
    }

    #[test]
    fn the_levels_with_shadows_trace_them_and_ray_tracing_counts_only_with_what_it_needs() {
        use crate::settings::RayTracingSettings;
        let all = RayTracingSettings {
            enabled: true,
            lights: true,
            indirect: true,
            reflections: true,
        };
        // Deluxe (RT) traces the shadows, the sun's and the local lights',
        // and the indirect light; the others nothing, the safe graphics'
        // Potato included; the reflections, experimental, in none
        for (p, traced) in [
            (Preset::Potato, RayTracingSettings::OFF),
            (Preset::Low, RayTracingSettings::OFF),
            (Preset::Medium, RayTracingSettings::OFF),
            (Preset::High, RayTracingSettings::OFF),
            (Preset::Deluxe, RayTracingSettings::DELUXE),
        ] {
            let mut s = Settings {
                ray_tracing: all,
                ..Default::default()
            };
            p.apply(&mut s);
            assert_eq!(s.ray_tracing, traced, "{p:?}");
        }
        // Low has no shadows: what is left on traces nothing, the level stays
        let mut s = Settings::default();
        Preset::Low.apply(&mut s);
        s.ray_tracing = all;
        assert_eq!(Preset::matching(&s), Some(Preset::Low));
        // High has them: ray tracing turned on there is custom
        Preset::High.apply(&mut s);
        assert_eq!(Preset::matching(&s), Some(Preset::High));
        s.ray_tracing = RayTracingSettings::SHADOWS;
        assert_eq!(Preset::matching(&s), None);
        // Deluxe (RT): back to the shadow maps is custom (High with the
        // projectors' shadows), and High once they are off too; the local
        // lights or the indirect light off is custom; the reflections,
        // without the screen-space ones there, do not count
        Preset::Deluxe.apply(&mut s);
        assert_eq!(Preset::matching(&s), Some(Preset::Deluxe));
        s.ray_tracing = RayTracingSettings { enabled: false, ..all };
        assert_eq!(Preset::matching(&s), None);
        s.projector_shadows = false;
        assert_eq!(Preset::matching(&s), Some(Preset::High));
        s.projector_shadows = true;
        for changed in [
            RayTracingSettings {
                lights: false,
                ..RayTracingSettings::DELUXE
            },
            RayTracingSettings::SHADOWS,
        ] {
            s.ray_tracing = changed;
            assert_eq!(Preset::matching(&s), None, "{changed:?}");
        }
        s.ray_tracing = all;
        assert_eq!(Preset::matching(&s), Some(Preset::Deluxe));
        // a saved profile and the safe graphics' backup keep it, and one
        // written before it reads as off
        let kept = Values::read(&s);
        assert_eq!(kept.effects.ray_tracing, all);
        let mut json = serde_json::to_value(kept).expect("the values serialize");
        let back: Values = serde_json::from_value(json.clone()).expect("the values read back");
        assert_eq!(back, kept);
        json["effects"]
            .as_object_mut()
            .expect("the effects are an object")
            .remove("ray_tracing");
        let before: Values = serde_json::from_value(json).expect("values written before ray tracing read");
        assert_eq!(before.effects.ray_tracing, RayTracingSettings::OFF);
    }

    #[test]
    fn an_effect_only_counts_while_what_it_needs_is_on() {
        let mut s = Settings::default();
        // Low has no shadows and no occlusion: contact shadows, indirect
        // light and their strengths left from before do not make it custom
        Preset::Low.apply(&mut s);
        s.contact_shadows = true;
        s.screen_indirect_light = true;
        s.screen_indirect_intensity = 3.0;
        s.bloom_strength = 0.9;
        assert_eq!(Preset::matching(&s), Some(Preset::Low));
        // Medium has GTAO but no shadows: the indirect light counts, the
        // contact shadows do not
        Preset::Medium.apply(&mut s);
        s.contact_shadows = true;
        assert_eq!(Preset::matching(&s), Some(Preset::Medium));
        s.screen_indirect_light = true;
        assert_eq!(Preset::matching(&s), None);
        // High has shadows and GTAO: its contact shadows turned off, or the
        // indirect light turned on, is custom; the strength of the indirect
        // light, off there, does not count
        Preset::High.apply(&mut s);
        s.screen_indirect_light = true;
        assert_eq!(Preset::matching(&s), None);
        Preset::High.apply(&mut s);
        s.contact_shadows = false;
        assert_eq!(Preset::matching(&s), None);
        Preset::High.apply(&mut s);
        s.screen_indirect_intensity = 2.0;
        assert_eq!(Preset::matching(&s), Some(Preset::High));
        // the former High (Legacy occlusion): the indirect light, GTAO only,
        // does not count there
        let mut legacy = Settings::default();
        high_v19().write(&mut legacy);
        let shown = Values::read(&legacy).as_shown();
        legacy.screen_indirect_light = true;
        assert_eq!(Values::read(&legacy).as_shown(), shown);
        // the bloom counts whenever it is on
        Preset::High.apply(&mut s);
        s.bloom = true;
        assert_eq!(Preset::matching(&s), None);
        // Deluxe with its contact shadows or traced indirect light off, or
        // the screen-space indirect light or the bloom on, is custom; the
        // strength of the bloom, off, does not count
        for change in [
            |s: &mut Settings| s.contact_shadows = false,
            |s: &mut Settings| s.ray_tracing.indirect = false,
            |s: &mut Settings| s.screen_indirect_light = true,
            |s: &mut Settings| s.bloom = true,
        ] {
            Preset::Deluxe.apply(&mut s);
            change(&mut s);
            assert_eq!(Preset::matching(&s), None);
        }
        Preset::Deluxe.apply(&mut s);
        s.bloom_strength = 0.8;
        assert_eq!(Preset::matching(&s), Some(Preset::Deluxe));
        // the screen-space light's strength, off there, does not count
        s.screen_indirect_intensity = 1.5000001;
        assert_eq!(Preset::matching(&s), Some(Preset::Deluxe));
        // on, the strength the slider shows reads as its own value
        deluxe_v45().write(&mut s);
        let shown = Values::read(&s).as_shown();
        s.screen_indirect_intensity = crate::settings::SCREEN_INDIRECT_INTENSITY + 0.0000001;
        assert_eq!(Values::read(&s).as_shown(), shown);
    }

    #[test]
    fn a_profile_on_the_deluxe_of_version_18_takes_the_effects_and_no_other() {
        let mut s = Settings::default();
        deluxe_v18().write(&mut s);
        assert_eq!(Preset::matching(&s), None);
        upgrade_deluxe_effects(&mut s);
        // to the Deluxe of then, which version 46 moves to High
        assert_eq!(Values::read(&s).as_shown(), deluxe_v45().as_shown());
        // straight to the former Deluxe: the experimental bloom stays off
        assert!(s.contact_shadows && !s.bloom && s.screen_indirect_light);
        // a custom profile close to it keeps its effects off
        let mut custom = Settings::default();
        deluxe_v18().write(&mut custom);
        custom.max_particles = 4096;
        upgrade_deluxe_effects(&mut custom);
        assert!(!custom.bloom && !custom.contact_shadows && !custom.screen_indirect_light);
        // one effect chosen by hand on the old Deluxe: custom, kept as is
        let mut chosen = Settings::default();
        deluxe_v18().write(&mut chosen);
        chosen.bloom = true;
        upgrade_deluxe_effects(&mut chosen);
        assert!(chosen.bloom && !chosen.contact_shadows && !chosen.screen_indirect_light);
        // the other levels are untouched
        for p in [Preset::Potato, Preset::Low, Preset::Medium, Preset::High] {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_deluxe_effects(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn a_profile_on_the_deluxe_of_version_19_turns_the_experimental_effects_off() {
        let mut s = Settings::default();
        deluxe_v19().write(&mut s);
        assert!(s.bloom && s.contact_shadows && s.screen_indirect_light);
        assert_eq!(Preset::matching(&s), None);
        upgrade_deluxe_experimental(&mut s);
        // to the Deluxe of then, which version 46 moves to High
        assert_eq!(Values::read(&s).as_shown(), deluxe_v45().as_shown());
        assert!(s.contact_shadows && !s.bloom && s.screen_indirect_light);
        // a custom profile close to it keeps its bloom and indirect light
        let mut custom = Settings::default();
        deluxe_v19().write(&mut custom);
        custom.max_particles = 4096;
        upgrade_deluxe_experimental(&mut custom);
        assert!(custom.bloom && custom.screen_indirect_light);
        // that Deluxe with another bloom strength chosen by hand: kept
        let mut chosen = Settings::default();
        deluxe_v19().write(&mut chosen);
        chosen.bloom_strength = 0.8;
        upgrade_deluxe_experimental(&mut chosen);
        assert!(chosen.bloom && chosen.screen_indirect_light);
        // the levels of now are untouched
        for p in Preset::ALL {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_deluxe_experimental(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn a_profile_on_the_former_deluxe_moves_to_high_and_no_other() {
        // the former Deluxe, its ray tracing off (version 46): to High
        let mut s = Settings::default();
        deluxe_v45().write(&mut s);
        assert_eq!(Preset::matching(&s), None);
        upgrade_deluxe_to_high(&mut s);
        assert_eq!(Preset::matching(&s), Some(Preset::High));
        // a custom profile close to it keeps its values
        let mut custom = Settings::default();
        deluxe_v45().write(&mut custom);
        custom.draw_distance = 300.0;
        let before = Values::read(&custom);
        upgrade_deluxe_to_high(&mut custom);
        assert_eq!(Values::read(&custom), before);
        // the levels of now are untouched, Deluxe (RT) included
        for p in Preset::ALL {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_deluxe_to_high(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn a_profile_on_the_former_high_follows_the_high_of_now_once() {
        // exactly on the High of version 19 (Legacy occlusion): to the High
        // of now
        let mut old = Settings::default();
        high_v19().write(&mut old);
        assert_eq!(Preset::matching(&old), None);
        upgrade_high_gtao(&mut old);
        assert_eq!(Preset::matching(&old), Some(Preset::High));
        assert_eq!((old.ao_method, old.gtao_quality), (1, 2));
        assert!(old.contact_shadows);
        // a High customized by hand keeps its Legacy occlusion
        let mut custom = Settings::default();
        high_v19().write(&mut custom);
        custom.draw_distance = 192.0;
        upgrade_high_gtao(&mut custom);
        assert_eq!(custom.ao_method, 0);
        // the levels of now are untouched
        for p in Preset::ALL {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_high_gtao(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn profiles_on_the_levels_of_version_20_follow_the_levels_of_now_once() {
        for (former, preset) in [
            (medium_v20(), Preset::Medium),
            (high_v20(), Preset::High),
            (deluxe_v20(), Preset::Deluxe),
        ] {
            let mut s = Settings::default();
            former.write(&mut s);
            assert_eq!(Preset::matching(&s), None, "{preset:?}");
            upgrade_levels_v21(&mut s);
            if preset == Preset::Deluxe {
                // the Deluxe of then, which version 46 moves to High
                assert_eq!(Values::read(&s).as_shown(), deluxe_v45().as_shown());
            } else {
                assert_eq!(Preset::matching(&s), Some(preset));
            }
            // customized on that level: kept
            let mut custom = Settings::default();
            former.write(&mut custom);
            custom.max_particles = 1024;
            let before = Values::read(&custom);
            upgrade_levels_v21(&mut custom);
            assert_eq!(Values::read(&custom), before, "{preset:?}");
        }
        // Potato and Low, and the levels of now, are untouched
        for p in Preset::ALL {
            let mut s = Settings::default();
            p.apply(&mut s);
            let before = Values::read(&s);
            upgrade_levels_v21(&mut s);
            assert_eq!(Values::read(&s), before, "{p:?}");
        }
    }

    #[test]
    fn demo_names() {
        assert_eq!(Preset::from_name("Potato"), Some(Preset::Potato));
        assert_eq!(Preset::from_name(" deluxe "), Some(Preset::Deluxe));
        assert_eq!(Preset::from_name("ultra"), None);
    }
}
