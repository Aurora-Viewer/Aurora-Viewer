// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterpreference.cpp, newview/llfloaterpreference.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/settings.xml,
//   newview/skins/default/xui/en/panel_preferences_graphics1.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Beq Janus (FIRE-16728, focus point follows the pointer
//     and focus lock; FIRE-32023, focus point shown), Techwolf Lupindo
//     (Phoenix, draw distance stepping) and Whirly Fizzle (patch provided,
//     FIRE-4460, glow toggle)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Graphics (panel_preferences_graphics1.xml and its
//! advanced floater): the level of the whole, then quality, light, the sky,
//! reflections and Aurora's water, the image (anti-aliasing, tone mapping,
//! depth of field), smoothness, parcel visibility and ray tracing.

use super::super::cx::{Custom, Cx, Nothing, field, fields};
use super::super::{COMBO_W, blend_order_choice, blend_precisions, preset_choice, stepped, toggle};
use crate::ui::widgets::ChoiceList as _;
use egui::RichText;

/// A slider of a share, 0 to 1, shown in percent.
fn percent(ui: &mut egui::Ui, share: &mut f32) -> bool {
    let mut shown = *share * 100.0;
    let changed = ui
        .add(
            egui::Slider::new(&mut shown, 0.0..=100.0)
                .custom_parser(aurora_i18n::parse_number)
                .step_by(1.0)
                .fixed_decimals(0)
                .suffix(aurora_i18n::tr!("ui-options-share-suffix"))
                .trailing_fill(true),
        )
        .changed();
    if changed {
        *share = (shown / 100.0).clamp(0.0, 1.0);
    }
    changed
}

/// The tabs opened from elsewhere (`OptionsUi::open_room_setting`).
pub const QUALITY_TAB: usize = 0;
pub const IMAGE_TAB: usize = 4;
pub const SMOOTHNESS_TAB: usize = 5;

pub fn page(cx: &mut Cx, tab: usize) {
    match tab {
        QUALITY_TAB => quality(cx),
        1 => light(cx),
        // the weather's settings are all in the Aurora Weather window
        2 => environment(cx),
        3 => reflections_and_water(cx),
        IMAGE_TAB => image(cx),
        SMOOTHNESS_TAB => {
            frames_per_second(cx);
            graphics_card(cx);
            overlays(cx);
        }
        6 => parcels(cx),
        7 => ray_tracing(cx),
        _ => {}
    }
}

/// Graphics › Sky and environment: the environment's own settings.
fn environment(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("common-environment"), |cx| {
        cx.row(
            tr!("common-time-of-day"),
            tr!("ui-options-shared-environment-region-parcel-eep-day-cycle"),
            &field!(time_of_day),
            |ui, s| {
                let names = crate::ui::bars::time_of_day();
                let mut changed = false;
                egui::ComboBox::from_id_salt(ui.scope_id().with("tod"))
                    .width(COMBO_W)
                    .selected_text(names[s.time_of_day.min(crate::world::env::TIME_OF_DAY_PRESETS) as usize])
                    .show_choices(ui, |ui| {
                        for i in std::iter::once(0).chain(crate::world::env::TIME_OF_DAY_ORDER) {
                            changed |= crate::ui::widgets::choice_value(ui, &mut s.time_of_day, i, names[i as usize]).changed();
                        }
                    });
                changed
            },
        );
        cx.row(
            tr!("ui-options-environment-fade"),
            tr!("ui-options-fade-duration-when-you-change-the-environment-yourself-selector"),
            &field!(env_manual_transition),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.env_manual_transition, 0.0..=60.0)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(0.5)
                        .suffix(" s")
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        // the stars' sky (world/night_sky.rs)
        {
            use crate::world::night_sky::NightSky;
            cx.unfolded().choice(
                tr!("ui-options-night-sky"),
                tr!("ui-options-night-sky-help"),
                &field!(night_sky),
                &[
                    (NightSky::Real, tr!("ui-options-night-sky-real"), false),
                    (NightSky::Legacy, tr!("ui-options-night-sky-legacy"), false),
                ],
            );
            let legacy = cx.s.night_sky != NightSky::Real;
            cx.subs(legacy, night_sky_rows);
        }
        // an Aurora difference, also listed in Preferences › Aurora
        cx.experimental().toggle(
            tr!("ui-options-colored-sky-ambient"),
            tr!("ui-options-colored-sky-ambient-help"),
            &field!(colored_sky_ambient),
        );
        // an Aurora difference: the sun's and the moon's shafts
        // (aurora-render sun_shafts.rs)
        cx.experimental()
            .toggle(tr!("ui-options-sun-rays"), tr!("ui-options-sun-rays-help"), &field!(sun_rays));
        let no_rays = !cx.s.sun_rays;
        cx.subs(no_rays, |cx| {
            cx.slider(
                tr!("ui-options-sun-rays-strength"),
                tr!("ui-options-sun-rays-strength-help"),
                &field!(sun_rays_strength),
                crate::settings::SUN_RAYS_STRENGTH,
                "",
            );
        });
        // an Aurora difference: the world drawn on a round planet
        cx.experimental().toggle(
            tr!("ui-options-planet-curvature"),
            tr!("ui-options-planet-curvature-help"),
            &field!(planet_curvature),
        );
        let flat = !cx.s.planet_curvature;
        cx.subs(flat, |cx| {
            cx.row(
                tr!("ui-options-planet-radius"),
                tr!("ui-options-planet-radius-help"),
                &field!(planet_radius_km),
                |ui, s| {
                    ui.add(
                        egui::Slider::new(&mut s.planet_radius_km, crate::settings::PLANET_RADIUS_KM_RANGE)
                            .logarithmic(true)
                            .step_by(1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .suffix(" km")
                            .trailing_fill(true),
                    )
                    .changed()
                },
            );
        });
        // an Aurora difference: the land past the draw distance
        cx.experimental().toggle(
            tr!("ui-options-far-terrain"),
            tr!("ui-options-far-terrain-help"),
            &field!(far_terrain),
        );
        let near = !cx.s.far_terrain;
        cx.subs(near, |cx| {
            cx.slider_step(
                tr!("ui-options-far-terrain-distance"),
                tr!("ui-options-far-terrain-distance-help"),
                &field!(far_terrain_km),
                crate::settings::FAR_TERRAIN_KM,
                crate::settings::FAR_TERRAIN_KM_STEP,
                " km",
            );
            cx.experimental().toggle(
                tr!("ui-options-far-objects"),
                tr!("ui-options-far-objects-help"),
                &field!(far_objects),
            );
        });
        let p = cx.p;
        cx.link_as("graphics.saved_regions").opens().press(
            tr!("ui-options-far-regions"),
            tr!("ui-options-far-regions-maps-help"),
            |ui, _, _| {
                use crate::ui::widgets::{ActionKind, action_button};
                action_button(
                    ui,
                    &p,
                    "map",
                    tr!("ui-options-far-regions-open"),
                    ActionKind::Flat,
                    egui::Vec2::new(0.0, 24.0),
                )
                .clicked()
            },
            |_, _, r| {
                r.open_far_regions = true;
                false
            },
        );
        cx.toggle(
            tr!("ui-options-keep-environment"),
            tr!("ui-options-restore-the-local-environment-selected-sky-water-and-day"),
            &field!(env_persist),
        );
        // the "ignore" box of SettingsMakeNoTrans (Legacy Viewer:
        // Preferences › Notifications › Alerts)
        cx.toggle(
            tr!("ui-options-confirm-no-transfer-settings"),
            tr!("ui-options-confirm-no-transfer-settings-help"),
            &field!(confirm_no_transfer_settings),
        );
    });
}

/// The GPU the viewer draws with (#894): automatic (discrete first) or one
/// by name; the renderer opens it at startup, so the choice applies at the
/// next start. `AURORA_GPU` overrides it.
/// The real sky's rows (world/night_sky.rs): what sets its hour (first: it
/// decides whether the longitude below counts), where it is seen from, its
/// latitude and longitude (set by a preset, typed for Custom; moving one
/// makes the place Custom), the stars' brightness and the Milky Way's.
fn night_sky_rows(cx: &mut Cx) {
    use crate::world::night_sky::{GAIN_RANGE, MILKY_WAY_RANGE, SkyPlace, StarHour};
    let hours: Vec<(StarHour, &str)> = StarHour::ALL.iter().map(|h| (*h, h.label())).collect();
    cx.combo(
        aurora_i18n::tr!("ui-options-night-sky-hour"),
        aurora_i18n::tr!("ui-options-night-sky-hour-help"),
        &field!(night_sky_hour),
        &hours,
    );
    let places: Vec<(SkyPlace, &str)> = SkyPlace::ALL.iter().map(|p| (*p, p.label())).collect();
    if cx.combo(
        aurora_i18n::tr!("ui-options-night-sky-place"),
        aurora_i18n::tr!("ui-options-night-sky-place-help"),
        &field!(night_sky_place),
        &places,
    ) {
        cx.s.sync_night_sky();
    }
    cx.greyed(cx.s.night_sky_place != SkyPlace::Custom);
    if cx.slider(
        aurora_i18n::tr!("ui-options-night-sky-latitude"),
        aurora_i18n::tr!("ui-options-night-sky-latitude-help"),
        &field!(night_sky_latitude),
        -90.0..=90.0,
        "°",
    ) {
        cx.s.night_sky_place = SkyPlace::Custom;
        cx.s.sync_night_sky();
    }
    // the longitude counts with the real time only
    cx.greyed(cx.s.night_sky_place != SkyPlace::Custom || cx.s.night_sky_hour != StarHour::RealTime);
    if cx.slider(
        aurora_i18n::tr!("ui-options-night-sky-longitude"),
        aurora_i18n::tr!("ui-options-night-sky-longitude-help"),
        &field!(night_sky_longitude),
        -180.0..=180.0,
        "°",
    ) {
        cx.s.night_sky_place = SkyPlace::Custom;
        cx.s.sync_night_sky();
    }
    cx.greyed(false);
    if cx.slider(
        aurora_i18n::tr!("ui-options-night-sky-brightness"),
        aurora_i18n::tr!("ui-options-night-sky-brightness-help"),
        &field!(night_sky_gain),
        GAIN_RANGE,
        "×",
    ) {
        cx.s.sync_night_sky();
    }
    if cx.slider(
        aurora_i18n::tr!("ui-options-night-sky-milky-way"),
        aurora_i18n::tr!("ui-options-night-sky-milky-way-help"),
        &field!(night_sky_milky_way),
        MILKY_WAY_RANGE,
        "×",
    ) {
        cx.s.sync_night_sky();
    }
}

/// Ray tracing (aurora-render's rt_shadows.rs): the sun's shadows, and
/// behind their cog what else traces the scene they build. Greyed with the
/// reason on a graphics card that cannot, in a run set up for VR, and
/// without the shadows.
fn ray_tracing(cx: &mut Cx) {
    use aurora_i18n::tr;
    use aurora_render::RayTracingSupport as Support;
    cx.group(tr!("ui-options-ray-tracing"), |cx| {
        let p = cx.p;
        let card = match cx.st.ray_tracing {
            Support::Unsupported => Some(tr!("ui-options-ray-tracing-unsupported")),
            Support::Vr => Some(tr!("ui-options-ray-tracing-vr")),
            Support::Ready | Support::NotOpened => None,
        };
        if let Some(why) = card {
            cx.note(why);
        }
        let blocked = card.or((cx.s.shadow_quality == 0).then(|| tr!("ui-options-ray-tracing-needs-shadows")));
        // (on by default where the card can, in the shadow maps' place: no
        // experimental mark; the indirect light and the reflections keep it)
        cx.keywords("RT raytracing").row(
            tr!("ui-options-ray-traced-shadows"),
            tr!("ui-options-ray-traced-shadows-help"),
            &field!(ray_tracing.enabled),
            |ui, s| {
                let r = ui.add_enabled_ui(blocked.is_none(), |ui| toggle(ui, &p, &mut s.ray_tracing.enabled));
                if let Some(why) = blocked {
                    r.response.on_disabled_hover_text(why);
                }
                r.inner
            },
        );
        if cx.st.ray_tracing_aside && cx.s.ray_tracing.enabled {
            cx.note(tr!("ui-options-ray-tracing-aside"));
        }
        let off = blocked.is_some() || !cx.s.ray_tracing.enabled;
        cx.subs(off, |cx| {
            use crate::settings::{RT_QUALITY_HIGH, RT_SHADOW_LAMPS_MAX, RT_SOFTNESS_MAX, Settings};
            // (Aurora's own, as the games that trace rays have it: every
            // traced effect stays on, with fewer samples; choosing one sets
            // its lamps' count, which the slider below still moves)
            let levels = [
                (0, tr!("ui-options-preset-low"), false),
                (1, tr!("ui-options-preset-medium"), false),
                (RT_QUALITY_HIGH, tr!("ui-options-preset-high"), false),
            ];
            if cx.keywords("RT raytracing").choice(
                tr!("ui-options-rt-quality"),
                tr!("ui-options-rt-quality-help"),
                &field!(rt_quality),
                &levels,
            ) {
                let lamps = Settings::rt_lamp_quality(cx.s.rt_quality).lamps;
                cx.s.rt_shadow_lamps = u8::try_from(lamps).unwrap_or(RT_SHADOW_LAMPS_MAX).clamp(1, RT_SHADOW_LAMPS_MAX);
            }
            // (Aurora's own: the Legacy Viewer's maps blur by a kernel,
            // RenderShadowBlurSize, a debug setting)
            cx.slider(
                tr!("ui-options-rt-sun-softness"),
                tr!("ui-options-rt-sun-softness-help"),
                &field!(rt_sun_softness),
                0.0..=RT_SOFTNESS_MAX,
                "×",
            );
            cx.toggle(
                tr!("ui-options-ray-traced-lights"),
                tr!("ui-options-ray-traced-lights-help"),
                &field!(ray_tracing.lights),
            );
            cx.greyed(!cx.s.ray_tracing.lights);
            cx.slider(
                tr!("ui-options-rt-lamp-softness"),
                tr!("ui-options-rt-lamp-softness-help"),
                &field!(rt_lamp_softness),
                0.0..=RT_SOFTNESS_MAX,
                "×",
            );
            cx.slider(
                tr!("ui-options-rt-shadow-lamps"),
                tr!("ui-options-rt-shadow-lamps-help"),
                &field!(rt_shadow_lamps),
                1..=RT_SHADOW_LAMPS_MAX,
                "",
            );
            cx.greyed(false);
            cx.experimental().toggle(
                tr!("ui-options-ray-traced-indirect"),
                tr!("ui-options-ray-traced-indirect-help"),
                &field!(ray_tracing.indirect),
            );
            // (Aurora's own, under the traced indirect light it completes)
            cx.greyed(!cx.s.ray_tracing.indirect);
            cx.experimental().toggle(
                tr!("ui-options-gi-probes"),
                tr!("ui-options-gi-probes-bounces-help"),
                &field!(rt_gi_probes),
            );
            // (all of it by default: the Second Life viewer lights a closed
            // place with the sky's ambient, which most places are built for)
            cx.greyed(!cx.s.ray_tracing.indirect || !cx.s.rt_gi_probes);
            cx.experimental().row(
                tr!("ui-options-gi-sky-kept"),
                tr!("ui-options-gi-sky-kept-help"),
                &field!(rt_gi_sky_kept),
                |ui, s| percent(ui, &mut s.rt_gi_sky_kept),
            );
            cx.row_note(tr!("ui-options-gi-sky-kept-note"));
            cx.greyed(false);
            let ssr = cx.s.ssr;
            cx.experimental().row(
                tr!("ui-options-ray-traced-reflections"),
                tr!("ui-options-ray-traced-reflections-help"),
                &field!(ray_tracing.reflections),
                |ui, s| {
                    let r = ui.add_enabled_ui(ssr, |ui| toggle(ui, &p, &mut s.ray_tracing.reflections));
                    r.response.on_disabled_hover_text(tr!("ui-options-ray-tracing-needs-ssr"));
                    r.inner
                },
            );
        });
    });
}

/// Why NVIDIA DLSS (aurora-render's dlss.rs) cannot be chosen: `None` in a
/// build without the `dlss` feature (off by default),
/// `Some(None)` when it draws, `Some(Some(reason))` when it does not: the
/// user's files not installed, the device not opened for them, or NVIDIA's
/// library refusing it while the viewer runs (the one reason that still
/// lets DLSS be chosen, `dlss_choosable`).
fn dlss_blocked(cx: &Cx) -> Option<Option<String>> {
    use aurora_i18n::tr;
    use aurora_render::DlssSupport as Support;
    Some(match cx.st.dlss {
        Support::NotBuilt => return None,
        Support::Ready => None,
        Support::Off => Some(tr!("ui-options-dlss-off").to_string()),
        Support::NoDevice => Some(tr!("ui-options-dlss-no-device").to_string()),
        Support::Failed => Some(tr!("ui-options-dlss-failed").to_string()),
        Support::Vr => Some(tr!("ui-options-dlss-vr").to_string()),
        Support::Busy => Some(tr!("ui-options-dlss-busy").to_string()),
        Support::NoFiles => Some(tr!(
            "ui-options-dlss-not-installed",
            folder = cx.st.dlss_folder.clone().unwrap_or_default()
        )),
    })
}

/// Why Apple MetalFX (aurora-render's metalfx.rs) does not draw on this Mac:
/// `None` when it draws or can be chosen.
fn metalfx_blocked(cx: &Cx) -> Option<String> {
    use aurora_i18n::tr;
    use aurora_render::MetalFxSupport as Support;
    match cx.st.metalfx {
        Support::Ready | Support::NotMacOs => None,
        Support::NoDevice => Some(tr!("ui-options-metalfx-no-device").to_string()),
        Support::Failed => Some(tr!("ui-options-metalfx-failed").to_string()),
    }
}

/// MetalFX chosen and able to draw here: the CAS sharpens after it, and
/// FSR's sharpening is hidden, as under DLSS.
fn metalfx_draws(cx: &Cx) -> bool {
    cx.s.antialiasing == 7 && aurora_render::metalfx_wanted(cx.s.metalfx) && cx.st.metalfx == aurora_render::MetalFxSupport::Ready
}

/// The anti-aliasing list on a Mac: Apple MetalFX is its own choice, kept
/// in the settings file as FSR (7) with `metalfx` on, as DLSS is elsewhere
/// (`anti_aliasing`). Greyed on a Mac without it; while it cannot draw at
/// the window's size, it stays chosen, FSR draws and the note says why.
fn anti_aliasing_metalfx(cx: &mut Cx, label: &str, hint: &str, base: &[(u8, &str)]) {
    use aurora_i18n::tr;
    const METALFX: u8 = 9;
    let blocked = metalfx_blocked(cx);
    let greyed = (cx.st.metalfx == aurora_render::MetalFxSupport::NoDevice)
        .then_some(blocked.as_deref())
        .flatten();
    let mut choices: Vec<(u8, &str, Option<&str>)> = base.iter().map(|&(v, l)| (v, l, None)).collect();
    choices.push((METALFX, tr!("ui-options-metalfx"), greyed));
    let words: Vec<&str> = choices.iter().map(|(_, l, _)| *l).collect();
    cx.keywords(&words.join(" "));
    cx.row(label, hint, &fields!(antialiasing, dlss, metalfx), |ui, s| {
        // (`AURORA_METALFX` for a test overrides the setting: the list
        // shows what draws, aurora_render::metalfx_wanted)
        let mut v = if s.antialiasing == 7 && aurora_render::metalfx_wanted(s.metalfx) {
            METALFX
        } else {
            s.antialiasing
        };
        let changed = crate::ui::options::combo_blocked(ui, &mut v, &choices);
        if changed {
            (s.antialiasing, s.metalfx) = if v == METALFX { (7, true) } else { (v, false) };
            s.dlss = false;
        }
        changed
    });
    if let Some(why) = &blocked
        && cx.s.antialiasing == 7
        && aurora_render::metalfx_wanted(cx.s.metalfx)
    {
        cx.note(&tr!("ui-options-metalfx-fallback", why = why.as_str()));
    }
}

/// DLSS can be chosen: the device was opened for it. After NVIDIA's
/// library refused it, it stays chosen while FSR draws, the note says why,
/// and the button under the note tries again (`anti_aliasing`).
fn dlss_choosable(cx: &Cx) -> bool {
    choosable(cx.st.dlss)
}

fn choosable(dlss: aurora_render::DlssSupport) -> bool {
    matches!(dlss, aurora_render::DlssSupport::Ready | aurora_render::DlssSupport::Failed)
}

/// Whether FSR's group is DLSS's ([`image`]), with `dlss` as the card has it.
pub fn dlss_mode_shown(dlss: aurora_render::DlssSupport, s: &crate::settings::Settings) -> bool {
    s.antialiasing == 7 && aurora_render::dlss_wanted(s.dlss) && choosable(dlss)
}

/// The anti-aliasing list. NVIDIA DLSS, where the build has it, is its own
/// choice but is kept in the settings file as FSR (7) with `dlss` on: DLSS
/// takes FSR's place in the renderer, and a build without it, sharing the
/// settings folder, then reads FSR rather than a value it does not know.
fn anti_aliasing(cx: &mut Cx) {
    use aurora_i18n::tr;
    const DLSS: u8 = 8;
    let label = tr!("ui-options-anti-aliasing");
    let hint = tr!("ui-options-msaa-sharp-but-costly-fxaa-lightweight-smaa-lightweight-and");
    let none = tr!("common-none");
    let base: [(u8, &str); 8] = [
        (0, none),
        (1, "FXAA"),
        (2, "MSAA 2×"),
        (3, "MSAA 4×"),
        (4, "MSAA 8×"),
        (5, "TAA"),
        (6, "SMAA"),
        (7, "FSR 3.1"),
    ];
    if cx.st.metalfx != aurora_render::MetalFxSupport::NotMacOs {
        anti_aliasing_metalfx(cx, label, hint, &base);
        return;
    }
    let Some(blocked) = dlss_blocked(cx) else {
        // (a build without DLSS: an anti-aliasing chosen here ends the
        // DLSS a DLSS build saved as FSR with `dlss` on, which that build
        // would otherwise pick again; the page only opened keeps it)
        let words: Vec<&str> = base.iter().map(|(_, l)| *l).collect();
        cx.keywords(&words.join(" "));
        cx.row(label, hint, &fields!(antialiasing, dlss), |ui, s| {
            let changed = crate::ui::options::combo(ui, &mut s.antialiasing, &base);
            if changed {
                s.dlss = false;
            }
            changed
        });
        return;
    };
    let mut choices: Vec<(u8, &str, Option<&str>)> = base.iter().map(|&(v, l)| (v, l, None)).collect();
    // without the files, choosing DLSS offers to install them (dlss_install)
    let installable = cfg!(any(windows, target_os = "linux")) && cx.st.dlss == aurora_render::DlssSupport::NoFiles;
    let greyed = if dlss_choosable(cx) || installable {
        None
    } else {
        blocked.as_deref()
    };
    let name = tr!("ui-options-dlss");
    choices.push((DLSS, name, greyed));
    let words: Vec<&str> = choices.iter().map(|(_, l, _)| *l).collect();
    cx.keywords(&words.join(" "));
    let install = std::cell::Cell::new(false);
    cx.row(label, hint, &fields!(antialiasing, dlss), |ui, s| {
        // (`AURORA_DLSS` for a test overrides the setting: the list shows
        // what draws, aurora_render::dlss_wanted)
        let mut v = if s.antialiasing == 7 && aurora_render::dlss_wanted(s.dlss) {
            DLSS
        } else {
            s.antialiasing
        };
        let mut changed = crate::ui::options::combo_blocked(ui, &mut v, &choices);
        if changed && v == DLSS && installable {
            install.set(true);
            changed = false;
        } else if changed {
            (s.antialiasing, s.dlss) = if v == DLSS { (7, true) } else { (v, false) };
        }
        changed
    });
    #[cfg(any(windows, target_os = "linux"))]
    if install.get() {
        cx.st.dlss_install.ask();
    }
    // (DLSS saved but kept out by `AURORA_DLSS=0`: the list shows FSR, which
    // draws, and the note still says why)
    if let Some(why) = &blocked
        && cx.s.antialiasing == 7
        && (cx.s.dlss || aurora_render::dlss_wanted(cx.s.dlss))
    {
        cx.note(&tr!("ui-options-dlss-fallback", why = why.as_str()));
        // chosen before its files were there: installed from here
        // (dlss_install)
        #[cfg(any(windows, target_os = "linux"))]
        if installable {
            let p = cx.p;
            let ask = std::cell::Cell::new(false);
            cx.row_with(
                tr!("ui-options-dlss-install"),
                tr!("ui-options-dlss-install-help"),
                &Nothing,
                |ui, _, _, _| {
                    use crate::ui::widgets::{ActionKind, action_button};
                    let label = tr!("ui-options-dlss-install-button");
                    ask.set(action_button(ui, &p, "download", label, ActionKind::Flat, egui::Vec2::new(0.0, 24.0)).clicked());
                    false
                },
            );
            if ask.get() {
                cx.st.dlss_install.ask();
            }
        }
        // NVIDIA's library refused it while the viewer runs: asked again
        // on demand (a refused start is not asked again by itself,
        // aurora-render's dlss.rs)
        if cx.st.dlss == aurora_render::DlssSupport::Failed {
            let p = cx.p;
            cx.row_with(
                tr!("ui-options-dlss-retry"),
                tr!("ui-options-dlss-retry-help"),
                &Nothing,
                |ui, _, _, _| {
                    use crate::ui::widgets::{ActionKind, action_button};
                    if action_button(
                        ui,
                        &p,
                        "refresh",
                        tr!("ui-options-dlss-retry-button"),
                        ActionKind::Flat,
                        egui::Vec2::new(0.0, 24.0),
                    )
                    .clicked()
                    {
                        aurora_render::dlss_retry();
                    }
                    false
                },
            );
        }
    }
}

fn graphics_card(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-graphics-card"), |cx| {
        // why the dedicated card may not be the one drawing, the startup
        // log's notice in words a user can act on; a software renderer
        // drawing says so first, as the login screen does (#3740)
        use crate::ui::login::software_notice;
        use aurora_render::adapter_choice::Notice;
        if let Some(s) = cx.st.gpu_software.clone() {
            cx.note(&software_notice::text(&s));
            if let Some(why) = software_notice::reason(&s) {
                cx.note(&why);
            }
        } else {
            match cx.st.gpu_notice {
                Some(Notice::NoDiscrete) => cx.note(tr!("ui-options-graphics-card-no-discrete")),
                Some(Notice::DiscreteCannotPresent) => cx.note(tr!("ui-options-graphics-card-cannot-present")),
                None => {}
            }
        }
        let in_use = tr!("ui-options-graphics-card-in-use", name = cx.st.gpu_in_use.clone());
        let hint = format!("{} {in_use}", tr!("ui-options-graphics-card-help"));
        cx.anywhere().row_with(
            tr!("ui-options-graphics-card-choice"),
            &hint,
            &field!(gpu_adapter),
            |ui, s, st, _| {
                super::super::named_combo(
                    ui,
                    "gpu_adapter",
                    &mut s.gpu_adapter,
                    &st.gpus,
                    COMBO_W,
                    tr!("ui-options-graphics-card-automatic"),
                    false,
                )
                .0
            },
        );
    });
}

/// Other programs' overlays (OBS's game capture, Steam, RivaTuner, Epic…): their Vulkan layers
/// are kept out at startup unless allowed (`aurora_render::vulkan_layers`),
/// so the choice applies at the next start. `AURORA_VULKAN_LAYERS=keep`
/// loads them all.
fn overlays(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-overlays"), |cx| {
        cx.toggle(
            tr!("ui-options-allow-overlays"),
            tr!("ui-options-allow-overlays-help"),
            &field!(allow_overlays),
        );
    });
}

fn frames_per_second(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-frames-per-second"), |cx| {
        // FSR's mode sets the world's size in their place
        let fsr = cx.s.antialiasing == 7;
        cx.greyed(fsr);
        cx.toggle(
            tr!("ui-options-render-scale-auto"),
            tr!("ui-options-render-scale-auto-help"),
            &field!(render_scale_auto),
        );
        // While the world matches the display, the slider shows the
        // percentage the display gives, greyed: not a choice of the user,
        // so neither modified nor reset by this row.
        let scale = Custom {
            path: "render_scale_percent",
            modified: |s: &crate::settings::Settings, d: &crate::settings::Settings| {
                !s.render_scale_auto && s.render_scale_percent != d.render_scale_percent
            },
            reset: |s: &mut crate::settings::Settings, d: &crate::settings::Settings| {
                if !s.render_scale_auto {
                    s.render_scale_percent = d.render_scale_percent;
                }
            },
        };
        cx.greyed(fsr || cx.s.render_scale_auto);
        cx.row(
            tr!("ui-options-render-scale"),
            tr!("ui-options-render-scale-help"),
            &scale,
            |ui, s| super::super::slider(ui, &mut s.render_scale_percent, 50..=100, "%"),
        );
        cx.greyed(false);
        // across, its switch in line with those of the limits below
        cx.wide().toggle(
            tr!("ui-options-vertical-synchronization"),
            tr!("ui-options-synchronizes-frames-with-the-monitor-refresh-rate-no-tearing"),
            &field!(vsync),
        );
        // (only where the driver has the slow path it leaves: elsewhere it
        // would tear for nothing. Greyed with vsync, which wins)
        cx.where_supported(cx.st.direct_present, |cx| {
            cx.also_greyed(cx.s.vsync);
            cx.experimental().wide().toggle(
                tr!("ui-options-direct-present"),
                tr!("ui-options-direct-present-tip"),
                &field!(direct_present),
            );
        });
        cx.wide().toggle(
            tr!("ui-options-borderless-fullscreen"),
            tr!("ui-options-borderless-fullscreen-help"),
            &field!(window_fullscreen),
        );
        // the limits show under their switches: the value is what the
        // switch is turned on for
        cx.unfolded().toggle(
            tr!("extra-limit-frame-rate"),
            tr!("ui-options-limit-frame-rate-help"),
            &field!(fps_cap),
        );
        let off = !cx.s.fps_cap;
        cx.subs(off, |cx| {
            let range = crate::settings::FPS_LIMIT_MIN..=crate::settings::FPS_LIMIT_MAX;
            cx.slider(tr!("ui-options-frame-limit"), "", &field!(fps_limit), range, tr!("status-fps"));
        });
        cx.unfolded().toggle(
            tr!("ui-options-limit-when-unfocused"),
            tr!("ui-options-when-the-window-is-not-in-the-foreground-the"),
            &field!(background_fps_cap),
        );
        let off = !cx.s.background_fps_cap;
        cx.subs(off, |cx| {
            cx.slider(
                tr!("ui-options-frame-limit-unfocused"),
                "",
                &field!(background_fps_limit),
                1..=120,
                tr!("status-fps"),
            );
        });
        // only where the system reports a power state: elsewhere the two
        // switches would do nothing, on their page or found by a search,
        // but a reset still covers them
        cx.where_supported(crate::power_state::reported(), power_saving);
        cx.unfolded().toggle(
            tr!("ui-options-pause-when-card-busy"),
            tr!("ui-options-pause-when-card-busy-tip"),
            &field!(background_gpu_pause),
        );
        cx.unfolded().toggle(
            tr!("ui-options-gpu-recovery"),
            tr!("ui-options-gpu-recovery-tip"),
            &field!(gpu_recovery),
        );
        cx.unfolded().toggle(
            tr!("ui-options-gaming-mode-leave-on-focus"),
            tr!("ui-options-gaming-mode-leave-on-focus-tip"),
            &field!(gaming_mode_leave_on_focus),
        );
    });
}

/// Power saving's limits (power_saving.rs): the frame rate in Low Power
/// Mode and on a hot computer (experimental), each under its switch like
/// the limits above, then the rate held now and why.
fn power_saving(cx: &mut Cx) {
    use crate::power_saving::{CRITICAL_FPS, LIMIT_MAX, LIMIT_MIN, Reason};
    use aurora_i18n::tr;
    cx.unfolded().toggle(
        tr!("ui-options-low-power-limit"),
        tr!("ui-options-low-power-limit-tip"),
        &field!(low_power_fps_cap),
    );
    let off = !cx.s.low_power_fps_cap;
    cx.subs(off, |cx| {
        cx.slider(
            tr!("ui-options-low-power-limit-value"),
            "",
            &field!(low_power_fps_limit),
            LIMIT_MIN..=LIMIT_MAX,
            tr!("status-fps"),
        );
    });
    cx.experimental().unfolded().toggle(
        tr!("ui-options-heat-limit"),
        &tr!("ui-options-heat-limit-tip", critical = CRITICAL_FPS),
        &field!(heat_fps_cap),
    );
    let off = !cx.s.heat_fps_cap;
    cx.subs(off, |cx| {
        cx.slider(
            tr!("ui-options-heat-limit-value"),
            "",
            &field!(heat_fps_limit),
            LIMIT_MIN..=LIMIT_MAX,
            tr!("status-fps"),
        );
    });
    if let Some(held) = cx.st.power_limit {
        cx.note(&match held.reason {
            Reason::LowPower => tr!("ui-options-power-saving-low-power", fps = held.fps),
            Reason::Heat => tr!("ui-options-power-saving-heat", fps = held.fps),
        });
    }
}

fn parcels(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("parcel-visibility-filter"), |cx| {
        cx.combo(
            tr!("parcel-visibility-mode"),
            tr!("parcel-visibility-help"),
            &field!(parcel_visibility.mode),
            &[
                (crate::world::parcel_visibility::Mode::Off, tr!("common-disabled")),
                (crate::world::parcel_visibility::Mode::Always, tr!("parcel-visibility-always")),
                (crate::world::parcel_visibility::Mode::Listed, tr!("parcel-visibility-listed")),
                (crate::world::parcel_visibility::Mode::ExceptListed, tr!("parcel-visibility-except")),
            ],
        );
        cx.toggle(
            tr!("parcel-visibility-same-owner"),
            tr!("parcel-visibility-same-owner-help"),
            &field!(parcel_visibility.same_owner),
        );
        cx.toggle(
            tr!("parcel-visibility-same-group"),
            tr!("parcel-visibility-same-group-help"),
            &field!(parcel_visibility.same_group),
        );
    });
    cx.group(tr!("parcel-visibility-parcels"), |cx| {
        parcel_list(
            cx,
            tr!("parcel-visibility-parcels"),
            tr!("parcel-visibility-parcels-help"),
            &field!(parcel_visibility.parcels),
            false,
        );
    });
    cx.group(tr!("parcel-visibility-always-visible"), |cx| {
        parcel_list(
            cx,
            tr!("parcel-visibility-always-visible"),
            tr!("parcel-visibility-always-visible-help"),
            &field!(parcel_visibility.always_visible),
            true,
        );
    });
    cx.group(tr!("parcel-environment-title"), parcel_environments);
}

fn quality(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-presets"), |cx| {
        let p = cx.p;
        let room = cx.control_room();
        cx.link_as("graphics.level")
            .wide()
            .keywords(tr!("ui-options-preset-custom"))
            .row_with(
                tr!("ui-options-preset-level"),
                tr!("ui-options-preset-level-help"),
                // a level writes the page's settings: they are the rows below
                &Nothing,
                |ui, s, st, _| preset_choice(ui, &p, s, st.ray_tracing, st.gpu_close_risk_until, room),
            );
        cx.link_as("graphics.saved_profiles").below().row_with(
            tr!("graphics-saved-title"),
            tr!("graphics-saved-help"),
            &Nothing,
            |ui, s, st, _| super::super::saved_graphics::controls(ui, &p, s, st),
        );
    });
    cx.group(tr!("ui-options-distance-and-detail"), |cx| {
        cx.wide().keywords("PBR glTF material textures terrain").toggle(
            tr!("ui-options-pbr-rendering"),
            tr!("ui-options-pbr-rendering-hint"),
            &field!(pbr_enabled),
        );
        cx.slider(
            tr!("common-draw-distance"),
            tr!("ui-options-objects-beyond-this-distance-are-not-drawn-96-m"),
            &field!(draw_distance),
            crate::settings::DRAW_DISTANCE_MIN..=crate::settings::DRAW_DISTANCE_MAX,
            " m",
        );
        // FSRenderFarClipStepping; its interval in Debug Settings (clean menus)
        cx.keywords("FSRenderFarClipStepping progressive").toggle(
            tr!("ui-options-draw-distance-stepping"),
            tr!("ui-options-draw-distance-stepping-hint"),
            &field!(draw_distance_stepping),
        );
        cx.row(
            tr!("ui-options-level-of-detail-lod"),
            tr!("ui-options-lod-factor-for-sl-objects-and-meshes-2-by"),
            &field!(lod_factor),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.lod_factor, 0.5..=4.0)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(0.125)
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        // Aurora's own (scene/lod_fade.rs): the Second Life viewer, Firestorm
        // and Alchemy swap an object's level of detail at once
        cx.keywords("LOD fade transition pop")
            .toggle(tr!("ui-options-smooth-lod"), tr!("ui-options-smooth-lod-hint"), &field!(smooth_lod));
        // Aurora's own, apart from the smooth detail changes, on by default
        // (2026-12-08): the Second Life viewer, Firestorm and Alchemy draw
        // an object whole or not at all (scene/edge_fade.rs)
        cx.keywords("draw distance fade in out dither pop").toggle(
            tr!("ui-options-object-fade"),
            tr!("ui-options-object-fade-help"),
            &field!(object_fade),
        );
        // TreeMeshDetail (panel_preferences_graphics1.xml). From 0, where the
        // Legacy slider starts at 0.125: 0 turns trees and grass off, as the
        // Potato level and Debug Settings do (the human's decision,
        // 2026-11-07)
        cx.keywords("RenderTreeLODFactor LOD").row(
            tr!("ui-options-trees"),
            tr!("ui-options-trees-hint"),
            &field!(tree_lod_factor),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.tree_lod_factor, 0.0..=1.0)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(0.125)
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        cx.row(
            tr!("common-particles"),
            tr!("ui-options-maximum-particles-0-disabled"),
            &field!(max_particles),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.max_particles, 0..=8192)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(256.0)
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        // RenderAttachedParticles (panel_preferences_graphics1.xml)
        cx.keywords("RenderAttachedParticles").toggle(
            tr!("ui-options-attached-particles"),
            tr!("ui-options-attached-particles-hint"),
            &field!(attached_particles),
        );
        cx.toggle(
            tr!("ui-options-occlusion"),
            tr!("ui-options-objects-hidden-behind-others-walls-floors-are-not-drawn"),
            &field!(occlusion_culling),
        );
        cx.toggle(
            tr!("ui-options-auto-texture-memory"),
            tr!("ui-options-based-on-detected-video-memory"),
            &field!(texture_budget_auto),
        );
        cx.subs(false, |cx| {
            if cx.s.texture_budget_auto {
                let (vram, shared, integrated) = cx.st.vram;
                let budget = crate::settings::auto_texture_budget(vram, shared, integrated);
                let gpu = match vram {
                    Some(v) if !integrated => tr!("ui-options-mb-of-video-memory-detected", value0 = format!("{}", v)),
                    _ if integrated => tr!("ui-options-integrated-graphics").to_owned(),
                    _ => tr!("ui-options-video-memory-not-detected").to_owned(),
                };
                let p = cx.p;
                cx.row(tr!("ui-options-texture-memory"), &gpu, &field!(texture_budget_mb), |ui, _| {
                    ui.label(RichText::new(tr!("status-budget-mb", budget = format!("{}", budget))).color(p.ink));
                    false
                });
            } else {
                cx.row(
                    tr!("ui-options-texture-memory"),
                    tr!("ui-options-video-memory-the-textures-may-use"),
                    &field!(texture_budget_mb),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.texture_budget_mb, crate::room_setting::TEXTURES_LEAST_MB..=32768)
                                .custom_parser(aurora_i18n::parse_number)
                                .logarithmic(true)
                                .suffix(tr!("memory-mb-suffix"))
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
            }
        });
        let label = |v: u16| {
            if v <= 1 {
                tr!("common-disabled").to_owned()
            } else {
                format!("{v}×")
            }
        };
        let names: Vec<(u16, String)> = [1u16, 2, 4, 8, 16].into_iter().map(|v| (v, label(v))).collect();
        let choices: Vec<(u16, &str)> = names.iter().map(|(v, l)| (*v, l.as_str())).collect();
        cx.combo(
            tr!("ui-options-anisotropic-filtering"),
            tr!("ui-options-sharp-textures-viewed-at-an-angle"),
            &field!(anisotropy),
            &choices,
        );
        // RenderMaxTextureResolution (panel_preferences_graphics1.xml,
        // FSRestrictMaxTexturePixels): 512, 1024 or 2048 pixels
        let names: Vec<(u32, String)> = crate::settings::MAX_TEXTURE_RESOLUTIONS
            .into_iter()
            .map(|v| (v, tr!("ui-options-texture-resolution-pixels", size = v.to_string())))
            .collect();
        let choices: Vec<(u32, &str)> = names.iter().map(|(v, l)| (*v, l.as_str())).collect();
        cx.combo(
            tr!("ui-options-maximum-texture-resolution"),
            tr!("ui-options-world-textures-load-no-larger-more-fit-before-blurring"),
            &field!(max_texture_resolution),
            &choices,
        );
        cx.combo(
            tr!("ui-options-adaptive-texture-loading"),
            tr!("ui-options-adaptive-texture-loading-hint"),
            &field!(adaptive_texture_loading),
            &[
                (0, tr!("ui-options-adaptive-texture-loading-auto")),
                (1, tr!("common-always")),
                (2, tr!("common-disabled")),
            ],
        );
        cx.toggle(
            tr!("ui-options-world-texture-priority"),
            tr!("ui-options-world-texture-priority-hint"),
            &field!(prioritize_world_textures),
        );
    });
    // Aurora's own (scene/meshes.rs): the Second Life viewer, Firestorm and
    // Alchemy draw every level of a mesh as uploaded. Both are marked
    // experimental (the human's request, 2026-12-09); the repair is off by
    // default, the lighter versions are on (their request, 2026-12-22)
    cx.group(tr!("ui-options-mesh-optimization"), |cx| {
        cx.keywords("LOD mesh decimate simplify collapse optimization")
            .experimental()
            .toggle(tr!("ui-options-lod-repair"), tr!("ui-options-lod-repair-hint"), &field!(lod_repair));
        cx.keywords("LOD mesh decimate simplify triangles performance optimization high")
            .experimental()
            .toggle(
                tr!("ui-options-lod-lighten"),
                tr!("ui-options-lod-lighten-hint"),
                &field!(lod_lighten),
            );
        let as_uploaded = !cx.s.lod_lighten;
        cx.subs(as_uploaded, |cx| {
            cx.keywords("LOD mesh avatar rigged attachment close-up original optimization")
                .toggle(
                    tr!("ui-options-lod-worn-original"),
                    tr!("ui-options-lod-worn-original-hint"),
                    &field!(lod_worn_original),
                );
            cx.keywords("LOD mesh avatar rigged attachment close-up optimization").slider(
                tr!("ui-options-lod-worn-distance"),
                tr!("ui-options-lod-worn-distance-hint"),
                &field!(lod_worn_distance),
                crate::scene::WORN_NEAR_BOUNDS,
                " m",
            );
        });
        // app/lod_repair_bar.rs; off by default (the human's request, 2026-12-09)
        cx.keywords("LOD mesh optimization test bar compare flash highlight").toggle(
            tr!("ui-options-lod-test-bar"),
            tr!("ui-options-lod-test-bar-hint"),
            &field!(lod_test_bar),
        );
    });
    cx.group(tr!("ui-options-avatars"), |cx| {
        cx.slider(
            tr!("ui-options-fully-rendered-avatars"),
            tr!("ui-options-nearest-avatars-are-fully-rendered-others-use-impostors-periodically"),
            &field!(max_avatars),
            1..=100,
            "",
        );
        cx.row(
            tr!("ui-options-maximum-avatar-complexity"),
            tr!("ui-options-above-this-limit-the-avatar-appears-as-a-gray"),
            &field!(max_complexity),
            |ui, s| {
                use crate::scene::complexity::slider;
                let mut pos = slider::from_limit(s.max_complexity);
                let text = |v: f64| {
                    let limit = slider::to_limit(v.round() as u32);
                    if limit == 0 {
                        tr!("ui-options-unlimited").to_owned()
                    } else {
                        format!("{} k", limit / 1000)
                    }
                };
                let r = ui.add(
                    egui::Slider::new(&mut pos, 1..=slider::OFF)
                        .custom_parser(aurora_i18n::parse_number)
                        .custom_formatter(move |v, _| text(v))
                        .trailing_fill(true),
                );
                if r.changed() {
                    s.max_complexity = slider::to_limit(pos);
                }
                r.changed()
            },
        );
        cx.row(
            tr!("ui-options-maximum-worn-surface-area"),
            tr!("ui-options-above-this-limit-the-avatar-also-appears-as-a"),
            &field!(max_attachment_area),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.max_attachment_area, 0.0..=10_000.0)
                        .custom_parser(aurora_i18n::parse_number)
                        .logarithmic(true)
                        .step_by(10.0)
                        .custom_formatter(|v, _| {
                            if v < 1.0 {
                                tr!("ui-options-unlimited").to_owned()
                            } else {
                                format!("{v:.0} m²")
                            }
                        })
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        // ShowMyComplexityChanges: a debug setting only in the Legacy
        // Viewer, a row here next to the limits it is about
        cx.slider(
            tr!("ui-options-complexity-notices"),
            tr!("ui-options-complexity-notices-help"),
            &field!(complexity_notice_seconds),
            0..=60,
            " s",
        );
        cx.combo(
            tr!("ui-options-avatar-loading-mode"),
            tr!("ui-options-avatar-loading-display-hint"),
            &field!(avatar_loading_mode),
            &[
                (0, tr!("ui-options-avatar-loading-progressive")),
                (1, tr!("ui-options-avatar-loading-logo")),
                (2, tr!("ui-options-avatar-loading-hide")),
            ],
        );
        cx.stepped(
            tr!("ui-options-loading-avatars"),
            tr!("ui-options-particle-cloud-until-the-avatar-and-its-attachments-load"),
            &field!(loading_avatars),
            &[tr!("ui-options-cloud-bar"), tr!("ui-options-bar-only"), tr!("common-nothing")],
        );
        cx.toggle(
            tr!("ui-options-avatar-cache"),
            tr!("ui-options-avatar-cache-help"),
            &field!(avatar_cache),
        );
        cx.stepped(
            tr!("ui-options-limit-applied"),
            tr!("ui-options-always-fully-render-friends-or-fully-render-only-friends"),
            &field!(complexity_mode),
            &[
                tr!("ui-options-to-everyone"),
                tr!("ui-options-except-friends"),
                tr!("ui-options-friends-only"),
            ],
        );
        cx.toggle(
            tr!("ui-options-avatar-physics"),
            tr!("ui-options-avatar-physics-help"),
            &field!(avatar_physics),
        );
        let off = !cx.s.avatar_physics;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-avatar-physics-detail"),
                tr!("ui-options-avatar-physics-detail-help"),
                &field!(avatar_physics_detail),
                |ui, s| {
                    ui.add(
                        egui::Slider::new(&mut s.avatar_physics_detail, 0.0..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.05)
                            .fixed_decimals(2)
                            .trailing_fill(true),
                    )
                    .changed()
                },
            );
        });
        {
            use crate::scene::soft_tissue::{SoftTissueScope, SoftTissueTier};
            cx.combo(
                tr!("ui-options-soft-tissue-scope"),
                tr!("ui-options-soft-tissue-scope-help"),
                &field!(soft_tissue.scope),
                &[
                    (SoftTissueScope::Off, tr!("ui-options-soft-tissue-off")),
                    (SoftTissueScope::SelfOnly, tr!("ui-options-soft-tissue-self")),
                    (SoftTissueScope::AllAvatars, tr!("ui-options-soft-tissue-all")),
                ],
            );
            let p = cx.p;
            cx.subs(off, |cx| {
                cx.combo(
                    tr!("ui-options-soft-tissue-tier"),
                    tr!("ui-options-soft-tissue-tier-help"),
                    &field!(soft_tissue.tier),
                    &[
                        (SoftTissueTier::EnhancedBone, tr!("ui-options-soft-tissue-tier-bone")),
                        (SoftTissueTier::ModalRom, tr!("ui-options-soft-tissue-tier-rom")),
                    ],
                );
                cx.link_as("graphics.soft_tissue_tuner").row_with(
                    tr!("ui-options-soft-tissue-tuner"),
                    tr!("ui-options-soft-tissue-tuner-help"),
                    &Nothing,
                    |ui, _, _, r| {
                        use crate::ui::widgets::{ActionKind, action_button};
                        if action_button(
                            ui,
                            &p,
                            "adjustments",
                            tr!("ui-options-soft-tissue-tuner-open"),
                            ActionKind::Flat,
                            egui::Vec2::new(0.0, 24.0),
                        )
                        .clicked()
                        {
                            r.open_soft_tissue = true;
                        }
                        false
                    },
                );
            });
        }
    });
    // the photo window's own switch, also here: a PC that crashes as soon
    // as the window opens with it on can still turn it off
    cx.group(tr!("photo-title"), |cx| {
        cx.toggle(tr!("photo-quality"), tr!("photo-quality-help"), &field!(snapshot.quality));
        cx.toggle(
            tr!("photo-quality-off-after-crash"),
            tr!("photo-quality-off-after-trouble-help"),
            &field!(snapshot.quality_off_after_crash),
        );
    });
}

fn light(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-local-lights"), |cx| {
        // the Legacy Viewer's "Max. nearby lights" (RenderLocalLightCount),
        // up to the 4096 the renderer holds (Settings::local_light_count);
        // logarithmic, so that the counts most places need have their room
        cx.row(
            tr!("ui-options-max-nearby-lights"),
            tr!("ui-options-max-nearby-lights-tip"),
            &field!(local_light_count),
            |ui, s| {
                ui.spacing_mut().slider_width = super::super::SLIDER_W;
                ui.add(crate::ui::widgets::restricted_number(
                    egui::Slider::new(&mut s.local_light_count, 0..=crate::scene::lights::LIST as u32)
                        .custom_parser(aurora_i18n::parse_number)
                        .logarithmic(true)
                        .trailing_fill(true),
                    crate::ui::widgets::TextPolicy::Decimal,
                ))
                .changed()
            },
        );
        cx.toggle(
            tr!("ui-options-others-attached-lights"),
            tr!("ui-options-others-attached-lights-help"),
            &field!(others_attached_lights),
        );
    });
    cx.group(tr!("ui-options-shadows"), |cx| {
        let p = cx.p;
        let levels = [
            tr!("ui-options-disabled-2"),
            tr!("ui-options-low"),
            tr!("common-medium"),
            tr!("ui-options-high"),
            tr!("ui-options-ultra"),
        ];
        cx.keywords(&levels.join(" ")).row(
            tr!("ui-options-shadow-quality"),
            tr!("ui-options-cascaded-shadow-resolution-and-distance"),
            &field!(shadow_quality),
            |ui, s| {
                let changed = stepped(ui, &p, &mut s.shadow_quality, &levels);
                s.shadows = s.shadow_quality > 0;
                changed
            },
        );
        // the switch follows the quality (`OptionsUi::after_reset` too)
        cx.track(&field!(shadows));
        let off = cx.s.shadow_quality == 0;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-projector-shadows"),
                tr!("ui-options-projector-shadows-help"),
                &field!(projector_shadows),
            );
            let enabled = cx.s.projector_shadows;
            cx.row(
                tr!("ui-options-projector-shadow-limit"),
                tr!("ui-options-projector-shadow-limit-help"),
                &field!(projector_shadow_limit),
                |ui, s| {
                    ui.add_enabled(
                        enabled,
                        egui::Slider::new(
                            &mut s.projector_shadow_limit,
                            1..=aurora_render::projector_shadows::MAX_PROJECTOR_SHADOWS as u8,
                        )
                        .trailing_fill(true),
                    )
                    .changed()
                },
            );
            cx.toggle(
                tr!("ui-options-contact-shadows"),
                tr!("ui-options-contact-shadows-help"),
                &field!(contact_shadows),
            );
            cx.experimental().toggle(
                tr!("ui-options-soft-shadows"),
                tr!("ui-options-soft-shadows-help"),
                &field!(soft_shadows),
            );
            // the size of the light acts with the soft shadows only
            let soft = cx.s.soft_shadows;
            cx.subs(!soft, |cx| {
                cx.row(
                    tr!("ui-options-shadow-softness"),
                    tr!("ui-options-shadow-softness-help"),
                    &field!(shadow_softness),
                    |ui, s| {
                        let slider = ui.add_enabled_ui(soft, |ui| {
                            ui.add(
                                egui::Slider::new(&mut s.shadow_softness, 0.0..=crate::settings::SHADOW_SOFTNESS_MAX)
                                    .custom_parser(aurora_i18n::parse_number)
                                    .fixed_decimals(2)
                                    .step_by(0.05)
                                    .trailing_fill(true),
                            )
                            .changed()
                        });
                        slider.response.on_disabled_hover_text(tr!("ui-options-shadow-softness-needs-soft"));
                        slider.inner
                    },
                );
            });
            cx.row(
                tr!("ui-options-shadow-intensity"),
                tr!("ui-options-shadow-intensity-help"),
                &field!(shadow_intensity),
                |ui, s| {
                    ui.add(
                        egui::Slider::new(&mut s.shadow_intensity, 0.0..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .fixed_decimals(2)
                            .step_by(0.05)
                            .trailing_fill(true),
                    )
                    .changed()
                },
            );
        });
    });
    cx.group(tr!("ui-options-ambient-occlusion"), |cx| {
        cx.stepped(
            tr!("ui-options-ambient-occlusion"),
            tr!("ui-options-darkens-corners-and-contact-areas-ssao"),
            &field!(ssao),
            &[tr!("ui-options-disabled"), tr!("ui-options-low"), tr!("ui-options-high")],
        );
        let off = cx.s.ssao == 0;
        cx.subs(off, |cx| {
            cx.combo(
                tr!("ui-options-ao-method"),
                tr!("ui-options-ao-method-help"),
                &field!(ao_method),
                &[(0, tr!("ui-options-ao-legacy")), (1, "GTAO")],
            );
            let gtao = cx.s.ao_method == 1;
            let p = cx.p;
            let levels = [
                tr!("ui-options-low"),
                tr!("common-medium"),
                tr!("ui-options-high"),
                tr!("ui-options-ultra"),
            ];
            cx.keywords(&levels.join(" ")).row(
                tr!("ui-options-gtao-quality"),
                tr!("ui-options-gtao-quality-help"),
                &field!(gtao_quality),
                |ui, s| ui.add_enabled_ui(gtao, |ui| stepped(ui, &p, &mut s.gtao_quality, &levels)).inner,
            );
            cx.experimental().row(
                tr!("ui-options-screen-indirect-light"),
                tr!("ui-options-screen-indirect-light-help"),
                &field!(screen_indirect_light),
                |ui, s| ui.add_enabled_ui(gtao, |ui| toggle(ui, &p, &mut s.screen_indirect_light)).inner,
            );
            let on = gtao && cx.s.screen_indirect_light;
            cx.row(
                tr!("ui-options-screen-indirect-intensity"),
                tr!("ui-options-screen-indirect-intensity-help"),
                &field!(screen_indirect_intensity),
                |ui, s| {
                    ui.add_enabled_ui(on, |ui| {
                        ui.add(
                            egui::Slider::new(&mut s.screen_indirect_intensity, 0.0..=4.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.1)
                                .trailing_fill(true),
                        )
                        .changed()
                    })
                    .inner
                },
            );
        });
    });
    cx.group(tr!("ui-options-exposure-and-glow"), |cx| {
        // greyed without HDR, as RenderExposure in the Legacy Viewer
        // (LLFloaterPreference::refreshEnabledState)
        let hdr = cx.s.hdr_emissive;
        cx.row(tr!("ui-options-exposure"), "", &field!(exposure), |ui, s| {
            let r = ui.add_enabled_ui(hdr, |ui| {
                ui.add(
                    egui::Slider::new(&mut s.exposure, 0.25..=4.0)
                        .custom_parser(aurora_i18n::parse_number)
                        .logarithmic(true)
                        .trailing_fill(true),
                )
                .changed()
            });
            r.response.on_disabled_hover_text(tr!("ui-options-needs-hdr-emissive"));
            r.inner
        });
        cx.greyed(!hdr);
        cx.experimental().toggle(
            tr!("ui-options-exposure-steady-dark"),
            tr!("ui-options-exposure-steady-dark-help"),
            &field!(exposure_steady_dark),
        );
        cx.experimental().toggle(
            tr!("ui-options-local-exposure"),
            tr!("ui-options-local-exposure-help"),
            &field!(local_exposure),
        );
        let off = !cx.s.local_exposure;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-local-exposure-strength"),
                tr!("ui-options-local-exposure-strength-help"),
                &field!(local_exposure_strength),
                |ui, s| percent(ui, &mut s.local_exposure_strength),
            );
        });
        cx.greyed(false);
        cx.toggle(
            tr!("ui-options-glow"),
            tr!("ui-options-glow-around-glowing-faces-as-in-firestorm"),
            &field!(glow),
        );
        cx.experimental()
            .toggle(tr!("ui-options-bloom"), tr!("ui-options-bloom-help"), &field!(bloom));
        let off = !cx.s.bloom;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-bloom-strength"),
                tr!("ui-options-bloom-strength-help"),
                &field!(bloom_strength),
                |ui, s| {
                    ui.add(
                        egui::Slider::new(&mut s.bloom_strength, 0.05..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.05)
                            .trailing_fill(true),
                    )
                    .changed()
                },
            );
        });
    });
}

fn reflections_and_water(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-reflections"), |cx| {
        let levels = [
            tr!("ui-options-disabled-3"),
            tr!("ui-options-low-14"),
            tr!("ui-options-medium-12"),
            tr!("ui-options-high-34"),
            tr!("ui-options-ultra-full"),
        ];
        cx.stepped(
            tr!("ui-options-water-reflections"),
            tr!("ui-options-planar-scene-reflection-high-and-ultra-are-costly"),
            &field!(water_reflections),
            &levels,
        );
        cx.stepped(
            tr!("ui-options-mirrors"),
            tr!("ui-options-sl-mirror-probes-render-resolution-low-by-default"),
            &field!(mirrors),
            &levels,
        );
        cx.toggle(
            tr!("ui-options-screen-space-reflections-ssr"),
            tr!("ui-options-shiny-surfaces-expensive-disabled-by-default"),
            &field!(ssr),
        );
        // (Aurora's own: the Legacy Viewer keeps its deferred normals in 16
        // bits whatever is drawn, LLPipeline::addDeferredAttachments; here
        // Automatic keeps them so for the traced reflections, which show
        // the steps of 8, and the user decides otherwise)
        cx.subs(!cx.s.ssr, |cx| {
            use crate::settings::{NORMAL_PRECISION_AUTO, NORMAL_PRECISION_HIGH, NORMAL_PRECISION_STANDARD};
            cx.keywords("normals G-buffer 8-bit 16-bit banding").choice(
                tr!("ui-options-normal-precision"),
                tr!("ui-options-normal-precision-help"),
                &field!(normal_precision),
                &[
                    (NORMAL_PRECISION_AUTO, tr!("ui-options-normal-precision-automatic"), false),
                    (NORMAL_PRECISION_STANDARD, tr!("ui-options-normal-precision-standard"), false),
                    (NORMAL_PRECISION_HIGH, tr!("ui-options-normal-precision-high"), false),
                ],
            );
        });
        cx.stepped(
            tr!("common-reflection-probes"),
            tr!("ui-options-what-shiny-surfaces-reflect-as-in-firestorm"),
            &field!(reflection_probes),
            &[
                tr!("ui-options-sky-only"),
                tr!("ui-options-manual"),
                tr!("ui-options-manual-terrain"),
                tr!("ui-options-entire-scene"),
            ],
        );
        cx.row(
            tr!("ui-options-probe-count"),
            tr!("ui-options-active-probes-around-you-video-memory"),
            &field!(probe_count),
            |ui, s| {
                ui.add(
                    egui::Slider::new(&mut s.probe_count, 8..=256)
                        .custom_parser(aurora_i18n::parse_number)
                        .step_by(8.0)
                        .trailing_fill(true),
                )
                .changed()
            },
        );
        cx.row(
            tr!("ui-options-probe-range"),
            tr!("ui-options-probe-range-help"),
            &field!(probe_range),
            |ui, s| {
                ui.add(
                    egui::Slider::new(
                        &mut s.probe_range,
                        crate::settings::PROBE_RANGE_MIN..=crate::settings::DRAW_DISTANCE_MAX,
                    )
                    .custom_parser(aurora_i18n::parse_number)
                    .step_by(16.0)
                    .suffix(" m")
                    .trailing_fill(true),
                )
                .changed()
            },
        );
        cx.row(
            tr!("ui-options-probe-refresh"),
            tr!("ui-options-probe-refresh-help"),
            &field!(probe_refresh),
            |ui, s| {
                ui.add(
                    egui::Slider::new(
                        &mut s.probe_refresh,
                        crate::settings::PROBE_REFRESH_MIN..=crate::settings::PROBE_REFRESH_MAX,
                    )
                    .custom_parser(aurora_i18n::parse_number)
                    // one unit: the settings keep every rate in range, and
                    // egui rounds the value to the step whenever it draws
                    .step_by(1.0)
                    .suffix(tr!("ui-options-probe-refresh-suffix"))
                    .trailing_fill(true),
                )
                .changed()
            },
        );
    });
    // Aurora's own water effects, experimental and off by default
    cx.group(tr!("ui-options-aurora-water"), |cx| {
        cx.experimental().toggle(
            tr!("water-effects-enabled"),
            tr!("water-effects-help"),
            &field!(water_effects.enabled),
        );
        let off = !cx.s.water_effects.enabled;
        cx.subs(off, |cx| {
            cx.stepped(
                tr!("water-effects-quality"),
                tr!("water-effects-quality-detail-help"),
                &field!(water_effects.quality),
                &[
                    tr!("ui-options-low"),
                    tr!("water-effects-medium"),
                    tr!("ui-options-high"),
                    tr!("ui-options-ultra"),
                ],
            );
            cx.toggle(tr!("water-effects-waves"), "", &field!(water_effects.waves));
            cx.toggle(tr!("water-effects-absorption"), "", &field!(water_effects.absorption));
            cx.toggle(tr!("water-effects-fresnel"), "", &field!(water_effects.fresnel));
            cx.toggle(tr!("water-effects-shore"), "", &field!(water_effects.shore_foam));
            cx.toggle(tr!("water-effects-wet-ground"), "", &field!(water_effects.wet_ground));
            cx.toggle(tr!("water-effects-contact"), "", &field!(water_effects.contact_foam));
            cx.toggle(tr!("water-effects-crests"), "", &field!(water_effects.crest_foam));
            cx.toggle(tr!("water-effects-interactions"), "", &field!(water_effects.interactions));
            cx.toggle(tr!("water-effects-caustics"), "", &field!(water_effects.caustics));
            cx.toggle(tr!("water-effects-splashes"), "", &field!(water_effects.splashes));
            cx.toggle(tr!("water-effects-bubbles"), "", &field!(water_effects.bubbles));
            cx.toggle(
                tr!("water-effects-wet-avatars"),
                tr!("water-effects-wet-avatars-help"),
                &field!(water_effects.wet_avatars),
            );
        });
    });
}

fn image(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-anti-aliasing"), |cx| {
        anti_aliasing(cx);
        cx.toggle(
            tr!("ui-options-specular-aa"),
            tr!("ui-options-specular-aa-help"),
            &field!(specular_aa),
        );
    });
    // the order of the blended faces (scene/blend_order.rs), beyond the
    // Legacy Viewer's sort
    cx.group(tr!("ui-options-transparency"), |cx| {
        let p = cx.p;
        // the search finds the row by its methods and the exact order's
        // precisions
        let mut words = vec![
            tr!("ui-options-blend-order-standard"),
            tr!("ui-options-blend-order-exact"),
            tr!("ui-options-blend-order-stochastic"),
        ];
        words.extend(blend_precisions().map(|(_, label)| label));
        cx.wide().keywords(&words.join(" ")).row(
            tr!("ui-options-blend-order"),
            tr!("ui-options-blend-order-help"),
            &field!(blend_order),
            |ui, s| blend_order_choice(ui, &p, &mut s.blend_order),
        );
    });
    // FSR's own settings (aurora_render fsr.rs), greyed under another
    // anti-aliasing; DLSS's under its own name, where it draws instead
    // (chosen and choosable: also while NVIDIA's library refuses it, so
    // that its model can still be picked and the retry finds it; only the
    // CAS below asks whether DLSS really draws)
    let dlss = dlss_mode_shown(cx.st.dlss, cx.s);
    let dlss_draws = dlss && matches!(dlss_blocked(cx), Some(None));
    let metalfx_drawing = metalfx_draws(cx);
    let title = if dlss { tr!("ui-options-dlss") } else { tr!("ui-options-fsr") };
    cx.group(title, |cx| {
        cx.note(if dlss {
            tr!("ui-options-dlss-note")
        } else {
            tr!("ui-options-fsr-note")
        });
        cx.greyed(cx.s.antialiasing != 7);
        cx.combo(
            if dlss {
                tr!("ui-options-dlss-quality")
            } else {
                tr!("ui-options-fsr-quality")
            },
            if dlss {
                tr!("ui-options-dlss-quality-help")
            } else {
                tr!("ui-options-fsr-quality-help")
            },
            &field!(fsr_quality),
            &[
                (
                    0,
                    if dlss {
                        tr!("ui-options-dlss-dlaa")
                    } else {
                        tr!("ui-options-fsr-native-aa")
                    },
                ),
                (1, tr!("ui-options-fsr-quality-mode")),
                (2, tr!("ui-options-fsr-balanced")),
                (3, tr!("ui-options-fsr-performance")),
                (4, tr!("ui-options-fsr-ultra-performance")),
            ],
        );
        // DLSS's model (NVIDIA's render presets, dlss.rs)
        cx.conditional(dlss, |cx| {
            cx.combo(
                tr!("ui-options-dlss-model"),
                tr!("ui-options-dlss-model-help"),
                &field!(dlss_model),
                &[
                    (0, tr!("ui-options-dlss-model-auto")),
                    (1, tr!("ui-options-dlss-model-k")),
                    (2, tr!("ui-options-dlss-model-l")),
                    (3, tr!("ui-options-dlss-model-m")),
                ],
            );
        });
        // Ray Reconstruction (dlss.rs), experimental and off by default.
        // Greyed only while off and not available; on, it can always be
        // turned off, and why it does not draw is said below it
        cx.conditional(dlss, |cx| {
            let p = cx.p;
            let on = cx.s.dlss_rr;
            // Streamline offered it, then refused it: a retry may help (video
            // memory freed); not when Streamline said it is not available here
            let refused = aurora_render::dlss_rr_refused();
            // refused for a photo or film frame alone: the window keeps
            // it, the captures draw super resolution until more video
            // memory is free, or a retry
            let capture_refused = aurora_render::dlss_rr_snapshot_refused();
            let blocked = (!aurora_render::dlss_rr_ready()).then(|| {
                if refused {
                    tr!("ui-options-dlss-rr-refused")
                } else {
                    tr!("ui-options-dlss-rr-unavailable")
                }
            });
            let greyed = blocked.filter(|_| !on);
            cx.experimental().row(
                tr!("ui-options-dlss-rr"),
                tr!("ui-options-dlss-rr-help"),
                &field!(dlss_rr),
                |ui, s| {
                    let r = ui.add_enabled_ui(greyed.is_none(), |ui| toggle(ui, &p, &mut s.dlss_rr));
                    if let Some(why) = &greyed {
                        r.response.on_disabled_hover_text(*why);
                    }
                    r.inner
                },
            );
            if let Some(why) = blocked.filter(|_| on) {
                cx.note(why);
            } else if on && blocked.is_none() && aurora_render::dlss_rr_untraced() {
                // chosen and ready, but nothing traced to clean up (not
                // said while it waits for anything else: a resize, the
                // guides compiling, a snapshot, a DLSS failure); before a
                // refusal for the captures, whose note says the view draws
                // it, which it does not then
                cx.note(if cx.st.ray_tracing_aside {
                    tr!("ui-options-ray-tracing-aside")
                } else {
                    tr!("ui-options-dlss-rr-idle")
                });
            } else if on && capture_refused {
                if aurora_render::dlss_rr_snapshot_waits() {
                    cx.note(tr!("ui-options-dlss-rr-snapshot-waits"));
                } else {
                    cx.note(tr!("ui-options-dlss-rr-snapshot-refused"));
                }
            }
            // Try again whenever Streamline refused it for the window, chosen or
            // not: off, the switch is greyed until a retry. Refused for the
            // captures alone, only while it is chosen, as the note above
            // is: off, nothing draws it, and switched on the row comes
            // back (DLSS's own button, above, when DLSS itself failed)
            if (refused || (capture_refused && on)) && cx.st.dlss != aurora_render::DlssSupport::Failed {
                let p = cx.p;
                cx.row_with(
                    tr!("ui-options-dlss-retry"),
                    tr!("ui-options-dlss-retry-help"),
                    &Nothing,
                    |ui, _, _, _| {
                        use crate::ui::widgets::{ActionKind, action_button};
                        if action_button(
                            ui,
                            &p,
                            "refresh",
                            tr!("ui-options-dlss-retry-button"),
                            ActionKind::Flat,
                            egui::Vec2::new(0.0, 24.0),
                        )
                        .clicked()
                        {
                            aurora_render::dlss_retry();
                        }
                        false
                    },
                );
            }
        });
        // Ray Reconstruction's model, while it is chosen: picking another
        // after Streamline refused one asks Streamline again with it
        cx.conditional(dlss && cx.s.dlss_rr, |cx| {
            cx.combo(
                tr!("ui-options-dlss-rr-model"),
                tr!("ui-options-dlss-rr-model-help"),
                &field!(dlss_rr_model),
                &[
                    (0, tr!("ui-options-dlss-model-auto")),
                    (1, tr!("ui-options-dlss-rr-model-d")),
                    (2, tr!("ui-options-dlss-rr-model-e")),
                    (3, tr!("ui-options-dlss-rr-model-f")),
                ],
            );
        });
        // Frame generation (dlss_fg.rs, dlss.rs), experimental, off by
        // default: Linux's sl-ngx, Windows' Streamline. Greyed while off
        // and not supported (an sl-ngx without it, or DLSS not started
        // yet); on, it can always be turned off, and why it does not run
        // is said below it. On Windows Streamline loads it at its start:
        // a change says it waits for a restart, and frame generation not
        // loaded is no reason to grey it (turned on, it would load at the
        // restart: `dlss_fg_restart(true)`)
        cx.conditional(dlss && cfg!(any(target_os = "linux", windows)), |cx| {
            let p = cx.p;
            // (`AURORA_DLSS_FG` for a test overrides the setting: the notes
            // and the status follow what runs, as RenderSettings does)
            let on = aurora_render::dlss_fg_wanted(cx.s.dlss_fg);
            let ready = aurora_render::dlss_fg_ready();
            let restart = aurora_render::dlss_fg_restart(on);
            // (why it cannot: Streamline's reason when it gave one)
            let unavailable = || fg_unavailable_text(aurora_render::dlss_fg_unavailable());
            let blocked = (!ready && !restart).then(unavailable);
            let greyed = (!on && !ready && !aurora_render::dlss_fg_restart(true)).then(unavailable);
            let help = if cfg!(windows) {
                tr!("ui-options-dlss-fg-help-library")
            } else {
                tr!("ui-options-dlss-fg-help-screen")
            };
            cx.experimental().row(tr!("ui-options-dlss-fg"), help, &field!(dlss_fg), |ui, s| {
                // (the switch shows what runs under `AURORA_DLSS_FG`, as
                // the anti-aliasing list does under `AURORA_DLSS`; a click
                // saves the setting, which the variable still overrides)
                let mut shown = aurora_render::dlss_fg_wanted(s.dlss_fg);
                let r = ui.add_enabled_ui(greyed.is_none(), |ui| toggle(ui, &p, &mut shown));
                if let Some(why) = &greyed {
                    r.response.on_disabled_hover_text(why.as_str());
                }
                if r.inner {
                    s.dlss_fg = shown;
                }
                r.inner
            });
            if let Some(why) = blocked.filter(|_| on) {
                cx.note(&why);
            }
            if restart {
                cx.note(tr!("ui-options-dlss-fg-restart"));
            }
            // How many frames it makes: 2x to 6x, those the card or an
            // older sl-ngx cannot make greyed, the reason on hover. The list
            // shows what runs under `AURORA_DLSS_FG_FRAMES`, as the switch
            // does; a pick saves the setting
            let chosen = aurora_render::dlss_fg_frames_wanted(u32::from(cx.s.dlss_fg_frames));
            let choices: Vec<(u8, String, Option<String>)> = (1..=aurora_render::DLSS_FG_FRAMES_MOST as u8)
                .map(|n| {
                    let why = aurora_render::dlss_fg_frames_blocked(u32::from(n)).map(fg_frames_blocked_text);
                    (n, fg_times(u32::from(n)), why)
                })
                .collect();
            let mut words: Vec<&str> = choices.iter().map(|(_, l, _)| l.as_str()).collect();
            words.push("DLSS");
            cx.keywords(&words.join(" "));
            cx.experimental().row(
                tr!("ui-options-dlss-fg-frames"),
                tr!("ui-options-dlss-fg-frames-help"),
                &field!(dlss_fg_frames),
                |ui, s| {
                    let mut v = aurora_render::dlss_fg_frames_wanted(u32::from(s.dlss_fg_frames)) as u8;
                    let list: Vec<(u8, &str, Option<&str>)> = choices.iter().map(|(n, l, why)| (*n, l.as_str(), why.as_deref())).collect();
                    let picked = crate::ui::options::combo_blocked_pick(ui, &mut v, &list).filter(|v| *v != s.dlss_fg_frames);
                    if let Some(v) = picked {
                        s.dlss_fg_frames = v;
                    }
                    picked.is_some()
                },
            );
            // what runs once it is on, in a line (`fg_status_line`)
            if on && ready && !restart {
                cx.note(&fg_status_line(&aurora_render::dlss_fg_status()));
                let count = aurora_render::dlss_fg_count();
                if let Some(line) = fg_count_line(chosen, count) {
                    cx.note(&line);
                }
                let limit = aurora_render::DlssFgLimit {
                    set: cx.s.fps_cap.then_some(cx.s.fps_limit),
                    range: crate::settings::FPS_LIMIT_MIN..=crate::settings::FPS_LIMIT_MAX,
                    launch: crate::cli::get().fps_limit,
                    screen_hz: cx.st.screen_hz,
                };
                if let Some(fps) = aurora_render::dlss_fg_limit_offered(chosen, count, &limit) {
                    fg_limit_row(cx, fps);
                }
                cx.ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
            if let Some(line) = dlss_update_line(&aurora_render::dlss_update()) {
                cx.note(&line);
            }
        });
        // NVIDIA Reflex (dlss.rs): Off, On, On + Boost, with or without
        // frame generation, which keeps it at least On (NVIDIA requires
        // it). Windows' Streamline loads it at its start (a change from
        // Off says it waits for a restart); Linux's sl-ngx runs it on its
        // presenter's swapchain only, so without frame generation the
        // presenter runs for real frames alone, and when it cannot, a line
        // says why Reflex is off (`reflex_alone_line`). The list shows what
        // runs under `AURORA_DLSS_REFLEX`, as the frame generation switch
        // does; a pick saves the setting, which the variable still overrides.
        // While frame generation runs with Reflex, the list shows On for Off
        // and greys Off, the reason on hover (`reflex_shown`); not on Linux
        // while frame generation presents without it (the fallback, or its
        // call failed: `fg_runs_reflex`). A click on the On it shows saves
        // On (`reflex_pick`)
        cx.conditional(dlss && cfg!(any(target_os = "linux", windows)), |cx| {
            let chosen = aurora_render::dlss_reflex_wanted(aurora_render::DlssReflex::from_index(cx.s.dlss_reflex));
            let fg = fg_with_reflex(
                aurora_render::dlss_fg_wanted(cx.s.dlss_fg) && aurora_render::dlss_fg_ready(),
                &aurora_render::dlss_fg_status(),
            );
            let choices = [
                (0u8, tr!("ui-options-dlss-reflex-off")),
                (1, tr!("ui-options-dlss-reflex-on")),
                (2, tr!("ui-options-dlss-reflex-boost")),
            ];
            // (DLSS too: a search for DLSS finds its neighbours by their help)
            let mut words: Vec<&str> = choices.iter().map(|(_, l)| *l).collect();
            words.push("DLSS");
            cx.keywords(&words.join(" "));
            let ready = aurora_render::dlss_reflex_ready();
            let fg_reflex = fg_runs_reflex(&aurora_render::dlss_fg_status(), cfg!(windows));
            let off_why = tr!("ui-options-dlss-reflex-kept-on");
            cx.experimental().row(
                tr!("ui-options-dlss-reflex"),
                tr!("ui-options-dlss-reflex-help"),
                &field!(dlss_reflex),
                |ui, s| {
                    let wanted = aurora_render::dlss_reflex_wanted(aurora_render::DlssReflex::from_index(s.dlss_reflex));
                    let (shown, off_blocked) = reflex_shown(wanted, fg, ready && fg_reflex);
                    let mut v = shown.index();
                    let list: Vec<(u8, &str, Option<&str>)> = choices
                        .iter()
                        .map(|(i, l)| (*i, *l, (off_blocked && *i == 0).then_some(off_why)))
                        .collect();
                    let picked = crate::ui::options::combo_blocked_pick(ui, &mut v, &list);
                    match reflex_pick(s.dlss_reflex, picked) {
                        Some(v) => {
                            s.dlss_reflex = v;
                            true
                        }
                        None => false,
                    }
                },
            );
            match reflex_note(chosen, fg, ready, aurora_render::dlss_reflex_restart(chosen)) {
                Some(ReflexNote::Restart) => cx.note(tr!("ui-options-dlss-fg-restart")),
                // (Linux: sl-ngx's presenter, which runs it, needs its own
                // queue and an sl-ngx that has it, besides the driver's
                // extension)
                Some(ReflexNote::Unavailable) if cfg!(target_os = "linux") => cx.note(tr!("ui-options-dlss-reflex-unavailable-linux")),
                Some(ReflexNote::Unavailable) => cx.note(tr!("ui-options-dlss-reflex-unavailable")),
                // (Linux, without frame generation: sl-ngx's presenter for
                // it, or why Reflex is off)
                None if chosen != aurora_render::DlssReflex::Off && !fg => {
                    if let Some(line) = reflex_alone_line(aurora_render::dlss_reflex_alone().as_ref()) {
                        cx.note(&line);
                    }
                }
                None => {}
            }
        });
        // DLSS 5 Neural Rendering (dlss_nr.rs), experimental, Windows Vulkan:
        // right alongside Ray Reconstruction, Frame generation and Reflex.
        cx.conditional(dlss && cfg!(windows), |cx| {
            use aurora_render::{DlssNrError, DlssNrStatus};
            let nr_before = cx.s.dlss_nr;
            let p = cx.p;
            let status = aurora_render::dlss_nr_status();
            let on = aurora_render::dlss_nr_wanted(cx.s.dlss_nr.enabled);
            let no_files = matches!(status, DlssNrStatus::NoFiles | DlssNrStatus::Unavailable);
            let env_off = matches!(status, DlssNrStatus::EnvDisabled);
            let blocked_reason = if no_files {
                Some(tr!("ui-options-dlss-nr-no-files"))
            } else if env_off {
                Some(tr!("ui-options-dlss-nr-off"))
            } else {
                None
            };
            let greyed = (!on).then_some(blocked_reason).flatten();
            cx.experimental().keywords("DLSS 5 NR").row(
                tr!("ui-options-dlss-nr"),
                tr!("ui-options-dlss-nr-help"),
                &field!(dlss_nr.enabled),
                |ui, s| {
                    let mut shown = aurora_render::dlss_nr_wanted(s.dlss_nr.enabled);
                    let r = ui.add_enabled_ui(greyed.is_none(), |ui| toggle(ui, &p, &mut shown));
                    if let Some(why) = greyed {
                        r.response.on_disabled_hover_text(why);
                    }
                    if r.inner {
                        s.dlss_nr.enabled = shown;
                    }
                    r.inner
                },
            );
            match &status {
                DlssNrStatus::Running { width, height } if on => {
                    cx.note(&tr!(
                        "ui-options-dlss-nr-active",
                        width = width.to_string(),
                        height = height.to_string()
                    ));
                }
                DlssNrStatus::NoFiles | DlssNrStatus::Unavailable if on => {
                    if let Some(why) = blocked_reason {
                        cx.note(why);
                    }
                }
                DlssNrStatus::EnvDisabled => {
                    cx.note(tr!("ui-options-dlss-nr-off"));
                }
                DlssNrStatus::Failed(why) => {
                    let reason = match why {
                        DlssNrError::DllLoad => tr!("ui-options-dlss-nr-err-dll"),
                        DlssNrError::OutOfVideoMemory => tr!("ui-options-dlss-nr-err-vram"),
                        DlssNrError::VulkanSetup => tr!("ui-options-dlss-nr-err-vulkan"),
                        DlssNrError::RuntimeInit => tr!("ui-options-dlss-nr-err-init"),
                        DlssNrError::FeatureCreate => tr!("ui-options-dlss-nr-err-create"),
                        DlssNrError::Evaluate => tr!("ui-options-dlss-nr-err-evaluate"),
                    };
                    cx.note(&tr!("ui-options-dlss-nr-failed", why = reason));
                    let p = cx.p;
                    cx.row_with(
                        tr!("ui-options-dlss-nr-retry"),
                        tr!("ui-options-dlss-nr-retry-help"),
                        &Nothing,
                        |ui, _, _, _| {
                            use crate::ui::widgets::{ActionKind, action_button};
                            if action_button(
                                ui,
                                &p,
                                "refresh",
                                tr!("ui-options-dlss-nr-retry-button"),
                                ActionKind::Flat,
                                egui::Vec2::new(0.0, 24.0),
                            )
                            .clicked()
                            {
                                aurora_render::dlss_nr_retry();
                            }
                            false
                        },
                    );
                }
                DlssNrStatus::Idle if on => {
                    cx.note(tr!("ui-options-dlss-nr-idle"));
                    cx.ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                }
                _ => {}
            }
            let subs_off = !on || no_files || env_off;
            cx.subs(subs_off, |cx| {
                let preset_choices = [
                    (0, tr!("ui-options-dlss-nr-preset-auto")),
                    (1, tr!("ui-options-dlss-nr-preset-a")),
                    (2, tr!("ui-options-dlss-nr-preset-b")),
                ];
                let preset_words = format!("DLSS 5 NR {} {} {}", preset_choices[0].1, preset_choices[1].1, preset_choices[2].1);
                cx.keywords(&preset_words).combo(
                    tr!("ui-options-dlss-nr-preset"),
                    tr!("ui-options-dlss-nr-preset-help"),
                    &field!(dlss_nr.preset),
                    &preset_choices,
                );
                let pass_choices = [
                    (1u8, tr!("ui-options-dlss-nr-passes-1")),
                    (2u8, tr!("ui-options-dlss-nr-passes-2")),
                    (3u8, tr!("ui-options-dlss-nr-passes-3")),
                ];
                cx.keywords("DLSS 5 NR multipass").combo(
                    tr!("ui-options-dlss-nr-passes"),
                    tr!("ui-options-dlss-nr-passes-help"),
                    &field!(dlss_nr.passes),
                    &pass_choices,
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-intensity"),
                    tr!("ui-options-dlss-nr-intensity-help"),
                    &field!(dlss_nr.intensity),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.intensity, 0.0..=2.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                let style_choices = [
                    (0, tr!("ui-options-dlss-nr-style-default")),
                    (1, tr!("ui-options-dlss-nr-style-natural")),
                    (2, tr!("ui-options-dlss-nr-style-cinematic")),
                ];
                let style_words = format!("DLSS 5 NR {} {} {}", style_choices[0].1, style_choices[1].1, style_choices[2].1);
                cx.keywords(&style_words).combo(
                    tr!("ui-options-dlss-nr-style"),
                    tr!("ui-options-dlss-nr-style-help"),
                    &field!(dlss_nr.style),
                    &style_choices,
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-local-structure"),
                    tr!("ui-options-dlss-nr-local-structure-help"),
                    &field!(dlss_nr.local_structure),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.local_structure, 0.0..=2.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-local-tone"),
                    tr!("ui-options-dlss-nr-local-tone-help"),
                    &field!(dlss_nr.local_tone),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.local_tone, 0.0..=2.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").toggle(
                    tr!("ui-options-dlss-nr-auto-mask"),
                    tr!("ui-options-dlss-nr-auto-mask-help"),
                    &field!(dlss_nr.auto_mask),
                );
                let auto_mask = cx.s.dlss_nr.auto_mask;
                let skin_auto = tr!("ui-options-dlss-nr-skin-structure-auto");
                let skin_disabled = tr!("ui-options-dlss-nr-skin-structure-disabled");
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-skin-structure"),
                    tr!("ui-options-dlss-nr-skin-structure-help"),
                    &field!(dlss_nr.skin_structure),
                    |ui, s| {
                        let r = ui.add_enabled_ui(auto_mask, |ui| {
                            let mut shown = if s.dlss_nr.skin_structure < 0.0 {
                                -0.05
                            } else {
                                s.dlss_nr.skin_structure
                            };
                            let s_resp = ui.add(
                                egui::Slider::new(&mut shown, -0.05..=2.0)
                                    .custom_parser(aurora_i18n::parse_number)
                                    .step_by(0.05)
                                    .custom_formatter(|v, _| {
                                        if v < 0.0 {
                                            skin_auto.to_owned()
                                        } else {
                                            aurora_i18n::number_text(&format!("{v:.2}"))
                                        }
                                    })
                                    .trailing_fill(true),
                            );
                            if s_resp.changed() {
                                s.dlss_nr.skin_structure = if shown < 0.0 { -1.0 } else { shown };
                            }
                            s_resp.changed()
                        });
                        r.response.on_disabled_hover_text(skin_disabled);
                        r.inner
                    },
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-detail-transfer"),
                    tr!("ui-options-dlss-nr-detail-transfer-help"),
                    &field!(dlss_nr.transfer_strength),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.transfer_strength, 0.0..=2.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-color-transfer"),
                    tr!("ui-options-dlss-nr-color-transfer-help"),
                    &field!(dlss_nr.colour_strength),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.colour_strength, 0.0..=2.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-highlight-guard"),
                    tr!("ui-options-dlss-nr-highlight-guard-help"),
                    &field!(dlss_nr.max_ratio),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.max_ratio, 1.0..=8.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .step_by(0.1)
                                .fixed_decimals(1)
                                .suffix("\u{00d7}")
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").row(
                    tr!("ui-options-dlss-nr-exposure-trim"),
                    tr!("ui-options-dlss-nr-exposure-trim-help"),
                    &field!(dlss_nr.trim),
                    |ui, s| {
                        ui.add(
                            egui::Slider::new(&mut s.dlss_nr.trim, 0.05..=16.0)
                                .custom_parser(aurora_i18n::parse_number)
                                .logarithmic(true)
                                .fixed_decimals(2)
                                .suffix("\u{00d7}")
                                .trailing_fill(true),
                        )
                        .changed()
                    },
                );
                cx.keywords("DLSS 5 NR").toggle(
                    tr!("ui-options-dlss-nr-flip-mv"),
                    tr!("ui-options-dlss-nr-flip-mv-help"),
                    &field!(dlss_nr.flip_mv),
                );
            });
            if cx.s.dlss_nr != nr_before {
                aurora_render::dlss_nr_set_config(cx.s.dlss_nr.render());
            }
        });
        // FSR's sharpening, hidden under DLSS and MetalFX, which the CAS
        // below sharpens instead
        cx.conditional(!dlss && !metalfx_drawing, |cx| {
            cx.slider(
                tr!("ui-options-fsr-sharpness"),
                tr!("ui-options-fsr-sharpness-help"),
                &field!(fsr_sharpness),
                0..=100,
                "%",
            );
        });
        // FSR frame generation (aurora_render frame_gen.rs), an Aurora
        // addition, experimental, off by default: beside DLSS's, which
        // takes its place while DLSS draws (DLSS chosen and refused, FSR
        // draws, and FSR's runs, as the renderer has it: `taa.dlss` none).
        // It follows the motion vectors of TAA and FSR, on Vulkan (not
        // macOS)
        cx.conditional(!dlss_draws && cfg!(not(target_os = "macos")), |cx| {
            let usable = matches!(cx.s.antialiasing, 5 | 7);
            cx.also_greyed(!usable);
            cx.experimental()
                .keywords("FidelityFX FSR")
                .toggle(tr!("ui-options-fsr-fg"), tr!("ui-options-fsr-fg-help"), &field!(fsr_fg));
            if !usable {
                cx.note(tr!("ui-options-fsr-fg-needs"));
            }
        });
        // MetalFX's reactive mask (aurora_render metalfx.rs), an Aurora
        // addition, experimental, off by default: with MetalFX chosen on a
        // Mac, greyed before macOS 14.4, which has no reactive mask
        let metalfx_chosen = cx.st.metalfx != aurora_render::MetalFxSupport::NotMacOs
            && cx.s.antialiasing == 7
            && aurora_render::metalfx_wanted(cx.s.metalfx);
        cx.conditional(metalfx_chosen, |cx| {
            let usable = aurora_render::metalfx_reactive_supported();
            cx.also_greyed(!usable);
            cx.experimental().keywords("MetalFX").toggle(
                tr!("ui-options-metalfx-reactive"),
                tr!("ui-options-metalfx-reactive-help"),
                &field!(metalfx_reactive),
            );
            if !usable {
                cx.note(tr!("ui-options-metalfx-reactive-needs"));
            }
        });
    });
    // MetalFX's frame interpolation (aurora_render metalfx_fg.rs), an
    // Aurora addition, experimental, off by default: on a Mac, with any
    // anti-aliasing; greyed where MetalFX has none (before macOS 26, or
    // on a GPU it does not interpolate on)
    if cx.st.metalfx_fg != aurora_render::MetalFxSupport::NotMacOs {
        cx.group(tr!("ui-options-frame-generation"), |cx| {
            let p = cx.p;
            // (`AURORA_METALFX_FG` for a test overrides the setting: the
            // switch and the note follow what runs, as the DLSS row does)
            let on = aurora_render::metalfx_fg_wanted(cx.s.metalfx_fg);
            let no_device = cx.st.metalfx_fg == aurora_render::MetalFxSupport::NoDevice;
            // (it rests while power saving holds the frame rate, app.rs
            // `frame_generation_allowed`: the switch stays as saved, the
            // note says why no frame is made)
            let note = metalfx_fg_note(cx.st.metalfx_fg, on, cx.st.power_limit.is_some()).map(|note| match note {
                MetalFxFgNote::NoDevice => tr!("ui-options-metalfx-fg-no-device"),
                MetalFxFgNote::Failed => tr!("ui-options-metalfx-fg-failed"),
                MetalFxFgNote::PowerSaving => tr!("ui-options-metalfx-fg-power-saving"),
            });
            cx.experimental().keywords("MetalFX frame generation").row(
                tr!("ui-options-metalfx-fg"),
                tr!("ui-options-metalfx-fg-help"),
                &field!(metalfx_fg),
                |ui, s| {
                    // (a click saves the setting, which the variable still
                    // overrides)
                    let mut shown = aurora_render::metalfx_fg_wanted(s.metalfx_fg);
                    let r = ui.add_enabled_ui(!no_device, |ui| toggle(ui, &p, &mut shown));
                    // said on the switch too: the notes below are not drawn
                    // in the rows the search and the Modified list show
                    if let Some(note) = note {
                        if no_device {
                            r.response.on_disabled_hover_text(note);
                        } else {
                            r.response.on_hover_text(note);
                        }
                    }
                    if r.inner {
                        s.metalfx_fg = shown;
                    }
                    r.inner
                },
            );
            if let Some(note) = note {
                cx.note(note);
            }
        });
    }
    cx.group(tr!("ui-options-color-and-sharpness"), |cx| {
        // "HDR and Emissive" (RenderDisableVintageMode): off, the tone
        // mapping, its mix and the sharpening are greyed, as in
        // LLFloaterPreference::refreshEnabledState
        cx.keywords("HDR Emissive Vintage").toggle(
            tr!("ui-options-hdr-emissive"),
            tr!("ui-options-hdr-emissive-help"),
            &field!(hdr_emissive),
        );
        let hdr = cx.s.hdr_emissive;
        // a classic sky is not tone mapped (no_post): the choice would
        // change nothing
        let mapped = cx.st.sky_tone_mapped && hdr;
        let why = if hdr {
            tr!("ui-options-tone-mapping-classic-sky")
        } else {
            tr!("ui-options-needs-hdr-emissive")
        };
        cx.keywords("ACES Khronos PBR Neutral").row(
            tr!("ui-options-tone-mapping"),
            tr!("ui-options-tone-mapping-help"),
            &field!(tonemapper),
            |ui, s| {
                let mut changed = false;
                ui.add_enabled_ui(mapped, |ui| {
                    changed = super::super::combo(ui, &mut s.tonemapper, &[(0, tr!("ui-options-khronos-pbr-neutral")), (1, "ACES")]);
                })
                .response
                .on_disabled_hover_text(why);
                changed
            },
        );
        cx.row(
            tr!("ui-options-tone-mapping-mix"),
            tr!("ui-options-tone-mapping-mix-help"),
            &field!(tonemap_mix),
            |ui, s| {
                let r = ui.add_enabled_ui(mapped, |ui| {
                    ui.add(
                        egui::Slider::new(&mut s.tonemap_mix, 0.0..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.1)
                            .fixed_decimals(1)
                            .trailing_fill(true),
                    )
                    .changed()
                });
                r.response.on_disabled_hover_text(why);
                r.inner
            },
        );
        cx.row(
            tr!("ui-options-sharpness"),
            tr!("ui-options-enhances-fine-details-amd-cas-0-4-as-in"),
            &field!(sharpen),
            |ui, s| {
                // FSR's RCAS takes its place: both on top of each other
                // turn FSR's faint sub-pixel pattern into a visible one.
                // DLSS and MetalFX have no sharpening of their own: CAS stays
                let fsr = s.antialiasing == 7 && !dlss_draws && !metalfx_drawing;
                let r = ui.add_enabled_ui(hdr && !fsr, |ui| {
                    ui.add(
                        egui::Slider::new(&mut s.sharpen, 0.0..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.05)
                            .trailing_fill(true),
                    )
                    .changed()
                });
                r.response.on_disabled_hover_text(if fsr {
                    tr!("ui-options-sharpness-off-with-fsr")
                } else {
                    tr!("ui-options-needs-hdr-emissive")
                });
                r.inner
            },
        );
    });
    world_look(cx);
    depth_of_field(cx);
    motion_blur(cx);
}

/// Motion blur (`crate::motion_blur`): Aurora's own, off by default (the
/// Legacy Viewer draws none).
fn motion_blur(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-motion-blur"), |cx| {
        cx.keywords("motion blur shutter cinematic").toggle(
            tr!("ui-options-motion-blur-enable"),
            tr!("ui-options-motion-blur-enable-help"),
            &field!(motion_blur.enabled),
        );
        let off = !cx.s.motion_blur.enabled;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-motion-blur-strength"),
                tr!("ui-options-motion-blur-strength-help"),
                &field!(motion_blur.strength),
                |ui, s| {
                    let mut pct = s.motion_blur.strength * 100.0;
                    let changed = ui
                        .add(
                            egui::Slider::new(&mut pct, 0.0..=100.0)
                                .suffix(" %")
                                .fixed_decimals(0)
                                .custom_parser(aurora_i18n::parse_number)
                                .trailing_fill(true),
                        )
                        .changed();
                    if changed {
                        s.motion_blur.strength = (pct / 100.0).clamp(0.0, 1.0);
                    }
                    changed
                },
            );
        });
    });
}

/// The world's own filters (`snapshot::looks::WorldLook`): switched on here,
/// chosen in their window (`ui/world_look.rs`). Aurora's own.
fn world_look(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-world-look"), |cx| {
        cx.keywords("LUT look filter colour grading").toggle(
            tr!("ui-options-world-look-on"),
            tr!("ui-options-world-look-on-help"),
            &field!(world_look.on),
        );
        let p = cx.p;
        cx.link_as("graphics.world_look_filters").opens().press(
            tr!("ui-options-world-look-choose"),
            tr!("ui-options-world-look-choose-help"),
            |ui, _, _| {
                use crate::ui::widgets::{ActionKind, action_button};
                action_button(
                    ui,
                    &p,
                    "color-filter",
                    tr!("ui-options-world-look-open"),
                    ActionKind::Flat,
                    egui::Vec2::new(0.0, 24.0),
                )
                .clicked()
            },
            |_, _, r| {
                r.open_world_look = true;
                false
            },
        );
    });
}

/// Depth of field (panel_preferences_graphics1.xml, "DOF panel":
/// RenderDepthOfField, RenderDepthOfFieldInEditMode,
/// FSFocusPointFollowsPointer, CameraFNumber, CameraFocalLength,
/// CameraFieldOfView, CameraFocusTransitionTime, CameraDoFResScale, with
/// Phototools' CameraMaxCoF and focus lock).
fn depth_of_field(cx: &mut Cx) {
    use crate::dof::FocusMode;
    use aurora_i18n::tr;
    /// A slider whose steps grow with its value (f-numbers, focal lengths).
    fn log_slider(
        ui: &mut egui::Ui,
        v: &mut f32,
        range: std::ops::RangeInclusive<f32>,
        prefix: &str,
        suffix: &str,
        decimals: usize,
    ) -> bool {
        ui.add(
            egui::Slider::new(v, range)
                .logarithmic(true)
                .prefix(prefix)
                .suffix(suffix)
                .fixed_decimals(decimals)
                .custom_parser(aurora_i18n::parse_number)
                .trailing_fill(true),
        )
        .changed()
    }
    fn plain_slider(ui: &mut egui::Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str, decimals: usize) -> bool {
        ui.add(
            egui::Slider::new(v, range)
                .suffix(suffix)
                .fixed_decimals(decimals)
                .custom_parser(aurora_i18n::parse_number)
                .trailing_fill(true),
        )
        .changed()
    }
    cx.group(tr!("ui-options-dof"), |cx| {
        cx.toggle(
            tr!("ui-options-dof-enable"),
            tr!("ui-options-dof-enable-help"),
            &field!(dof.enabled),
        );
        let off = !cx.s.dof.enabled;
        cx.subs(off, |cx| {
            cx.toggle(tr!("ui-options-dof-edit"), tr!("ui-options-dof-edit-help"), &field!(dof.in_edit));
            cx.choice(
                tr!("ui-options-dof-focus"),
                tr!("ui-options-dof-focus-help"),
                &field!(dof.focus),
                &[
                    (FocusMode::Camera, tr!("ui-options-dof-focus-camera"), true),
                    (FocusMode::Pointer, tr!("ui-options-dof-focus-pointer"), true),
                    (FocusMode::Click, tr!("ui-options-dof-focus-click"), true),
                    (FocusMode::Locked, tr!("ui-options-dof-focus-locked"), true),
                ],
            );
            cx.toggle(
                tr!("ui-options-dof-show-focus-point"),
                tr!("ui-options-dof-show-focus-point-help"),
                &field!(dof.show_focus_point),
            );
            cx.row(
                tr!("ui-options-dof-aperture"),
                tr!("ui-options-dof-aperture-help"),
                &field!(dof.f_number),
                |ui, s| log_slider(ui, &mut s.dof.f_number, 1.0..=64.0, "f/", "", 1),
            );
            cx.row(
                tr!("ui-options-dof-focal-length"),
                tr!("ui-options-dof-focal-length-help"),
                &field!(dof.focal_length),
                |ui, s| log_slider(ui, &mut s.dof.focal_length, 1.0..=1000.0, "", " mm", 0),
            );
            cx.row(
                tr!("ui-options-dof-reference-fov"),
                tr!("ui-options-dof-reference-fov-help"),
                &field!(dof.reference_fov),
                |ui, s| plain_slider(ui, &mut s.dof.reference_fov, 10.0..=200.0, "°", 0),
            );
            cx.row(
                tr!("ui-options-dof-max-blur"),
                tr!("ui-options-dof-max-blur-help"),
                &field!(dof.max_coc),
                |ui, s| plain_slider(ui, &mut s.dof.max_coc, crate::dof::MAX_COC, " px", 0),
            );
            cx.row(
                tr!("ui-options-dof-transition"),
                tr!("ui-options-dof-transition-help"),
                &field!(dof.transition),
                |ui, s| plain_slider(ui, &mut s.dof.transition, 0.1..=10.0, " s", 2),
            );
            cx.row(
                tr!("ui-options-dof-quality"),
                tr!("ui-options-dof-quality-help"),
                &field!(dof.quality),
                |ui, s| plain_slider(ui, &mut s.dof.quality, crate::dof::QUALITY, "", 2),
            );
        });
    });
}

/// The environments saved for parcels (`world/parcel_env.rs`), set from the
/// Environment window and the inventory: this list only removes them. They
/// are the account's on this grid, in its own file, not settings: the app
/// lists them in `OptionsUi::parcel_environments` and removes them.
fn parcel_environments(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.section_body().row_with(
        tr!("parcel-environment-title"),
        tr!("parcel-environment-help"),
        &Nothing,
        |ui, _, st, r| {
            ui.vertical(|ui| {
                let entries = &st.parcel_environments;
                if entries.is_empty() {
                    ui.label(RichText::new(tr!("parcel-environment-empty")).color(p.muted));
                    return;
                }
                let remove = parcel_rows(ui, &p, "parcel_environments", entries, |e| {
                    ((e.region, e.local_id), &e.name, &e.region_name)
                });
                if let Some(e) = remove.and_then(|i| entries.get(i)) {
                    r.forget_parcel_environment = Some((e.region, e.local_id));
                }
                if ui.button(tr!("parcel-environment-remove-all")).clicked() {
                    st.confirm_remove_parcel_environments = true;
                }
            });
            false
        },
    );
}

/// Scope and rendering exceptions use the same saved identities and list controls.
fn parcel_list(
    cx: &mut Cx,
    label: &str,
    hint: &str,
    field: &super::super::cx::F<Vec<crate::world::parcel_visibility::Entry>>,
    selected: bool,
) {
    use aurora_i18n::tr;
    let p = cx.p;
    let get = field.get_mut;
    cx.section_body().row_with(label, hint, field, |ui, s, st, _| {
        let entries = get(s);
        let mut changed = false;
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                for (entry, label) in std::iter::once((st.current_parcel.as_ref(), tr!("parcel-visibility-add")))
                    .chain(selected.then_some((st.selected_parcel.as_ref(), tr!("parcel-visibility-add-selected"))))
                {
                    let listed = entry.is_some_and(|p| entries.iter().any(|saved| saved.same_parcel(p)));
                    let response = ui.add_enabled(entry.is_some() && !listed, egui::Button::new(label));
                    if let Some(parcel) = entry {
                        let response = response.on_hover_text(format!("{} — {}", parcel.name, parcel.region_name));
                        if response.clicked() {
                            entries.push(parcel.clone());
                            changed = true;
                        }
                    }
                }
            });
            if entries.is_empty() {
                ui.label(RichText::new(tr!("parcel-visibility-empty")).color(p.muted));
                return;
            }

            let remove = parcel_rows(ui, &p, field.path, entries, |e| ((e.region, e.local_id), &e.name, &e.region_name));
            if let Some(i) = remove {
                entries.remove(i);
                changed = true;
            }
        });
        changed
    });
}

/// The rows of a saved parcel list: the parcel's name over its region, and a
/// remove button. Returns the index of the row whose button was clicked.
/// Shared by the scope and rendering exceptions (`parcel_list`) and the
/// parcels' saved environments (`parcel_environments`).
fn parcel_rows<'a, T, K: egui::AsIdSalt>(
    ui: &mut egui::Ui,
    p: &crate::theme::Palette,
    salt: impl egui::AsIdSalt,
    entries: &'a [T],
    row: impl Fn(&'a T) -> (K, &'a str, &'a str),
) -> Option<usize> {
    use crate::ui::widgets;
    use aurora_i18n::tr;
    let mut remove = None;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(180.0)
        // Cx measures controls from a short first-frame placeholder.
        // Let the list establish its height, then shrink to its content.
        .min_scrolled_height(180.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (i, entry) in entries.iter().enumerate() {
                let (key, name, region) = row(entry);
                ui.push_id(key, |ui| {
                    ui.horizontal_top(|ui| {
                        let width = (ui.available_width() - 20.0 - ui.spacing().item_spacing.x).max(1.0);
                        ui.allocate_ui_with_layout(egui::vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_min_width(width);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(RichText::new(name).strong()).wrap());
                            ui.add(egui::Label::new(RichText::new(region).size(12.0).color(p.muted)).wrap());
                        });
                        if widgets::icon_button(ui, p, "trash-filled", tr!("common-remove"), true) {
                            remove = Some(i);
                        }
                    });
                });
            }
        });
    remove
}

/// What Preferences says under the Reflex list, if anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReflexNote {
    /// Windows: Streamline started without Reflex; it loads at the restart
    Restart,
    /// Wanted, but the card, driver or library has none
    Unavailable,
}

/// What the Reflex list shows for the mode `wanted`, and whether its Off
/// is greyed: while frame generation runs (`fg`) with Reflex (`ready`),
/// Off cannot be had (NVIDIA requires Reflex), so Off shows On.
fn reflex_shown(wanted: aurora_render::DlssReflex, fg: bool, ready: bool) -> (aurora_render::DlssReflex, bool) {
    let forced = fg && ready;
    (wanted.with_fg(forced), forced)
}

/// Frame generation, as it runs (`status`), runs Reflex with it: always on
/// Windows (Streamline's, loaded with it); on Linux only on sl-ngx's
/// presenter, its Reflex call not failed. The fallback presents without
/// it, and its line says Reflex is off: the Reflex list then keeps Off.
fn fg_runs_reflex(status: &aurora_render::DlssFgStatus, windows: bool) -> bool {
    windows || status.reflex
}

/// Whether the Reflex list counts frame generation on: its setting on and
/// able to run (`on`), and not turned off after failures in a row (Linux),
/// where Reflex runs without it, as with its setting off.
fn fg_with_reflex(on: bool, status: &aurora_render::DlssFgStatus) -> bool {
    on && !matches!(status.shown, aurora_render::DlssFgShown::GaveUp { .. })
}

/// The setting a click in the Reflex list saves: the choice clicked
/// (`picked`), even the one shown, when it is not the setting `saved`
/// already. Frame generation shows On for a saved Off: a click on that On
/// saves On, which stays once frame generation is off.
fn reflex_pick(saved: u8, picked: Option<u8>) -> Option<u8> {
    picked.filter(|v| *v != saved)
}

/// The note under the Reflex list, from the mode `chosen` (the setting, or
/// `AURORA_DLSS_REFLEX`), whether frame generation is on and can run
/// (`fg`), Reflex can run in this start (`ready`) and the choice waits
/// for a restart (`restart`, Windows).
fn reflex_note(chosen: aurora_render::DlssReflex, fg: bool, ready: bool, restart: bool) -> Option<ReflexNote> {
    use aurora_render::DlssReflex as R;
    if restart {
        Some(ReflexNote::Restart)
    } else if (chosen != R::Off || fg) && !ready {
        Some(ReflexNote::Unavailable)
    } else {
        None
    }
}

/// Linux: the line under the Reflex list while Reflex runs without frame
/// generation, on sl-ngx's presenter (`aurora_render::dlss_reflex_alone`):
/// nothing while it runs, else why Reflex is off.
fn reflex_alone_line(status: Option<&aurora_render::DlssReflexAlone>) -> Option<String> {
    use aurora_i18n::tr;
    use aurora_render::{DlssFgRefusal, DlssReflexAlone as A};
    match status? {
        A::Running => None,
        A::Failed => Some(tr!("ui-options-dlss-fg-status-reflex-failed").to_owned()),
        A::Refused(DlssFgRefusal::PresentMode) => Some(tr!("ui-options-dlss-reflex-present-mode").to_owned()),
        A::Refused(why) => {
            let why = refusal_why(Some(why));
            Some(tr!("ui-options-dlss-reflex-refused", why = why.as_str()))
        }
    }
}

/// Why sl-ngx's presenter does not run (`None`: this build has none), in
/// the words frame generation's fallback line uses.
fn refusal_why(why: Option<&aurora_render::DlssFgRefusal>) -> String {
    use aurora_i18n::tr;
    use aurora_render::DlssFgRefusal as R;
    match why {
        Some(R::OldSlNgx) => tr!("ui-options-dlss-fg-why-old-sl-ngx").to_owned(),
        Some(R::NoQueue) => tr!("ui-options-dlss-fg-why-no-queue").to_owned(),
        Some(R::SecondCamera) => tr!("ui-options-dlss-fg-why-second-camera").to_owned(),
        Some(R::Stalled) => tr!("ui-options-dlss-fg-why-stalled").to_owned(),
        Some(R::Failed(detail)) => tr!("ui-options-dlss-fg-why-failed", detail = detail.as_str()),
        // (said by a line of its own where it can happen)
        Some(R::PresentMode) | None => tr!("ui-options-dlss-fg-why-none").to_owned(),
    }
}

/// Why DLSS frame generation cannot be chosen: what Streamline said when
/// the user can act on it (Windows' GPU scheduling or version, the driver,
/// the DLSS folder) or its answer by name, else the general reason (no
/// reason given, or the card has none).
fn fg_unavailable_text(reason: Option<aurora_render::DlssFgUnavailable>) -> String {
    use aurora_i18n::tr;
    use aurora_render::DlssFgUnavailable as U;
    match reason {
        Some(U::GpuSchedulingOff) => tr!("ui-options-dlss-fg-unavailable-gpu-scheduling").to_owned(),
        Some(U::WindowsOutOfDate) => tr!("ui-options-dlss-fg-unavailable-windows").to_owned(),
        Some(U::DriverOutOfDate) => tr!("ui-options-dlss-fg-unavailable-driver").to_owned(),
        Some(U::FilesMissing) => tr!("ui-options-dlss-fg-unavailable-files").to_owned(),
        Some(U::Other(name)) => tr!("ui-options-dlss-fg-unavailable-other", reason = name),
        Some(U::Card) | None => tr!("ui-options-dlss-fg-unavailable").to_owned(),
    }
}

/// Preferences' line under the frame generation switch, from what runs
/// (`aurora_render::dlss_fg_status`): what shows the frames (the fallback:
/// why and what it costs), and Reflex only when it is not running. The
/// frame rates are the top bar's and the Resource monitor's.
fn fg_status_line(status: &aurora_render::DlssFgStatus) -> String {
    use aurora_i18n::tr;
    use aurora_render::{DlssFgHeld, DlssFgRefusal, DlssFgShown};
    let line = match &status.shown {
        DlssFgShown::Off => return tr!("ui-options-dlss-fg-status-not-running").to_owned(),
        // (its feature not made for want of video memory)
        DlssFgShown::HeldForMemory => return tr!("ui-options-dlss-fg-status-held-room").to_owned(),
        // (the viewer turned it off after failures in a row, its
        // one try again still to come or used)
        DlssFgShown::GaveUp { retries: true } => return tr!("ui-options-dlss-fg-status-gave-up").to_owned(),
        DlssFgShown::GaveUp { retries: false } => return tr!("ui-options-dlss-fg-status-gave-up-again").to_owned(),
        DlssFgShown::Presenter => tr!("ui-options-dlss-fg-status-presenter").to_owned(),
        DlssFgShown::Streamline(None) => tr!("ui-options-dlss-fg-status-streamline").to_owned(),
        DlssFgShown::Streamline(Some(status)) => {
            return tr!("ui-options-dlss-fg-status-streamline-off", status = status.as_str());
        }
        // (Windows: the viewer asked it off)
        DlssFgShown::StreamlineHeld(held) => {
            return match held {
                DlssFgHeld::Small(min) => {
                    let min = min.to_string();
                    tr!("ui-options-dlss-fg-status-held-small", min = min.as_str())
                }
                DlssFgHeld::Memory => tr!("ui-options-dlss-fg-status-held-memory").to_owned(),
                DlssFgHeld::NoCopy => tr!("ui-options-dlss-fg-status-held-no-copy").to_owned(),
            };
        }
        DlssFgShown::TwoPresents(why) => {
            let why = match why {
                // (a forced mode is not paced at half the refresh rate:
                // a line of its own, not the fallback's)
                Some(DlssFgRefusal::PresentMode) => None,
                other => Some(refusal_why(other.as_ref())),
            };
            // (the fallback's line already says Reflex is off)
            return match why {
                Some(why) => tr!("ui-options-dlss-fg-status-fallback", why = why.as_str()),
                None => tr!("ui-options-dlss-fg-status-present-mode").to_owned(),
            };
        }
    };
    // Reflex running is what is expected: said only when it is not
    let reflex = if status.reflex {
        None
    } else if status.reflex_failed {
        Some(tr!("ui-options-dlss-fg-status-reflex-failed"))
    } else if status.shown == DlssFgShown::Presenter {
        Some(tr!("ui-options-dlss-fg-status-reflex-off"))
    } else {
        None
    };
    match reflex {
        Some(reflex) => format!("{line} {reflex}"),
        None => line,
    }
}

/// Frame generation's frames as its name has them: "4x" for three generated
/// for each one drawn.
fn fg_times(frames: u32) -> String {
    let times = (frames + 1).to_string();
    aurora_i18n::tr!("ui-options-dlss-fg-frames-times", times = times.as_str())
}

/// Why a number of frames is greyed: what the card makes at most, or what
/// shows them.
fn fg_frames_blocked_text(why: aurora_render::DlssFgFewer) -> String {
    use aurora_i18n::tr;
    match why {
        aurora_render::DlssFgFewer::Card => tr!("ui-options-dlss-fg-frames-card").to_owned(),
        _ => tr!("ui-options-dlss-fg-frames-most-unknown").to_owned(),
    }
}

/// Preferences' line on the frames shown for each one drawn, while frame
/// generation runs (`aurora_render::dlss_fg_count`): only when they are fewer
/// than `chosen`, and why.
fn fg_count_line(chosen: u32, count: Option<aurora_render::DlssFgCount>) -> Option<String> {
    use aurora_i18n::tr;
    use aurora_render::DlssFgFewer as F;
    let count = count?;
    let (now, chosen) = (fg_times(count.frames), fg_times(chosen));
    let (now, chosen) = (now.as_str(), chosen.as_str());
    Some(match count.fewer? {
        F::Card => tr!("ui-options-dlss-fg-count-card", now = now, chosen = chosen),
        F::Presenter => tr!("ui-options-dlss-fg-count-presenter", now = now, chosen = chosen),
        F::Memory => tr!("ui-options-dlss-fg-count-memory", now = now, chosen = chosen),
        F::Rate => tr!("ui-options-dlss-fg-count-rate", now = now, chosen = chosen),
    })
}

/// Under that line, where the frame rate limit is what holds the count: a
/// button that sets it to `fps`, the screen's rate
/// (`aurora_render::dlss_fg_limit_offered`). The limit stays on.
pub(in crate::ui::options) fn fg_limit_row(cx: &mut Cx, fps: u32) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.row_with(
        tr!("ui-options-dlss-fg-limit"),
        tr!("ui-options-dlss-fg-limit-help"),
        &Nothing,
        |ui, s, _, _| {
            use crate::ui::widgets::{ActionKind, action_button};
            let label = tr!("ui-options-dlss-fg-limit-button", fps = fps);
            let clicked = action_button(ui, &p, "gauge-filled", &label, ActionKind::Flat, egui::Vec2::new(0.0, 24.0)).clicked();
            if clicked {
                s.fps_limit = fps;
            }
            clicked
        },
    );
}

/// Preferences' line on sl-ngx's update for this viewer
/// (`aurora_render::dlss_update`), if there is one to say; the dialog the
/// update opens says it too (app.rs).
pub(crate) fn dlss_update_line(update: &aurora_render::DlssUpdate) -> Option<String> {
    use aurora_i18n::tr;
    use aurora_render::DlssUpdate;
    let script = aurora_render::DLSS_SETUP;
    Some(match update {
        DlssUpdate::None => return None,
        DlssUpdate::Running => tr!("ui-options-dlss-update-running").to_owned(),
        DlssUpdate::Done => tr!("ui-options-dlss-update-done").to_owned(),
        DlssUpdate::Licence => tr!("ui-options-dlss-update-licence", script = script),
        DlssUpdate::Failed(why) => tr!("ui-options-dlss-update-failed", why = why.as_str(), script = script),
    })
}

/// The DLSS installation started by choosing NVIDIA DLSS without its files
/// (dlss_install): NVIDIA's licence, the progress, then the restart.
#[cfg(any(windows, target_os = "linux"))]
pub(in crate::ui::options) fn dlss_install_modal(
    ctx: &egui::Context,
    p: &crate::theme::Palette,
    s: &mut crate::settings::Settings,
    st: &mut super::super::OptionsUi,
    r: &mut super::super::OptionsResult,
) {
    use crate::dlss_install::State;
    use crate::ui::widgets;
    use aurora_i18n::tr;
    use egui::Vec2;
    if !st.dlss_install.active() {
        return;
    }
    let state = st.dlss_install.state();
    let folder = st.dlss_folder.clone().map(std::path::PathBuf::from);
    let (mut accept, mut cancel, mut restart) = (false, false, false);
    let modal = widgets::Modal::new(egui::Id::unique("dlss_install")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.label(RichText::new(tr!("ui-options-dlss-install")).strong().size(16.0));
        ui.add_space(6.0);
        match &state {
            State::Idle => {}
            State::Fetching => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!("ui-options-dlss-install-fetching"));
                });
            }
            State::Licence(text) => {
                ui.label(if cfg!(windows) {
                    tr!("ui-options-dlss-install-intro-windows")
                } else {
                    tr!("ui-options-dlss-install-intro-linux")
                });
                ui.add_space(4.0);
                widgets::surface(ui, p, |ui| {
                    crate::ui::scroll_area::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(text.shown.as_str()).small());
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = tr!("ui-options-dlss-install-accept");
                    accept = widgets::primary_button_sized(ui, p, label, Vec2::new(150.0, 26.0)).clicked();
                    cancel = ui.button(tr!("common-cancel")).clicked();
                });
            }
            State::Working(step, f) => {
                use crate::dlss_install::Step;
                ui.label(match step {
                    Step::Starting => tr!("ui-options-dlss-install-starting"),
                    Step::Downloading => tr!("ui-options-dlss-install-downloading"),
                    Step::Building => tr!("ui-options-dlss-install-building"),
                    Step::Installing => tr!("ui-options-dlss-install-installing"),
                });
                let percent = format!("{:.0} %", f * 100.0);
                widgets::progress(ui, p, "dlss_install_progress", *f, ui.available_width(), &percent, None);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            State::Done => {
                ui.label(tr!("ui-options-dlss-install-done"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = tr!("ui-options-dlss-install-restart");
                    restart = widgets::primary_button_sized(ui, p, label, Vec2::new(130.0, 26.0)).clicked();
                    cancel = ui.button(tr!("ui-options-dlss-install-later")).clicked();
                });
            }
            State::Failed(why) => {
                ui.label(tr!("ui-options-dlss-install-failed", why = why.as_str()));
                ui.add_space(8.0);
                cancel = ui.button(tr!("common-close")).clicked();
            }
        }
    });
    if matches!(state, State::Fetching | State::Working(..)) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if accept {
        match folder {
            Some(folder) => st.dlss_install.install(folder),
            // (said, instead of an Accept that does nothing)
            None => st.dlss_install.fail("the viewer has no folder for NVIDIA's files"),
        }
    }
    if matches!(state, State::Done) && (restart || cancel) {
        // DLSS is the choice from the next start
        (s.antialiasing, s.dlss) = (7, true);
        r.changed = true;
        r.restart_for_dlss = restart;
        st.dlss_install.close();
    } else if cancel || (modal.should_close() && !matches!(state, State::Working(..) | State::Fetching)) {
        st.dlss_install.close();
    }
}

#[cfg(test)]
mod fg_status_tests {
    //! The lines are compared with the catalogue of the running language
    //! (the system's: these tests pass in any), what the English messages
    //! say with `text_in("en", …)`.
    use super::{dlss_update_line, fg_status_line};
    use aurora_i18n::{text, text_in, tr, tr_in};
    use aurora_render::{DlssFgHeld, DlssFgRefusal, DlssFgShown, DlssFgStatus, DlssUpdate};

    #[test]
    fn the_presenter_says_what_shows_the_frames_in_one_line_without_the_rates() {
        let status = DlssFgStatus {
            shown: DlssFgShown::Presenter,
            reflex: true,
            reflex_failed: false,
            per_drawn: 1.98,
            drawn_fps: 59.6,
            shown_fps: 118.4,
        };
        let line = fg_status_line(&status);
        assert_eq!(line, text("ui-options-dlss-fg-status-presenter"));
        assert!(text_in("en", "ui-options-dlss-fg-status-presenter").contains("presenter"));
        assert!(!line.contains('\n') && !line.contains("Reflex"), "{line}");
        assert!(!line.contains("118") && !line.contains("60"), "{line}");
    }

    #[test]
    fn the_count_is_said_only_when_it_is_fewer_than_chosen() {
        use super::{fg_count_line, fg_times};
        use aurora_render::{DlssFgCount as Count, DlssFgFewer as F};
        assert_eq!(fg_count_line(3, None), None, "not running");
        assert_eq!(fg_count_line(3, Some(Count { frames: 3, fewer: None })), None);
        for why in [F::Card, F::Presenter, F::Memory, F::Rate] {
            let line = fg_count_line(
                3,
                Some(Count {
                    frames: 1,
                    fewer: Some(why),
                }),
            )
            .expect("fewer");
            assert!(line.contains(&fg_times(1)) && line.contains(&fg_times(3)), "{line}");
        }
        assert_eq!(tr_in!("en", "ui-options-dlss-fg-frames-times", times = "4"), "4x");
        let rate = tr_in!("en", "ui-options-dlss-fg-count-rate", now = "2x", chosen = "4x");
        assert!(rate.contains("30") && rate.contains("frame rate limit"), "{rate}");
    }

    #[test]
    fn the_fallback_says_why_and_nothing_of_reflex_beyond_it() {
        let status = DlssFgStatus {
            shown: DlssFgShown::TwoPresents(Some(DlssFgRefusal::Failed(String::from("VK_ERROR_SURFACE_LOST_KHR")))),
            reflex_failed: true,
            ..DlssFgStatus::default()
        };
        let line = fg_status_line(&status);
        assert!(line.contains("VK_ERROR_SURFACE_LOST_KHR"), "{line}");
        assert!(!line.contains("Reflex: "), "{line}");
    }

    #[test]
    fn streamline_off_at_this_size_says_only_that() {
        let status = DlssFgStatus {
            shown: DlssFgShown::Streamline(Some(String::from("eFailResolutionTooLow"))),
            reflex_failed: true,
            ..DlssFgStatus::default()
        };
        let line = fg_status_line(&status);
        assert!(line.contains("eFailResolutionTooLow") && !line.contains("Reflex"), "{line}");
    }

    #[test]
    fn frame_generation_held_by_the_viewer_says_why_alone() {
        let held = |held| {
            fg_status_line(&DlssFgStatus {
                shown: DlssFgShown::StreamlineHeld(held),
                reflex_failed: true,
                ..DlssFgStatus::default()
            })
        };
        // (the held line alone: nothing of Reflex after it)
        assert_eq!(held(DlssFgHeld::Small(64)), tr!("ui-options-dlss-fg-status-held-small", min = "64"));
        assert_eq!(held(DlssFgHeld::Memory), text("ui-options-dlss-fg-status-held-memory"));
        assert_eq!(held(DlssFgHeld::NoCopy), text("ui-options-dlss-fg-status-held-no-copy"));
        let small_en = tr_in!("en", "ui-options-dlss-fg-status-held-small", min = "64");
        assert!(small_en.contains("Not running") && small_en.contains("64"), "{small_en}");
        assert!(text_in("en", "ui-options-dlss-fg-status-held-memory").contains("video memory"));
        assert!(text_in("en", "ui-options-dlss-fg-status-held-no-copy").contains("cannot be copied"));
    }

    #[test]
    fn frame_generation_held_for_video_memory_says_it_waits_for_room() {
        let line = fg_status_line(&DlssFgStatus {
            shown: DlssFgShown::HeldForMemory,
            ..DlssFgStatus::default()
        });
        // (the held line alone: nothing of Reflex after it)
        assert_eq!(line, text("ui-options-dlss-fg-status-held-room"));
        let en = text_in("en", "ui-options-dlss-fg-status-held-room");
        assert!(
            en.contains("Not running") && en.contains("video memory") && en.contains("by itself"),
            "{en}"
        );
    }

    #[test]
    fn frame_generation_turned_off_after_failures_says_how_it_comes_back() {
        // (the viewer's own try is promised only while it is still to come)
        for (retries, key) in [
            (true, "ui-options-dlss-fg-status-gave-up"),
            (false, "ui-options-dlss-fg-status-gave-up-again"),
        ] {
            let line = fg_status_line(&DlssFgStatus {
                shown: DlssFgShown::GaveUp { retries },
                ..DlssFgStatus::default()
            });
            // (the line alone: nothing of Reflex after it)
            assert_eq!(line, text(key));
            let en = text_in("en", key);
            assert!(
                en.contains("Not running") && en.contains("in a row") && en.contains("off and on"),
                "{en}"
            );
            assert_eq!(en.contains("by itself"), retries, "{en}");
        }
    }

    #[test]
    fn a_forced_present_mode_says_so_not_half_the_refresh_rate() {
        let status = DlssFgStatus {
            shown: DlssFgShown::TwoPresents(Some(DlssFgRefusal::PresentMode)),
            ..DlssFgStatus::default()
        };
        let line = fg_status_line(&status);
        assert!(line.contains("AURORA_PRESENT_MODE"), "{line}");
        assert!(!line.contains("half") && !line.contains("Reflex: "), "{line}");
    }

    #[test]
    fn reflex_says_a_failed_call_apart_from_a_driver_without_it() {
        let status = |reflex_failed| DlssFgStatus {
            shown: DlssFgShown::Presenter,
            reflex_failed,
            ..DlssFgStatus::default()
        };
        let presenter = text("ui-options-dlss-fg-status-presenter");
        let (failed, driver) = (
            text("ui-options-dlss-fg-status-reflex-failed"),
            text("ui-options-dlss-fg-status-reflex-off"),
        );
        assert_eq!(fg_status_line(&status(true)), format!("{presenter} {failed}"));
        assert_eq!(fg_status_line(&status(false)), format!("{presenter} {driver}"));
        let failed_en = text_in("en", "ui-options-dlss-fg-status-reflex-failed");
        assert!(failed_en.contains("Reflex: off") && failed_en.contains("failed"), "{failed_en}");
        assert!(!failed_en.contains("VK_NV_low_latency2"), "{failed_en}");
        let driver_en = text_in("en", "ui-options-dlss-fg-status-reflex-off");
        assert!(
            driver_en.contains("VK_NV_low_latency2") && !driver_en.contains("failed"),
            "{driver_en}"
        );
        // Windows: a failed call is said there too; the driver line is
        // the presenter's alone
        let streamline = |reflex_failed| DlssFgStatus {
            shown: DlssFgShown::Streamline(None),
            reflex_failed,
            ..DlssFgStatus::default()
        };
        let running = text("ui-options-dlss-fg-status-streamline");
        assert_eq!(fg_status_line(&streamline(true)), format!("{running} {failed}"));
        assert_eq!(fg_status_line(&streamline(false)), running);
    }

    #[test]
    fn the_update_says_nothing_once_current() {
        assert_eq!(dlss_update_line(&DlssUpdate::None), None);
        assert_eq!(
            dlss_update_line(&DlssUpdate::Done).as_deref(),
            Some(text("ui-options-dlss-update-done"))
        );
        assert!(text_in("en", "ui-options-dlss-update-done").to_lowercase().contains("restart"));
        assert!(dlss_update_line(&DlssUpdate::Licence).is_some_and(|l| l.contains(aurora_render::DLSS_SETUP)));
    }
}

/// What is said under MetalFX frame interpolation's switch.
#[derive(Debug, Clone, Copy, PartialEq)]
enum MetalFxFgNote {
    /// MetalFX has none on this Mac.
    NoDevice,
    /// It could not be made at this window size.
    Failed,
    /// It rests while power saving holds the frame rate.
    PowerSaving,
}

/// `on`: the switch as it runs; `power_held`: power saving lowers the frame
/// rate now (`State::power_limit`).
fn metalfx_fg_note(support: aurora_render::MetalFxSupport, on: bool, power_held: bool) -> Option<MetalFxFgNote> {
    use aurora_render::MetalFxSupport as S;
    match support {
        S::NoDevice => Some(MetalFxFgNote::NoDevice),
        S::Failed if on => Some(MetalFxFgNote::Failed),
        _ if on && power_held => Some(MetalFxFgNote::PowerSaving),
        _ => None,
    }
}

#[cfg(test)]
mod metalfx_fg_note_tests {
    use super::{MetalFxFgNote as N, metalfx_fg_note};
    use aurora_render::MetalFxSupport as S;

    #[test]
    fn frame_interpolation_says_it_rests_only_while_on_and_held() {
        assert_eq!(metalfx_fg_note(S::Ready, true, true), Some(N::PowerSaving));
        assert_eq!(metalfx_fg_note(S::Ready, true, false), None, "the hold over: nothing to say");
        assert_eq!(metalfx_fg_note(S::Ready, false, true), None, "off: nothing rests");
        // what keeps it from running at all is said first
        assert_eq!(metalfx_fg_note(S::NoDevice, true, true), Some(N::NoDevice));
        assert_eq!(metalfx_fg_note(S::NoDevice, false, false), Some(N::NoDevice));
        assert_eq!(metalfx_fg_note(S::Failed, true, true), Some(N::Failed));
        assert_eq!(metalfx_fg_note(S::Failed, false, true), None);
    }
}

#[cfg(test)]
mod reflex_note_tests {
    use super::{ReflexNote, fg_runs_reflex, fg_with_reflex, reflex_alone_line, reflex_note, reflex_pick, reflex_shown};
    use aurora_render::{DlssFgRefusal, DlssReflex as R, DlssReflexAlone as A};

    #[test]
    fn nothing_is_said_while_reflex_runs_as_chosen() {
        assert_eq!(reflex_note(R::On, true, true, false), None);
        assert_eq!(reflex_note(R::Boost, true, true, false), None);
        assert_eq!(reflex_note(R::On, false, true, false), None);
        assert_eq!(reflex_note(R::Off, false, true, false), None);
        assert_eq!(reflex_note(R::Off, false, false, false), None);
    }

    #[test]
    fn frame_generation_greys_off_and_shows_on() {
        assert_eq!(reflex_shown(R::Off, true, true), (R::On, true));
        assert_eq!(reflex_shown(R::On, true, true), (R::On, true));
        assert_eq!(reflex_shown(R::Boost, true, true), (R::Boost, true));
        // the greyed Off says why on hover: no note under the list
        assert_eq!(reflex_note(R::Off, true, true, false), None);
    }

    #[test]
    fn off_stays_free_without_frame_generation_or_without_reflex() {
        for mode in [R::Off, R::On, R::Boost] {
            assert_eq!(reflex_shown(mode, false, true), (mode, false));
            assert_eq!(reflex_shown(mode, false, false), (mode, false));
            // frame generation without Reflex (Linux's fallback): the
            // list keeps the choice and the note says Reflex is not here
            assert_eq!(reflex_shown(mode, true, false), (mode, false));
        }
    }

    /// Turned off after failures in a row, frame generation keeps Reflex on
    /// no longer: Off can be had again, even with Reflex still running.
    #[test]
    fn frame_generation_turned_off_after_failures_leaves_off_free() {
        use aurora_render::{DlssFgShown, DlssFgStatus};
        let status = |shown| DlssFgStatus {
            shown,
            ..DlssFgStatus::default()
        };
        for retries in [true, false] {
            let gave_up = fg_with_reflex(true, &status(DlssFgShown::GaveUp { retries }));
            assert_eq!(reflex_shown(R::Off, gave_up, true), (R::Off, false));
            // Reflex chosen Off and not to be had: no note that it is
            // missing, as frame generation wants it no longer
            assert_eq!(reflex_note(R::Off, gave_up, false, false), None);
        }
        // on and not running yet, frame generation still wants it
        let waiting = fg_with_reflex(true, &status(DlssFgShown::Off));
        assert_eq!(reflex_note(R::Off, waiting, false, false), Some(ReflexNote::Unavailable));
        assert!(!fg_with_reflex(false, &status(DlssFgShown::Off)));
    }

    #[test]
    fn linux_frame_generation_without_reflex_leaves_off_free() {
        use aurora_render::{DlssFgRefusal, DlssFgShown, DlssFgStatus};
        // the presenter with Reflex running: Off greyed, On shown
        let running = DlssFgStatus {
            shown: DlssFgShown::Presenter,
            reflex: true,
            ..DlssFgStatus::default()
        };
        assert!(fg_runs_reflex(&running, false));
        assert_eq!(reflex_shown(R::Off, true, fg_runs_reflex(&running, false)), (R::On, true));
        // the fallback, and the presenter whose Reflex call failed: Reflex
        // is off, so the list keeps Off free and shows what was chosen
        let fallback = DlssFgStatus {
            shown: DlssFgShown::TwoPresents(Some(DlssFgRefusal::SecondCamera)),
            ..DlssFgStatus::default()
        };
        let failed = DlssFgStatus {
            shown: DlssFgShown::Presenter,
            reflex_failed: true,
            ..DlssFgStatus::default()
        };
        for status in [&fallback, &failed] {
            assert!(!fg_runs_reflex(status, false));
            assert_eq!(reflex_shown(R::Off, true, fg_runs_reflex(status, false)), (R::Off, false));
        }
        // Windows: Streamline's frame generation runs it whatever the status
        assert!(fg_runs_reflex(&fallback, true));
    }

    #[test]
    fn a_click_on_the_on_shown_for_off_saves_on() {
        // frame generation shows On for a saved Off: clicking On saves it
        assert_eq!(reflex_pick(0, Some(1)), Some(1));
        assert_eq!(reflex_pick(0, Some(2)), Some(2));
        // the setting's own value clicked, or nothing: nothing to save
        assert_eq!(reflex_pick(1, Some(1)), None);
        assert_eq!(reflex_pick(2, None), None);
    }

    #[test]
    fn a_windows_start_without_reflex_waits_for_the_restart() {
        assert_eq!(reflex_note(R::On, false, false, true), Some(ReflexNote::Restart));
        assert_eq!(reflex_note(R::Boost, false, false, true), Some(ReflexNote::Restart));
    }

    #[test]
    fn reflex_wanted_where_the_card_has_none_is_said_unavailable() {
        assert_eq!(reflex_note(R::On, false, false, false), Some(ReflexNote::Unavailable));
        assert_eq!(reflex_note(R::Off, true, false, false), Some(ReflexNote::Unavailable));
        assert_eq!(reflex_note(R::Boost, true, false, false), Some(ReflexNote::Unavailable));
    }

    #[test]
    fn linux_says_why_reflex_alone_is_off_and_nothing_while_it_runs() {
        assert_eq!(reflex_alone_line(None), None);
        assert_eq!(reflex_alone_line(Some(&A::Running)), None);
        let failed = reflex_alone_line(Some(&A::Failed)).unwrap_or_default();
        assert_eq!(failed, aurora_i18n::tr!("ui-options-dlss-fg-status-reflex-failed"));
        assert!(aurora_i18n::text_in("en", "ui-options-dlss-fg-status-reflex-failed").contains("Reflex"));
        let forced = reflex_alone_line(Some(&A::Refused(DlssFgRefusal::PresentMode))).unwrap_or_default();
        assert!(forced.contains("AURORA_PRESENT_MODE"), "{forced}");
        let detail = "slngxPresenterCreate: -3";
        let refused = reflex_alone_line(Some(&A::Refused(DlssFgRefusal::Failed(detail.to_owned())))).unwrap_or_default();
        let why = aurora_i18n::tr!("ui-options-dlss-fg-why-failed", detail = detail);
        assert_eq!(refused, aurora_i18n::tr!("ui-options-dlss-reflex-refused", why = why.as_str()));
        assert!(refused.contains(detail), "{refused}");
        assert!(aurora_i18n::tr_in!("en", "ui-options-dlss-reflex-refused", why = "why").contains("Reflex"));
        // (the running language's catalogue, any system language; what
        // the English message says, with `text_in`)
        let camera = reflex_alone_line(Some(&A::Refused(DlssFgRefusal::SecondCamera))).unwrap_or_default();
        let why = aurora_i18n::text("ui-options-dlss-fg-why-second-camera");
        assert_eq!(camera, aurora_i18n::tr!("ui-options-dlss-reflex-refused", why = why));
        assert!(aurora_i18n::text_in("en", "ui-options-dlss-fg-why-second-camera").contains("second camera"));
    }
}
