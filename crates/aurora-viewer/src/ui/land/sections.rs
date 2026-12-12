// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterland.cpp, newview/llfloaterland.h,
//   newview/llpanellandaudio.cpp, newview/llpanellandaudio.h,
//   newview/llpanellandmedia.cpp, newview/llpanellandmedia.h,
//   newview/llpanelenvironment.cpp, newview/llpanelexperiencelisteditor.cpp,
//   llinventory/llparcel.cpp, llinventory/llparcel.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The eight sections of Manage (`manage.rs`), one setting per row: the
//! rules of LLPanelLandGeneral, LLPanelLandAccess, LLPanelLandOptions,
//! LLPanelLandObjects, LLPanelLandAudio and LLPanelLandMedia (with
//! Firestorm's saved streams, FIRE-593 / FIRE-29157),
//! LLPanelLandExperiences and LLPanelLandEnvironment, through the classic
//! panes' commit code. Every change goes through `world.land.update` or the
//! stage, so it waits for "Review and save".

use super::access::AccessState;
use super::aurora::{Pictures, caps_galley, cover_uv, semibold};
use super::dialogs::{Confirm, SellForm};
use super::manage::{Env, Line, Rows, Section, button, choice, group, heading, heading_caption, missing_power, switch, tile};
use super::options::{self, Shown};
use super::settings::{self, Setting};
use super::{Dialog, LandUi};
use crate::ui::sheet::{editable, icon_at, lock_line};
use crate::ui::widgets;
use crate::world::World;
use crate::world::land::{EnvState, PrimUsage, powers};
use aurora_net::land::{AL_ALLOW_EXPERIENCE, AL_BLOCK_EXPERIENCE, OS_LEASED, RT_GROUP, RT_OTHER, RT_OWNER};
use aurora_net::{parcel_flags as pf, region_flags as rf};
use egui::{CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use glam::Vec3;
use uuid::Uuid;

/// The quick picks of auto return (minutes); the third is recommended.
const RETURN_PICKS: [i32; 5] = [15, 30, 60, 240, 1440];
/// The recommended auto return (minutes).
const RETURN_RECOMMENDED: i32 = 60;

/// A section's page. True when the saved music streams changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    e: &Env,
    s: &mut LandUi,
    world: &mut World,
    pics: &Pictures,
    streams: &mut Vec<String>,
    sec: Section,
) -> bool {
    match sec {
        Section::General => general(ui, e, s, world, pics),
        Section::Access => access(ui, e, s, world),
        Section::Options => abilities(ui, e, s, world),
        Section::Objects => objects(ui, e, s, world, pics),
        Section::Media => return media(ui, e, s, world, pics, streams),
        Section::Experiences => experiences(ui, e, s, world),
        Section::Environment => environment(ui, e, s, world),
        Section::Ownership => ownership(ui, e, s, world),
    }
    false
}

/// Join words as a sentence's list: "a, b and c".
fn listed(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!(
            "{}{}{last}",
            rest.join(aurora_i18n::tr!("ui-land-m-list-sep")),
            aurora_i18n::tr!("ui-land-m-list-and")
        ),
    }
}

/// The sentence under a section's title: what its settings mean now.
pub(super) fn lede(sec: Section, e: &Env, world: &World) -> String {
    let p = e.parcel;
    let flag = |b: u32| p.flags & b != 0;
    match sec {
        Section::General => {
            if flag(pf::SHOW_DIRECTORY) {
                aurora_i18n::tr!(
                    "ui-land-m-lede-general",
                    name = p.name.trim().to_owned(),
                    category = Setting::Category.words(p, &e.now),
                    rating = Setting::Rating.words(p, &e.now)
                )
            } else {
                aurora_i18n::tr!("ui-land-m-lede-general-hidden", name = p.name.trim().to_owned())
            }
        }
        Section::Access => {
            let allowed = world.land.sel.as_ref().map_or(0, |s| s.access.len()) as i64;
            let who = match settings::access_choice(p) {
                0 => aurora_i18n::tr!("ui-land-m-lede-access-all").to_owned(),
                1 => aurora_i18n::tr!("ui-land-m-lede-access-group", group = e.group.to_owned(), n = allowed),
                _ => aurora_i18n::tr!("ui-land-m-lede-access-list", n = allowed),
            };
            let arrive = match settings::routing_choice(p) {
                0 => aurora_i18n::tr!("ui-land-m-lede-arrive-point"),
                1 => aurora_i18n::tr!("ui-land-m-lede-arrive-anywhere"),
                _ => aurora_i18n::tr!("ui-land-m-lede-arrive-blocked"),
            };
            format!("{who} {arrive}")
        }
        Section::Options => {
            let abilities = [
                (
                    aurora_i18n::tr!("ui-land-m-verb-fly"),
                    if flag(pf::ALLOW_FLY) {
                        settings::Who::Everyone
                    } else {
                        settings::Who::OnlyYou
                    },
                ),
                (
                    aurora_i18n::tr!("ui-land-m-verb-build"),
                    settings::who(p, pf::CREATE_OBJECTS, pf::CREATE_GROUP_OBJECTS),
                ),
                (
                    aurora_i18n::tr!("ui-land-m-verb-entry"),
                    settings::who(p, pf::ALLOW_ALL_OBJECT_ENTRY, pf::ALLOW_GROUP_OBJECT_ENTRY),
                ),
                (
                    aurora_i18n::tr!("ui-land-m-verb-scripts"),
                    settings::who(p, pf::ALLOW_OTHER_SCRIPTS, pf::ALLOW_GROUP_SCRIPTS),
                ),
                (
                    aurora_i18n::tr!("ui-land-m-verb-terrain"),
                    if flag(pf::ALLOW_TERRAFORM) {
                        settings::Who::Everyone
                    } else {
                        settings::Who::OnlyYou
                    },
                ),
            ];
            let of = |w: settings::Who| -> Vec<&str> { abilities.iter().filter(|a| a.1 == w).map(|a| a.0).collect() };
            let mut out = Vec::new();
            let all = of(settings::Who::Everyone);
            if !all.is_empty() {
                out.push(aurora_i18n::tr!("ui-land-m-lede-everyone-can", list = listed(&all)));
            }
            let grp = of(settings::Who::Group);
            if !grp.is_empty() {
                let g = if e.group.is_empty() {
                    aurora_i18n::tr!("common-group").to_owned()
                } else {
                    e.group.to_owned()
                };
                out.push(aurora_i18n::tr!("ui-land-m-lede-group-can", group = g, list = listed(&grp)));
            }
            let mine = of(settings::Who::OnlyYou);
            if !mine.is_empty() {
                out.push(aurora_i18n::tr!("ui-land-m-lede-only-you-can", list = listed(&mine)));
            }
            out.push(
                match (!flag(pf::ALLOW_DAMAGE), flag(pf::RESTRICT_PUSHOBJECT)) {
                    (true, true) => aurora_i18n::tr!("ui-land-m-lede-safe-no-push"),
                    (true, false) => aurora_i18n::tr!("ui-land-m-lede-safe"),
                    (false, true) => aurora_i18n::tr!("ui-land-m-lede-damage-no-push"),
                    (false, false) => aurora_i18n::tr!("ui-land-m-lede-damage"),
                }
                .to_owned(),
            );
            out.join(" ")
        }
        Section::Objects => {
            let region_max = e.v.region.as_ref().map_or(0, |r| r.max_tasks);
            let capacity = super::manage::parcel_capacity(p, region_max);
            let back = if e.clean_time > 0 {
                aurora_i18n::tr!("ui-land-m-lede-return-after", time = settings::minutes_words(e.clean_time))
            } else {
                aurora_i18n::tr!("ui-land-m-lede-return-never").to_owned()
            };
            let used = aurora_i18n::tr!(
                "ui-land-m-lede-impact",
                used = aurora_i18n::integer(i64::from(p.total_prims)),
                capacity = aurora_i18n::integer(i64::from(capacity))
            );
            format!("{back} {used}")
        }
        Section::Media => {
            let voice = match settings::voice_choice(p) {
                0 => aurora_i18n::tr!("ui-land-m-lede-voice-on"),
                1 => aurora_i18n::tr!("ui-land-m-lede-voice-parcel"),
                _ => aurora_i18n::tr!("ui-land-m-lede-voice-off"),
            };
            let music = if p.music_url.trim().is_empty() {
                aurora_i18n::tr!("ui-land-m-lede-no-music")
            } else {
                aurora_i18n::tr!("ui-land-m-lede-music")
            };
            format!("{voice} {music}")
        }
        Section::Experiences => aurora_i18n::tr!(
            "ui-land-m-lede-experiences",
            allowed = e.now.experiences.0 as i64,
            blocked = e.now.experiences.1 as i64
        ),
        Section::Environment => {
            let own = world
                .land
                .sel
                .as_ref()
                .is_some_and(|s| matches!(&s.env, EnvState::Ready(env) if env.has_day));
            if own {
                aurora_i18n::tr!("ui-land-m-lede-env-own", name = p.name.trim().to_owned())
            } else {
                aurora_i18n::tr!("ui-land-m-lede-env-region", name = p.name.trim().to_owned())
            }
        }
        Section::Ownership => {
            if flag(pf::FOR_SALE) {
                Setting::Sale.words(p, &e.now)
            } else {
                aurora_i18n::tr!("ui-land-m-lede-not-for-sale").to_owned()
            }
        }
    }
}

/// The picture of the parcel (or its media texture) in `rect`.
fn thumb(ui: &mut egui::Ui, p: &crate::theme::Palette, s: &mut LandUi, pics: &Pictures, id: Uuid, rect: Rect) {
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let tex = (!id.is_nil())
        .then(|| {
            s.wanted_images.insert(id);
            pics.images.get(&id)
        })
        .flatten();
    match tex {
        Some(t) => {
            let [w, h] = t.size();
            egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), rect.size()))
                .uv(cover_uv(w, h, rect.size()))
                .corner_radius(radius)
                .paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, radius, p.bar);
            icon_at(ui, "photo-filled", rect.center(), 16.0, p.muted_dim);
        }
    }
}

fn general(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World, pics: &Pictures) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let can_identity = !e.lock && v.can(powers::LAND_CHANGE_IDENTITY);
    let sim_access = v.region.as_ref().map_or(0, |r| r.sim_access);
    let before = Shown::of(parcel, parcel.region_push_override, options::mature_value(parcel, sim_access));
    let mut now = before;
    let (search_on, search_tip) = options::search_state(v, parcel, before.directory);
    let search_on = search_on && !e.lock;

    // how it looks in Search
    let width = ui.available_width();
    let top = ui.cursor().min;
    let rect = Rect::from_min_size(top, vec2(width, 72.0));
    ui.painter().add(super::overview::card_shape(ui, p, rect, false));
    let pic = Rect::from_min_size(rect.min + vec2(14.0, 10.0), vec2(80.0, 52.0));
    thumb(ui, p, s, pics, parcel.snapshot_id, pic);
    let x = pic.right() + 14.0;
    let cap = caps_galley(ui, aurora_i18n::tr!("ui-land-m-search-preview"), 10.0, p.muted);
    ui.painter().galley(pos2(x, rect.top() + 12.0), cap, p.muted);
    let name = ui.painter().layout_job(semibold(ui, &parcel.name, 14.0, p.ink));
    ui.painter().galley(pos2(x, rect.top() + 27.0), name, p.ink);
    let region = e.v.region.as_ref().map(|r| r.name.clone()).unwrap_or_default();
    let meta = [
        Setting::Category.words(parcel, &e.now),
        Setting::Rating.words(parcel, &e.now),
        region,
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    widgets::paint_elided(
        ui,
        &meta,
        pos2(x, rect.top() + 54.0),
        rect.right() - x - 14.0,
        egui::FontId::proportional(12.0),
        p.violet_light,
    );
    ui.allocate_rect(rect, Sense::hover());
    ui.add_space(super::overview::GAP);

    let mut extra: options::Extra = None;
    group(ui, p, |rows| {
        let says = aurora_i18n::tr!("ui-land-m-count-of", n = s.name.text.chars().count() as i64, max = 63);
        rows.row(e, Line::of(Setting::Name, &says), |ui| {
            let w = if e.compact() { ui.available_width() } else { e.control_w };
            let r = editable(ui, can_identity, |ui| super::parcel_name_field(ui, true, &mut s.name, w));
            let pending = s.name.after(&r);
            s.apply_name(world, pending);
        });
        s.desc.sync(&parcel.desc);
        let says = aurora_i18n::tr!("ui-land-m-count-of", n = s.desc.text.chars().count() as i64, max = 255);
        rows.row(e, Line::of(Setting::Description, &says).tall(), |ui| {
            let w = if e.compact() { ui.available_width() } else { e.control_w };
            let r = editable(ui, can_identity, |ui| {
                widgets::text_edit(
                    ui,
                    egui::TextEdit::multiline(&mut s.desc.text)
                        .desired_rows(3)
                        .desired_width(w)
                        .char_limit(255),
                )
            });
            if let Some(desc) = s.desc.after(&r) {
                world.land.update(|u| u.desc = desc);
            }
        });
        rows.row(e, Line::of(Setting::Category, aurora_i18n::tr!("ui-land-m-category-says")), |ui| {
            let current = Setting::Category.words(parcel, &e.now);
            editable(ui, search_on, |ui| {
                egui::ComboBox::from_id_salt("land_category_aurora")
                    .selected_text(current)
                    .width(if e.compact() { 200.0 } else { e.control_w - 8.0 })
                    .show_ui(ui, |ui| {
                        for (id, label) in options::categories() {
                            if ui.selectable_label(id == parcel.category, label).clicked() && id != parcel.category {
                                extra = Some(Box::new(move |u| u.category = id as u8));
                            }
                        }
                    });
            });
        });
        rows.row(
            e,
            Line::of(Setting::Picture, aurora_i18n::tr!("ui-land-manage-picture-desc")),
            |ui| {
                if button(ui, p, "photo-filled", aurora_i18n::tr!("common-choose"), can_identity).clicked() {
                    s.texture_snapshot = true;
                    s.texture
                        .open_copy_transfer(aurora_i18n::tr!("ui-land-options-land-picture"), parcel.snapshot_id);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(64.0, 40.0), Sense::hover());
                thumb(ui, p, s, pics, parcel.snapshot_id, rect);
                s.texture.drop_target_slot_copy_transfer(ui, rect, can_identity, 1);
            },
        );
        let group_name = Setting::Group.words(parcel, &e.now);
        rows.row(e, Line::of(Setting::Group, aurora_i18n::tr!("ui-land-m-group-says")), |ui| {
            let can = !e.lock && v.can(powers::NONE) && !parcel.is_group_owned;
            if button(ui, p, "", aurora_i18n::tr!("common-choose"), can).clicked() {
                s.dialog = Some(Dialog::GroupPicker);
            }
            ui.label(semibold(ui, &group_name, 13.0, p.ink));
        });
    });
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-search"));
    group(ui, p, |rows| {
        let says = aurora_i18n::tr!("ui-land-manage-search-desc", fee = options::DIRECTORY_FEE.to_string());
        rows.row(e, Line::of(Setting::InSearch, &says), |ui| {
            let r = ui.scope(|ui| switch(ui, p, &mut now.directory, search_on)).response;
            r.on_hover_text(search_tip);
        });
        let says = if sim_access == 21 {
            aurora_i18n::tr!("ui-land-m-rating-says")
        } else {
            aurora_i18n::tr!("ui-land-m-rating-region")
        };
        rows.row(e, Line::of(Setting::Rating, says), |ui| {
            if sim_access == 21 {
                let opts = [
                    (aurora_i18n::tr!("common-general"), None),
                    (aurora_i18n::tr!("common-moderate"), None),
                ];
                let w = if e.compact() { 260.0 } else { e.control_w };
                let changed = e.changed.contains(&Setting::Rating);
                if let Some(i) = choice(ui, p, w, &opts, usize::from(now.mature), can_identity, changed) {
                    now.mature = i == 1;
                }
            } else {
                widgets::maturity_badge_of(ui, p, sim_access, 15.0);
                ui.label(RichText::new(crate::ui::bars::maturity_name(sim_access)).size(12.5).color(p.muted));
            }
        });
    });
    options::commit(s, v, world, parcel, before, now, extra);
}

fn access(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let override_ok = parcel.region_allow_access_override;
    let can = !e.lock && override_ok && v.can(powers::LAND_MANAGE_ALLOWED);
    let group_known = !parcel.group_id.is_nil() && !e.group.is_empty();
    let mut now = AccessState::of(parcel, s.pass_to_group);
    let before = now;
    let (allowed, banned) = world.land.sel.as_ref().map_or((0, 0), |s| (s.access.len(), s.bans.len()));

    // who comes in: three tiles
    let changed = e.changed.contains(&Setting::Access);
    let current = super::manage::access_choice(&now);
    let group_title = if group_known {
        aurora_i18n::tr!("ui-land-m-access-group", group = e.group.to_owned())
    } else {
        aurora_i18n::tr!("ui-land-m-access-group-none").to_owned()
    };
    let tiles = [
        (
            "world-filled",
            aurora_i18n::tr!("ui-land-m-access-all").to_owned(),
            aurora_i18n::tr!("ui-land-m-access-all-sub").to_owned(),
            true,
        ),
        (
            "users-group",
            group_title,
            aurora_i18n::tr!("ui-land-m-access-group-sub", n = allowed as i64),
            group_known,
        ),
        (
            "user-plus",
            aurora_i18n::tr!("ui-land-m-access-list").to_owned(),
            aurora_i18n::tr!("ui-land-m-people", n = allowed as i64),
            true,
        ),
    ];
    let width = ui.available_width();
    let stacked = e.compact();
    let tile_w = if stacked { width } else { (width - 2.0 * 10.0) / 3.0 };
    let tile_h = tiles
        .iter()
        .map(|(_, title, sub, _)| super::manage::tile_height(ui, p, tile_w, title, sub, stacked))
        .fold(0.0, f32::max);
    let top = ui.cursor().min;
    for (i, (icon, title, sub, ok)) in tiles.iter().enumerate() {
        let rect = if stacked {
            Rect::from_min_size(top + vec2(0.0, i as f32 * (tile_h + 8.0)), vec2(tile_w, tile_h))
        } else {
            Rect::from_min_size(top + vec2(i as f32 * (tile_w + 10.0), 0.0), vec2(tile_w, tile_h))
        };
        if tile(
            ui,
            p,
            rect,
            icon,
            title,
            sub,
            current == i,
            can && *ok,
            changed && current == i,
            stacked,
        ) {
            now = super::manage::with_access_choice(now, i, group_known);
        }
    }
    let h = if stacked { 3.0 * tile_h + 16.0 } else { tile_h };
    ui.allocate_rect(Rect::from_min_size(top, vec2(width, h)), Sense::hover());
    ui.add_space(super::overview::GAP);
    let see = aurora_i18n::tr!("ui-land-manage-see-in-region");
    if !override_ok && crate::ui::sheet::lock_line_link(ui, p, aurora_i18n::tr!("ui-land-manage-access-estate"), see) {
        crate::ui::region::request_open(ui.ctx());
    }
    if now.public {
        heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-who-may"));
        group(ui, p, |rows| {
            let estate = aurora_i18n::tr!("ui-land-manage-set-by-estate");
            let says = if parcel.region_deny_age_unverified {
                estate
            } else {
                aurora_i18n::tr!("ui-land-manage-age-desc")
            };
            rows.row(e, Line::of(Setting::Age, says), |ui| {
                switch(ui, p, &mut now.age, can && !parcel.region_deny_age_unverified);
            });
            let says = if parcel.region_deny_anonymous {
                estate
            } else {
                aurora_i18n::tr!("ui-land-m-payment-says")
            };
            rows.row(e, Line::of(Setting::Payment, says), |ui| {
                switch(ui, p, &mut now.payment, can && !parcel.region_deny_anonymous);
            });
        });
    }

    // the two lists, managed on People
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-lists"));
    let width = ui.available_width();
    let top = ui.cursor().min;
    let card_h = 62.0;
    let (card_w, stacked) = if e.compact() {
        (width, true)
    } else {
        ((width - 10.0) / 2.0, false)
    };
    let lists = [
        (
            "user-plus",
            p.teal,
            aurora_i18n::tr!("ui-land-m-list-allow"),
            aurora_i18n::tr!("ui-land-m-list-allow-sub"),
            allowed,
        ),
        (
            "user-x",
            p.danger,
            aurora_i18n::tr!("ui-land-m-list-ban"),
            aurora_i18n::tr!("ui-land-m-list-ban-sub"),
            banned,
        ),
    ];
    for (i, (icon, tint, name, sub, n)) in lists.into_iter().enumerate() {
        let rect = if stacked {
            Rect::from_min_size(top + vec2(0.0, i as f32 * (card_h + 8.0)), vec2(card_w, card_h))
        } else {
            Rect::from_min_size(top + vec2(i as f32 * (card_w + 10.0), 0.0), vec2(card_w, card_h))
        };
        ui.painter().add(super::overview::card_shape(ui, p, rect, false));
        let tile = Rect::from_center_size(pos2(rect.left() + 32.0, rect.center().y), Vec2::splat(36.0));
        ui.painter()
            .rect_filled(tile, ui.visuals().window_corner_radius, tint.gamma_multiply(0.18));
        icon_at(ui, icon, tile.center(), 17.0, tint);
        // Manage at the right, then the words in the room left
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(14.0, 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        if widgets::action_button(
            &mut child,
            p,
            "arrow-right",
            aurora_i18n::tr!("ui-land-m-manage"),
            widgets::ActionKind::Flat,
            vec2(0.0, 30.0),
        )
        .clicked()
        {
            s.page = super::Page::People;
        }
        let text_left = tile.right() + 12.0;
        let room = (child.min_rect().left() - 12.0 - text_left).max(20.0);
        let count = format!("{n} / {}", aurora_net::land::PARCEL_MAX_ACCESS_LIST);
        let c = ui.painter().layout_no_wrap(count, egui::FontId::proportional(12.5), p.muted);
        let mut job = semibold(ui, name, 14.0, p.ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width((room - c.size().x - 8.0).max(20.0));
        let t = ui.painter().layout_job(job);
        let mut job = egui::text::LayoutJob::simple_singleline(sub.to_owned(), egui::FontId::proportional(12.0), p.muted);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let sg = ui.painter().layout_job(job);
        let (th, tw) = (t.size().y, t.size().x);
        let top_y = rect.center().y - (th + 2.0 + sg.size().y) / 2.0;
        ui.painter().galley(pos2(text_left, top_y), t, p.ink);
        ui.painter()
            .galley(pos2(text_left + tw + 8.0, top_y + th - c.size().y - 1.0), c, p.muted);
        ui.painter().galley(pos2(text_left, top_y + th + 2.0), sg, p.muted);
    }
    let h = if stacked { card_h * 2.0 + 8.0 } else { card_h };
    ui.allocate_rect(Rect::from_min_size(top, vec2(width, h)), Sense::hover());
    ui.add_space(super::overview::GAP);

    // at the border: passes, teleports, who sees in from next door
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-border"));
    let can_landing = !e.lock && v.can(powers::LAND_SET_LANDING_POINT);
    group(ui, p, |rows| {
        if !now.public {
            let says = if now.pass {
                aurora_i18n::tr!("ui-land-m-passes-on")
            } else {
                aurora_i18n::tr!("ui-land-m-passes-off")
            };
            rows.row(e, Line::of(Setting::Passes, says), |ui| {
                switch(ui, p, &mut now.pass, can);
            });
            if now.pass {
                rows.below(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        editable(ui, can, |ui| {
                            ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-pass-price")).size(12.5).color(p.muted));
                            // staged: nothing goes out while a value is dragged
                            ui.add(
                                egui::DragValue::new(&mut now.price)
                                    .custom_parser(aurora_i18n::parse_number)
                                    .range(0..=500)
                                    .suffix(format!(" {}", aurora_i18n::currency())),
                            );
                            ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-pass-for")).size(12.5).color(p.muted));
                            ui.add(
                                egui::DragValue::new(&mut now.hours)
                                    .custom_parser(aurora_i18n::parse_number)
                                    .range(0.0..=24.0)
                                    .speed(0.1)
                                    .fixed_decimals(2)
                                    .suffix(" h"),
                            );
                            ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-pass-to")).size(12.5).color(p.muted));
                            let mut to = usize::from(now.pass_group);
                            let opts = [
                                (aurora_i18n::tr!("common-everyone"), true),
                                (aurora_i18n::tr!("common-group"), group_known),
                            ];
                            if widgets::segmented(ui, p, &mut to, &opts) {
                                now.pass_group = to == 1;
                            }
                        });
                    });
                });
            }
        }
        let routing = [
            (aurora_i18n::tr!("ui-land-overview-arrival-fixed"), None),
            (aurora_i18n::tr!("ui-land-overview-arrival-anywhere"), None),
            (aurora_i18n::tr!("ui-land-overview-arrival-blocked"), None),
        ];
        let says = match settings::routing_choice(parcel) {
            0 => aurora_i18n::tr!("ui-land-m-routing-point"),
            1 => aurora_i18n::tr!("ui-land-m-routing-anywhere"),
            _ => aurora_i18n::tr!("ui-land-m-routing-blocked"),
        };
        rows.row(e, Line::of(Setting::Routing, says), |ui| {
            let w = if e.compact() { ui.available_width() } else { e.control_w };
            let changed = e.changed.contains(&Setting::Routing);
            if let Some(i) = choice(ui, p, w, &routing, settings::routing_choice(parcel), can_landing, changed) {
                // LLParcel::ELandingType: 0 blocked, 1 landing point, 2 anywhere
                let t = [1u8, 2, 0][i];
                world.land.update(|u| u.landing_type = t);
            }
        });
        if settings::routing_choice(parcel) == 0 {
            landing_point(rows, e, s, world, can_landing);
        }
        rows.row(e, Line::of(Setting::SeeAvatars, aurora_i18n::tr!("ui-land-m-see-says")), |ui| {
            let mut on = parcel.see_avatars;
            // the server must know SeeAVs (getHaveNewParcelLimitData)
            let ok = !e.lock && v.can(powers::LAND_OPTIONS) && parcel.have_new_parcel_limit_data;
            if switch(ui, p, &mut on, ok) {
                world.land.update(|u| u.see_avs = on);
            }
        });
    });
    s.pass_to_group = now.pass_group;
    if now != before {
        super::access::commit(world, parcel, &now, group_known);
    }
    if !e.lock && can && !can_landing {
        lock_line(ui, p, &missing_power(v, powers::LAND_SET_LANDING_POINT).unwrap_or_default());
    }
}

/// The landing point under the routing: where it is, "Set" to where the
/// agent stands, "Clear", and Firestorm's teleport to it (FIRE-10043).
fn landing_point(rows: &mut Rows, e: &Env, s: &mut LandUi, world: &mut World, can: bool) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let lp = parcel.user_location;
    let has = lp != Vec3::ZERO;
    let changed = e.changed.contains(&Setting::LandingPoint);
    rows.below(|ui| {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
        let radius = ui.visuals().widgets.inactive.corner_radius;
        ui.painter().rect_filled(rect, radius, p.field.gamma_multiply(0.9));
        if changed {
            ui.painter()
                .rect_stroke(rect, radius, Stroke::new(1.0, p.violet_light), StrokeKind::Inside);
        }
        icon_at(
            ui,
            "map-pin-filled",
            pos2(rect.left() + 16.0, rect.center().y),
            14.0,
            p.violet_light,
        );
        let label = ui.painter().layout_no_wrap(
            aurora_i18n::tr!("ui-land-manage-landing-point").to_owned(),
            egui::FontId::proportional(12.5),
            p.muted,
        );
        let lw = label.size().x;
        ui.painter()
            .galley(pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0), label, p.muted);
        let at = if has {
            format!(
                "{}, {}, {}  ·  {}°",
                lp.x.round(),
                lp.y.round(),
                lp.z.round(),
                heading(parcel.user_look_at)
            )
        } else {
            aurora_i18n::tr!("status-none").to_owned()
        };
        let g = ui.painter().layout_job(semibold(ui, &at, 13.0, p.ink));
        ui.painter()
            .galley(pos2(rect.left() + 44.0 + lw, rect.center().y - g.size().y / 2.0), g, p.ink);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(6.0, 4.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 6.0;
        // the saved point, as Firestorm's floater teleports to it
        let real = world.land.sel.as_ref().and_then(|sel| sel.parcel.clone());
        let saved_lp = real.as_ref().map_or(Vec3::ZERO, |r| r.user_location);
        if button(&mut child, p, "", aurora_i18n::tr!("ui-land-m-teleport"), saved_lp != Vec3::ZERO)
            .on_hover_text(aurora_i18n::tr!("ui-land-overview-go-to-landing-point"))
            .clicked()
        {
            let (ox, oy) = aurora_net::handle_to_origin(v.handle);
            world.map.track_location(
                f64::from(ox) + f64::from(saved_lp.x),
                f64::from(oy) + f64::from(saved_lp.y),
                saved_lp.z,
                true,
            );
        }
        if button(&mut child, p, "", aurora_i18n::tr!("ui-land-manage-clear"), can && has)
            .on_hover_text(aurora_i18n::tr!("ui-land-options-clear-landing-point"))
            .clicked()
        {
            world.land.update(|u| {
                u.user_location = Vec3::ZERO;
                u.user_look_at = Vec3::ZERO;
            });
        }
        if button(&mut child, p, "", aurora_i18n::tr!("ui-land-m-set"), can)
            .on_hover_text(aurora_i18n::tr!(
                "ui-land-options-sets-the-landing-point-for-visitors-to-your-avatar"
            ))
            .clicked()
        {
            // onClickSet: only from inside the parcel
            let inside = v.same_region && world.parcel.as_ref().is_some_and(|a| a.local_id == parcel.local_id);
            if inside {
                let (pos, at) = (world.agent.position, world.agent.forward());
                world.land.update(|u| {
                    u.user_location = pos;
                    u.user_look_at = at;
                });
            } else {
                s.dialog = Some(Dialog::Message(
                    aurora_i18n::tr!("ui-land-options-you-must-be-inside-the-parcel-to-set-its").into(),
                ));
            }
        }
    });
}

/// "Allow other Residents to": who may fly, build, bring objects in, run
/// scripts, edit the terrain; then damage and pushing.
fn abilities(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let can = !e.lock && v.can(powers::LAND_OPTIONS);
    let can_terraform = !e.lock && v.can(powers::LAND_EDIT);
    let sim_access = v.region.as_ref().map_or(0, |r| r.sim_access);
    let before = Shown::of(parcel, parcel.region_push_override, options::mature_value(parcel, sim_access));
    let mut now = before;
    let no_group = aurora_i18n::tr!("ui-land-m-no-group-choice");
    let three = |na_group: Option<&'static str>| {
        [
            (aurora_i18n::tr!("common-everyone"), None),
            (aurora_i18n::tr!("common-group"), na_group),
            (aurora_i18n::tr!("ui-land-m-only-you"), None),
        ]
    };
    let group_na = (parcel.group_id.is_nil()).then_some(aurora_i18n::tr!("ui-land-m-no-group-set"));
    let w = |ui: &egui::Ui| if e.compact() { ui.available_width() } else { e.control_w };
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-allow"));
    group(ui, p, |rows| {
        let fly_says = if before.fly {
            aurora_i18n::tr!("ui-land-m-fly-on")
        } else {
            aurora_i18n::tr!("ui-land-m-fly-off")
        };
        rows.row(e, Line::of(Setting::Fly, fly_says), |ui| {
            let sel = if now.fly { 0 } else { 2 };
            if let Some(i) = choice(ui, p, w(ui), &three(Some(no_group)), sel, can, e.changed.contains(&Setting::Fly)) {
                now.fly = i == 0;
            }
        });
        for (set, all, grp) in [
            (Setting::Build, pf::CREATE_OBJECTS, pf::CREATE_GROUP_OBJECTS),
            (Setting::ObjectEntry, pf::ALLOW_ALL_OBJECT_ENTRY, pf::ALLOW_GROUP_OBJECT_ENTRY),
            (Setting::Scripts, pf::ALLOW_OTHER_SCRIPTS, pf::ALLOW_GROUP_SCRIPTS),
        ] {
            let who = settings::who(parcel, all, grp);
            let says = ability_says(set, who);
            rows.row(e, Line::of(set, says), |ui| {
                let sel = match who {
                    settings::Who::Everyone => 0,
                    settings::Who::Group => 1,
                    settings::Who::OnlyYou => 2,
                };
                if let Some(i) = choice(ui, p, w(ui), &three(group_na), sel, can, e.changed.contains(&set)) {
                    let (a, g) = (i == 0, i <= 1);
                    match set {
                        Setting::Build => (now.edit_objects, now.edit_group) = (a, g),
                        Setting::ObjectEntry => (now.all_entry, now.group_entry) = (a, g),
                        _ => (now.other_scripts, now.group_scripts) = (a, g),
                    }
                }
            });
        }
        let says = if before.terraform {
            aurora_i18n::tr!("ui-land-m-terrain-on")
        } else {
            aurora_i18n::tr!("ui-land-m-terrain-off")
        };
        rows.row(e, Line::of(Setting::Terrain, says), |ui| {
            let sel = if now.terraform { 0 } else { 2 };
            let r = choice(
                ui,
                p,
                w(ui),
                &three(Some(no_group)),
                sel,
                can_terraform,
                e.changed.contains(&Setting::Terrain),
            );
            if let Some(i) = r {
                now.terraform = i == 0;
            }
        });
    });
    if !e.lock && can && !can_terraform {
        lock_line(ui, p, &missing_power(v, powers::LAND_EDIT).unwrap_or_default());
    }
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-damage"));
    group(ui, p, |rows| {
        let says = if before.safe {
            aurora_i18n::tr!("ui-land-m-safe-on")
        } else {
            aurora_i18n::tr!("ui-land-m-safe-off")
        };
        rows.row(e, Line::of(Setting::Safe, says), |ui| {
            switch(ui, p, &mut now.safe, can);
        });
        let says = if parcel.region_push_override {
            aurora_i18n::tr!("ui-land-manage-push-region")
        } else {
            aurora_i18n::tr!("ui-land-manage-push-desc")
        };
        rows.row(e, Line::of(Setting::Push, says), |ui| {
            switch(ui, p, &mut now.push, can && !parcel.region_push_override);
        });
    });
    options::commit(s, v, world, parcel, before, now, None);
}

/// The sentence of an ability for who has it.
fn ability_says(set: Setting, who: settings::Who) -> &'static str {
    use settings::Who::*;
    match (set, who) {
        (Setting::Build, Everyone) => aurora_i18n::tr!("ui-land-m-build-all"),
        (Setting::Build, Group) => aurora_i18n::tr!("ui-land-m-build-group"),
        (Setting::Build, OnlyYou) => aurora_i18n::tr!("ui-land-m-build-you"),
        (Setting::ObjectEntry, Everyone) => aurora_i18n::tr!("ui-land-m-entry-all"),
        (Setting::ObjectEntry, Group) => aurora_i18n::tr!("ui-land-m-entry-group"),
        (Setting::ObjectEntry, OnlyYou) => aurora_i18n::tr!("ui-land-m-entry-you"),
        (_, Everyone) => aurora_i18n::tr!("ui-land-m-scripts-all"),
        (_, Group) => aurora_i18n::tr!("ui-land-m-scripts-group"),
        (_, OnlyYou) => aurora_i18n::tr!("ui-land-m-scripts-you"),
    }
}

fn objects(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World, pics: &Pictures) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let region_max = v.region.as_ref().map_or(0, |r| r.max_tasks);
    let usage = PrimUsage::of(parcel, region_max);
    let capacity = super::manage::parcel_capacity(parcel, region_max);
    let can_owned = !e.lock && v.can(powers::LAND_RETURN_GROUP_OWNED);
    let can_group = !e.lock && v.can(powers::LAND_RETURN_GROUP_SET);
    let can_other = !e.lock && v.can(powers::LAND_RETURN_NON_GROUP);
    let any = can_owned || can_group || can_other;

    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-impact"));
    group(ui, p, |rows| {
        rows.block(p, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(semibold(ui, &aurora_i18n::integer(i64::from(parcel.total_prims)), 22.0, p.ink));
                ui.label(
                    RichText::new(aurora_i18n::tr!(
                        "ui-land-m-out-of",
                        max = aurora_i18n::integer(i64::from(capacity))
                    ))
                    .size(12.5)
                    .color(p.muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let free = (capacity - parcel.total_prims).max(0);
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-land-m-available", n = aurora_i18n::integer(i64::from(free))))
                            .size(12.5)
                            .color(p.muted),
                    );
                });
            });
            // the split of the parcel's capacity: owner, group, others
            let width = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
            let colors = [p.marks.violet, p.teal, p.amber];
            let widths = super::manage::split_widths([parcel.owner_prims, parcel.group_prims, parcel.other_prims], capacity, width, 4.0);
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, widgets::TRACK_RADIUS, p.bar);
            let mut x = rect.left();
            for (w, c) in widths.iter().zip(colors) {
                if *w > 0.0 {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, rect.top()), vec2(*w, rect.height())),
                        CornerRadius::ZERO,
                        c,
                    );
                    x += w;
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for (label, count, color) in [
                    (aurora_i18n::tr!("ui-land-m-owned-by-owner"), parcel.owner_prims, p.marks.violet),
                    (aurora_i18n::tr!("ui-land-m-set-to-group"), parcel.group_prims, p.teal),
                    (aurora_i18n::tr!("ui-land-m-owned-by-others"), parcel.other_prims, p.amber),
                    (aurora_i18n::tr!("ui-land-m-selected"), parcel.selected_prims, p.muted_dim),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (sq, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                        ui.painter().rect_filled(sq, widgets::TRACK_RADIUS, color);
                        ui.label(RichText::new(label).size(12.0).color(p.muted));
                        ui.label(semibold(ui, &aurora_i18n::integer(i64::from(count)), 12.0, p.ink));
                    });
                }
            });
            let region = aurora_i18n::tr!(
                "ui-land-manage-impact-region",
                used = aurora_i18n::integer(i64::from(usage.used)),
                max = aurora_i18n::integer(i64::from(usage.max))
            );
            let bonus = aurora_i18n::tr!(
                "ui-land-objects-object-bonus-factor",
                value0 = aurora_i18n::number_text(&format!("{:.2}", parcel.prim_bonus))
            );
            ui.label(RichText::new(format!("{region} · {bonus}")).size(12.0).color(p.muted));
        });
    });

    // auto return: a switch, the time and the quick picks
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-auto-return"));
    let current = e.clean_time;
    let real = parcel.other_clean_time;
    let mut set_to: Option<i32> = None;
    group(ui, p, |rows| {
        let says = if current > 0 {
            aurora_i18n::tr!("ui-land-m-return-on", time = settings::minutes_words(current))
        } else {
            aurora_i18n::tr!("ui-land-m-return-off").to_owned()
        };
        rows.row(e, Line::of(Setting::AutoReturn, &says), |ui| {
            let mut on = current > 0;
            if switch(ui, p, &mut on, any) {
                set_to = Some(if on { RETURN_RECOMMENDED } else { 0 });
            }
        });
        if current > 0 {
            rows.below(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-return-after")).size(12.5).color(p.muted));
                    let hours = s.clean_hours && current % 60 == 0;
                    let shown = if hours { current / 60 } else { current };
                    s.clean_time.sync(&shown.to_string());
                    let r = editable(ui, any, |ui| {
                        widgets::restricted_text_field(ui, true, &mut s.clean_time.text, widgets::TextPolicy::Digits, |b, _| {
                            egui::TextEdit::singleline(b).desired_width(56.0)
                        })
                    });
                    if let Some(t) = s.clean_time.after(&r)
                        && let Ok(n) = t.parse::<i32>()
                    {
                        set_to = Some(if hours { n.saturating_mul(60) } else { n });
                    }
                    let mut unit = usize::from(hours);
                    let units = [
                        (aurora_i18n::tr!("ui-land-m-unit-minutes"), true),
                        (aurora_i18n::tr!("ui-land-m-unit-hours"), true),
                    ];
                    if editable(ui, any, |ui| widgets::segmented(ui, p, &mut unit, &units)) {
                        s.clean_hours = unit == 1;
                        s.clean_time = Default::default();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for m in RETURN_PICKS {
                        let mut label = settings::minutes_words(m);
                        if m == RETURN_RECOMMENDED {
                            label = aurora_i18n::tr!("ui-land-m-recommended", value = label);
                        }
                        let lit = m == current;
                        let r = editable(ui, any, |ui| widgets::filter_pill(ui, p, "", &label, lit));
                        if r.clicked() && !lit {
                            set_to = Some(m);
                        }
                    }
                });
            });
        }
    });
    if let Some(m) = set_to
        && let Some(stage) = world.land.capture.as_mut()
    {
        // ParcelSetOtherCleanTime, sent with the rest on "Save"
        stage.set_clean_time(real, m.max(0));
        s.clean_time = Default::default();
    }

    // the objects on the land by who owns them: show, return
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-on-land"));
    group(ui, p, |rows| {
        for (name, color, count, can, kind, confirm) in [
            (
                aurora_i18n::tr!("ui-land-m-owned-by-owner"),
                p.marks.violet,
                parcel.owner_prims,
                can_owned,
                RT_OWNER,
                Confirm::ReturnOwner,
            ),
            (
                aurora_i18n::tr!("ui-land-m-set-to-group"),
                p.teal,
                parcel.group_prims,
                can_group,
                RT_GROUP,
                Confirm::ReturnGroup,
            ),
            (
                aurora_i18n::tr!("ui-land-m-owned-by-others"),
                p.amber,
                parcel.other_prims,
                can_other,
                RT_OTHER,
                Confirm::ReturnOther,
            ),
        ] {
            let says = aurora_i18n::tr!("ui-land-m-impact-n", n = aurora_i18n::integer(i64::from(count)));
            rows.row(e, Line::plain("box", name, &says), |ui| {
                if widgets::action_button_if(
                    ui,
                    p,
                    "",
                    aurora_i18n::tr!("ui-land-m-return"),
                    widgets::ActionKind::SoftDanger,
                    vec2(0.0, 30.0),
                    can && count > 0,
                )
                .on_hover_text(aurora_i18n::tr!("ui-land-objects-return-objects-to-their-owners"))
                .clicked()
                {
                    s.dialog = Some(Dialog::Confirm(confirm));
                }
                // onClickShow*Objects: the simulator highlights them (ForceObjectSelect)
                if button(ui, p, "eye-filled", aurora_i18n::tr!("common-show"), count > 0)
                    .on_hover_text(aurora_i18n::tr!("ui-land-manage-show-tip"))
                    .clicked()
                {
                    world.land.show_objects(kind, Vec::new());
                }
                let (sq, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().rect_filled(sq, widgets::TRACK_RADIUS, color);
            });
        }
        if v.region.as_ref().is_some_and(|r| r.has_land_resources) {
            rows.row(
                e,
                Line::plain(
                    "code",
                    aurora_i18n::tr!("ui-land-m-scripts-here"),
                    aurora_i18n::tr!("ui-land-m-scripts-here-says"),
                ),
                |ui| {
                    if button(ui, p, "code", aurora_i18n::tr!("ui-land-general-script-info"), true).clicked() {
                        s.scripts.open(ui.ctx());
                    }
                },
            );
        }
    });

    // the owners of the objects (LLPanelLandObjects' list), moved here
    // from People
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-owners"));
    if std::mem::take(&mut s.refresh_owners_once)
        && world
            .land
            .sel
            .as_ref()
            .is_some_and(|sel| matches!(sel.owners, crate::world::land::OwnerList::Idle))
    {
        world.land.refresh_owners();
    }
    let owners = super::people::owners_card(ui, p, s, v, world, pics, e.lock);
    if std::mem::take(&mut s.scroll_to_owners) {
        ui.scroll_to_rect(owners, Some(egui::Align::TOP));
    }
}

/// The Sound tab (LLPanelLandAudio, with FIRE-593 / FIRE-29157 for the saved
/// streams) and the Media tab (LLPanelLandMedia).
fn media(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World, pics: &Pictures, streams: &mut Vec<String>) -> bool {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let can_media = !e.lock && v.can(powers::LAND_CHANGE_MEDIA);
    let mut streams_changed = false;
    // FIRE-29157: the region answered with another URL than the one we set
    if let Some((local_id, url)) = s.last_music_url.clone()
        && local_id == parcel.local_id
        && world.land.sel.as_ref().is_some_and(|sel| sel.revision > s.last_music_rev)
    {
        if parcel.music_url != url && !url.is_empty() {
            log::warn!("removing stream from saved streams list because it was rejected by the region: {url}");
            streams.retain(|x| *x != url);
            streams_changed = true;
        }
        s.last_music_url = None;
    }
    let voice_region = v.region_flag(rf::ALLOW_VOICE);
    let w = |ui: &egui::Ui| if e.compact() { ui.available_width() } else { e.control_w };
    group(ui, p, |rows| {
        let says = if voice_region {
            match settings::voice_choice(parcel) {
                0 => aurora_i18n::tr!("ui-land-m-voice-on"),
                1 => aurora_i18n::tr!("ui-land-m-voice-parcel"),
                _ => aurora_i18n::tr!("ui-land-m-voice-off"),
            }
        } else {
            aurora_i18n::tr!("ui-land-sound-enable-voice-controlled-by-estate")
        };
        rows.row(e, Line::of(Setting::Voice, says), |ui| {
            let opts = [
                (aurora_i18n::tr!("ui-land-state-on"), None),
                (aurora_i18n::tr!("ui-land-m-parcel-only"), None),
                (aurora_i18n::tr!("ui-land-state-off"), None),
            ];
            let changed = e.changed.contains(&Setting::Voice);
            if let Some(i) = choice(
                ui,
                p,
                w(ui),
                &opts,
                settings::voice_choice(parcel),
                can_media && voice_region,
                changed,
            ) {
                world.land.update(|u| {
                    let mut f = u.flags;
                    f = super::general::set(f, pf::ALLOW_VOICE_CHAT, i != 2);
                    f = super::general::set(f, pf::USE_ESTATE_VOICE_CHAN, i == 0);
                    u.flags = f;
                });
            }
        });
        let says = if parcel.flags & pf::SOUND_LOCAL != 0 {
            aurora_i18n::tr!("ui-land-m-sound-local-on")
        } else {
            aurora_i18n::tr!("ui-land-m-sound-local-off")
        };
        rows.row(e, Line::of(Setting::SoundLocal, says), |ui| {
            let mut on = parcel.flags & pf::SOUND_LOCAL != 0;
            if switch(ui, p, &mut on, can_media) {
                world.land.update(|u| u.flags = super::general::set(u.flags, pf::SOUND_LOCAL, on));
            }
        });
        let says = match settings::avatar_sounds_choice(parcel) {
            0 => aurora_i18n::tr!("ui-land-m-av-sounds-all"),
            1 => aurora_i18n::tr!("ui-land-m-av-sounds-group"),
            _ => aurora_i18n::tr!("ui-land-m-av-sounds-none"),
        };
        rows.row(e, Line::of(Setting::AvatarSounds, says), |ui| {
            let can_av = !e.lock && v.can(powers::LAND_OPTIONS) && parcel.have_new_parcel_limit_data;
            let opts = [
                (aurora_i18n::tr!("common-everyone"), None),
                (aurora_i18n::tr!("common-group"), None),
                (aurora_i18n::tr!("ui-land-m-no-one"), None),
            ];
            let changed = e.changed.contains(&Setting::AvatarSounds);
            if let Some(i) = choice(ui, p, w(ui), &opts, settings::avatar_sounds_choice(parcel), can_av, changed) {
                // "everyone" implies the group
                world.land.update(|u| {
                    u.any_av_sounds = i == 0;
                    u.group_av_sounds = i <= 1;
                });
            }
        });
    });

    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-music"));
    let mut commit: Option<String> = None;
    group(ui, p, |rows| {
        s.music_url.sync(&parcel.music_url);
        rows.row(e, Line::of(Setting::Music, aurora_i18n::tr!("ui-land-m-music-says")), |ui| {
            let current = s.music_url.text.trim().to_owned();
            if widgets::icon_button(
                ui,
                p,
                "copy-filled",
                aurora_i18n::tr!("ui-land-sound-copy-music-stream-url-to-clipboard"),
                !current.is_empty(),
            ) {
                ui.ctx().copy_text(current.clone());
            }
            let fw = (if e.compact() { ui.available_width() } else { e.control_w } - 40.0).max(120.0);
            let r = editable(ui, can_media, |ui| {
                widgets::text_field(ui, true, &mut s.music_url.text, |b, _| {
                    egui::TextEdit::singleline(b).desired_width(fw).hint_text("http://")
                })
            });
            if let Some(u) = s.music_url.after(&r) {
                commit = Some(u);
            }
        });
        rows.below(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-saved-streams")).size(12.0).color(p.muted));
                let mut remove = None;
                for url in streams.iter() {
                    let name = super::overview::stream_host(url);
                    let label = if name.is_empty() { url.as_str() } else { name };
                    let lit = parcel.music_url == *url;
                    let r = editable(ui, can_media, |ui| widgets::filter_pill(ui, p, "music", label, lit)).on_hover_text(url);
                    if r.clicked() && !lit {
                        commit = Some(url.clone());
                    }
                    if r.secondary_clicked() || (r.hovered() && ui.input(|i| i.key_pressed(egui::Key::Delete))) {
                        remove = Some(url.clone());
                    }
                }
                if let Some(url) = remove {
                    streams.retain(|x| *x != url);
                    streams_changed = true;
                }
                let current = s.music_url.text.trim().to_owned();
                let can_save = can_media && !current.is_empty() && !streams.contains(&current);
                if editable(ui, can_save, |ui| {
                    widgets::action_button(
                        ui,
                        p,
                        "plus",
                        aurora_i18n::tr!("ui-land-m-save-stream"),
                        widgets::ActionKind::Flat,
                        vec2(0.0, 26.0),
                    )
                })
                .on_hover_text(aurora_i18n::tr!("ui-land-sound-add-the-music-stream-url-to-the-saved-streams"))
                .clicked()
                {
                    streams.push(current);
                    streams_changed = true;
                }
                let current = s.music_url.text.trim().to_owned();
                if streams.contains(&current)
                    && editable(ui, can_media, |ui| {
                        widgets::action_button(
                            ui,
                            p,
                            "minus",
                            aurora_i18n::tr!("ui-land-m-forget-stream"),
                            widgets::ActionKind::Flat,
                            vec2(0.0, 26.0),
                        )
                    })
                    .on_hover_text(aurora_i18n::tr!("ui-land-sound-remove-the-music-stream-url-from-the-saved-stream"))
                    .clicked()
                {
                    let no_http = current.strip_prefix("http://").unwrap_or("").to_owned();
                    streams.retain(|x| *x != current && !(!x.contains("://") && *x == no_http));
                    streams_changed = true;
                }
            });
        });
    });
    if let Some(u) = commit {
        let music = super::sound::normalize_url(&u);
        s.music_url.base = music.clone();
        s.music_url.text = music.clone();
        world.land.update(|u| u.music_url = music.clone());
        s.last_music_url = Some((parcel.local_id, music));
        s.last_music_rev = world.land.sel.as_ref().map_or(0, |sel| sel.revision);
    }

    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-media"));
    let wdg = super::media::widget(&parcel.media.mime);
    let allow_resize = wdg.is_some_and(|w| w.3);
    let allow_loop = wdg.is_some_and(|w| w.4);
    group(ui, p, |rows| {
        let says = if parcel.media_url.is_empty() {
            aurora_i18n::tr!("ui-land-m-media-none").to_owned()
        } else {
            parcel.media_url.clone()
        };
        rows.row(e, Line::of(Setting::MediaUrl, &says), |ui| {
            if button(ui, p, "", aurora_i18n::tr!("common-choose"), can_media).clicked() {
                world.land.media_type = None;
                s.dialog = Some(Dialog::MediaUrl(parcel.media_url.clone()));
            }
        });
        s.media_desc.sync(&parcel.media.desc);
        rows.row(
            e,
            Line::of(
                Setting::MediaDesc,
                aurora_i18n::tr!("ui-land-media-text-displayed-beside-the-play-load-button"),
            ),
            |ui| {
                let fw = if e.compact() { ui.available_width() } else { e.control_w };
                let r = editable(ui, can_media, |ui| {
                    widgets::text_field(ui, true, &mut s.media_desc.text, |b, _| {
                        egui::TextEdit::singleline(b).desired_width(fw)
                    })
                });
                if let Some(d) = s.media_desc.after(&r) {
                    world.land.update(|u| u.media_desc = d);
                }
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::MediaType,
                aurora_i18n::tr!("ui-land-media-specify-whether-the-url-points-to-a-movie-web"),
            ),
            |ui| {
                editable(ui, can_media, |ui| {
                    egui::ComboBox::from_id_salt("land_media_type_aurora")
                        .selected_text(wdg.map_or("", |w| w.1))
                        .width(if e.compact() { 200.0 } else { e.control_w - 8.0 })
                        .show_ui(ui, |ui| {
                            for (key, label, default_type, _, _) in super::media::widgets() {
                                if ui.selectable_label(wdg.is_some_and(|w| w.0 == key), label).clicked() && wdg.is_none_or(|w| w.0 != key) {
                                    // onCommitType: the widget's default type
                                    world.land.update(|u| u.media_type = default_type.to_owned());
                                }
                            }
                        });
                });
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::MediaTexture,
                aurora_i18n::tr!("ui-land-media-objects-using-this-texture-show-the-movie-or-web"),
            ),
            |ui| {
                let id = parcel.media.media_id;
                if button(ui, p, "photo-filled", aurora_i18n::tr!("common-choose"), can_media).clicked() {
                    s.texture_snapshot = false;
                    s.texture.open_copy_transfer(aurora_i18n::tr!("ui-land-media-media-texture"), id);
                }
                let (rect, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                thumb(ui, p, s, pics, id, rect);
                s.texture.drop_target_slot_copy_transfer(ui, rect, can_media, 0);
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::MediaScale,
                aurora_i18n::tr!("ui-land-media-selecting-this-option-automatically-scales-the-content-of-this"),
            ),
            |ui| {
                let mut on = parcel.media.auto_scale;
                if switch(ui, p, &mut on, can_media) {
                    world.land.update(|u| u.media_auto_scale = on);
                }
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::MediaSize,
                aurora_i18n::tr!("ui-land-media-web-media-size-leave-0-for-the-default"),
            ),
            |ui| {
                // disallowed sizes show 0 (findAllowResize)
                let (mut width, mut height) = if allow_resize {
                    (parcel.media.width, parcel.media.height)
                } else {
                    (0, 0)
                };
                let (rh, rw) = editable(ui, can_media && allow_resize, |ui| {
                    let rh = ui.add(
                        egui::DragValue::new(&mut height)
                            .custom_parser(aurora_i18n::parse_number)
                            .range(0..=1024),
                    );
                    ui.label(RichText::new("×").size(12.0).color(p.muted));
                    let rw = ui.add(
                        egui::DragValue::new(&mut width)
                            .custom_parser(aurora_i18n::parse_number)
                            .range(0..=1024),
                    );
                    (rh, rw)
                });
                let done = |r: &egui::Response| (r.changed() && !r.dragged()) || r.drag_stopped();
                if done(&rw) || done(&rh) {
                    world.land.update(|u| {
                        u.media_width = width;
                        u.media_height = height;
                    });
                }
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::MediaLoop,
                aurora_i18n::tr!("ui-land-media-loop-media-when-playback-ends-it-starts-again"),
            ),
            |ui| {
                // DEV-10042: no looping for static types
                let mut on = allow_loop && parcel.media.looping;
                if switch(ui, p, &mut on, can_media && allow_loop) {
                    world.land.update(|u| u.media_loop = on);
                }
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::Moap,
                aurora_i18n::tr!("ui-land-sound-media-on-prims-outside-a-parcel-must-not-auto"),
            ),
            |ui| {
                let mut on = parcel.media.obscure_moap;
                if switch(ui, p, &mut on, can_media) {
                    world.land.update(|u| u.obscure_moap = on);
                }
            },
        );
    });
    streams_changed
}

fn experiences(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World) {
    let p = e.p;
    // LLPanelLandExperiences::refreshPanel: read only without GP_LAND_OPTIONS
    let can = !e.lock && e.v.can(powers::LAND_OPTIONS);
    let (allowed, blocked) = world.land.sel.as_ref().map_or((Vec::new(), Vec::new()), |s| {
        (s.allowed_experiences.clone(), s.blocked_experiences.clone())
    });
    ui.horizontal_wrapped(|ui| {
        widgets::glyph(ui, "info-circle-filled", p.muted, 13.0);
        ui.label(RichText::new(aurora_i18n::tr!("ui-land-m-xp-info")).size(12.5).color(p.muted));
    });
    ui.add_space(10.0);
    for (kind, list, caption, add, help) in [
        (
            AL_ALLOW_EXPERIENCE,
            &allowed,
            aurora_i18n::tr!("ui-land-m-cap-xp-allowed"),
            aurora_i18n::tr!("ui-land-m-xp-allow"),
            aurora_i18n::tr!("ui-land-experiences-only-experiences-defined-for-the-parcel-are-allowed-allowed"),
        ),
        (
            AL_BLOCK_EXPERIENCE,
            &blocked,
            aurora_i18n::tr!("ui-land-m-cap-xp-blocked"),
            aurora_i18n::tr!("ui-land-m-xp-block"),
            aurora_i18n::tr!("ui-land-experiences-any-resident-experience-can-be-blocked-blocked-experiences-cannot"),
        ),
    ] {
        heading_caption(ui, p, caption);
        let mut remove = None;
        group(ui, p, |rows| {
            let count = aurora_i18n::tr!(
                "status-parcel-max-experience-list-max",
                value0 = list.len().to_string(),
                PARCEL_MAX_EXPERIENCE_LIST = aurora_net::land::PARCEL_MAX_EXPERIENCE_LIST.to_string()
            );
            rows.row(e, Line::plain("flask-filled", &count, help), |ui| {
                if button(ui, p, "plus", add, super::experiences::can_add(can, list.len())).clicked() {
                    // LLPanelExperienceListEditor::onAdd: the experience picker
                    super::experiences::open_picker(s, world, kind);
                }
            });
            for id in list {
                let name = world
                    .land
                    .experience_name(id)
                    .unwrap_or_else(|| aurora_i18n::tr!("common-loading").into());
                rows.row(e, Line::plain("flask-filled", &name, ""), |ui| {
                    if button(ui, p, "", aurora_i18n::tr!("ui-land-m-remove"), can).clicked() {
                        remove = Some(*id);
                    }
                    // the list's "Profile" button: the experience profile
                    if button(ui, p, "", aurora_i18n::tr!("common-profile-2"), true).clicked() {
                        world.experiences.open_profile(*id);
                    }
                });
            }
        });
        if let Some(id) = remove {
            super::experiences::remove_experience(world, kind, id);
        }
    }
}

fn environment(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let env = world.land.sel.as_ref().map(|s| s.env.clone()).unwrap_or_default();
    let unavailable = super::environment::unavailable(v, &env);
    let summary = match &env {
        EnvState::Ready(e) => Some(e.clone()),
        _ => None,
    };
    // canEdit: LLEnvironment::canAgentUpdateParcelEnvironment and the estate's permission
    let can_edit = !e.lock && unavailable.is_none() && v.owns(powers::LAND_ALLOW_ENVIRONMENT) && parcel.region_allow_env_override;
    let can_enable = can_edit && summary.as_ref().is_some_and(|e| e.has_day);
    let loading = matches!(env, EnvState::Loading);
    let current = super::manage::environment_choice(&env);
    let tiles = [
        (
            "world-filled",
            aurora_i18n::tr!("ui-land-manage-env-region"),
            aurora_i18n::tr!("ui-land-m-env-region-sub"),
        ),
        (
            "sun-filled",
            aurora_i18n::tr!("ui-land-manage-env-inventory"),
            aurora_i18n::tr!("ui-land-m-env-inventory-sub"),
        ),
        (
            "pencil-filled",
            aurora_i18n::tr!("ui-land-manage-env-custom"),
            aurora_i18n::tr!("ui-land-m-env-custom-sub"),
        ),
    ];
    let width = ui.available_width();
    let stacked = e.compact();
    let tile_w = if stacked { width } else { (width - 20.0) / 3.0 };
    let tile_h = tiles
        .iter()
        .map(|(_, title, sub)| super::manage::tile_height(ui, p, tile_w, title, sub, stacked))
        .fold(0.0, f32::max);
    let top = ui.cursor().min;
    for (i, (icon, title, sub)) in tiles.iter().enumerate() {
        let rect = if stacked {
            Rect::from_min_size(top + vec2(0.0, i as f32 * (tile_h + 8.0)), vec2(tile_w, tile_h))
        } else {
            Rect::from_min_size(top + vec2(i as f32 * (tile_w + 10.0), 0.0), vec2(tile_w, tile_h))
        };
        if tile(
            ui,
            p,
            rect,
            icon,
            title,
            sub,
            current == i && i < 2,
            can_edit && !loading,
            false,
            stacked,
        ) {
            match i {
                // onBtnDefault: "Use region settings" = resetParcel, confirmed
                0 if current != 0 && can_enable => s.dialog = Some(Dialog::Confirm(Confirm::ResetEnvironment)),
                // onBtnSelect: the settings picker for the whole day
                1 => {
                    s.dialog = Some(Dialog::EnvironmentPicker(super::dialogs::EnvironmentPicker {
                        track: None,
                        filter: String::new(),
                        selected: None,
                    }));
                }
                // onBtnEdit: the day cycle editor on the parcel's day
                2 => s.custom_day = true,
                _ => {}
            }
        }
    }
    let h = if stacked { 3.0 * tile_h + 16.0 } else { tile_h };
    ui.allocate_rect(Rect::from_min_size(top, vec2(width, h)), Sense::hover());
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        widgets::glyph(ui, "info-circle-filled", p.muted, 13.0);
        let text = match unavailable {
            Some(reason) => reason,
            None if loading => aurora_i18n::tr!("common-loading"),
            None => aurora_i18n::tr!("ui-land-m-env-info"),
        };
        ui.label(RichText::new(text).size(12.5).color(p.muted));
    });
    ui.add_space(super::overview::GAP);
    if unavailable.is_some() {
        return;
    }
    let Some(summary) = summary.filter(|s| s.has_day) else {
        return;
    };
    // the day: staged, sent on "Save" (commitDayLenOffsetChanges)
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-day"));
    let (mut length_h, mut offset_h) = s.env_drag.unwrap_or(e.day);
    let real_day = super::environment::day_hours(Some(&summary), None);
    let mut dragging = false;
    let mut changed = false;
    group(ui, p, |rows| {
        rows.row(
            e,
            Line::of(Setting::DayCycle, aurora_i18n::tr!("ui-land-environment-day-length-hours")).tall(),
            |ui| {
                let r = editable(ui, can_enable, |ui| {
                    ui.add(
                        egui::Slider::new(&mut length_h, 4.0..=168.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.5)
                            .fixed_decimals(1)
                            .suffix(" h"),
                    )
                });
                dragging |= r.dragged() || r.has_focus();
                changed |= r.changed();
                let r = editable(ui, can_enable, |ui| {
                    ui.add(
                        egui::Slider::new(&mut offset_h, -11.5..=12.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .step_by(0.5)
                            .fixed_decimals(1)
                            .suffix(" h"),
                    )
                    .on_hover_text(aurora_i18n::tr!("ui-land-environment-time-offset-hours"))
                });
                dragging |= r.dragged() || r.has_focus();
                changed |= r.changed();
            },
        );
        let shown = crate::world::land::EnvSummary {
            day_length: (length_h * 3600.0) as i64,
            day_offset: {
                let o = (offset_h * 3600.0) as i64;
                if o <= 0 { o + 86400 } else { o }
            },
            ..summary.clone()
        };
        // udpateApparentTimeOfDay
        if let Some((h, m, pct)) = shown.apparent_time(v.now) {
            let text = format!("{h}:{m:02} ({pct}%)");
            rows.row(
                e,
                Line::plain("clock-filled", aurora_i18n::tr!("ui-land-manage-apparent-time"), ""),
                |ui| {
                    ui.label(semibold(ui, &text, 13.0, p.ink));
                },
            );
        }
        // the tracks: skies 4 to 2 at their altitude, the ground and the
        // water; each takes a settings item (onPickerCommitted, at once)
        for (track, label) in (2..=4)
            .rev()
            .map(|sky| {
                let alt = summary.altitudes[(sky - 1) as usize];
                (
                    sky,
                    aurora_i18n::tr!(
                        "ui-land-environment-sky-m",
                        sky = sky.to_string(),
                        alt = aurora_i18n::number_text(&format!("{alt:.0}"))
                    ),
                )
            })
            .chain([
                (1, aurora_i18n::tr!("ui-land-environment-ground").to_owned()),
                (0, aurora_i18n::tr!("common-water").to_owned()),
            ])
        {
            let says = summary.track_name(track);
            rows.row(e, Line::plain("droplet-filled", &label, &says), |ui| {
                if button(ui, p, "", aurora_i18n::tr!("ui-land-manage-choose"), can_edit && !loading).clicked() {
                    s.dialog = Some(Dialog::EnvironmentPicker(super::dialogs::EnvironmentPicker {
                        track: Some(track),
                        filter: String::new(),
                        selected: None,
                    }));
                }
            });
        }
    });
    if dragging || changed {
        s.env_drag = Some((length_h, offset_h));
    }
    if !dragging
        && let Some(d) = s.env_drag.take()
        && let Some(stage) = world.land.capture.as_mut()
    {
        stage.set_day(real_day, d);
    }
}

fn ownership(ui: &mut egui::Ui, e: &Env, s: &mut LandUi, world: &mut World) {
    let p = e.p;
    let v = e.v;
    let parcel = e.parcel;
    let agent = v.agent;
    let is_public = parcel.owner_id.is_nil();
    let is_leased = parcel.status == OS_LEASED;
    let region_owner = v.region.as_ref().is_some_and(|r| r.owner == agent);
    let estate_manager = v.region.as_ref().is_some_and(|r| r.estate_manager);
    let owner = if is_public {
        aurora_i18n::tr!("status-none").to_owned()
    } else if parcel.is_group_owned {
        e.group.to_owned()
    } else {
        world.social.want_name(parcel.owner_id);
        world.social.name_in(crate::world::names::NameScope::Roster, &parcel.owner_id)
    };
    let claimed = if is_public {
        String::new()
    } else {
        super::claim_date(parcel.claim_date as i64)
    };
    let caption = if claimed.is_empty() {
        aurora_i18n::tr!("ui-land-m-cap-owner-only", owner = owner)
    } else {
        aurora_i18n::tr!("ui-land-m-cap-owner", owner = owner, date = claimed)
    };
    heading_caption(ui, p, &caption);
    // deeding: our land with a group we are in; doing it needs GP_LAND_DEED
    let enable_deed = !e.lock && parcel.owner_id == agent && !parcel.group_id.is_nil() && v.rights().in_group(&parcel.group_id);
    let allow_deed = parcel.flags & pf::ALLOW_DEED_TO_GROUP != 0;
    group(ui, p, |rows| {
        rows.row(
            e,
            Line::of(
                Setting::AllowDeed,
                aurora_i18n::tr!("ui-land-general-a-group-officer-can-deed-this-land-to-the"),
            ),
            |ui| {
                let mut on = allow_deed;
                if switch(ui, p, &mut on, enable_deed) {
                    world
                        .land
                        .update(|u| u.flags = super::general::set(u.flags, pf::ALLOW_DEED_TO_GROUP, on));
                }
            },
        );
        rows.row(
            e,
            Line::of(
                Setting::Contribute,
                aurora_i18n::tr!("ui-land-general-when-land-is-deeded-to-a-group-the-previous"),
            ),
            |ui| {
                let mut on = parcel.flags & pf::CONTRIBUTE_WITH_DEED != 0;
                if switch(ui, p, &mut on, enable_deed && allow_deed) {
                    world
                        .land
                        .update(|u| u.flags = super::general::set(u.flags, pf::CONTRIBUTE_WITH_DEED, on));
                }
            },
        );
    });

    // sale
    heading_caption(ui, p, aurora_i18n::tr!("ui-land-m-cap-sell"));
    let region_xfer = !v.region_flag(rf::BLOCK_LAND_RESELL);
    let estate_sellable = parcel.auction_id == 0 && estate_manager && v.region.as_ref().is_some_and(|r| parcel.owner_id == r.owner);
    let owner_sellable = region_xfer && parcel.auction_id == 0 && v.can(powers::LAND_SET_SALE_INFO);
    let can_be_sold = !e.lock && (owner_sellable || estate_sellable);
    let for_sale = parcel.flags & pf::FOR_SALE != 0;
    group(ui, p, |rows| {
        let mut says = Setting::Sale.words(parcel, &e.now);
        if for_sale {
            says.push_str(" · ");
            says.push_str(if parcel.flags & pf::SELL_PARCEL_OBJECTS != 0 {
                aurora_i18n::tr!("ui-land-general-objects-included-in-sale")
            } else {
                aurora_i18n::tr!("ui-land-general-objects-not-included-in-sale")
            });
        }
        if !is_public && !is_leased && parcel.owner_id == agent {
            says.push_str(" · ");
            says.push_str(aurora_i18n::tr!(
                "ui-land-general-you-must-approve-your-purchase-before-editing-this-land"
            ));
        } else if !is_public && parcel.auction_id != 0 {
            says.push_str(" · ");
            says.push_str(&aurora_i18n::tr!(
                "ui-land-general-auction-id",
                value0 = parcel.auction_id.to_string()
            ));
        }
        rows.row(e, Line::of(Setting::Sale, &says), |ui| {
            let mut on = for_sale;
            if switch(ui, p, &mut on, can_be_sold) {
                if on {
                    // LLFloaterSellLand: price, buyer, objects; staged on OK
                    s.dialog = Some(Dialog::Sell(SellForm::new(parcel)));
                } else {
                    // onClickStopSellLand
                    world.land.update(|u| {
                        u.flags &= !pf::FOR_SALE;
                        u.sale_price = 0;
                        u.auth_buyer = Uuid::nil();
                    });
                }
            }
            if for_sale && button(ui, p, "pencil-filled", aurora_i18n::tr!("ui-land-m-edit-sale"), can_be_sold).clicked() {
                s.dialog = Some(Dialog::Sell(SellForm::new(parcel)));
            }
        });
        // onClickBuyLand(true): for the active group, with its power
        let active = world.groups.active;
        let buy_group = !active.is_nil() && crate::world::land::can_agent_buy(parcel, &v.rights(), Some(active), true);
        if buy_group {
            rows.row(
                e,
                Line::plain(
                    "users-group",
                    aurora_i18n::tr!("ui-land-general-buy-for-group"),
                    aurora_i18n::tr!("ui-land-m-buy-group-says"),
                ),
                |ui| {
                    if button(ui, p, "", aurora_i18n::tr!("ui-land-general-buy-for-group"), true).clicked() {
                        world.land.request_buy(true);
                    }
                },
            );
        }
        if region_owner {
            // reclaimParcel: the region owner takes back someone's parcel
            rows.row(
                e,
                Line::plain(
                    "arrow-back-up",
                    aurora_i18n::tr!("ui-land-general-reclaim-land"),
                    aurora_i18n::tr!("ui-land-m-reclaim-says"),
                ),
                |ui| {
                    if button(
                        ui,
                        p,
                        "",
                        aurora_i18n::tr!("ui-land-general-reclaim-land"),
                        !is_public && parcel.owner_id != agent,
                    )
                    .clicked()
                    {
                        world
                            .land
                            .parcel_command(|handle, local_id| aurora_net::land::LandCommand::Reclaim { handle, local_id });
                    }
                },
            );
        }
    });

    // what cannot be undone: deed and abandon, the land's name typed first
    let can_deed = !e.lock
        && allow_deed
        && !parcel.group_id.is_nil()
        && v.rights().has_power(&parcel.group_id, powers::LAND_DEED)
        && !parcel.is_group_owned;
    let release =
        !e.lock && (v.owns(powers::LAND_RELEASE) || (estate_manager && v.region.as_ref().is_some_and(|r| parcel.owner_id != r.owner)));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(2.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        widgets::glyph(ui, "alert-triangle-filled", p.danger, 12.0);
        let g = caps_galley(ui, aurora_i18n::tr!("ui-land-m-cap-cannot-undo"), 10.5, p.danger);
        let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
        ui.painter().galley(r.min, g, p.danger);
    });
    ui.add_space(8.0);
    let width = ui.available_width();
    let top = ui.cursor().min;
    let face = ui.painter().add(egui::Shape::Noop);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(top, vec2(width, 10_000.0)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.spacing_mut().item_spacing.y = 0.0;
    let mut rows = super::manage::rows(&mut child);
    let line = Line {
        icon: "alert-triangle-filled",
        name: aurora_i18n::tr!("ui-land-m-deed-abandon"),
        says: aurora_i18n::tr!("ui-land-m-deed-abandon-says"),
        setting: None,
        tall: false,
        danger: true,
    };
    rows.row(e, line, |ui| {
        if widgets::action_button_if(
            ui,
            p,
            "",
            aurora_i18n::tr!("common-abandon-land"),
            widgets::ActionKind::SoftDanger,
            vec2(0.0, 30.0),
            release,
        )
        .clicked()
        {
            s.dialog = Some(Dialog::Typed {
                action: Confirm::Release,
                typed: String::new(),
            });
        }
        if widgets::action_button_if(
            ui,
            p,
            "",
            aurora_i18n::tr!("common-deed"),
            widgets::ActionKind::SoftDanger,
            vec2(0.0, 30.0),
            can_deed,
        )
        .on_hover_text(aurora_i18n::tr!("ui-land-general-you-can-only-deed-land-if-you-have-an"))
        .clicked()
        {
            s.dialog = Some(Dialog::Typed {
                action: Confirm::Deed,
                typed: String::new(),
            });
        }
    });
    let rect = Rect::from_min_size(top, vec2(width, child.min_rect().height()));
    let radius = ui.visuals().window_corner_radius;
    ui.painter().set(
        face,
        egui::Shape::Vec(vec![
            egui::Shape::rect_filled(rect, radius, p.danger.gamma_multiply(0.12)),
            egui::Shape::rect_stroke(rect, radius, Stroke::new(1.0, p.danger.gamma_multiply(0.7)), StrokeKind::Inside),
        ]),
    );
    ui.allocate_rect(rect, Sense::hover());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_read_as_a_sentence() {
        let and = aurora_i18n::tr!("ui-land-m-list-and");
        let sep = aurora_i18n::tr!("ui-land-m-list-sep");
        assert_eq!(listed(&["fly"]), "fly");
        assert_eq!(listed(&["fly", "build"]), format!("fly{and}build"));
        assert_eq!(listed(&["a", "b", "c"]), format!("a{sep}b{and}c"));
    }

    #[test]
    fn the_recommended_auto_return_is_a_quick_pick() {
        assert!(RETURN_PICKS.contains(&RETURN_RECOMMENDED));
    }
}
