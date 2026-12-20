// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbuyland.cpp, newview/llfloaterbuyland.h,
//   newview/llfloaterland.cpp, newview/llfloaterreporter.cpp,
//   newview/llfloaterreporter.h, llinventory/llparcel.cpp,
//   llinventory/llparcel.h, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, teleport to landing
//     point)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Overview" of the Aurora About Land (`aurora.rs`): what anyone wants to
//! know of a parcel before its settings, in the cards of the mockup's
//! round 19. At the left the parcel's picture with its description, and
//! the estate covenant of LLPanelLandCovenant (an excerpt, read in full in
//! a window of its own); at the right "Who can" and "On this land", then
//! the owner and the facts of the General tab (area, traffic, objects,
//! sale, rating, type, claim date, search, music and media, parcel UUID).
//! Under them the actions of Firestorm's floater that are not settings:
//! the map, the SLurl, a landmark, home, for visitors the passes and the
//! purchase, and in "…" the teleport to the landing point (FIRE-10043),
//! the report and the script info.
//!
//! "Who can" follows the rules of the navigation bar's parcel icons
//! (`ui/parcel_icons.rs`, LLViewerParcelMgr::allowAgent*) for what the
//! region overrides, with the parcel's own three states (everyone, group,
//! the owner) of LLPanelLandOptions where it has them. Each state has its
//! own shape and badge and is written under it: the colour is never the
//! only cue.

use super::aurora::{Pictures, Size, caps_galley, cover_uv, semibold};
use super::dialogs::{Confirm, Reading};
use super::{Dialog, LandUi, View};
use crate::theme::Palette;
use crate::ui::sheet::icon_at;
use crate::ui::{menu, widgets};
use crate::world::World;
use crate::world::land::{PrimRoom, PrimUsage, can_agent_buy, powers};
use aurora_net::land::OS_LEASE_PENDING;
use aurora_net::{ParcelInfo, parcel_flags as pf, region_flags as rf};
use egui::{Color32, CornerRadius, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use glam::Vec3;
use std::sync::Arc;
use uuid::Uuid;

/// How far a permission of visitors goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    Everyone,
    Group,
    /// The owner (and the group's members with the power) alone.
    Owner,
    /// Nobody: the region stops it.
    Nobody,
}

impl Reach {
    fn word(self) -> &'static str {
        match self {
            Reach::Everyone => aurora_i18n::tr!("ui-land-who-everyone"),
            Reach::Group => aurora_i18n::tr!("ui-land-who-group"),
            Reach::Owner => aurora_i18n::tr!("ui-land-who-owner-only"),
            Reach::Nobody => aurora_i18n::tr!("ui-land-who-nobody"),
        }
    }

    fn badge(self) -> &'static str {
        match self {
            Reach::Everyone => "world-filled",
            Reach::Group => "users-group",
            Reach::Owner | Reach::Nobody => "lock-filled",
        }
    }
}

/// One permission of "Who can": what it is and who may.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Who {
    pub icon: &'static str,
    pub label: &'static str,
    pub reach: Reach,
    pub tip: &'static str,
}

/// Everyone (`all`), the parcel's group (`group`) or its owner: the two
/// columns of the Options tab.
fn reach(all: bool, group: bool) -> Reach {
    if all {
        Reach::Everyone
    } else if group {
        Reach::Group
    } else {
        Reach::Owner
    }
}

/// "Who can", in the mockup's order: fly, build, bring objects, run
/// scripts, edit the terrain.
pub(super) fn who_can(parcel: &ParcelInfo, region_flags: u32) -> [Who; 5] {
    let f = |b: u32| parcel.flags & b != 0;
    let region = |b: u32| region_flags & b != 0;

    let fly = if region(rf::BLOCK_FLY) {
        Reach::Nobody
    } else {
        reach(f(pf::ALLOW_FLY), false)
    };
    let build = reach(f(pf::CREATE_OBJECTS), f(pf::CREATE_GROUP_OBJECTS));
    let entry = reach(f(pf::ALLOW_ALL_OBJECT_ENTRY), f(pf::ALLOW_GROUP_OBJECT_ENTRY));
    // the region can stop every script whatever the parcel says
    let stopped = region(rf::SKIP_SCRIPTS) || region(rf::ESTATE_SKIP_SCRIPTS);
    let scripts = if stopped {
        Reach::Nobody
    } else {
        reach(f(pf::ALLOW_OTHER_SCRIPTS), f(pf::ALLOW_GROUP_SCRIPTS))
    };
    let terrain = if region(rf::BLOCK_TERRAFORM) {
        Reach::Nobody
    } else {
        reach(f(pf::ALLOW_TERRAFORM), false)
    };
    [
        Who {
            icon: "plane-tilt-filled",
            label: aurora_i18n::tr!("ui-land-overview-fly"),
            reach: fly,
            tip: match fly {
                Reach::Everyone => aurora_i18n::tr!("ui-parcel-icons-flight-allowed"),
                Reach::Nobody => aurora_i18n::tr!("ui-parcel-icons-flight-disabled-in-this-region-you-cannot-fly-here"),
                _ => aurora_i18n::tr!("ui-parcel-icons-flight-disabled-on-this-parcel-you-cannot-fly-here"),
            },
        },
        Who {
            icon: "box",
            label: aurora_i18n::tr!("ui-land-overview-build"),
            reach: build,
            tip: match build {
                Reach::Everyone => aurora_i18n::tr!("ui-parcel-icons-building-allowed-for-everyone-you-can-create-and-rez"),
                Reach::Group => aurora_i18n::tr!("ui-parcel-icons-building-restricted-to-the-parcel-group-you-cannot-create"),
                _ => aurora_i18n::tr!("ui-parcel-icons-building-prohibited-you-cannot-create-or-rez-objects-here"),
            },
        },
        Who {
            icon: "package-import",
            label: aurora_i18n::tr!("ui-land-who-bring-objects"),
            reach: entry,
            tip: match entry {
                Reach::Everyone => aurora_i18n::tr!("ui-land-options-when-checked-residents-can-move-their-objects-from-other"),
                Reach::Group => aurora_i18n::tr!("ui-land-options-when-checked-parcel-group-members-can-move-their-objects"),
                _ => aurora_i18n::tr!("ui-land-overview-no-object-entry-tip"),
            },
        },
        Who {
            icon: "code",
            label: aurora_i18n::tr!("ui-land-who-run-scripts"),
            reach: scripts,
            tip: if region(rf::ESTATE_SKIP_SCRIPTS) {
                aurora_i18n::tr!("ui-parcel-icons-an-administrator-has-temporarily-stopped-scripts-in-this-region")
            } else if region(rf::SKIP_SCRIPTS) {
                aurora_i18n::tr!("ui-parcel-icons-no-scripts-are-running-in-this-region")
            } else if scripts == Reach::Everyone {
                aurora_i18n::tr!("ui-parcel-icons-scripts-allowed")
            } else if scripts == Reach::Group {
                aurora_i18n::tr!("ui-parcel-icons-visitor-scripts-disabled-only-the-land-owner-s-and")
            } else {
                aurora_i18n::tr!("ui-parcel-icons-visitor-scripts-disabled-only-the-land-owner-s-scripts")
            },
        },
        Who {
            icon: "mountain-filled",
            label: aurora_i18n::tr!("ui-land-who-edit-terrain"),
            reach: terrain,
            tip: match terrain {
                Reach::Everyone => aurora_i18n::tr!("ui-land-who-terrain-everyone-tip"),
                Reach::Nobody => aurora_i18n::tr!("ui-land-who-terrain-region-tip"),
                _ => aurora_i18n::tr!("ui-land-who-terrain-owner-tip"),
            },
        },
    ]
}

/// One switch of "On this land": damage, pushing, voice.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Toggle {
    pub icon: &'static str,
    pub label: &'static str,
    pub on: bool,
    pub tip: &'static str,
}

/// "On this land": whether one can be hurt, pushed and heard here.
pub(super) fn on_this_land(parcel: &ParcelInfo, region_flags: u32) -> [Toggle; 3] {
    let f = |b: u32| parcel.flags & b != 0;
    let region = |b: u32| region_flags & b != 0;
    let damage = region(rf::ALLOW_DAMAGE) || f(pf::ALLOW_DAMAGE);
    let push = !region(rf::RESTRICT_PUSHOBJECT) && !f(pf::RESTRICT_PUSHOBJECT) && !parcel.region_push_override;
    let voice = region(rf::ALLOW_VOICE) && f(pf::ALLOW_VOICE_CHAT);
    [
        Toggle {
            icon: "heart-filled",
            label: aurora_i18n::tr!("ui-land-overview-damage"),
            on: damage,
            tip: if damage {
                aurora_i18n::tr!("ui-land-overview-damage-tip")
            } else {
                aurora_i18n::tr!("ui-parcel-icons-safe-zone-no-damage")
            },
        },
        Toggle {
            icon: "hand-stop",
            label: aurora_i18n::tr!("ui-land-overview-push"),
            on: push,
            tip: if push {
                aurora_i18n::tr!("ui-parcel-icons-pushing-allowed-other-people-s-scripts-can-push-you")
            } else {
                aurora_i18n::tr!("ui-parcel-icons-pushing-restricted-only-the-landowner-can-push-others")
            },
        },
        Toggle {
            icon: "microphone-filled",
            label: aurora_i18n::tr!("ui-land-overview-voice"),
            on: voice,
            tip: if voice {
                aurora_i18n::tr!("ui-parcel-icons-voice-allowed")
            } else if !region(rf::ALLOW_VOICE) {
                aurora_i18n::tr!("ui-parcel-icons-voice-disabled-in-this-region-you-will-not-hear")
            } else {
                aurora_i18n::tr!("ui-parcel-icons-voice-disabled-on-this-parcel-you-will-not-hear")
            },
        },
    ]
}

/// Who may come, as the Access tab's checkboxes say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Everyone,
    GroupAndList,
    ListOnly,
}

/// LLPanelLandAccess::refresh: public unless the estate lets the parcel
/// restrict it and the parcel uses its access list.
pub(super) fn access(parcel: &ParcelInfo) -> Access {
    let override_ok = parcel.region_allow_access_override;
    if !override_ok || parcel.flags & pf::USE_ACCESS_LIST == 0 {
        Access::Everyone
    } else if parcel.flags & pf::USE_ACCESS_GROUP != 0 {
        Access::GroupAndList
    } else {
        Access::ListOnly
    }
}

fn access_words(a: Access) -> &'static str {
    match a {
        Access::Everyone => aurora_i18n::tr!("ui-land-who-comes-anyone"),
        Access::GroupAndList => aurora_i18n::tr!("ui-land-who-comes-group-and-list"),
        Access::ListOnly => aurora_i18n::tr!("ui-land-who-comes-list-only"),
    }
}

/// Teleport routing (LLParcel::ELandingType) and the landing point.
pub(super) fn arrival(parcel: &ParcelInfo) -> String {
    let lp = parcel.user_location;
    match parcel.landing_type {
        0 => aurora_i18n::tr!("ui-land-overview-arrival-blocked").to_owned(),
        1 if lp != Vec3::ZERO => aurora_i18n::tr!("ui-land-overview-arrival-fixed-at", position = position(lp)),
        1 => aurora_i18n::tr!("ui-land-overview-arrival-fixed").to_owned(),
        _ => aurora_i18n::tr!("ui-land-overview-arrival-anywhere").to_owned(),
    }
}

/// "x, y, z" rounded, as Firestorm writes a position in a region.
pub(super) fn position(v: Vec3) -> String {
    format!("{}, {}, {}", v.x.round() as i64, v.y.round() as i64, v.z.round() as i64)
}

/// The place the parcel stands for: its landing point, else the middle of
/// its bounding box on the ground (`ground` gives the terrain height).
pub(super) fn place_point(parcel: &ParcelInfo, ground: impl Fn(f32, f32) -> f32) -> Vec3 {
    if parcel.user_location != Vec3::ZERO {
        return parcel.user_location;
    }
    let c = (parcel.aabb_min + parcel.aabb_max) * 0.5;
    Vec3::new(c.x, c.y, ground(c.x, c.y))
}

/// A stream's address without its scheme nor the closing slash.
pub(super) fn stream_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.strip_suffix('/').unwrap_or(rest)
}

/// "Mar 12, 2025" in SLT, the date of a time stamp without its hour.
pub(crate) fn day(secs: i64) -> String {
    let (y, m, d, ..) = super::slt_parts(secs);
    aurora_i18n::tr!(
        "ui-land-overview-date",
        day = d.to_string(),
        month = super::months()[m - 1].to_owned(),
        year = y.to_string()
    )
}

/// The parcel's share of its region: "1/16 of the region" for a power of
/// two, else a percentage; None when the region's size is not known.
pub(super) fn region_share(area: i32, region_area: f32) -> Option<String> {
    if region_area <= 0.0 || area <= 0 {
        return None;
    }
    let ratio = region_area / area as f32;
    let whole = ratio.round();
    if (ratio - whole).abs() < 1e-3 && whole >= 1.0 && (whole as u32).is_power_of_two() {
        if whole == 1.0 {
            return Some(aurora_i18n::tr!("ui-land-facts-whole-region").to_owned());
        }
        return Some(aurora_i18n::tr!("ui-land-facts-region-fraction", parts = whole as i64));
    }
    let percent = (area as f32 / region_area * 100.0).round().max(1.0) as i64;
    Some(aurora_i18n::tr!("ui-land-facts-region-percent", percent = percent))
}

/// What the land impact figure says under its bar: the room left, or how
/// many objects are over.
pub(super) fn objects_left(used: i32, max: i32) -> String {
    let left = max - used;
    if left >= 0 {
        aurora_i18n::tr!(
            "ui-land-overview-objects-free",
            n = i64::from(left),
            count = aurora_i18n::integer(i64::from(left))
        )
    } else {
        aurora_i18n::tr!("ui-land-mod-objects-over-capacity", count = i64::from(-left))
    }
}

/// Why no pass can be bought on a parcel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoPass {
    Own,
    NotSold,
    Banned,
}

/// LLPanelLandGeneral::refresh and LLMenuParcelObserver::changed: a pass
/// for someone else's land that sells them, unless the last ban line the
/// agent ran into was a ban (`banned`, isCollisionBanned).
pub(super) fn pass_refusal(parcel: &ParcelInfo, agent: Uuid, banned: bool) -> Option<NoPass> {
    if parcel.owner_id == agent {
        Some(NoPass::Own)
    } else if parcel.flags & pf::USE_PASS_LIST == 0 {
        Some(NoPass::NotSold)
    } else if banned {
        Some(NoPass::Banned)
    } else {
        None
    }
}

/// Why no pass can be bought, in words (empty when one can).
pub(super) fn pass_refusal_words(refusal: Option<NoPass>) -> &'static str {
    match refusal {
        None => "",
        Some(NoPass::Own) => aurora_i18n::tr!("ui-land-pass-own-land"),
        Some(NoPass::NotSold) => aurora_i18n::tr!("ui-land-pass-not-sold"),
        Some(NoPass::Banned) => aurora_i18n::tr!("ui-land-pass-banned"),
    }
}

pub(super) fn can_buy_pass(parcel: &ParcelInfo, agent: Uuid, banned: bool) -> bool {
    pass_refusal(parcel, agent, banned).is_none()
}

/// LLViewerParcelMgr::isCollisionBanned: only BA_BANNED, not "not in the
/// group" nor "not on the list" (which a pass is for).
pub(super) fn collision_banned(world: &World) -> bool {
    world.map.collision.as_ref().is_some_and(|c| c.kind == 1)
}

/// The point of the region the floater talks about, on the ground.
pub(super) fn point_of(v: &View, parcel: &ParcelInfo, world: &World) -> Vec3 {
    let ground = |x: f32, y: f32| world.regions.get(&v.handle).map_or(0.0, |r| r.heightmap.sample(x, y));
    place_point(parcel, ground)
}

/// "Landmark" and "Set Home" only for the parcel the agent stands on.
pub(super) fn landmark_here(v: &View, parcel: &ParcelInfo, agent_parcel: Option<i32>) -> bool {
    v.same_region && agent_parcel == Some(parcel.local_id)
}

/// LLPanelLandGeneral::refresh: buying for the active group, with its power.
fn parcel_for_group(parcel: &ParcelInfo, v: &View, world: &World) -> bool {
    let group = world.groups.active;
    !group.is_nil() && can_agent_buy(parcel, &v.rights(), Some(group), true)
}

/// The camera of the title bar: LLPanelLandOptions' snapshot, with
/// GP_LAND_CHANGE_IDENTITY.
pub(super) fn can_change_picture(v: &View) -> bool {
    v.can(powers::LAND_CHANGE_IDENTITY)
}

/// Space between the cards.
pub(super) const GAP: f32 = 12.0;
/// Height of the bottom bar.
pub(super) const FOOT_H: f32 = 46.0;
/// The cards' inner margin.
const PAD: f32 = 14.0;
/// The picture's side in the wide layout: a square, as the parcels'
/// pictures mostly are (power-of-two textures).
const PICTURE: f32 = 360.0;
/// The least the covenant card takes under the picture (wide), and its
/// height in the compact layout.
const COVENANT_MIN: f32 = 150.0;
const COVENANT_COMPACT: f32 = 200.0;
/// The figures card's height.
const FIGURES_H: f32 = 96.0;
/// A row of Details, and the width of its labels.
const DETAIL_H: f32 = 30.0;
const DETAIL_LABEL: f32 = 100.0;
/// How wide the rules card must be for "On this land" to sit on one row
/// with its caption.
const RULES_INLINE: f32 = 540.0;

/// A card of the page: the cards' glass and a fine edge; `amber`: the
/// covenant's warm wash, edge and stripe.
pub(super) fn card(ui: &egui::Ui, p: &Palette, rect: Rect, amber: bool) {
    ui.painter().add(card_shape(ui, p, rect, amber));
}

/// The shapes of `card`, to set in a slot painted before what lies on it.
pub(super) fn card_shape(ui: &egui::Ui, p: &Palette, rect: Rect, amber: bool) -> Shape {
    let radius = ui.visuals().window_corner_radius;
    let mut shapes = vec![Shape::rect_filled(rect, radius, p.field.gamma_multiply(0.8))];
    if amber {
        shapes.push(Shape::rect_filled(rect, radius, p.amber.gamma_multiply(0.05)));
        shapes.push(Shape::rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, p.amber.gamma_multiply(0.28)),
            StrokeKind::Inside,
        ));
        let stripe = Rect::from_min_max(rect.min, pos2(rect.left() + 3.0, rect.bottom()));
        let r = radius.nw;
        shapes.push(Shape::rect_filled(
            stripe,
            CornerRadius {
                nw: r,
                sw: r,
                ne: 0,
                se: 0,
            },
            p.amber,
        ));
    } else {
        shapes.push(Shape::rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, p.ink.gamma_multiply(0.07)),
            StrokeKind::Inside,
        ));
    }
    Shape::Vec(shapes)
}

/// A child laid out in `rect`, clipped to it.
pub(super) fn inside(ui: &mut egui::Ui, rect: Rect) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    // no space between its rows but the one the cards ask for: their
    // heights are counted from it
    child.spacing_mut().item_spacing.y = 0.0;
    child
}

/// A caption of the cards (small spread capitals).
pub(super) fn caption(ui: &mut egui::Ui, p: &Palette, text: &str) {
    let galley = caps_galley(ui, text, 10.5, p.muted);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, p.muted);
}

/// A thin line across a card.
pub(super) fn rule(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.ink.gamma_multiply(0.07));
}

/// `galley` with its rows fading from `from` (its own height) to nothing at
/// `to`: the mockup's masked excerpts.
fn faded(galley: &Arc<egui::Galley>, from: f32, to: f32) -> Arc<egui::Galley> {
    let mut g = (**galley).clone();
    for placed in &mut g.rows {
        let y0 = placed.pos.y;
        let row = Arc::make_mut(&mut placed.row);
        for v in &mut row.visuals.mesh.vertices {
            let y = y0 + v.pos.y;
            let a = if y <= from {
                1.0
            } else if y >= to {
                0.0
            } else {
                1.0 - (y - from) / (to - from)
            };
            v.color = v.color.gamma_multiply(a);
        }
    }
    Arc::new(g)
}

/// The page: the cards, then the bottom bar.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, world: &mut World, pics: &Pictures, size: Size) {
    let Some(parcel) = v.parcel.clone() else {
        return;
    };
    let avail = ui.available_rect_before_wrap();
    let window = widgets::floater_backdrop(ui).map_or(avail.expand(8.0), |(_, r)| r);
    let foot = Rect::from_min_max(pos2(window.left(), window.bottom() - FOOT_H), window.max);
    let body = Rect::from_min_max(avail.min, pos2(avail.right(), (foot.top() - PAD).max(avail.top())));
    ui.allocate_rect(avail, Sense::hover());

    match size {
        Size::Compact => {
            let mut child = inside(ui, body);
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("about_land_overview")
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    // room for the scroll bar
                    let w = ui.available_width() - 10.0;
                    let at = |ui: &mut egui::Ui, h: f32| ui.allocate_exact_size(vec2(w, h), Sense::hover()).0;
                    // 16:9 across the window
                    let pic = at(ui, (w * 9.0 / 16.0).round());
                    picture_card(ui, p, s, v, &parcel, pics, pic, size);
                    ui.add_space(GAP);
                    let figs = at(ui, FIGURES_H);
                    figures_card(ui, p, v, world, &parcel, figs);
                    ui.add_space(GAP);
                    let rules = at(ui, rules_height(w));
                    rules_card(ui, p, v, &parcel, rules, size);
                    ui.add_space(GAP);
                    let details = at(ui, details_height(false));
                    details_card(ui, p, s, v, world, &parcel, pics, details, false);
                    // the covenant last: read once, rarely again
                    ui.add_space(GAP);
                    let cov = at(ui, COVENANT_COMPACT);
                    covenant_card(ui, p, s, v, world, cov);
                });
        }
        Size::Wide => {
            let left_w = PICTURE.min((body.width() - 16.0) * 0.45);
            let left = Rect::from_min_size(body.min, vec2(left_w, body.height()));
            let right = Rect::from_min_max(pos2(left.right() + 16.0, body.top()), body.max);
            // the picture square while the window is tall enough, the
            // covenant under it
            let side = left_w.min(left.height() - GAP - COVENANT_MIN).max(120.0);
            let pic = Rect::from_min_size(left.min, vec2(left_w, side));
            let cov = Rect::from_min_max(pos2(left.left(), pic.bottom() + GAP), left.max);
            picture_card(ui, p, s, v, &parcel, pics, pic, size);
            covenant_card(ui, p, s, v, world, cov);
            // the figures, who can, the details
            let figs = Rect::from_min_size(right.min, vec2(right.width(), FIGURES_H));
            figures_card(ui, p, v, world, &parcel, figs);
            let rules = Rect::from_min_size(
                pos2(right.left(), figs.bottom() + GAP),
                vec2(right.width(), rules_height(right.width())),
            );
            rules_card(ui, p, v, &parcel, rules, size);
            let details = Rect::from_min_max(pos2(right.left(), rules.bottom() + GAP), right.max);
            let two = details.width() - 2.0 * PAD >= 440.0;
            details_card(ui, p, s, v, world, &parcel, pics, details, two);
        }
    }
    footer(ui, p, s, v, world, &parcel, foot, avail, size);
}

/// The parcel's picture, sharp and filling its frame, with its description
/// on it along the bottom over a dark shade: the first sentence as a lead
/// ("More" opens the whole text when it is cut); a dropped texture changes
/// it for who may (LLPanelLandOptions' snapshot).
#[allow(clippy::too_many_arguments)]
fn picture_card(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, parcel: &ParcelInfo, pics: &Pictures, rect: Rect, size: Size) {
    let radius = ui.visuals().window_corner_radius;
    let tex = (!parcel.snapshot_id.is_nil())
        .then(|| {
            s.wanted_images.insert(parcel.snapshot_id);
            pics.images.get(&parcel.snapshot_id)
        })
        .flatten();
    match tex {
        Some(t) => {
            let [w, h] = t.size();
            egui::Image::from_texture(egui::load::SizedTexture::new(t.id(), rect.size()))
                .uv(cover_uv(w, h, rect.size()))
                .tint(widgets::PICTURE_TINT)
                .corner_radius(radius)
                .paint_at(ui, rect);
        }
        None => {
            card(ui, p, rect, false);
            icon_at(ui, "mountain-filled", rect.center() - vec2(0.0, 20.0), 40.0, p.muted_dim);
        }
    }
    // nothing changes the parcel while "View as" previews it
    let can_drop = s.view_as.is_none() && can_change_picture(v);
    s.texture.drop_target_slot_copy_transfer(ui, rect, can_drop, 1);

    let width = rect.width() - 2.0 * PAD;
    let rows = if size == Size::Compact { 2 } else { 4 };
    let job = description_job(ui, p, parcel.desc.trim(), width, rows);
    let galley = ui.painter().layout_job(job.clone());
    let cut = galley.elided;
    let more_h = if cut { 18.0 } else { 0.0 };
    let text_h = galley.size().y;
    let text_top = rect.bottom() - 12.0 - more_h - text_h;
    // the shade eases in above the text and is full from its middle down
    let shade_top = (text_top - 56.0).max(rect.top());
    let full_at = (text_top + text_h * 0.4).max(shade_top + 1.0);
    picture_shade(ui, p, rect, shade_top, full_at);
    // the picture's fine edge over the shade, the same at its four corners
    ui.painter()
        .rect_stroke(rect, radius, Stroke::new(1.0, p.ink.gamma_multiply(0.08)), StrokeKind::Inside);
    let text_rect = Rect::from_min_size(pos2(rect.left() + PAD, text_top), vec2(width, text_h));
    let mut child = inside(ui, text_rect);
    // selectable, like Firestorm's description field (#5416)
    child.add(egui::Label::new(egui::WidgetText::LayoutJob(Arc::new(job))).selectable(true));
    if cut {
        let link = Rect::from_min_size(pos2(text_rect.left(), text_rect.bottom() + 2.0), vec2(width, 16.0));
        let mut child = inside(ui, link);
        let r = child
            .add(
                egui::Label::new(semibold(
                    &child,
                    aurora_i18n::tr!("ui-land-overview-read-more"),
                    12.0,
                    p.violet_pale,
                ))
                .sense(Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if r.clicked() {
            s.dialog = Some(Dialog::Read(Reading::Description));
        }
    }
}

/// The description's words on the picture: the first sentence semibold as
/// a lead, the rest regular; all regular when it is one sentence or none.
fn description_job(ui: &egui::Ui, p: &Palette, desc: &str, width: f32, rows: usize) -> egui::text::LayoutJob {
    let line = Some(18.0);
    let soft = p.ink.lerp_to_gamma(p.muted, 0.15);
    let regular = |ink: Color32| egui::TextFormat {
        line_height: line,
        ..egui::TextFormat::simple(egui::FontId::proportional(12.5), ink)
    };
    let mut job = egui::text::LayoutJob::default();
    if desc.is_empty() {
        job.append(
            aurora_i18n::tr!("ui-land-overview-no-description"),
            0.0,
            regular(p.ink.gamma_multiply(0.7)),
        );
    } else if let Some((lead, rest)) = lead_split(desc) {
        let bold = crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(ui.ctx()), 12.5, p.ink);
        job.append(lead, 0.0, egui::TextFormat { line_height: line, ..bold });
        job.append(rest, 0.0, regular(soft));
    } else {
        job.append(desc, 0.0, regular(soft));
    }
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job
}

/// The first sentence of `text` and the rest (which starts with the space
/// or the line break after it): up to the first '.', '!' or '?' followed by
/// a space, a full stop of Japanese or Chinese, or the first line break.
/// None when the text is a single sentence.
pub(super) fn lead_split(text: &str) -> Option<(&str, &str)> {
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = match c {
            '\n' => i,
            '。' | '！' | '？' => i + c.len_utf8(),
            '.' | '!' | '?' if chars.peek().is_some_and(|(_, n)| n.is_whitespace()) => i + c.len_utf8(),
            _ => continue,
        };
        let (lead, rest) = text.split_at(end);
        return (!lead.trim().is_empty() && !rest.trim().is_empty()).then_some((lead, rest));
    }
    None
}

/// How dark the shade under the picture's description gets.
const TEXT_BACKING: f32 = 0.78;

/// The shade under the description at the bottom of the picture card
/// `rect`: from `top` (nothing) to `full_at` (full), full down to the
/// card's bottom; a neutral dark (no blue cast), and no blur (the mockup
/// tried one and kept the plain shade). It is a rounded rectangle textured
/// with an eased ramp, so egui rounds and smooths its bottom corners exactly
/// as it does the picture's: no pixel of the picture shows past it.
fn picture_shade(ui: &egui::Ui, p: &Palette, rect: Rect, top: f32, full_at: f32) {
    let ramp = shade_texture(ui.ctx());
    // 1 px past the picture's sides and bottom: its own smoothed edge lies
    // half a pixel outside, and the shade must cover it there too
    let shade = Rect::from_min_max(pos2(rect.left() - 1.0, top), rect.max + vec2(1.0, 1.0));
    let r = ui.visuals().window_corner_radius;
    egui::Image::from_texture(egui::load::SizedTexture::new(ramp.id(), shade.size()))
        .uv(shade_uv(top, full_at, shade.bottom()))
        .tint(p.field.gamma_multiply(TEXT_BACKING))
        .corner_radius(CornerRadius {
            nw: 0,
            ne: 0,
            sw: r.sw.saturating_add(1),
            se: r.se.saturating_add(1),
        })
        .paint_at(ui, shade);
}

/// The ramp's texels: transparent at the top to opaque at the bottom,
/// eased (smoothstep), so that no edge shows where the shade starts.
pub(super) fn shade_ramp() -> egui::ColorImage {
    const TEXELS: usize = 64;
    let mut px = Vec::with_capacity(TEXELS * 4);
    for i in 0..TEXELS {
        let t = i as f32 / (TEXELS - 1) as f32;
        let a = t * t * (3.0 - 2.0 * t);
        px.extend_from_slice(&[255, 255, 255, (a * 255.0).round() as u8]);
    }
    egui::ColorImage::from_rgba_unmultiplied([1, TEXELS], &px)
}

/// The ramp's texture, made once for the context.
fn shade_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("about-land-shade-ramp");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let t = ctx.load_texture("about-land-shade-ramp", shade_ramp(), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Where the ramp lies on the shade from `top` to `bottom`: it ends at
/// `full_at`, and the texture's last texel (clamped) holds the rest.
pub(super) fn shade_uv(top: f32, full_at: f32, bottom: f32) -> Rect {
    let span = (full_at - top).max(1.0);
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, (bottom - top) / span))
}

/// The estate covenant: a tile, its estate and date, "View"; the opening of
/// its text (a click reads it all); what it allows of the land.
fn covenant_card(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, world: &mut World, rect: Rect) {
    card(ui, p, rect, false);
    let covenant = world.land.covenant.clone().filter(|c| c.handle == v.handle);
    let can = covenant
        .as_ref()
        .is_some_and(|c| c.text.as_ref().is_some_and(|t| !t.trim().is_empty()));
    let inner = rect.shrink2(vec2(PAD, 12.0));
    let mut ui = inside(ui, inner);
    let mut open = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        ui.painter()
            .rect_filled(tile, widgets::inner_radius(ui.visuals()), p.amber.gamma_multiply(0.16));
        icon_at(ui, "file-description-filled", tile.center(), 15.0, p.amber);
        let view = aurora_i18n::tr!("ui-land-covenant-view");
        let view_w = widgets::action_button_fit(ui, "", view);
        let text_w = (ui.available_width() - view_w - 10.0).max(40.0);
        ui.allocate_ui_with_layout(vec2(text_w, 32.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(semibold(ui, aurora_i18n::tr!("ui-land-overview-covenant"), 13.5, p.ink)).truncate());
            if let Some(c) = &covenant {
                let when = if c.timestamp == 0 {
                    aurora_i18n::tr!("ui-land-overview-never-modified").to_owned()
                } else {
                    aurora_i18n::tr!("ui-land-covenant-updated", date = day(c.timestamp as i64))
                };
                let line = if c.estate_name.is_empty() {
                    when
                } else {
                    format!("{} · {when}", c.estate_name)
                };
                ui.add(egui::Label::new(RichText::new(line).size(11.5).color(p.muted)).truncate())
                    .on_hover_text(aurora_i18n::tr!("ui-land-overview-estate"));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            open |= widgets::action_button_if(ui, p, "", view, widgets::ActionKind::Flat, vec2(0.0, 28.0), can)
                .on_hover_text(aurora_i18n::tr!("ui-land-covenant-read"))
                .clicked();
        });
    });
    ui.add_space(10.0);
    let facts_h = 18.0;
    let box_h = (ui.available_height() - 10.0 - facts_h).max(24.0);
    let (bx, resp) = ui.allocate_exact_size(vec2(ui.available_width(), box_h), Sense::click());
    ui.painter().rect_filled(bx, widgets::inner_radius(ui.visuals()), p.field);
    let body = covenant
        .as_ref()
        .and_then(|c| c.text.clone())
        .unwrap_or_else(|| aurora_i18n::tr!("common-loading").to_owned());
    let body = if body.trim().is_empty() {
        aurora_i18n::tr!("ui-land-covenant-none").to_owned()
    } else {
        body
    };
    let text = bx.shrink2(vec2(10.0, 8.0));
    let ink = p.ink.lerp_to_gamma(p.muted, 0.12);
    let mut job = egui::text::LayoutJob::single_section(
        body,
        egui::TextFormat {
            line_height: Some(17.5),
            ..egui::TextFormat::simple(egui::FontId::proportional(12.5), ink)
        },
    );
    job.wrap.max_width = text.width();
    job.wrap.max_rows = (text.height() / 17.5).ceil() as usize + 1;
    let galley = ui.painter().layout_job(job);
    // the last 12 px fade when the text goes on
    let shown = if galley.size().y > text.height() {
        faded(&galley, text.height() - 12.0, text.height())
    } else {
        galley
    };
    ui.painter()
        .with_clip_rect(text.intersect(ui.clip_rect()))
        .galley(text.min, shown, ink);
    if can {
        open |= resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(aurora_i18n::tr!("ui-land-covenant-read"))
            .clicked();
    }
    ui.add_space(10.0);
    // what it allows of the land bought here
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let resell = !v.region_flag(rf::BLOCK_LAND_RESELL);
        covenant_fact(
            ui,
            p,
            resell,
            if resell {
                aurora_i18n::tr!("ui-land-covenant-resale-allowed")
            } else {
                aurora_i18n::tr!("ui-land-covenant-resale-not-allowed")
            },
        )
        .on_hover_text(if resell {
            aurora_i18n::tr!("ui-land-covenant-land-bought-in-this-region-can-be-resold")
        } else {
            aurora_i18n::tr!("ui-land-covenant-land-bought-in-this-region-cannot-be-resold")
        });
        let changes = v.region_flag(rf::ALLOW_PARCEL_CHANGES);
        covenant_fact(
            ui,
            p,
            changes,
            if changes {
                aurora_i18n::tr!("ui-land-covenant-join-allowed")
            } else {
                aurora_i18n::tr!("ui-land-covenant-join-not-allowed")
            },
        )
        .on_hover_text(if changes {
            aurora_i18n::tr!("ui-land-covenant-land-bought-in-this-region-can-be-joined-or")
        } else {
            aurora_i18n::tr!("ui-land-covenant-land-bought-in-this-region-cannot-be-joined-or")
        });
    });
    if open {
        s.dialog = Some(Dialog::Read(Reading::Covenant));
    }
}

/// A fact of the covenant: a check or a cross and its words, plain (no
/// face: they are not buttons).
fn covenant_fact(ui: &mut egui::Ui, p: &Palette, yes: bool, words: &str) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (icon, ink) = if yes { ("check", p.teal) } else { ("x", p.danger) };
        widgets::glyph(ui, icon, ink, 12.0);
        ui.label(RichText::new(words).size(11.5).color(p.ink.gamma_multiply(0.78)));
    })
    .response
}

/// Area, traffic and the land impact against what the parcel holds.
fn figures_card(ui: &mut egui::Ui, p: &Palette, v: &View, world: &World, parcel: &ParcelInfo, rect: Rect) {
    card(ui, p, rect, false);
    let region_area = world
        .regions
        .get(&v.handle)
        .map_or(0.0, |r| r.heightmap.size_x as f32 * r.heightmap.size_y as f32);
    let dwell = world.land.sel.as_ref().and_then(|s| s.dwell);
    let usage = PrimUsage::of(parcel, v.region.as_ref().map_or(0, |r| r.max_tasks));
    let sub = |ui: &mut egui::Ui, text: &str| {
        ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).truncate());
    };
    centered(ui, rect.shrink2(vec2(PAD, 12.0)), |ui| {
        ui.columns(3, |cols| {
            figure(
                &mut cols[0],
                p,
                aurora_i18n::tr!("ui-land-facts-area"),
                &format!("{} m²", aurora_i18n::integer(i64::from(parcel.area))),
                None,
            );
            if let Some(share) = region_share(parcel.area, region_area) {
                sub(&mut cols[0], &share);
            }
            figure(
                &mut cols[1],
                p,
                aurora_i18n::tr!("ui-land-overview-traffic"),
                &dwell.map_or("…".to_owned(), |d| aurora_i18n::number(f64::from(d), 0)),
                None,
            );
            sub(&mut cols[1], aurora_i18n::tr!("ui-land-facts-traffic-daily"));
            let of = aurora_i18n::tr!("ui-land-facts-of", max = aurora_i18n::integer(i64::from(usage.max)));
            figure(
                &mut cols[2],
                p,
                aurora_i18n::tr!("ui-land-facts-land-impact"),
                &aurora_i18n::integer(i64::from(usage.used)),
                (usage.max > 0).then_some(of.as_str()),
            );
            if usage.max > 0 {
                let ui = &mut cols[2];
                ui.add_space(4.0);
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width().min(180.0), 4.0), Sense::hover());
                let radius = ui.visuals().widgets.inactive.corner_radius;
                ui.painter().rect_filled(bar, radius, p.ink.gamma_multiply(0.1));
                let tint = match usage.room() {
                    PrimRoom::Plenty => p.violet_light,
                    PrimRoom::Low => p.warn,
                    PrimRoom::Critical => p.danger,
                };
                let fill = Rect::from_min_size(bar.min, vec2(bar.width() * usage.fraction().clamp(0.0, 1.0), bar.height()));
                ui.painter().rect_filled(fill, radius, tint);
                ui.add_space(3.0);
                sub(ui, &objects_left(usage.used, usage.max));
            }
        });
    });
}

/// `body` laid out in `rect`, centred on its height: measured first in an
/// invisible sizing pass, then drawn.
fn centered(ui: &mut egui::Ui, rect: Rect, body: impl Fn(&mut egui::Ui)) {
    let mut probe = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .sizing_pass()
            .invisible(),
    );
    probe.spacing_mut().item_spacing.y = 0.0;
    body(&mut probe);
    let h = probe.min_rect().height();
    let top = rect.top() + ((rect.height() - h) / 2.0).max(0.0);
    let mut child = inside(ui, Rect::from_min_max(pos2(rect.left(), top), rect.max));
    body(&mut child);
}

/// A figure: its caption, its number and what it is out of.
fn figure(ui: &mut egui::Ui, p: &Palette, caption_text: &str, number: &str, of: Option<&str>) {
    ui.add(egui::Label::new(RichText::new(caption_text).size(11.5).color(p.muted)).truncate());
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.add(egui::Label::new(semibold(ui, number, 20.0, p.ink)).selectable(true));
        if let Some(of) = of {
            ui.label(RichText::new(of).size(12.0).color(p.muted));
        }
    });
}

/// The rules card's height: "On this land" on the row of its caption when
/// the card is wide enough, else under it.
fn rules_height(width: f32) -> f32 {
    if width - 2.0 * PAD >= RULES_INLINE { 178.0 } else { 196.0 }
}

/// "Who can" (five round marks, each with its badge and its word) and "On
/// this land" (damage, pushing, voice).
fn rules_card(ui: &mut egui::Ui, p: &Palette, v: &View, parcel: &ParcelInfo, rect: Rect, size: Size) {
    card(ui, p, rect, false);
    let region_flags = v.region.as_ref().map_or(0, |r| r.flags);
    let mut ui = inside(ui, rect.shrink2(vec2(PAD, 12.0)));
    caption(&mut ui, p, aurora_i18n::tr!("ui-land-who-can"));
    ui.add_space(10.0);
    let who = who_can(parcel, region_flags);
    let circle = if size == Size::Wide { 38.0 } else { 34.0 };
    let cell_w = ui.available_width() / who.len() as f32;
    let row_h = circle + 40.0;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
    for (i, w) in who.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(row.left() + i as f32 * cell_w, row.top()), vec2(cell_w, row_h));
        let center = pos2(cell.center().x, cell.top() + circle / 2.0);
        reach_mark(&ui, p, center, circle, w.icon, w.reach);
        let ink = if w.reach == Reach::Everyone || w.reach == Reach::Group {
            p.ink
        } else {
            p.muted
        };
        let mut job = semibold(&ui, w.label, 12.5, ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(cell_w - 4.0);
        let label = ui.painter().layout_job(job);
        let y = cell.top() + circle + 6.0;
        ui.painter()
            .galley(pos2(cell.center().x - label.size().x / 2.0, y), label.clone(), ink);
        let word = ui
            .painter()
            .layout_no_wrap(w.reach.word().to_owned(), egui::FontId::proportional(11.5), reach_ink(p, w.reach));
        ui.painter().galley(
            pos2(cell.center().x - word.size().x / 2.0, y + label.size().y + 1.0),
            word,
            reach_ink(p, w.reach),
        );
        ui.interact(cell, ui.scope_id().with(("who", i)), Sense::hover())
            .on_hover_text(format!("{}: {}\n{}", w.label, w.reach.word(), w.tip));
    }
    ui.add_space(8.0);
    rule(&mut ui, p);
    ui.add_space(10.0);
    let toggles = on_this_land(parcel, region_flags);
    let pill_h = 32.0;
    if ui.available_width() >= RULES_INLINE {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let cap = caps_galley(ui, aurora_i18n::tr!("ui-land-on-this-land"), 10.5, p.muted);
            let (r, _) = ui.allocate_exact_size(vec2(cap.size().x + 10.0, pill_h), Sense::hover());
            ui.painter().galley(pos2(r.left(), r.center().y - cap.size().y / 2.0), cap, p.muted);
            for t in &toggles {
                toggle_pill(ui, p, t, pill_h);
            }
        });
    } else {
        caption(&mut ui, p, aurora_i18n::tr!("ui-land-on-this-land"));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for t in &toggles {
                toggle_pill(ui, p, t, pill_h);
            }
        });
    }
}

fn reach_ink(p: &Palette, r: Reach) -> Color32 {
    match r {
        Reach::Everyone => p.teal,
        Reach::Group => p.violet_pale,
        Reach::Owner | Reach::Nobody => p.danger,
    }
}

/// A round mark of "Who can": filled for everyone, a ring for the group,
/// a dashed ring for the owner or nobody, and the badge of its reach.
fn reach_mark(ui: &egui::Ui, p: &Palette, center: egui::Pos2, side: f32, icon: &str, r: Reach) {
    let painter = ui.painter();
    let radius = side / 2.0;
    let icon_ink = match r {
        Reach::Everyone => {
            painter.circle_filled(center, radius, p.teal);
            p.navy
        }
        Reach::Group => {
            painter.circle_filled(center, radius, p.violet_pale.gamma_multiply(0.14));
            painter.circle_stroke(center, radius - 1.0, Stroke::new(2.0, p.violet_pale));
            p.violet_pale
        }
        Reach::Owner | Reach::Nobody => {
            painter.circle_filled(center, radius, p.navy.gamma_multiply(0.35));
            let n = 28;
            let pts: Vec<egui::Pos2> = (0..=n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    center + vec2(a.cos(), a.sin()) * (radius - 0.75)
                })
                .collect();
            painter.extend(egui::Shape::dashed_line(
                &pts,
                Stroke::new(1.5, p.muted.gamma_multiply(0.6)),
                3.5,
                3.0,
            ));
            p.muted
        }
    };
    icon_at(ui, icon, center, side * 0.4, icon_ink);
    // the badge at its bottom right
    let b = center + vec2(radius * 0.72, radius * 0.72);
    painter.circle_filled(b, 8.5, p.bar);
    painter.circle_stroke(b, 8.5, Stroke::new(2.0, p.navy.gamma_multiply(0.55)));
    icon_at(ui, r.badge(), b, 9.0, reach_ink(p, r));
}

/// A pill of "On this land": its icon in a disc, its name and its state.
fn toggle_pill(ui: &mut egui::Ui, p: &Palette, t: &Toggle, height: f32) {
    let state = if t.on {
        aurora_i18n::tr!("ui-land-state-on")
    } else {
        aurora_i18n::tr!("ui-land-state-off")
    };
    let name = ui.painter().layout_job(semibold(ui, t.label, 12.5, p.ink));
    let value = ui
        .painter()
        .layout_no_wrap(format!("· {state}"), egui::FontId::proportional(12.5), p.ink.gamma_multiply(0.85));
    let disc = height - 8.0;
    let w = 4.0 + disc + 8.0 + name.size().x + 6.0 + value.size().x + 12.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(rect, radius, p.ink.gamma_multiply(0.05));
    ui.painter()
        .rect_stroke(rect, radius, Stroke::new(1.0, p.ink.gamma_multiply(0.07)), StrokeKind::Inside);
    let c = pos2(rect.left() + 4.0 + disc / 2.0, rect.center().y);
    ui.painter().circle_filled(c, disc / 2.0, p.ink.gamma_multiply(0.1));
    icon_at(ui, t.icon, c, 13.0, p.ink);
    let x = rect.left() + 4.0 + disc + 8.0;
    let pos = widgets::row_text_origin(ui.painter(), &name, x, rect.center().y);
    let name_w = name.size().x;
    ui.painter().galley(pos, name, p.ink);
    let pos = widgets::row_text_origin(ui.painter(), &value, x + name_w + 6.0, rect.center().y);
    ui.painter().galley(pos, value, p.ink);
    resp.on_hover_text(t.tip);
}

/// The Details card's height in the compact layout (its caption, ten rows,
/// the margins); the wide one fills the column.
fn details_height(two: bool) -> f32 {
    let rows = if two { 6.0 } else { 10.0 };
    24.0 + 18.0 + rows * DETAIL_H
}

/// The facts of the General tab as label and value rows: the owner, the
/// group, who comes in, the sale; the rating, the type, since when it is
/// owned, Search; then the music and the parcel's UUID. `two`: in two
/// columns.
#[allow(clippy::too_many_arguments)]
fn details_card(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    parcel: &ParcelInfo,
    pics: &Pictures,
    rect: Rect,
    two: bool,
) {
    card(ui, p, rect, false);
    let mut outer = inside(ui, rect.shrink2(vec2(PAD, 12.0)));
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("about_land_details")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(&mut outer, |ui| {
            caption(ui, p, aurora_i18n::tr!("ui-land-details"));
            ui.add_space(4.0);
            if two {
                ui.columns(2, |cols| {
                    cols[0].spacing_mut().item_spacing.y = 0.0;
                    cols[1].spacing_mut().item_spacing.y = 0.0;
                    who_rows(&mut cols[0], p, s, world, parcel, pics);
                    place_rows(&mut cols[1], p, v, parcel);
                });
            } else {
                who_rows(ui, p, s, world, parcel, pics);
                place_rows(ui, p, v, parcel);
            }
            detail(ui, p, aurora_i18n::tr!("common-music"), |ui| {
                let url = parcel.music_url.trim();
                if url.is_empty() {
                    value(ui, p, aurora_i18n::tr!("ui-land-overview-none"));
                } else {
                    value(ui, p, stream_host(url)).on_hover_text(url);
                }
            });
            detail(ui, p, aurora_i18n::tr!("ui-land-overview-land-id"), |ui| parcel_id(ui, p, world));
        });
}

/// One row of Details: its label, then what `body` draws.
fn detail(ui: &mut egui::Ui, p: &Palette, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), DETAIL_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(DETAIL_H);
            ui.spacing_mut().item_spacing.x = 0.0;
            let (r, _) = ui.allocate_exact_size(vec2(DETAIL_LABEL, DETAIL_H), Sense::hover());
            let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), egui::FontId::proportional(12.5), p.muted);
            job.wrap = egui::text::TextWrapping::truncate_at_width(DETAIL_LABEL - 8.0);
            let g = ui.painter().layout_job(job);
            ui.painter()
                .galley(widgets::row_text_origin(ui.painter(), &g, r.left(), r.center().y), g, p.muted);
            ui.spacing_mut().item_spacing.x = 6.0;
            body(ui);
        },
    );
}

/// A value of Details: selectable and copyable, as the read-only fields of
/// Firestorm's About Land are (#5416).
fn value(ui: &mut egui::Ui, p: &Palette, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(RichText::new(text).size(12.5).color(p.ink))
            .truncate()
            .selectable(true),
    )
}

/// Owner, group, access, for sale.
fn who_rows(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &mut World, parcel: &ParcelInfo, pics: &Pictures) {
    let groups = world.groups.groups.clone();
    let group_name = (!parcel.group_id.is_nil())
        .then(|| world.land.group_name(&parcel.group_id, &groups))
        .flatten()
        // a group's name may end in spaces: none before the next words
        .map(|g| g.trim().to_owned());
    detail(ui, p, aurora_i18n::tr!("ui-land-facts-owner"), |ui| {
        owner_value(ui, p, s, world, parcel, pics, group_name.as_deref());
    });
    detail(ui, p, aurora_i18n::tr!("common-group"), |ui| match group_name.as_ref() {
        Some(g) => {
            let r = ui
                .add(
                    egui::Label::new(RichText::new(g).size(12.5).color(p.ink))
                        .truncate()
                        .sense(Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(aurora_i18n::tr!("ui-group-profile-view"));
            if r.clicked() {
                crate::ui::group_profile::request_open(ui.ctx(), parcel.group_id);
            }
        }
        None => {
            value(ui, p, "—");
        }
    });
    detail(ui, p, aurora_i18n::tr!("ui-land-details-access"), |ui| {
        let passes = (parcel.flags & pf::USE_PASS_LIST != 0).then(|| {
            aurora_i18n::tr!(
                "ui-land-facts-passes",
                price = super::money(parcel.pass_price),
                hours = aurora_i18n::number(f64::from(parcel.pass_hours), 1)
            )
        });
        let tip = match passes {
            Some(pass) => format!("{}\n{pass}", arrival(parcel)),
            None => arrival(parcel),
        };
        value(ui, p, access_words(access(parcel))).on_hover_text(tip);
    });
    detail(ui, p, aurora_i18n::tr!("ui-land-facts-for-sale"), |ui| {
        if parcel.flags & pf::FOR_SALE != 0 {
            value(ui, p, &format!("L$ {}", super::money(parcel.sale_price)));
            if !parcel.auth_buyer.is_nil() {
                super::agent_link(ui, p, world, parcel.auth_buyer);
            }
        } else if parcel.status == OS_LEASE_PENDING {
            value(ui, p, aurora_i18n::tr!("ui-land-general-sale-pending"));
        } else {
            value(ui, p, aurora_i18n::tr!("common-no"));
        }
    });
}

/// Rating, type, owned since, Search.
fn place_rows(ui: &mut egui::Ui, p: &Palette, v: &View, parcel: &ParcelInfo) {
    let region = v.region.as_ref();
    detail(ui, p, aurora_i18n::tr!("ui-land-facts-rating"), |ui| {
        let name = region.map_or("", |r| crate::ui::bars::maturity_name(r.sim_access));
        value(ui, p, if name.is_empty() { "—" } else { name });
    });
    detail(ui, p, aurora_i18n::tr!("ui-land-facts-type"), |ui| {
        let product = super::product_name(region.map_or("", |r| r.product.as_str()));
        value(ui, p, if product.is_empty() { "—" } else { &product });
    });
    detail(ui, p, aurora_i18n::tr!("ui-land-facts-claimed"), |ui| {
        if parcel.owner_id.is_nil() {
            value(ui, p, "—");
        } else {
            value(ui, p, &day(parcel.claim_date as i64));
        }
    });
    detail(ui, p, aurora_i18n::tr!("ui-land-overview-in-search"), |ui| {
        value(ui, p, in_search(parcel)).on_hover_text(aurora_i18n::tr!("ui-land-facts-category"));
    });
}

/// "In Search": its category when the parcel is listed, else No.
pub(super) fn in_search(parcel: &ParcelInfo) -> &'static str {
    if parcel.flags & pf::SHOW_DIRECTORY == 0 {
        aurora_i18n::tr!("common-no")
    } else {
        super::options::category_name(parcel.category).unwrap_or(aurora_i18n::tr!("common-yes"))
    }
}

/// The owner: their small round picture and their name (their profile),
/// "(you)" for the agent; a group's name; public land.
#[allow(clippy::too_many_arguments)]
fn owner_value(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    world: &mut World,
    parcel: &ParcelInfo,
    pics: &Pictures,
    group_name: Option<&str>,
) {
    if parcel.owner_id.is_nil() {
        value(ui, p, aurora_i18n::tr!("ui-land-overview-public-land"));
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    let (name, person) = if parcel.is_group_owned {
        (group_name.unwrap_or("…").to_owned(), None)
    } else {
        world.social.want_name(parcel.owner_id);
        (
            world.social.name_in(crate::world::names::NameScope::Roster, &parcel.owner_id),
            Some(parcel.owner_id),
        )
    };
    match person {
        Some(id) => {
            let pic = pics.avatars.get(&id);
            if pic.is_none() {
                s.wanted_pics.insert(id);
            }
            widgets::avatar_disc(ui, p, rect, pic, &name, false);
        }
        // a group: the square of the group lists, not a disc
        None => widgets::avatar_picture(ui, p, rect, None, &name, false),
    }
    let shown = if person == Some(world.agent_id) {
        aurora_i18n::tr!("ui-land-details-you", name = name.clone())
    } else {
        name
    };
    let r = ui
        .add(
            egui::Label::new(RichText::new(shown).size(12.5).color(p.ink))
                .truncate()
                .sense(Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.clicked() {
        if let Some(id) = person {
            crate::ui::profile::request_open_in(ui.ctx(), crate::world::names::NameScope::Roster, id);
        } else {
            crate::ui::group_profile::request_open(ui.ctx(), parcel.group_id);
        }
    }
}

/// The parcel's UUID and its copy button (LLPanelLandGeneral's land ID).
fn parcel_id(ui: &mut egui::Ui, p: &Palette, world: &World) {
    match world.land.sel.as_ref().and_then(|s| s.parcel_uuid) {
        Some(Some(id)) => {
            let copy_w = 24.0;
            ui.allocate_ui_with_layout(
                vec2((ui.available_width() - copy_w - 6.0).max(40.0), DETAIL_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(id.to_string()).monospace().size(11.5).color(p.muted))
                            .truncate()
                            .selectable(true),
                    );
                },
            );
            let r = widgets::action_button(ui, p, "copy-filled", "", widgets::ActionKind::Flat, Vec2::splat(copy_w))
                .on_hover_text(aurora_i18n::tr!("ui-land-overview-copy-land-id"));
            if r.clicked() {
                ui.ctx().copy_text(id.to_string());
            }
        }
        Some(None) => {
            value(ui, p, aurora_i18n::tr!("ui-land-general-could-not-resolve-parcel-id"));
        }
        None => {
            value(ui, p, aurora_i18n::tr!("common-loading"));
        }
    }
}

/// Height of a button of the bottom bar.
const ACTION_H: f32 = 28.0;

/// The face of the bottom bar across the window (Overview's and Manage's).
pub(super) fn foot_face(ui: &egui::Ui, p: &Palette, foot: Rect) {
    let radius = ui.visuals().window_corner_radius;
    let r = radius.sw;
    let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(foot);
    painter.rect_filled(
        foot,
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: r,
            se: r,
        },
        p.field.gamma_multiply(0.72),
    );
    painter.rect_filled(
        Rect::from_min_size(foot.min, vec2(foot.width(), 1.0)),
        CornerRadius::ZERO,
        p.ink.gamma_multiply(0.06),
    );
}

/// The bottom bar across the window: the map, the SLurl, a landmark and
/// home; at its right end the pass and the purchase (greyed out with the
/// reason when they do not apply).
/// The compact layout
/// shows their icons alone, their names in the tooltips.
#[allow(clippy::too_many_arguments)]
fn footer(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    parcel: &ParcelInfo,
    foot: Rect,
    avail: Rect,
    size: Size,
) {
    foot_face(ui, p, foot);
    let inner = Rect::from_min_max(pos2(avail.left(), foot.top()), pos2(avail.right(), foot.bottom()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(foot);
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 8.0;
    let labels = size == Size::Wide;
    let label = |text: &'static str| if labels { text } else { "" };
    let btn = |text: &str| vec2(if text.is_empty() { ACTION_H + 2.0 } else { 0.0 }, ACTION_H);

    let point = point_of(v, parcel, world);
    let region = v.region.as_ref().map_or(String::new(), |r| r.name.clone());
    let (ox, oy) = aurora_net::handle_to_origin(v.handle);
    let text = label(aurora_i18n::tr!("ui-land-foot-show-on-map"));
    let mappable = crate::ui::context::can_show_on_map(world);
    if widgets::action_button_if(ui, p, "map", text, widgets::ActionKind::Flat, btn(text), mappable)
        .on_hover_text(aurora_i18n::tr!("ui-land-foot-show-on-map"))
        .on_disabled_hover_text(aurora_i18n::tr!("ui-land-foot-show-on-map"))
        .clicked()
    {
        crate::ui::context::request(
            ui.ctx(),
            crate::ui::context::CtxAction::ShowPlaceOnMap {
                x: f64::from(ox) + f64::from(point.x),
                y: f64::from(oy) + f64::from(point.y),
                z: point.z,
            },
        );
    }
    let slurl = (!region.is_empty()).then(|| crate::slurl::make(&region, point));
    let text = label(aurora_i18n::tr!("common-copy-slurl"));
    if widgets::action_button_if(ui, p, "copy-filled", text, widgets::ActionKind::Flat, btn(text), slurl.is_some())
        .on_hover_text(aurora_i18n::tr!("common-copy-slurl"))
        .clicked()
        && let Some(url) = slurl
    {
        ui.ctx().copy_text(url);
    }
    // "Create landmark" and "Set Home" are for where the agent stands (STORM-411)
    let here = landmark_here(v, parcel, world.parcel.as_ref().map(|a| a.local_id));
    let text = label(aurora_i18n::tr!("ui-land-foot-create-landmark"));
    if widgets::action_button_if(ui, p, "map-pin-filled", text, widgets::ActionKind::Flat, btn(text), here)
        .on_hover_text(aurora_i18n::tr!("ui-land-foot-create-landmark"))
        .on_disabled_hover_text(aurora_i18n::tr!("ui-land-overview-landmark-here"))
        .clicked()
    {
        crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::CreateLandmark);
    }
    let text = label(aurora_i18n::tr!("ui-land-foot-set-home"));
    if widgets::action_button_if(
        ui,
        p,
        "home-filled",
        text,
        widgets::ActionKind::Flat,
        btn(text),
        here && world.can_set_home(),
    )
    .on_hover_text(aurora_i18n::tr!("ui-land-foot-set-home"))
    .on_disabled_hover_text(aurora_i18n::tr!("ui-land-foot-home-here"))
    .clicked()
    {
        crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::SetHomeHere);
    }
    // at the right end the pass and the purchase, each only when it can be
    // done (the user's choice over Firestorm's greyed buttons): one alone
    // sits at the right edge
    // "View as" shows the page as someone else, but a purchase would be
    // ours, for real: none while previewing
    let preview = s.view_as.is_some();
    let pass = !preview && pass_refusal(parcel, v.agent, collision_banned(world)).is_none();
    let for_group = !preview && parcel_for_group(parcel, v, world);
    // onClickBuyLand: startBuyLand on the selection (LLFloaterBuyLand)
    let land = !preview && can_agent_buy(parcel, &v.rights(), None, true);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let text = label(aurora_i18n::tr!("ui-land-foot-buy-land"));
        if land
            && widgets::action_button(ui, p, "shopping-cart-filled", text, widgets::ActionKind::Flat, btn(text))
                .on_hover_text(aurora_i18n::tr!("ui-land-foot-buy-land"))
                .clicked()
        {
            world.land.request_buy(false);
        }
        if for_group {
            let text = label(aurora_i18n::tr!("ui-land-general-buy-for-group"));
            if widgets::action_button(ui, p, "users-group", text, widgets::ActionKind::Flat, btn(text))
                .on_hover_text(aurora_i18n::tr!("ui-land-general-buy-for-group"))
                .clicked()
            {
                world.land.request_buy(true);
            }
        }
        let text = label(aurora_i18n::tr!("ui-land-foot-buy-pass"));
        if pass
            && widgets::action_button(ui, p, "ticket-filled", text, widgets::ActionKind::Flat, btn(text))
                .on_hover_text(aurora_i18n::tr!("ui-land-general-a-pass-grants-temporary-access-to-this-land"))
                .clicked()
        {
            s.dialog = Some(Dialog::Confirm(Confirm::BuyPass));
        }
    });
}

/// What the header's "…" menu asked for.
#[derive(Default)]
pub(super) struct More {
    go: bool,
    report: bool,
    scripts: bool,
}

/// The rarer actions of Firestorm's floater, in the header's "…": the
/// teleport to the landing point (FIRE-10043), the report, the script info.
pub(super) fn more_items(ui: &mut egui::Ui, p: &Palette, v: &View, parcel: &ParcelInfo, more: &mut More) {
    let go = if parcel.user_location != Vec3::ZERO {
        aurora_i18n::tr!("ui-land-overview-go-to-landing-point")
    } else {
        aurora_i18n::tr!("ui-land-overview-go-to-parcel")
    };
    if menu::item(ui, p, "send-filled", go) {
        more.go = true;
    }
    if menu::item(ui, p, "flag-filled", aurora_i18n::tr!("ui-land-overview-report")) {
        more.report = true;
    }
    if v.region.as_ref().is_some_and(|r| r.has_land_resources) && menu::item(ui, p, "code", aurora_i18n::tr!("ui-land-general-script-info"))
    {
        more.scripts = true;
    }
}

/// Does what `more_items` asked for.
pub(super) fn run_more(ui: &egui::Ui, s: &mut LandUi, v: &View, world: &mut World, parcel: &ParcelInfo, more: &More) {
    if more.go {
        let point = point_of(v, parcel, world);
        let (ox, oy) = aurora_net::handle_to_origin(v.handle);
        world.map.track_location(
            f64::from(ox) + f64::from(point.x),
            f64::from(oy) + f64::from(point.y),
            point.z,
            true,
        );
    }
    if more.report {
        crate::ui::context::request(
            ui.ctx(),
            crate::ui::context::CtxAction::ReportAbuse(crate::report_abuse::ReportTarget::Nothing),
        );
    }
    if more.scripts {
        s.scripts.open(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::land::powers;
    use aurora_net::GroupMembership;

    fn reaches(parcel: &ParcelInfo, region: u32) -> Vec<(&'static str, Reach)> {
        who_can(parcel, region).into_iter().map(|w| (w.icon, w.reach)).collect()
    }

    /// The demo parcel of the mockup: building, entry and scripts for the
    /// group, flying for all, the terrain for the owner.
    #[test]
    fn the_shade_eases_in_and_holds() {
        let ramp = shade_ramp();
        let alphas: Vec<u8> = ramp.pixels.iter().map(|c| c.a()).collect();
        assert_eq!(alphas.first(), Some(&0), "nothing where it starts");
        assert_eq!(alphas.last(), Some(&255), "full at the end of the ramp");
        assert!(alphas.windows(2).all(|w| w[1] >= w[0]), "{alphas:?}");
        // eased: it starts and ends slowly
        assert!(alphas[4] < 10 && alphas[59] > 245, "{alphas:?}");
        // the ramp ends at `full_at`; the clamped last texel holds the rest
        let uv = shade_uv(200.0, 250.0, 300.0);
        assert_eq!(uv.min, pos2(0.0, 0.0));
        assert!((uv.max.y - 2.0).abs() < 1e-6);
        assert!(shade_uv(200.0, 200.0, 300.0).max.y.is_finite());
    }

    #[test]
    fn the_lead_is_the_first_sentence() {
        assert_eq!(
            lead_split("A quiet harbour. Everyone is welcome."),
            Some(("A quiet harbour.", " Everyone is welcome."))
        );
        assert_eq!(lead_split("Welcome! Have fun"), Some(("Welcome!", " Have fun")));
        assert_eq!(lead_split("Shop\nOpen daily"), Some(("Shop", "\nOpen daily")));
        assert_eq!(lead_split("静かな港。ようこそ"), Some(("静かな港。", "ようこそ")));
        // one sentence, or none: no lead
        assert_eq!(lead_split("Just one sentence."), None);
        assert_eq!(lead_split("No full stop here"), None);
        // a dot inside a word or a number does not end the sentence
        assert_eq!(lead_split("Version 1.5 is out"), None);
        assert_eq!(
            lead_split("Visit example.com today. Bye"),
            Some(("Visit example.com today.", " Bye"))
        );
    }

    #[test]
    fn who_can_says_who_may_do_what() {
        let parcel = ParcelInfo {
            flags: pf::ALLOW_FLY
                | pf::CREATE_GROUP_OBJECTS
                | pf::ALLOW_GROUP_SCRIPTS
                | pf::ALLOW_GROUP_OBJECT_ENTRY
                | pf::ALLOW_VOICE_CHAT
                | pf::RESTRICT_PUSHOBJECT,
            ..Default::default()
        };
        assert_eq!(
            reaches(&parcel, rf::ALLOW_VOICE),
            vec![
                ("plane-tilt-filled", Reach::Everyone),
                ("box", Reach::Group),
                ("package-import", Reach::Group),
                ("code", Reach::Group),
                ("mountain-filled", Reach::Owner),
            ]
        );
        let land: Vec<bool> = on_this_land(&parcel, rf::ALLOW_VOICE).iter().map(|t| t.on).collect();
        assert_eq!(land, vec![false, false, true], "safe, no pushing, voice");
        // each reach has its own word and badge: never the colour alone
        let words = [Reach::Everyone, Reach::Group, Reach::Owner, Reach::Nobody].map(Reach::word);
        for (i, a) in words.iter().enumerate() {
            for b in &words[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(Reach::Everyone.badge(), Reach::Group.badge());
        assert_ne!(Reach::Group.badge(), Reach::Owner.badge());
    }

    #[test]
    fn the_region_overrides_the_parcel() {
        let parcel = ParcelInfo {
            flags: pf::ALLOW_FLY | pf::ALLOW_OTHER_SCRIPTS | pf::ALLOW_VOICE_CHAT | pf::CREATE_OBJECTS | pf::ALLOW_TERRAFORM,
            ..Default::default()
        };
        let regions = rf::BLOCK_FLY | rf::ESTATE_SKIP_SCRIPTS | rf::RESTRICT_PUSHOBJECT | rf::ALLOW_DAMAGE | rf::BLOCK_TERRAFORM;
        let r = reaches(&parcel, regions);
        assert_eq!(r[0], ("plane-tilt-filled", Reach::Nobody));
        assert_eq!(r[1], ("box", Reach::Everyone), "building is the parcel's alone");
        assert_eq!(r[3], ("code", Reach::Nobody));
        assert_eq!(r[4], ("mountain-filled", Reach::Nobody));
        let land: Vec<bool> = on_this_land(&parcel, regions).iter().map(|t| t.on).collect();
        assert_eq!(land, vec![true, false, false], "damage on, no pushing, no voice in the region");
        let scripts = &who_can(&parcel, rf::ESTATE_SKIP_SCRIPTS)[3];
        assert_eq!(
            scripts.tip,
            aurora_i18n::tr!("ui-parcel-icons-an-administrator-has-temporarily-stopped-scripts-in-this-region")
        );
        // a push restriction set by the region shows on the parcel too
        let overridden = ParcelInfo {
            region_push_override: true,
            ..Default::default()
        };
        assert!(!on_this_land(&overridden, 0)[1].on);
    }

    #[test]
    fn access_like_the_access_tab() {
        let mut parcel = ParcelInfo {
            region_allow_access_override: true,
            ..Default::default()
        };
        assert_eq!(access(&parcel), Access::Everyone);
        parcel.flags = pf::USE_ACCESS_LIST;
        assert_eq!(access(&parcel), Access::ListOnly);
        parcel.flags |= pf::USE_ACCESS_GROUP;
        assert_eq!(access(&parcel), Access::GroupAndList);
        // the estate does not let the parcel restrict access
        parcel.region_allow_access_override = false;
        assert_eq!(access(&parcel), Access::Everyone);
    }

    #[test]
    fn arrival_and_place() {
        let mut parcel = ParcelInfo {
            landing_type: 1,
            user_location: Vec3::new(140.2, 129.6, 25.4),
            aabb_min: Vec3::new(128.0, 128.0, 0.0),
            aabb_max: Vec3::new(256.0, 256.0, 0.0),
            ..Default::default()
        };
        assert_eq!(
            arrival(&parcel),
            aurora_i18n::tr!("ui-land-overview-arrival-fixed-at", position = "140, 130, 25".to_string())
        );
        assert_eq!(place_point(&parcel, |_, _| 0.0), parcel.user_location);
        parcel.user_location = Vec3::ZERO;
        assert_eq!(arrival(&parcel), aurora_i18n::tr!("ui-land-overview-arrival-fixed"));
        // no landing point: the middle of the parcel, on the ground
        assert_eq!(place_point(&parcel, |x, y| (x + y) / 100.0), Vec3::new(192.0, 192.0, 3.84));
        parcel.landing_type = 0;
        assert_eq!(arrival(&parcel), aurora_i18n::tr!("ui-land-overview-arrival-blocked"));
        parcel.landing_type = 2;
        assert_eq!(arrival(&parcel), aurora_i18n::tr!("ui-land-overview-arrival-anywhere"));
    }

    #[test]
    fn small_texts() {
        assert_eq!(stream_host("http://radio.demo.invalid:8000/"), "radio.demo.invalid:8000");
        assert_eq!(stream_host("radio.demo.invalid"), "radio.demo.invalid");
        // 2025-03-12 18:00 UTC = 11:00 PDT
        assert_eq!(
            day(1_741_802_400),
            aurora_i18n::tr!(
                "ui-land-overview-date",
                day = "12".to_string(),
                month = aurora_i18n::tr!("extra-mar").to_owned(),
                year = "2025".to_string()
            )
        );
        assert!(objects_left(10_500, 15_000).contains(&aurora_i18n::integer(4500)));
        assert_eq!(
            objects_left(16_200, 15_000),
            aurora_i18n::tr!("ui-land-mod-objects-over-capacity", count = 1200_i64)
        );
    }

    #[test]
    fn the_share_of_the_region() {
        let region = 256.0 * 256.0;
        assert_eq!(
            region_share(4096, region),
            Some(aurora_i18n::tr!("ui-land-facts-region-fraction", parts = 16_i64))
        );
        assert_eq!(
            region_share(65_536, region).as_deref(),
            Some(aurora_i18n::tr!("ui-land-facts-whole-region"))
        );
        assert_eq!(
            region_share(5000, region),
            Some(aurora_i18n::tr!("ui-land-facts-region-percent", percent = 8_i64))
        );
        assert_eq!(region_share(512, 0.0), None, "the region's size not known");
    }

    fn view(parcel: ParcelInfo, agent: Uuid, groups: Vec<GroupMembership>) -> View {
        View {
            parcel: Some(std::sync::Arc::new(parcel)),
            handle: 0,
            region: None,
            agent,
            god: false,
            groups,
            same_region: true,
            now: 0,
        }
    }

    /// The camera of the title bar and the pass follow the rights: the
    /// owner, an officer with the identity power, not a visitor.
    #[test]
    fn rights_decide_the_picture_and_the_pass() {
        let (me, other, group) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(9));
        let member = |powers: u64| GroupMembership {
            id: group,
            name: String::new(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        };
        let leased = |owner: Uuid| ParcelInfo {
            owner_id: owner,
            group_id: group,
            is_group_owned: owner == group,
            status: aurora_net::land::OS_LEASED,
            flags: pf::USE_PASS_LIST,
            ..Default::default()
        };
        // owner
        let v = view(leased(me), me, Vec::new());
        assert!(can_change_picture(&v));
        assert_eq!(
            pass_refusal(v.parcel.as_deref().unwrap(), me, false),
            Some(NoPass::Own),
            "no pass for one's own land"
        );
        // officer of the owning group with GP_LAND_CHANGE_IDENTITY
        let v = view(leased(group), me, vec![member(powers::LAND_CHANGE_IDENTITY)]);
        assert!(can_change_picture(&v));
        // a member without the power, and a visitor
        assert!(!can_change_picture(&view(leased(group), me, vec![member(0)])));
        let v = view(leased(other), me, Vec::new());
        assert!(!can_change_picture(&v));
        assert!(can_buy_pass(v.parcel.as_deref().unwrap(), me, false));
        // isCollisionBanned refuses it; a parcel without passes says so
        assert_eq!(pass_refusal(v.parcel.as_deref().unwrap(), me, true), Some(NoPass::Banned));
        let mut closed = leased(other);
        closed.flags = 0;
        assert_eq!(pass_refusal(&closed, me, false), Some(NoPass::NotSold));
    }

    #[test]
    fn an_excerpt_fades_to_nothing() {
        let ctx = egui::Context::default();
        let mut out = None;
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = ui.painter().layout(
                "one\ntwo\nthree\nfour".to_owned(),
                egui::FontId::proportional(14.0),
                Color32::RED,
                400.0,
            );
            out = Some(faded(&galley, 10.0, galley.size().y - 1.0));
        }));
        let g = out.expect("laid out");
        let first = g
            .rows
            .first()
            .and_then(|r| r.row.visuals.mesh.vertices.first())
            .map(|v| v.color.a());
        let last = g.rows.last().and_then(|r| r.row.visuals.mesh.vertices.last()).map(|v| v.color.a());
        assert_eq!(first, Some(255));
        assert!(last.is_some_and(|a| a < 40), "{last:?}");
    }
}
