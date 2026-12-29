// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpanellandaudio.cpp, newview/llpanellandaudio.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, FIRE-593, saved stream URLs)
//     and Testicular Slingshot (FS:Testy, rejected stream URL cleanup)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Sound" (LLPanelLandAudio::refresh / onCommitAny, with Firestorm's saved
//! stream list: FIRE-593 add / remove / copy, FIRE-29157 drop a URL the
//! region refused).

use super::general::set;
use super::{LandUi, View, check};
use crate::theme::Palette;
use crate::world::World;
use crate::world::land::powers;
use aurora_net::{parcel_flags as pf, region_flags as rf};

/// The music URL as onCommitAny sends it: trimmed, "http://" added when
/// there is no scheme.
pub(super) fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if !url.is_empty() && !url.contains("://") {
        format!("http://{url}")
    } else {
        url.to_owned()
    }
}

/// Returns true when the saved stream list changed (to save the settings).
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, world: &mut World, streams: &mut Vec<String>) -> bool {
    let Some(parcel) = v.parcel.clone() else {
        super::no_selection(ui, p);
        return false;
    };
    let mut streams_changed = false;
    let can_media = v.can(powers::LAND_CHANGE_MEDIA);
    // FIRE-29157: the region answered with another URL than the one we set
    // (only checked on the parcel we set it on, unlike Firestorm which also
    // dropped it when another parcel was shown)
    if let Some((target, url)) = s.last_music_url.clone()
        && world
            .land
            .sel
            .as_ref()
            .is_some_and(|sel| target == (sel.handle, parcel.local_id) && sel.properties > s.last_music_rev)
    {
        if parcel.music_url != url && !url.is_empty() {
            log::warn!("removing stream from saved streams list because it was rejected by the region: {url}");
            streams.retain(|x| *x != url);
            streams_changed = true;
        }
        s.last_music_url = None;
    }
    let mut commit: Option<String> = None;
    super::row(ui, p, aurora_i18n::tr!("ui-land-sound-music-url"), |ui| {
        s.music_url.sync(&parcel.music_url);
        let r = crate::ui::widgets::text_field(ui, can_media, &mut s.music_url.text, |b, ui| {
            egui::TextEdit::singleline(b).desired_width(ui.available_width() - 4.0 * 32.0)
        });
        if let Some(u) = s.music_url.after(&r) {
            commit = Some(u);
        }
        // the combo's drop-down: the parcel's URL, then the saved streams
        ui.add_enabled_ui(can_media, |ui| {
            let img = super::super::icons::global("caret-down-filled")
                .map(|t| egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), egui::Vec2::splat(14.0))).tint(p.muted));
            let button = match img {
                Some(img) => egui::Button::image(img),
                None => egui::Button::new("v"),
            };
            egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
                ui.set_min_width(320.0);
                if ui.button(parcel.music_url.as_str()).clicked() {
                    ui.close();
                }
                super::super::menu::separator(ui, p);
                for url in streams.iter() {
                    if ui.button(url.as_str()).clicked() {
                        commit = Some(url.clone());
                        ui.close();
                    }
                }
            });
        });
        let current = s.music_url.text.trim().to_owned();
        if super::icon_button(ui, p, "plus", can_media)
            .on_hover_text(aurora_i18n::tr!("ui-land-sound-add-the-music-stream-url-to-the-saved-streams"))
            .clicked()
            && !current.is_empty()
        {
            if streams.contains(&current) {
                log::info!("could not add stream to saved streams list because it is already in the list: {current}");
            } else {
                streams.push(current.clone());
                streams_changed = true;
            }
        }
        if super::icon_button(ui, p, "minus", can_media)
            .on_hover_text(aurora_i18n::tr!("ui-land-sound-remove-the-music-stream-url-from-the-saved-stream"))
            .clicked()
        {
            let before = streams.len();
            let no_http = current.strip_prefix("http://").unwrap_or("").to_owned();
            streams.retain(|x| *x != current && !(!x.contains("://") && *x == no_http));
            streams_changed |= streams.len() != before;
        }
        if super::icon_button(ui, p, "copy-filled", true)
            .on_hover_text(aurora_i18n::tr!("ui-land-sound-copy-music-stream-url-to-clipboard"))
            .clicked()
            && !current.is_empty()
        {
            ui.ctx().copy_text(current);
        }
    });
    let mut flags = parcel.flags;
    let mut any_av = parcel.any_av_sounds;
    let mut group_av = parcel.group_av_sounds || parcel.any_av_sounds;
    let mut obscure = parcel.media.obscure_moap;
    let before = (flags, any_av, group_av, obscure);
    super::row(ui, p, aurora_i18n::tr!("ui-land-sound-sound"), |ui| {
        let (_, on) = check(
            ui,
            p,
            can_media,
            flags & pf::SOUND_LOCAL != 0,
            aurora_i18n::tr!("ui-land-sound-restrict-gesture-and-object-sounds-to-this-parcel"),
        );
        flags = set(flags, pf::SOUND_LOCAL, on);
    });
    super::row(ui, p, aurora_i18n::tr!("ui-land-sound-avatar-sounds"), |ui| {
        let can_av = v.can(powers::LAND_OPTIONS) && parcel.have_new_parcel_limit_data;
        super::fixed(ui, 130.0, |ui| {
            let (_, on) = check(ui, p, can_av, any_av, aurora_i18n::tr!("common-everyone"));
            any_av = on;
        });
        // on (and greyed) while "everyone" is
        let (_, on) = check(ui, p, can_av && !parcel.any_av_sounds, group_av, aurora_i18n::tr!("common-group"));
        group_av = on;
    });
    let voice_region = v.region_flag(rf::ALLOW_VOICE);
    let allow_voice = flags & pf::ALLOW_VOICE_CHAT != 0;
    super::row(ui, p, aurora_i18n::tr!("ui-land-sound-voice"), |ui| {
        if voice_region {
            let (_, on) = check(ui, p, can_media, allow_voice, aurora_i18n::tr!("ui-land-sound-enable-voice-chat"));
            flags = set(flags, pf::ALLOW_VOICE_CHAT, on);
        } else {
            // voice off for the estate: a disabled box says so
            check(
                ui,
                p,
                false,
                false,
                aurora_i18n::tr!("ui-land-sound-enable-voice-controlled-by-estate"),
            );
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(super::KEY_W);
        let (_, on) = check(
            ui,
            p,
            voice_region && can_media && allow_voice,
            parcel.flags & pf::USE_ESTATE_VOICE_CHAN == 0,
            aurora_i18n::tr!("ui-land-sound-restrict-voice-chat-to-this-parcel"),
        );
        flags = set(flags, pf::USE_ESTATE_VOICE_CHAN, !on);
    });
    super::row(ui, p, aurora_i18n::tr!("ui-land-sound-media"), |ui| {
        let (r, on) = check(ui, p, can_media, obscure, aurora_i18n::tr!("ui-land-sound-hide-moap"));
        r.on_hover_text(aurora_i18n::tr!("ui-land-sound-media-on-prims-outside-a-parcel-must-not-auto"));
        obscure = on;
    });
    if commit.is_some() || before != (flags, any_av, group_av, obscure) {
        let music = normalize_url(&commit.unwrap_or_else(|| parcel.music_url.clone()));
        s.music_url.base = music.clone();
        s.music_url.text = music.clone();
        // "everyone" implies the group
        let group = any_av || group_av;
        world.land.update(|u| {
            u.flags = flags;
            u.music_url = music.clone();
            u.any_av_sounds = any_av;
            u.group_av_sounds = group;
            u.obscure_moap = obscure;
        });
        if let Some(sel) = &world.land.sel {
            s.last_music_url = Some(((sel.handle, parcel.local_id), music));
            s.last_music_rev = sel.properties;
        }
    }
    streams_changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_urls_get_a_scheme() {
        assert_eq!(normalize_url("  radio.demo.invalid:8000/ "), "http://radio.demo.invalid:8000/");
        assert_eq!(normalize_url("https://x.fr/s"), "https://x.fr/s");
        assert_eq!(normalize_url(""), "");
    }
}
