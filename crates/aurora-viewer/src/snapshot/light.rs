// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llenvironment.cpp, newview/llenvironment.h, newview/pipeline.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/quickprefs.cpp
//     Copyright (C) 2011, WoLf Loonie @ Second Life
//     Copyright (C) 2013, Zi Ree @ Second Life
//     Copyright (C) 2013, Ansariel Hiller @ Second Life
//     Copyright (C) 2013, Cinder Biscuits @ Me too
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_phototools.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by paperwork (FIRE-6004, the Phototools design), Ansariel
//     Hiller (Pause Clouds, quick environment lists) and William Weaver
//     (FS:William_W, Phototools 2.0 exposure)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Quick light for photos (Firestorm's Phototools, floater_phototools.xml:
//! Quick Environments, the sky, water and day cycle lists of its Env tab,
//! Pause Clouds, Enable Attached Lights, Exposure, and the sun of "Personal
//! lighting"): a time of day, a sky, a water, a day cycle, the sun's
//! azimuth and elevation, an exposure, the clouds held still and the lights
//! worn by avatars (face lights) off, the softness and the darkness of the
//! sun's shadows, for the photo only, while the photo
//! window is open. Firestorm changes the environment, the cloud scroll and
//! RenderAttachedLights until they are changed back; here nothing is saved
//! and closing the window gives back the user's own (`app::snapshot`; the
//! environment is a layer of its own, `world::eep_photo`), unless "Keep
//! this light" makes the photo's environment theirs.
//!
//! The shadow quality and the ambient occlusion are the Phototools' Shadow
//! detail (RenderShadowDetail) and Ambient Occlusion (RenderDeferredSSAO),
//! on Preferences' own levels; the Legacy Viewer changes the settings
//! themselves, here they hold for the photo only, like the rest.

use crate::world::eep_photo::PhotoChoice;

/// The photo window's light, all at the user's own by default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhotoLight {
    /// The photo's time of day (1 sunrise, 2 noon, 3 sunset, 4 midnight),
    /// sky, water, day cycle and sun over the environment shown.
    pub env: PhotoChoice,
    /// The exposure for the photo; None: Preferences' one.
    pub exposure: Option<f32>,
    /// The shadow quality for the photo (0 off, as Preferences' levels);
    /// None: Preferences' one.
    pub shadow_quality: Option<u8>,
    /// The ambient occlusion for the photo (0 off, as Preferences'
    /// levels); None: Preferences' one.
    pub ambient_occlusion: Option<u8>,
    /// The softness of the sun's shadows for the photo (soft shadows on);
    /// None: Preferences' one.
    pub shadow_softness: Option<f32>,
    /// How dark the sun's shadows are for the photo; None: Preferences' one.
    pub shadow_intensity: Option<f32>,
    /// The clouds stop moving (LLEnvironment::pauseCloudScroll). A switch
    /// of the session, shared with Phototools and kept when the window
    /// closes (`closed`).
    pub clouds_paused: bool,
    /// The lights worn by avatars light the scene
    /// (LLPipeline::sRenderAttachedLights).
    pub attached_lights: bool,
    /// The studio lights with a beam, spots and softboxes, which ask for a
    /// shadow map: not a choice, the app counts them each frame
    /// (`app::placed_lights`).
    pub placed_spots: u8,
    /// The torches of a light painting drawn in one frame (`app::painting`):
    /// a map each, on top of all the others'.
    pub painted_torches: u8,
}

impl PhotoLight {
    /// The light while the photo window is closed: everything back to the
    /// user's own, but the paused clouds, which are a switch of the session
    /// (never saved) that Phototools shares with the photo window, as the
    /// Legacy Viewer's pauseCloudScroll lasts the session.
    pub fn closed(self) -> Self {
        Self {
            clouds_paused: self.clouds_paused,
            ..Self::default()
        }
    }
}

impl Default for PhotoLight {
    fn default() -> Self {
        Self {
            env: PhotoChoice::default(),
            exposure: None,
            shadow_quality: None,
            ambient_occlusion: None,
            shadow_softness: None,
            shadow_intensity: None,
            clouds_paused: false,
            attached_lights: true,
            placed_spots: 0,
            painted_torches: 0,
        }
    }
}

/// The range of the exposure (`Settings::exposure`).
pub const EXPOSURE: std::ops::RangeInclusive<f32> = 0.25..=4.0;
/// The ranges of the shadow softness and intensity (`Settings`).
pub const SHADOW_SOFTNESS: std::ops::RangeInclusive<f32> = 0.0..=crate::settings::SHADOW_SOFTNESS_MAX;
pub const SHADOW_INTENSITY: std::ops::RangeInclusive<f32> = 0.0..=1.0;

/// The level a photo override (shadow quality, ambient occlusion) draws
/// with: the photo's while its window is `open`, else the user's. Under the
/// photo quality's boost (`snapshot::quality`) the user's level is the
/// boost's, fitted to the video memory: the photo may lower it, never raise
/// it past what the fit allows.
pub fn photo_level(open: bool, chosen: Option<u8>, user: u8, boosted: bool) -> u8 {
    match chosen {
        Some(level) if open && boosted => level.min(user),
        Some(level) if open => level,
        _ => user,
    }
}

/// The shadow quality and ambient occlusion the world is drawn with: the
/// photo's while its window is `open`, else Preferences'.
pub fn drawn_levels(settings: &crate::settings::Settings, light: &PhotoLight, open: bool) -> (u8, u8) {
    let boost = settings.photo_held.is_some();
    (
        photo_level(open, light.shadow_quality, settings.shadow_quality, boost),
        photo_level(open, light.ambient_occlusion, settings.ssao, boost),
    )
}

/// The order of the transparent surfaces and the anti-aliasing the world is
/// drawn with (`Settings::blend_order`, `antialiasing`): the photo's while
/// its window is `open`, else Preferences'.
pub fn drawn_order(settings: &crate::settings::Settings, open: bool) -> (u8, u8) {
    let own = (settings.blend_order, settings.antialiasing);
    if open {
        crate::snapshot::quality::photo_order(settings.snapshot.blend_order, own, crate::scene::blend_order::exact_supported())
    } else {
        own
    }
}

/// The softness and the intensity of the sun's shadows the world is drawn
/// with: the photo's while its window is `open`, else Preferences'. The
/// photo's light is reset as the window closes, but not while the Director
/// gives the sun (`App::photo_light`): closed, the photo's values would stay
/// on the world until its track ended.
pub fn drawn_shadows(settings: &crate::settings::Settings, light: &PhotoLight, open: bool) -> (f32, f32) {
    let chosen = |value: Option<f32>| value.filter(|_| open);
    (
        chosen(light.shadow_softness).unwrap_or(settings.shadow_softness),
        chosen(light.shadow_intensity).unwrap_or(settings.shadow_intensity),
    )
}

/// How many projector shadow maps the world is drawn with: Preferences'
/// (none with the projectors' shadows off), or more while the studio lights'
/// spots and softboxes ask for more, the photo window open or, in the Avatar
/// Studio, without it (`PhotoLight::placed_spots` counts those that shine).
/// With the shadows off no map is drawn: they ask for none.
pub fn projector_budget(settings: &crate::settings::Settings, light: &PhotoLight, open: bool) -> u8 {
    let own = if settings.projector_shadows {
        settings.projector_shadow_limit
    } else {
        0
    };
    if drawn_levels(settings, light, open).0 > 0 {
        (own.max(light.placed_spots) + light.painted_torches).min(aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS as u8)
    } else {
        own
    }
}

/// Preferences' render settings with the photo's shadow quality, ambient
/// occlusion and order of the transparent surfaces over them, the order while
/// `order_open` (`Snapshots::order_open`). Every `apply_settings` goes
/// through it: a change made elsewhere while the photo window is open
/// (Preferences, a resize, a recovered GPU) keeps the photo's. The contact
/// shadows keep their setting: the renderer draws them only with the shadows.
pub fn render_settings(
    settings: &crate::settings::Settings,
    light: &PhotoLight,
    open: bool,
    order_open: bool,
) -> aurora_render::RenderSettings {
    let (shadow_quality, ssao) = drawn_levels(settings, light, open);
    let mut out = settings.render_settings();
    out.shadow_resolution = crate::settings::Settings::shadow_params_of(shadow_quality).0;
    out.ssao = ssao;
    out.projector_shadow_limit = projector_budget(settings, light, open);
    out.photo_paths = photo_paths(settings, light, open);
    let (order, antialiasing) = drawn_order(settings, order_open);
    out.oit = order == crate::graphics_presets::BLEND_ORDER_STOCHASTIC;
    if antialiasing != settings.antialiasing {
        // (the one change the photo makes to it: `quality::photo_order`)
        out.aa = aurora_render::AntiAliasing::Smaa;
    }
    out
}

/// Whether the mirrors' shader path is compiled and kept without one in the
/// view (`RenderSettings::photo_paths`), for a photo not to wait for it: while
/// the photo quality is on, and from the opening of the window where the set
/// of now, with that path, is the one the quality draws with. With its
/// MSAA 8x, or sun shadows that are off now, a set made ahead would only be
/// replaced: the quality's switch makes its own. With the ambient occlusion
/// off now nothing is made ahead either, though the contact shadows may use
/// its path already.
pub fn photo_paths(settings: &crate::settings::Settings, light: &PhotoLight, open: bool) -> bool {
    let same_set = || {
        let user = crate::snapshot::quality::in_photo_order(crate::graphics_presets::Values::read(settings), settings);
        let quality = crate::snapshot::quality::boosted(user);
        let same = |chosen, now, then| (photo_level(true, chosen, now, false) > 0) == (photo_level(true, chosen, then, true) > 0);
        quality.antialiasing == user.antialiasing
            && same(light.shadow_quality, user.shadow_quality, quality.shadow_quality)
            && same(light.ambient_occlusion, user.ssao, quality.ssao)
    };
    open && (settings.photo_held.is_some() || same_set())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_photo_level_holds_while_the_window_is_open() {
        // nothing chosen: the user's
        assert_eq!(photo_level(true, None, 3, false), 3);
        // chosen: the photo's, lower or higher
        assert_eq!(photo_level(true, Some(0), 3, false), 0);
        assert_eq!(photo_level(true, Some(4), 1, false), 4);
        // the window closed: the user's again
        assert_eq!(photo_level(false, Some(0), 3, false), 3);
    }

    #[test]
    fn the_photo_shadow_sliders_hold_while_the_window_is_open() {
        let settings = crate::settings::Settings {
            shadow_softness: 0.25,
            shadow_intensity: 1.0,
            ..Default::default()
        };
        let light = PhotoLight {
            shadow_softness: Some(2.0),
            shadow_intensity: Some(0.3),
            ..Default::default()
        };
        assert_eq!(drawn_shadows(&settings, &light, true), (2.0, 0.3));
        // closed with the light not reset yet (the Director gives the sun)
        assert_eq!(drawn_shadows(&settings, &light, false), (0.25, 1.0));
        // one chosen, the other Preferences'
        let light = PhotoLight {
            shadow_intensity: Some(0.5),
            ..Default::default()
        };
        assert_eq!(drawn_shadows(&settings, &light, true), (0.25, 0.5));
    }

    #[test]
    fn the_photo_quality_boost_is_a_ceiling() {
        assert_eq!(photo_level(true, Some(4), 3, true), 3, "never past the fit");
        assert_eq!(photo_level(true, Some(0), 3, true), 0, "lowered at will");
        assert_eq!(photo_level(true, None, 3, true), 3);
    }

    #[test]
    fn closing_the_photo_window_keeps_only_the_paused_clouds() {
        let light = PhotoLight {
            exposure: Some(2.0),
            clouds_paused: true,
            attached_lights: false,
            ..Default::default()
        };
        let closed = light.closed();
        assert!(closed.clouds_paused, "a session switch, shared with Phototools");
        assert_eq!(
            closed,
            PhotoLight {
                clouds_paused: true,
                ..Default::default()
            }
        );
        assert!(!PhotoLight::default().closed().clouds_paused);
    }

    #[test]
    fn the_renderer_gets_the_photo_levels_only_while_the_window_is_open() {
        let settings = crate::settings::Settings {
            shadow_quality: 3,
            ssao: 2,
            ..Default::default()
        };
        let light = PhotoLight {
            shadow_quality: Some(0),
            ambient_occlusion: Some(0),
            ..Default::default()
        };
        let open = render_settings(&settings, &light, true, true);
        assert_eq!((open.shadow_resolution, open.ssao), (0, 0));
        assert_eq!(open.contact_shadows, settings.contact_shadows, "kept: drawn only with the shadows");
        let closed = render_settings(&settings, &light, false, false);
        assert_eq!(closed, settings.render_settings());
    }

    #[test]
    fn the_photos_order_holds_while_the_window_is_open() {
        use crate::graphics_presets::BlendMethod;
        use aurora_render::AntiAliasing;
        // Preferences on the sorted order with MSAA 4x: the photo is exact
        let mut settings = crate::settings::Settings {
            blend_order: 0,
            antialiasing: 3,
            ..Default::default()
        };
        let light = PhotoLight::default();
        let drawn = |s: &crate::settings::Settings, open: bool| {
            let r = render_settings(s, &light, open, open);
            (drawn_order(s, open), r.aa, r.oit)
        };
        assert_eq!(drawn(&settings, true), ((4, 6), AntiAliasing::Smaa, false));
        assert_eq!(drawn(&settings, false), ((0, 3), AntiAliasing::Msaa(4), false));
        // the stochastic order of Preferences is not a photo's
        settings.blend_order = 5;
        assert_eq!(drawn(&settings, true), ((4, 6), AntiAliasing::Smaa, false));
        // the sorted one is drawn under MSAA
        settings.snapshot.blend_order = BlendMethod::Standard;
        assert_eq!(drawn(&settings, true), ((0, 3), AntiAliasing::Msaa(4), false));
        assert_eq!(drawn(&settings, false), ((5, 3), AntiAliasing::Msaa(4), true));
    }

    #[test]
    fn the_studio_spots_get_their_shadow_maps() {
        let with_torches = |on: bool, limit: u8, spots: u8, torches: u8, quality: u8, open: bool| {
            let settings = crate::settings::Settings {
                projector_shadows: on,
                projector_shadow_limit: limit,
                shadow_quality: quality,
                ..Default::default()
            };
            let light = PhotoLight {
                placed_spots: spots,
                painted_torches: torches,
                ..Default::default()
            };
            let given = render_settings(&settings, &light, open, open).projector_shadow_limit;
            assert_eq!(given, projector_budget(&settings, &light, open));
            given
        };
        let budget = |on, limit, spots, quality, open| with_torches(on, limit, spots, 0, quality, open);
        assert_eq!(with_torches(true, 2, 4, 8, 3, true), 12, "a painting's come on top");
        assert_eq!(with_torches(false, 2, 0, 8, 3, true), 8);
        assert_eq!(with_torches(true, 12, 8, 8, 3, true), 16, "as many as there are");
        assert_eq!(with_torches(true, 2, 4, 8, 0, true), 2, "none without shadows");
        assert_eq!(budget(true, 2, 0, 3, true), 2, "none: the user's");
        assert_eq!(budget(true, 2, 1, 3, true), 2, "the user's has room for it");
        assert_eq!(budget(true, 2, 4, 3, true), 4);
        assert_eq!(budget(false, 2, 8, 4, true), 8, "as many as there can be: a map each");
        assert_eq!(budget(false, 8, 1, 3, true), 1, "the projectors' shadows off: theirs alone");
        assert_eq!(budget(false, 8, 1, 0, true), 0, "no shadows, no map");
        assert_eq!(budget(true, 2, 0, 3, false), 2, "the window closed: none shines");
        assert_eq!(budget(false, 2, 4, 3, false), 4, "in the Avatar Studio, without the window");
        assert_eq!(budget(false, 2, 4, 0, false), 0, "nor there without shadows");
    }

    /// A level of Preferences with no photo quality on.
    fn level(preset: crate::graphics_presets::Preset) -> crate::settings::Settings {
        let mut settings = crate::settings::Settings::default();
        preset.values().write(&mut settings);
        settings
    }

    /// #6979: High draws no mirror until the photo quality is on.
    #[test]
    fn the_photo_paths_are_compiled_from_the_opening_to_the_closing() {
        let high = level(crate::graphics_presets::Preset::High);
        assert_eq!(high.mirrors, 0);
        let light = PhotoLight::default();
        assert!(
            render_settings(&high, &light, true, true).photo_paths,
            "the switch off: ahead of it"
        );
        assert!(!render_settings(&high, &light, false, false).photo_paths);
        let mut raised = high.clone();
        raised.photo_held = Some(crate::snapshot::quality::boost(&mut raised));
        assert!(render_settings(&raised, &light, true, true).photo_paths, "the switch on");
        // the photo's own shadows off stay off under the quality: its set
        let unlit = PhotoLight {
            shadow_quality: Some(0),
            ..light
        };
        assert!(render_settings(&high, &unlit, true, true).photo_paths);
        assert!(render_settings(&raised, &unlit, true, true).photo_paths);
    }

    /// Where the quality raises the samples, the sun shadows or the ambient
    /// occlusion from off, the opening compiles nothing ahead; the switch
    /// makes the one set, mirrors included.
    #[test]
    fn no_set_is_compiled_ahead_that_the_photo_quality_replaces() {
        use crate::graphics_presets::Preset;
        let light = PhotoLight::default();
        let by_hand = |change: fn(&mut crate::settings::Settings)| {
            let mut settings = level(Preset::High);
            change(&mut settings);
            settings
        };
        for (what, settings) in [
            ("Medium has no sun shadows", level(Preset::Medium)),
            ("High, the shadows off by hand", by_hand(|s| s.shadow_quality = 0)),
            ("High, the ambient occlusion off by hand", by_hand(|s| s.ssao = 0)),
            (
                "High, the photo in the sorted order: the quality's MSAA 8x",
                by_hand(|s| s.snapshot.blend_order = crate::graphics_presets::BlendMethod::Standard),
            ),
            (
                "the same with mirrors",
                by_hand(|s| (s.snapshot.blend_order, s.mirrors) = (crate::graphics_presets::BlendMethod::Standard, 1)),
            ),
        ] {
            assert!(!render_settings(&settings, &light, true, true).photo_paths, "{what}");
            let mut raised = settings.clone();
            raised.photo_held = Some(crate::snapshot::quality::boost(&mut raised));
            assert!(render_settings(&raised, &light, true, true).photo_paths, "{what}, the switch on");
        }
        // on a card short of video memory the quality starts without shadows
        let mut tight = level(Preset::Medium);
        tight.photo_held = Some(crate::snapshot::quality::boost(&mut tight));
        tight.shadow_quality = 0;
        assert!(
            render_settings(&tight, &light, true, true).photo_paths,
            "the switch on, no room for shadows"
        );
        // the photo's own shadows on Medium: now the quality's set
        let lit = PhotoLight {
            shadow_quality: Some(3),
            ..light
        };
        assert!(render_settings(&level(Preset::Medium), &lit, true, true).photo_paths);
    }
}
