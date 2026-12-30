// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbanduration.cpp, newview/llfloaterbanduration.h
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llfloaterland.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "People" of the Aurora About Land (`aurora.rs`): the banned and allowed
//! residents of LLPanelLandAccess side by side (one at a time in a compact
//! window), each list with a name field that suggests who is around, the
//! friends and the name search's results, and "Choose", which opens the
//! resident picker as the panel's Add buttons do (a ban takes one of
//! LLFloaterBanDuration's durations as a quick pick, and offers who is
//! nearby as chips), rows with
//! a round picture, the name and user name, how long the entry lasts and ×. The lists go out at once
//! as the panels send them (`Land::send_lists`), with an Undo of a few
//! seconds; the CSV export / import of FS:PP and LLFloaterBanDuration are
//! the classic window's. The object owners of LLPanelLandObjects
//! (`owners_card`) are drawn in Manage › Objects.

use super::aurora::{Pictures, Size, semibold};
use super::dialogs::Confirm;
use super::manage::{card_begin, card_end, missing_power};
use super::overview::{FOOT_H, GAP, card, foot_face, inside};
use super::{Dialog, LandUi, PickFor, View};
use crate::theme::Palette;
use crate::ui::sheet::{matches, names};
use crate::ui::widgets;
use crate::world::World;
use crate::world::land::{OwnerList, add_entry, powers};
use crate::world::names::NameScope;
use aurora_net::land::{AL_ACCESS, AL_BAN, AccessEntry, ObjectOwner, PARCEL_MAX_ACCESS_LIST};
use egui::{Rect, RichText, Sense, Vec2, pos2, vec2};
use uuid::Uuid;

/// The time an entry has left, "4 h" or "24 min"; None for always.
pub(super) fn time_left(time: i32, now: i64) -> Option<String> {
    if time == 0 {
        return None;
    }
    let s = (i64::from(time) - now).max(0);
    Some(if s >= 3600 {
        format!("{} h", s / 3600)
    } else if s >= 60 {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    })
}

/// "today 09:12", "yesterday", a weekday, then the date: when an owner's
/// newest object came, in SLT.
pub(super) fn when(secs: i64, now: i64) -> String {
    let (y, m, d, w, h, mi, _) = super::slt_parts(secs);
    let (ny, nm, nd, ..) = super::slt_parts(now);
    let days = (now - secs).div_euclid(86_400);
    if (y, m, d) == (ny, nm, nd) {
        aurora_i18n::tr!("ui-land-people-today", time = format!("{h:02}:{mi:02}"))
    } else if (0..2).contains(&days) && super::slt_parts(now - 86_400).2 == d {
        aurora_i18n::tr!("ui-land-people-yesterday").to_owned()
    } else if (0..7).contains(&days) {
        super::weekdays()[w].to_owned()
    } else {
        super::overview::day(secs)
    }
}

/// The ban durations of the ban field, in seconds (0 = always): the
/// LLFloaterBanDuration choice, as four quick picks.
const DURATIONS: [i64; 4] = [0, 3600, 86_400, 7 * 86_400];
/// How long a list change can be undone, in seconds.
const UNDO_SECS: f64 = 10.0;
/// Height of a resident's row: a picture, a name and a user name.
const ROW: f32 = 42.0;
/// The most suggestions under a name field.
const MAX_SUGGESTIONS: usize = 6;
/// The name search starts once the typing has paused this long (seconds).
const SEARCH_PAUSE: f64 = 0.45;

/// The last change made on this page, to take back with "Undo" (the lists
/// go out at once, `Land::send_lists`).
#[derive(Clone, Debug)]
pub(super) struct ListUndo {
    /// The parcel the lists belong to (region, local id).
    pub parcel: (aurora_net::RegionHandle, i32),
    /// The residents the change touched and their entries in each list
    /// before it (a ban takes the resident off Always allowed, an allow off
    /// the bans): Undo puts back only those, in the lists as they are then
    /// (a reply that came meanwhile is kept).
    pub touched: Vec<Uuid>,
    /// The lists the change sent (AL_* bits): Undo sends each of them back,
    /// even when a late reply already shows them as they were.
    pub lists: u32,
    pub access: Vec<AccessEntry>,
    pub bans: Vec<AccessEntry>,
    /// What was done, for the bottom bar.
    pub words: String,
    /// Until when (egui time) it can be undone.
    pub until: f64,
}

/// The suggestions under a name field, in this order: who is around
/// (nearest first), the friends of that name (`friend_rows`), then the name
/// search's results, without the residents in `skip` (already on that list)
/// and without doubles. Rows are (id, name, what is said beside it).
pub(super) fn suggestions(
    query: &str,
    near: &[(Uuid, String, String)],
    friends: &[(Uuid, String, String)],
    found: Option<&[(Uuid, String, String)]>,
    skip: &[Uuid],
) -> Vec<(Uuid, String, String)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(Uuid, String, String)> = Vec::new();
    let near_hits = near.iter().filter(|(_, name, _)| name.to_lowercase().contains(&q));
    for row in near_hits.chain(friends).chain(found.unwrap_or_default()) {
        if out.len() >= MAX_SUGGESTIONS {
            break;
        }
        if !skip.contains(&row.0) && !out.iter().any(|o| o.0 == row.0) {
            out.push(row.clone());
        }
    }
    out
}

/// The friends whose display name or user name holds `query`, by name, with
/// the user name beside it. Both are looked at even when Preferences hides
/// one, as the grid's name search does. As in the picker's Friends tab, RLVa
/// @shownames hides none of them: they are known besides the world
/// (`NameScope::Roster`).
fn friend_rows(world: &mut World, query: &str) -> Vec<(Uuid, String, String)> {
    let ids: Vec<Uuid> = world.social.friends.iter().map(|f| f.id).collect();
    let mut rows: Vec<(Uuid, String, String)> = ids
        .into_iter()
        .filter_map(|id| {
            let (name, user) = names(world, &id);
            let known = world.social.avatar_names.get_in(NameScope::Roster, &id);
            let found = matches(query, &name, user.as_deref())
                || known.is_some_and(|n| matches(query, &n.display_name, Some(&n.username)) || matches(query, &n.user_name(), None));
            found.then(|| (id, name, user.unwrap_or_default()))
        })
        .collect();
    rows.sort_by_key(|r| crate::natural_order::key(&r.1));
    rows
}

/// The parcel selected now (region, local id).
pub(super) fn parcel_here(world: &World) -> Option<(aurora_net::RegionHandle, i32)> {
    world.land.sel.as_ref().and_then(|sel| sel.local_id().map(|id| (sel.handle, id)))
}

/// "Choose" of a list: the resident picker, for one resident to allow
/// (LLPanelLandAccess::onClickAddAccess) or several to ban
/// (onClickAddBanned).
pub(super) fn open_picker(s: &mut LandUi, world: &World, kind: u32) {
    s.pick_for = Some(PickFor::People {
        kind,
        parcel: parcel_here(world),
    });
    s.picker.open("land_avatar_picker", kind == AL_BAN);
}

/// Who the resident picker chose for a list of `parcel`: put on it as from
/// the name field, unless another parcel was selected meanwhile (the
/// reference viewers' callbacks then change that other one).
pub(super) fn picked(
    s: &mut LandUi,
    world: &mut World,
    kind: u32,
    parcel: Option<(aurora_net::RegionHandle, i32)>,
    ids: &[Uuid],
    now: i64,
    now_t: f64,
) {
    if parcel.is_some() && parcel == parcel_here(world) {
        put_on(s, world, kind, ids, now, now_t);
    } else {
        log::info!("land: residents chosen for another parcel were dropped");
    }
}

/// Put residents on a list, a ban for the duration picked on the page
/// (LLFloaterBanDuration's question is the page's quick pick), and keep the
/// change for Undo. Who the list does not take (the parcel's owner, one too
/// many) is left out of both.
fn put_on(s: &mut LandUi, world: &mut World, kind: u32, ids: &[Uuid], now: i64, now_t: f64) {
    let ban = kind == AL_BAN;
    let time = if ban { ban_time(s.ban_pick, now) } else { 0 };
    let Some(sel) = world.land.sel.as_ref() else {
        return;
    };
    let Some(owner) = sel.parcel.as_ref().map(|p| p.owner_id) else {
        return;
    };
    let mut after = if ban { sel.bans.clone() } else { sel.access.clone() };
    let ids: Vec<Uuid> = ids.iter().copied().filter(|id| add_entry(&mut after, &owner, *id, time)).collect();
    let words = match ids.as_slice() {
        [] => return,
        [id] => {
            let (name, _) = names(world, id);
            if ban {
                aurora_i18n::tr!("ui-land-p-did-ban", name = name)
            } else {
                aurora_i18n::tr!("ui-land-p-did-allow", name = name)
            }
        }
        _ => aurora_i18n::tr!("ui-land-p-did-ban-several", count = ids.len() as i64),
    };
    remember(s, world, kind, &ids, words, now_t);
    if ban {
        super::access::add_banned(world, &ids, time);
    } else {
        super::access::add_allowed(world, &ids);
    }
}

/// The expiry time of a ban of `DURATIONS[pick]` from `now` (0 = always).
pub(super) fn ban_time(pick: usize, now: i64) -> i32 {
    match DURATIONS.get(pick).copied().unwrap_or(0) {
        0 => 0,
        secs => i32::try_from(now + secs).unwrap_or(i32::MAX),
    }
}

/// The page: Banned and Always allowed side by side, or in a compact window
/// one of them with a tile that turns to the other; each with its name
/// field, and the bottom bar that says the changes go out at once and
/// offers Undo. `preview`: "View as" is on, nothing can be changed.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    pics: &Pictures,
    preview: bool,
    size: Size,
) {
    if v.parcel.is_none() {
        return;
    }
    let now_t = ui.input(|i| i.time);
    let here = parcel_here(world);
    if s.list_undo.as_ref().is_some_and(|u| u.until < now_t || Some(u.parcel) != here) {
        s.list_undo = None;
    }
    let avail = ui.available_rect_before_wrap();
    let window = widgets::floater_backdrop(ui).map_or(avail.expand(8.0), |(_, r)| r);
    let foot = Rect::from_min_max(pos2(window.left(), window.bottom() - FOOT_H), window.max);
    let body = Rect::from_min_max(avail.min, pos2(avail.right(), (foot.top() - GAP).max(avail.top())));
    ui.allocate_rect(avail, Sense::hover());
    if size == Size::Compact {
        let shown = if s.people_list == AL_ACCESS { AL_ACCESS } else { AL_BAN };
        let other = if shown == AL_BAN { AL_ACCESS } else { AL_BAN };
        if list_card(ui, p, s, v, world, pics, shown, preview, body, now_t, Some(other)) {
            s.people_list = other;
        }
    } else {
        let w = (body.width() - GAP) / 2.0;
        let ban_rect = Rect::from_min_size(body.min, vec2(w, body.height()));
        let allow_rect = Rect::from_min_max(pos2(body.left() + w + GAP, body.top()), body.max);
        list_card(ui, p, s, v, world, pics, AL_BAN, preview, ban_rect, now_t, None);
        list_card(ui, p, s, v, world, pics, AL_ACCESS, preview, allow_rect, now_t, None);
    }
    // nothing is sent while previewing, Undo included
    if preview {
        s.list_undo = None;
    }
    footer(ui, p, s, world, foot, now_t);
    // an import finished while previewing waits for the preview to end
    super::access::poll_files(s, world, preview);
}

/// The bottom bar: what the page's changes do, or the last change and Undo.
fn footer(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &mut World, foot: Rect, now_t: f64) {
    foot_face(ui, p, foot);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(foot.shrink2(vec2(14.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(foot);
    let ui = &mut child;
    ui.spacing_mut().item_spacing.x = 8.0;
    match s.list_undo.clone() {
        Some(undo) => {
            widgets::glyph(ui, "circle-check-filled", p.teal, 14.0);
            ui.label(RichText::new(&undo.words).size(12.5).color(p.ink));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64((undo.until - now_t).max(0.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::action_button(
                    ui,
                    p,
                    "arrow-back-up",
                    aurora_i18n::tr!("ui-land-m-undo"),
                    widgets::ActionKind::Flat,
                    vec2(0.0, 28.0),
                )
                .clicked()
                    && let Some(sel) = world.land.sel.as_mut()
                {
                    // each list the change sent, back as it was for those
                    // residents; nothing changes when one would go past
                    // its limit (an addition made since keeps its place)
                    let access = undone(&sel.access, &undo.touched, &undo.access);
                    let bans = undone(&sel.bans, &undo.touched, &undo.bans);
                    if fits(&access, &bans) {
                        if undo.lists & AL_ACCESS != 0 {
                            sel.access = access;
                        }
                        if undo.lists & AL_BAN != 0 {
                            sel.bans = bans;
                        }
                        sel.revision += 1;
                        world.land.send_lists(undo.lists);
                    } else {
                        s.dialog = Some(super::Dialog::Message(aurora_i18n::tr!(
                            "ui-land-p-undo-full",
                            max = PARCEL_MAX_ACCESS_LIST as i64
                        )));
                    }
                    s.list_undo = None;
                }
            });
        }
        None => {
            ui.label(RichText::new(aurora_i18n::tr!("ui-land-p-sent")).size(12.5).color(p.muted));
        }
    }
}

/// Keep the two lists as they are now, before a change `words` says.
fn remember(s: &mut LandUi, world: &World, list: u32, touched: &[Uuid], words: String, now_t: f64) {
    let Some(sel) = world.land.sel.as_ref() else {
        return;
    };
    let Some(local) = sel.local_id() else {
        return;
    };
    let of = |list: &[AccessEntry]| -> Vec<AccessEntry> { list.iter().filter(|e| touched.contains(&e.id)).cloned().collect() };
    let (access, bans) = (of(&sel.access), of(&sel.bans));
    // a ban takes the resident off Always allowed, an allow off the bans
    let other = if list == AL_BAN { AL_ACCESS } else { AL_BAN };
    let moved = if other == AL_ACCESS { !access.is_empty() } else { !bans.is_empty() };
    s.list_undo = Some(ListUndo {
        parcel: (sel.handle, local),
        touched: touched.to_vec(),
        lists: list | if moved { other } else { 0 },
        access,
        bans,
        words,
        until: now_t + UNDO_SECS,
    });
}

/// `list` with a change taken back: the residents it touched leave, and
/// their entries from before (`before`) come back as they were.
fn undone(list: &[AccessEntry], touched: &[Uuid], before: &[AccessEntry]) -> Vec<AccessEntry> {
    let mut out: Vec<AccessEntry> = list.iter().filter(|e| !touched.contains(&e.id)).cloned().collect();
    out.extend(before.iter().cloned());
    out
}

/// Whether both lists stay within the simulator's limit.
fn fits(access: &[AccessEntry], bans: &[AccessEntry]) -> bool {
    access.len() <= PARCEL_MAX_ACCESS_LIST && bans.len() <= PARCEL_MAX_ACCESS_LIST
}

/// A list's card: its head (what the list does, how many it holds of the
/// most it may, import and export), its name field, for the bans their
/// duration and who is nearby, then its rows. `other`, in a compact window:
/// the list the head's tile turns to; true when it is clicked.
#[allow(clippy::too_many_arguments)]
fn list_card(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    pics: &Pictures,
    kind: u32,
    preview: bool,
    rect: Rect,
    now_t: f64,
    other: Option<u32>,
) -> bool {
    let ban = kind == AL_BAN;
    let tint = if ban { p.danger } else { p.teal };
    card(ui, p, rect, false);
    // the lists' coloured edges: red for the banned, teal for the allowed
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.0, tint.gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    let mut child = inside(ui, rect.shrink(14.0));
    let ui = &mut child;
    let parcel = v.parcel.clone();
    let override_ok = parcel.as_ref().is_some_and(|p| p.region_allow_access_override);
    // the estate owner may not let parcel owners manage access
    let power = if ban {
        powers::LAND_MANAGE_BANNED
    } else {
        powers::LAND_MANAGE_ALLOWED
    };
    let can = !preview && v.can(power) && (ban || override_ok);
    let lists = world.land.sel.as_ref().map(|sel| (sel.bans.clone(), sel.access.clone()));
    let (bans, allowed) = lists.unwrap_or_default();
    let list = if ban { bans.clone() } else { allowed.clone() };
    let full = list.len() >= PARCEL_MAX_ACCESS_LIST;
    let compact = other.is_some();

    // head: tile, title and what the list does; the count; import, export
    // (beside the field when compact) or the other list's tile
    let width = ui.available_width();
    let (head, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
    let mut right = head.right();
    let mut turned = false;
    if let Some(o) = other {
        let other_list = if o == AL_BAN { &bans } else { &allowed };
        let tile = Rect::from_min_max(pos2(right - 150.0, head.top()), head.max);
        turned = other_tile(ui, p, world, pics, s, o, other_list, tile);
        right = tile.left() - 12.0;
    } else {
        let mut icons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        icons.spacing_mut().item_spacing.x = 4.0;
        file_buttons(&mut icons, p, s, world, kind, &list, can && !full);
        right = icons.min_rect().left() - 10.0;
    }
    let num = ui.painter().layout_job(semibold(
        ui,
        &aurora_i18n::integer(list.len() as i64),
        18.0,
        if full { p.amber } else { p.ink },
    ));
    let of = ui.painter().layout_no_wrap(
        aurora_i18n::tr!("ui-land-p-of-max", max = PARCEL_MAX_ACCESS_LIST as i64),
        egui::FontId::proportional(10.5),
        p.muted,
    );
    let block_w = num.size().x.max(of.size().x);
    let mid = right - block_w / 2.0;
    let total = num.size().y + of.size().y;
    let top = head.center().y - total / 2.0;
    let num_h = num.size().y;
    let of_w = of.size().x;
    ui.painter().galley(pos2(mid - num.size().x / 2.0, top), num, p.ink);
    ui.painter().galley(pos2(mid - of_w / 2.0, top + num_h), of, p.muted);
    let right = right - block_w - 12.0;
    let tile = Rect::from_min_size(pos2(head.left(), head.center().y - 15.0), Vec2::splat(30.0));
    ui.painter().rect_filled(tile, radius, tint.gamma_multiply(0.16));
    crate::ui::sheet::icon_at(ui, if ban { "ban" } else { "user-check" }, tile.center(), 16.0, tint);
    let x = tile.right() + 10.0;
    let title = if ban {
        aurora_i18n::tr!("ui-land-people-banned")
    } else {
        aurora_i18n::tr!("ui-land-people-allowed")
    };
    let mut job = semibold(ui, title, 15.0, p.ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(20.0));
    let t = ui.painter().layout_job(job);
    let t_h = t.size().y;
    let says = if ban {
        aurora_i18n::tr!("ui-land-people-banned-hint")
    } else {
        aurora_i18n::tr!("ui-land-people-allowed-hint")
    };
    let top = head.center().y - (t_h + 15.0) / 2.0;
    ui.painter().galley(pos2(x, top), t, p.ink);
    widgets::paint_elided(
        ui,
        says,
        pos2(x, top + t_h + 7.5),
        (right - x).max(20.0),
        egui::FontId::proportional(11.5),
        p.muted,
    );
    ui.add_space(10.0);
    if !can
        && !preview
        && let Some(m) = missing_power(v, power)
    {
        ui.label(RichText::new(m).size(11.5).color(p.amber));
        ui.add_space(6.0);
    }

    // the name field, its suggestions; (bans) the duration and who is near
    let on_list: Vec<Uuid> = list.iter().map(|e| e.id).collect();
    let mut taken = if compact {
        // import and export beside the field
        let top = ui.cursor().min;
        let w = ui.available_width();
        let mut icons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(pos2(top.x + w - 60.0, top.y), vec2(60.0, 32.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        icons.spacing_mut().item_spacing.x = 4.0;
        file_buttons(&mut icons, p, s, world, kind, &list, can && !full);
        let mut field = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(top, vec2(w - 66.0, 10_000.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let taken = name_field(&mut field, p, s, world, pics, kind, can && !full, &on_list, now_t);
        let bottom = field.min_rect().bottom().max(top.y + 32.0);
        ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + w, bottom)), Sense::hover());
        taken
    } else {
        name_field(ui, p, s, world, pics, kind, can && !full, &on_list, now_t)
    };
    if ban {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(aurora_i18n::tr!("ui-land-p-for")).size(12.0).color(p.muted));
            let picks = [
                (aurora_i18n::tr!("ui-land-p-permanent"), None),
                (aurora_i18n::tr!("ui-land-p-dur-hour"), None),
                (aurora_i18n::tr!("ui-land-p-dur-day"), None),
                (aurora_i18n::tr!("ui-land-p-dur-week"), None),
            ];
            let w = ui.available_width();
            if let Some(i) = super::manage::choice(ui, p, w, &picks, s.ban_pick, can, false) {
                s.ban_pick = i;
            }
        });
        // who is around and not banned yet: a click bans them (not while
        // RLVa @shownames hides them, as the field's suggestions)
        let near: Vec<(Uuid, String, String)> = if world.rlva.has("shownames") {
            Vec::new()
        } else {
            crate::ui::avatar_picker::near_rows(world)
                .into_iter()
                .filter(|n| !on_list.contains(&n.0))
                .take(if compact { 2 } else { 3 })
                .collect()
        };
        if !near.is_empty() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(aurora_i18n::tr!("ui-land-p-nearby")).size(12.0).color(p.muted));
                // only the chips that fit: one past the card's edge would
                // widen the list under it and push its chips and its × out
                for (id, name, far) in &near {
                    match near_chip(ui, p, s, pics, *id, name, if compact { "" } else { far }, can && !full) {
                        None => break,
                        Some(true) => taken = Some(*id),
                        Some(false) => {}
                    }
                }
            });
        }
    }
    if let Some(id) = taken {
        put_on(s, world, kind, &[id], v.now, now_t);
    }
    ui.add_space(10.0);

    // the rows
    let mut rows: Vec<(AccessEntry, String, Option<String>)> = list
        .iter()
        .map(|e| {
            let (name, user) = names(world, &e.id);
            (*e, name, user)
        })
        .collect();
    rows.sort_by_key(|r| crate::natural_order::key(&r.1));
    let selected = if ban { &mut s.ban_sel } else { &mut s.access_sel };
    selected.retain(|id| list.iter().any(|e| e.id == *id));
    let picked: Vec<Uuid> = selected.iter().copied().collect();
    let bar_h = if picked.is_empty() { 0.0 } else { 32.0 };
    let list_h = (ui.available_height() - bar_h).max(ROW);
    let mut remove: Vec<Uuid> = Vec::new();
    let mut duration: Option<Vec<Uuid>> = None;
    let mut toggle: Option<Uuid> = None;
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("land_people", kind))
        .max_width(width)
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if rows.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new(aurora_i18n::tr!("status-empty")).size(12.0).color(p.muted_dim));
            }
            let w = ui.available_width();
            for (i, (e, name, user)) in rows.iter().enumerate() {
                let left = time_left(e.time, v.now);
                if !pics.avatars.contains_key(&e.id) {
                    s.wanted_pics.insert(e.id);
                }
                let shown = RowShown {
                    name,
                    user: user.as_deref(),
                    left: left.as_deref(),
                    selected: picked.contains(&e.id),
                    divider: i > 0,
                };
                match row(ui, p, world, pics, e, &shown, can, ban, w) {
                    Some(RowAction::Toggle) => toggle = Some(e.id),
                    Some(RowAction::Remove) => remove = vec![e.id],
                    Some(RowAction::Duration) => duration = Some(vec![e.id]),
                    None => {}
                }
            }
        });
    if let Some(id) = toggle {
        let selected = if ban { &mut s.ban_sel } else { &mut s.access_sel };
        if !selected.remove(&id) {
            selected.insert(id);
        }
    }

    // what is selected and what can be done with it
    if !picked.is_empty() {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-land-people-selected", count = picked.len() as i64))
                    .size(12.0)
                    .color(p.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::action_button_if(
                    ui,
                    p,
                    "",
                    aurora_i18n::tr!("ui-land-people-remove"),
                    widgets::ActionKind::Flat,
                    vec2(0.0, 26.0),
                    can,
                )
                .clicked()
                {
                    remove = picked.clone();
                }
                if ban
                    && widgets::action_button_if(
                        ui,
                        p,
                        "",
                        aurora_i18n::tr!("ui-land-p-change-duration"),
                        widgets::ActionKind::Flat,
                        vec2(0.0, 26.0),
                        can,
                    )
                    .clicked()
                {
                    duration = Some(picked.clone());
                }
            });
        });
    }

    if !remove.is_empty() {
        remember(
            s,
            world,
            if ban { AL_BAN } else { AL_ACCESS },
            &remove,
            aurora_i18n::tr!("ui-land-p-did-remove", count = remove.len() as i64),
            now_t,
        );
        if let Some(sel) = world.land.sel.as_mut() {
            if ban {
                sel.bans.retain(|e| !remove.contains(&e.id));
            } else {
                sel.access.retain(|e| !remove.contains(&e.id));
            }
            sel.revision += 1;
            world.land.send_lists(kind);
        }
        if ban {
            s.ban_sel.clear();
        } else {
            s.access_sel.clear();
        }
    }
    if let Some(ids) = duration {
        // LLFloaterBanDuration for residents already banned
        s.dialog = Some(Dialog::BanDuration {
            ids,
            temporary: true,
            hours: 1,
            replace: true,
        });
    }
    turned
}

/// Import and export of a list (FS:PP's CSV), as two icon buttons.
fn file_buttons(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &World, kind: u32, list: &[AccessEntry], can_add: bool) {
    let ban = kind == AL_BAN;
    // one file job at a time: a second one would drop the first's result
    let free = s.file_job.is_none() && s.import_waiting.is_none();
    if widgets::icon_button(
        ui,
        p,
        "file-export",
        aurora_i18n::tr!("ui-land-access-export"),
        free && !list.is_empty(),
    ) {
        let file = if ban { "land_banned_list.csv" } else { "land_access_list.csv" };
        let csv = super::access::export_csv(list, |id| world.social.name_in(NameScope::Roster, id));
        s.file_job = Some(super::files::save(file, csv));
    }
    if widgets::icon_button(
        ui,
        p,
        "file-import",
        aurora_i18n::tr!("ui-land-access-import-a-csv-file-containing-only-valid-uuids-one"),
        free && can_add,
    ) {
        s.file_job = Some(super::files::open(kind));
        s.file_for = world.land.sel.as_ref().and_then(|sel| sel.local_id().map(|id| (sel.handle, id)));
    }
}

/// The compact window's tile for the list not shown: an arrow, its name,
/// the first pictures and how many. True when clicked.
#[allow(clippy::too_many_arguments)]
fn other_tile(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    pics: &Pictures,
    s: &mut LandUi,
    kind: u32,
    list: &[AccessEntry],
    rect: Rect,
) -> bool {
    let tint = if kind == AL_BAN { p.danger } else { p.teal };
    let r = ui.interact(rect, ui.scope_id().with(("land_people_other", kind)), Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let face = if r.hovered() {
        tint.gamma_multiply(0.16)
    } else {
        tint.gamma_multiply(0.09)
    };
    ui.painter().rect_filled(rect, radius, face);
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.0, tint.gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    crate::ui::sheet::icon_at(ui, "chevron-left", pos2(rect.left() + 12.0, rect.center().y), 12.0, p.muted);
    let x = rect.left() + 24.0;
    let title = if kind == AL_BAN {
        aurora_i18n::tr!("ui-land-people-banned")
    } else {
        aurora_i18n::tr!("ui-land-people-allowed")
    };
    let mut job = semibold(ui, title, 12.0, tint);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - 8.0 - x);
    let t = ui.painter().layout_job(job);
    ui.painter().galley(pos2(x, rect.top() + 4.0), t, tint);
    let y = rect.bottom() - 12.0;
    let mut dx = x + 8.0;
    for e in list.iter().take(3) {
        let disc = Rect::from_center_size(pos2(dx, y), Vec2::splat(16.0));
        let (name, _) = names(world, &e.id);
        let pic = pics.avatars.get(&e.id);
        if pic.is_none() {
            s.wanted_pics.insert(e.id);
        }
        widgets::avatar_disc(ui, p, disc, pic, &name, false);
        dx += 11.0;
    }
    let n = ui
        .painter()
        .layout_no_wrap(aurora_i18n::integer(list.len() as i64), egui::FontId::proportional(11.5), p.ink);
    let n_h = n.size().y;
    ui.painter().galley(pos2(dx + 4.0, y - n_h / 2.0), n, p.ink);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Someone nearby, as a chip: picture, name and (wide) how far. True when
/// clicked; `None`, and nothing drawn, when it does not fit the line.
#[allow(clippy::too_many_arguments)]
fn near_chip(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, pics: &Pictures, id: Uuid, name: &str, far: &str, can: bool) -> Option<bool> {
    let font = egui::FontId::proportional(12.0);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, p.ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(120.0);
    let n = ui.painter().layout_job(job);
    let f = ui
        .painter()
        .layout_no_wrap(far.to_owned(), egui::FontId::proportional(11.0), p.muted);
    let far_w = if far.is_empty() { 0.0 } else { f.size().x + 6.0 };
    let size = vec2(6.0 + 18.0 + 6.0 + n.size().x + far_w + 8.0, 26.0);
    if size.x > ui.available_width() {
        return None;
    }
    // its id is the resident's: the chips follow the distance, and a press
    // must not be credited to whoever takes its place before the release
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let r = ui.interact(
        rect,
        ui.scope_id().with(("near", id)),
        if can { Sense::click() } else { Sense::hover() },
    );
    let radius = ui.visuals().widgets.inactive.corner_radius;
    let face = if can && r.hovered() {
        p.raised
    } else {
        p.raised.gamma_multiply(0.7)
    };
    ui.painter().rect_filled(rect, radius, face);
    let disc = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), Vec2::splat(18.0));
    let pic = pics.avatars.get(&id);
    if pic.is_none() {
        s.wanted_pics.insert(id);
    }
    widgets::avatar_disc(ui, p, disc, pic, name, false);
    let nx = disc.right() + 6.0;
    let n_w = n.size().x;
    let at = crate::ui::widgets::row_text_origin(ui.painter(), &n, nx, rect.center().y);
    ui.painter().galley(at, n, p.ink);
    if !far.is_empty() {
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &f, nx + n_w + 6.0, rect.center().y);
        ui.painter().galley(at, f, p.muted);
    }
    Some(
        can && r
            .on_hover_text(aurora_i18n::tr!("ui-land-p-nearby-tip"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked(),
    )
}

/// The name field of a list, with "Choose" beside it (the resident picker:
/// friends, nearby, by name or UUID): suggestions as the name is typed (who
/// is around, the friends, then the name search), Up and Down to move among
/// them, Enter or a click to take one. Returns the resident taken.
#[allow(clippy::too_many_arguments)]
fn name_field(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    world: &mut World,
    pics: &Pictures,
    kind: u32,
    can: bool,
    on_list: &[Uuid],
    now_t: f64,
) -> Option<Uuid> {
    let ban = kind == AL_BAN;
    let hint = if ban {
        aurora_i18n::tr!("ui-land-p-ban-hint")
    } else {
        aurora_i18n::tr!("ui-land-p-allow-hint")
    };
    let query = if ban { &mut s.ban_query } else { &mut s.allow_query };
    let before = query.clone();
    let mut taken = None;
    let choose = aurora_i18n::tr!("common-choose");
    let gap = 6.0;
    let width = (ui.available_width() - widgets::action_button_fit(ui, "users", choose) - gap).max(60.0);
    let (r, choose) = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let r = ui
                .add_enabled_ui(can, |ui| {
                    // the hint and the name inset and centred, as the other
                    // search fields (`board::search`)
                    let font = egui::FontId::proportional(12.5);
                    let mut margin = widgets::field_text_margin(ui.ctx(), &font);
                    margin.left += 8;
                    widgets::search_text_edit_with_margin(ui, p, query, margin, |edit| {
                        edit.hint_text(RichText::new(hint).size(12.5).color(p.muted))
                            .font(font)
                            .desired_width(width - 8.0)
                            .min_size(vec2(width, 30.0))
                            .align(egui::Align2::LEFT_CENTER)
                    })
                })
                .inner;
            let choose = widgets::action_button_if(ui, p, "users", choose, widgets::ActionKind::Flat, vec2(0.0, 30.0), can)
                .on_hover_text(aurora_i18n::tr!("ui-land-p-choose-tip"))
                .clicked();
            (r, choose)
        })
        .inner;
    let q = query.trim().to_owned();
    if choose {
        open_picker(s, world, kind);
    }
    if q != before.trim() {
        s.people_typed = (kind, now_t);
        s.people_hi = 0;
    }
    // the name search, once the typing pauses (AvatarPickerSearch: 3
    // characters at least, LLFloaterAvatarPicker::onBtnFind). The picker
    // shares it: while it is open, the search is the picker's
    let picking = s.picker.open;
    let searched = world.land.avatar_search.as_ref().map(|(sq, _)| sq.trim().to_owned());
    if !picking && q.chars().count() >= 3 && s.people_typed.0 == kind && searched.as_deref() != Some(q.as_str()) {
        let wait = s.people_typed.1 + SEARCH_PAUSE - now_t;
        if wait <= 0.0 {
            world.land.search_avatars(&q);
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }
    if q.is_empty() {
        return None;
    }
    // who is around, by name: not while RLVa @shownames hides them, as the
    // picker's Nearby tab (`avatar_picker::near_rows`)
    let near = if world.rlva.has("shownames") {
        Vec::new()
    } else {
        crate::ui::avatar_picker::near_rows(world)
    };
    let (found, waiting) = match &world.land.avatar_search {
        Some((sq, Some(list))) if sq.trim() == q => (
            Some(
                list.iter()
                    .map(|a| (a.id, a.display_name.clone(), a.username.clone()))
                    .collect::<Vec<_>>(),
            ),
            false,
        ),
        Some((sq, None)) if sq.trim() == q => (None, true),
        _ => (None, q.chars().count() >= 3),
    };
    let friends = friend_rows(world, &q);
    let rows = suggestions(&q, &near, &friends, found.as_deref(), on_list);
    if r.has_focus() && !rows.is_empty() {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
            s.people_hi = (s.people_hi + 1).min(rows.len() - 1);
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
            s.people_hi = s.people_hi.saturating_sub(1);
        }
    }
    s.people_hi = s.people_hi.min(rows.len().saturating_sub(1));
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && can {
        taken = rows.get(s.people_hi).map(|row| row.0);
    }
    ui.add_space(4.0);
    let w = ui.available_width();
    for (i, (id, name, extra)) in rows.iter().enumerate() {
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
        let radius = ui.visuals().widgets.inactive.corner_radius;
        let lit = i == s.people_hi;
        if lit {
            ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.22));
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.35));
        }
        let disc = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(20.0));
        let pic = pics.avatars.get(id);
        widgets::avatar_disc(ui, p, disc, pic, name, false);
        if pic.is_none() {
            s.wanted_pics.insert(*id);
        }
        let extra_g = ui
            .painter()
            .layout_no_wrap(extra.clone(), egui::FontId::proportional(11.5), p.muted);
        let extra_x = rect.right() - 8.0 - extra_g.size().x;
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &extra_g, extra_x, rect.center().y);
        ui.painter().galley(at, extra_g, p.muted);
        let mut job = semibold(ui, name, 12.5, p.ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width((extra_x - disc.right() - 18.0).max(20.0));
        let g = ui.painter().layout_job(job);
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, disc.right() + 9.0, rect.center().y);
        ui.painter().galley(at, g, p.ink);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && can {
            taken = Some(*id);
        }
    }
    // (a name the picker keeps from being searched is neither)
    if (rows.is_empty() || waiting) && !(waiting && picking) {
        let text = if waiting {
            aurora_i18n::tr!("ui-land-p-searching")
        } else if q.chars().count() < 3 {
            aurora_i18n::tr!("ui-land-p-type-more")
        } else {
            aurora_i18n::tr!("ui-land-p-nobody")
        };
        ui.add_space(2.0);
        ui.label(RichText::new(text).size(12.0).color(p.muted));
    }
    if taken.is_some() {
        if ban {
            s.ban_query.clear();
        } else {
            s.allow_query.clear();
        }
        s.people_hi = 0;
    }
    taken
}

/// What a click on a row asks for.
enum RowAction {
    Toggle,
    Remove,
    Duration,
}

/// What a row shows of its resident.
struct RowShown<'a> {
    name: &'a str,
    /// The user name under the name, when the names differ.
    user: Option<&'a str>,
    /// How long the entry has left; None for always.
    left: Option<&'a str>,
    selected: bool,
    divider: bool,
}

/// A resident's row: picture, name and user name, how long the entry
/// lasts (a ban's always shows, red; a timed entry amber; a ban's chip
/// opens its duration), × to take them off. A click selects the row, a
/// double click opens the profile.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    pics: &Pictures,
    e: &AccessEntry,
    shown: &RowShown,
    can: bool,
    ban: bool,
    width: f32,
) -> Option<RowAction> {
    let (rect, r) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    if shown.divider && !shown.selected {
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(rect.left() + 4.0, rect.top()), vec2(rect.width() - 8.0, 1.0)),
            egui::CornerRadius::ZERO,
            p.ink.gamma_multiply(0.05),
        );
    }
    if shown.selected {
        ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.18));
    } else if r.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.35));
    }
    let mut out = None;
    // the picture with its status
    let disc = Rect::from_center_size(pos2(rect.left() + 4.0 + 13.0, rect.center().y), Vec2::splat(26.0));
    let pic = pics.avatars.get(&e.id);
    widgets::avatar_disc(ui, p, disc, pic, shown.name, false);
    let status = crate::ui::presence::of(world, &e.id);
    if status != crate::ui::presence::Status::Unknown {
        crate::ui::presence::paint_dot(ui.painter(), p, disc, status, p.field);
    }
    // ×, at the right end
    let x_rect = Rect::from_center_size(pos2(rect.right() - 4.0 - 13.0, rect.center().y), Vec2::splat(26.0));
    let mut x_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(x_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if widgets::icon_button(&mut x_ui, p, "x", aurora_i18n::tr!("ui-land-p-remove-tip"), can) {
        out = Some(RowAction::Remove);
    }
    // how long it lasts: a chip, red for a ban for good, amber when it ends
    let mut text_right = x_rect.left() - 8.0;
    let chip = match shown.left {
        Some(l) => Some((
            "clock-filled",
            aurora_i18n::tr!("ui-land-people-left", left = l.to_owned()),
            p.amber,
        )),
        None if ban => Some(("ban", aurora_i18n::tr!("ui-land-p-permanent").to_owned(), p.danger)),
        None => None,
    };
    if let Some((icon, words, ink)) = chip {
        let g = ui.painter().layout_no_wrap(words, egui::FontId::proportional(11.5), ink);
        let pill = Rect::from_min_size(
            pos2(text_right - g.size().x - 30.0, rect.center().y - 10.0),
            vec2(g.size().x + 30.0, 20.0),
        );
        let opens = ban && can;
        let pill_r = ui.interact(
            pill,
            ui.scope_id().with(("land_ban_pill", e.id)),
            if opens { Sense::click() } else { Sense::hover() },
        );
        let fill = ink.gamma_multiply(if opens && pill_r.hovered() { 0.26 } else { 0.14 });
        ui.painter().rect_filled(pill, radius, fill);
        crate::ui::sheet::icon_at(ui, icon, pos2(pill.left() + 13.0, pill.center().y), 11.0, ink);
        let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, pill.left() + 22.0, pill.center().y);
        ui.painter().galley(at, g, ink);
        if opens
            && pill_r
                .on_hover_text(aurora_i18n::tr!("ui-land-p-duration-tip"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            out = Some(RowAction::Duration);
        }
        text_right = pill.left() - 10.0;
    }
    // the name, and the user name under it, in the room left
    let text_left = disc.right() + 10.0;
    let room = (text_right - text_left).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(shown.name.to_owned(), egui::FontId::proportional(12.5), p.ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    let ng = ui.painter().layout_job(job);
    let user = shown.user.filter(|u| !u.eq_ignore_ascii_case(shown.name));
    match user {
        Some(u) => {
            let mut job = egui::text::LayoutJob::simple_singleline(u.to_owned(), egui::FontId::proportional(11.0), p.muted);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            let ug = ui.painter().layout_job(job);
            let n_h = ng.size().y;
            let top = rect.center().y - (n_h + ug.size().y) / 2.0;
            ui.painter().galley(pos2(text_left, top), ng, p.ink);
            ui.painter().galley(pos2(text_left, top + n_h), ug, p.muted);
        }
        None => {
            let at = crate::ui::widgets::row_text_origin(ui.painter(), &ng, text_left, rect.center().y);
            ui.painter().galley(at, ng, p.ink);
        }
    }
    if r.double_clicked() {
        crate::ui::profile::request_open(ui.ctx(), e.id);
    } else if r.clicked() && can && out.is_none() {
        out = Some(RowAction::Toggle);
    }
    out
}

/// sortByColumnIndex(count, descending), as the Objects tab.
const DEFAULT_SORT: (usize, bool) = (2, false);
/// Columns of the owners' list: box, name, count, newest, actions.
const COLS: [f32; 4] = [22.0, 70.0, 110.0, 150.0];

/// Sort the owners' rows like the Objects tab's columns (1 name, 2 count,
/// 3 newest; anything else by kind).
pub(super) fn sort_owners(rows: &mut [(ObjectOwner, String)], sort: (usize, bool)) {
    let (col, asc) = sort;
    rows.sort_by(|a, b| {
        let o = match col {
            1 => crate::natural_order::cmp(&a.1, &b.1),
            2 => a.0.count.cmp(&b.0.count),
            3 => a.0.most_recent.cmp(&b.0.most_recent),
            _ => a.0.is_group.cmp(&b.0.is_group),
        };
        if asc { o } else { o.reverse() }
    });
}

/// The confirmation of "Return the selection": one owner as the Objects
/// tab's button, several in one message.
pub(super) fn return_selection(selected: Vec<ObjectOwner>) -> Option<Confirm> {
    match selected.len() {
        0 => None,
        1 => selected.into_iter().next().map(Confirm::ReturnList),
        _ => Some(Confirm::ReturnOwners(selected)),
    }
}

pub(super) fn owners_card(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    world: &mut World,
    pics: &Pictures,
    preview: bool,
) -> Rect {
    let any = !preview
        && (v.can(powers::LAND_RETURN_GROUP_OWNED) || v.can(powers::LAND_RETURN_GROUP_SET) || v.can(powers::LAND_RETURN_NON_GROUP));
    let owners = world.land.sel.as_ref().map(|s| s.owners.clone()).unwrap_or_default();
    let mut rows: Vec<(ObjectOwner, String)> = match &owners {
        OwnerList::Rows(rows) => rows
            .iter()
            .map(|o| {
                let name = if o.is_group {
                    let groups = world.groups.groups.clone();
                    world
                        .land
                        .group_name(&o.id, &groups)
                        .unwrap_or_else(|| aurora_i18n::tr!("status-loading-4").into())
                } else {
                    names(world, &o.id).0
                };
                (o.clone(), name)
            })
            .collect(),
        _ => Vec::new(),
    };
    sort_owners(&mut rows, s.owner_sort.unwrap_or(DEFAULT_SORT));
    s.owners_sel.retain(|id| rows.iter().any(|r| r.0.id == *id));
    let total: i64 = rows.iter().map(|r| i64::from(r.0.count)).sum();
    let most = rows.iter().map(|r| r.0.count).max().unwrap_or(1).max(1);
    let searching = matches!(owners, OwnerList::Searching);
    let mut c = card_begin(ui);
    let ui2 = &mut c.child;
    ui2.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.spacing_mut().item_spacing.x = 7.0;
        widgets::glyph(ui, "box", p.violet_light, 15.0);
        ui.label(semibold(ui, aurora_i18n::tr!("ui-land-people-owners"), 13.0, p.ink));
        if !rows.is_empty() {
            ui.label(semibold(
                ui,
                &aurora_i18n::tr!("ui-land-people-owners-count", objects = total, owners = rows.len() as i64),
                11.0,
                p.muted_dim,
            ));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let chosen: Vec<ObjectOwner> = rows
                .iter()
                .filter(|r| s.owners_sel.contains(&r.0.id))
                .map(|r| r.0.clone())
                .collect();
            if widgets::action_button_if(
                ui,
                p,
                "arrow-back-up",
                aurora_i18n::tr!("ui-land-people-return-selection"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, 26.0),
                any && !chosen.is_empty(),
            )
            .on_hover_text(aurora_i18n::tr!("ui-land-objects-return-objects-to-their-owners"))
            .clicked()
                && let Some(confirm) = return_selection(chosen)
            {
                s.dialog = Some(Dialog::Confirm(confirm));
            }
            if widgets::action_button_if(
                ui,
                p,
                "refresh",
                aurora_i18n::tr!("ui-land-people-refresh"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, 26.0),
                any && !searching,
            )
            .on_hover_text(aurora_i18n::tr!("ui-land-objects-refresh-object-list"))
            .clicked()
            {
                s.owners_sel.clear();
                world.land.refresh_owners();
            }
        });
    });
    if !any && let Some(m) = missing_power(v, powers::LAND_RETURN_NON_GROUP) {
        ui2.label(RichText::new(m).size(11.5).color(p.amber));
    }
    ui2.add_space(4.0);
    let width = ui2.available_width();
    let name_w = width - COLS.iter().sum::<f32>();
    // the head: click to sort
    ui2.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (sort_col, sort_asc) = s.owner_sort.unwrap_or(DEFAULT_SORT);
        for (i, (label, w, right)) in [
            ("", COLS[0], false),
            (aurora_i18n::tr!("ui-land-people-owner-head"), name_w, false),
            (aurora_i18n::tr!("ui-land-people-objects-head"), COLS[1], true),
            (aurora_i18n::tr!("ui-land-people-newest-head"), COLS[2], false),
            ("", COLS[3], false),
        ]
        .into_iter()
        .enumerate()
        {
            let (rect, r) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::click());
            if label.is_empty() {
                continue;
            }
            const CARET: f32 = 9.0;
            let sorted = sort_col == i;
            let caret_w = if sorted { widgets::caret_room(CARET) } else { 0.0 };
            let g = ui.painter().layout_job(semibold(ui, label, 11.0, p.muted_dim));
            let x = if right {
                rect.right() - 6.0 - g.size().x - caret_w
            } else {
                rect.left() + 6.0
            };
            if sorted {
                let center = egui::pos2(x + g.size().x + caret_w - CARET / 2.0, rect.center().y);
                widgets::paint_glyph(ui.painter(), widgets::sort_caret(sort_asc), center, CARET, p.muted);
            }
            let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, x, rect.center().y);
            ui.painter().galley(at, g, p.muted_dim);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                s.owner_sort = Some(if sort_col == i { (i, !sort_asc) } else { (i, true) });
            }
        }
    });
    match &owners {
        OwnerList::Idle => {
            ui2.add_space(6.0);
            ui2.label(
                RichText::new(aurora_i18n::tr!("ui-land-people-owners-idle"))
                    .size(12.0)
                    .color(p.muted),
            );
        }
        OwnerList::Searching => {
            ui2.add_space(6.0);
            ui2.label(RichText::new(aurora_i18n::tr!("common-search")).size(12.0).color(p.muted));
        }
        OwnerList::Rows(_) if rows.is_empty() => {
            ui2.add_space(6.0);
            ui2.label(RichText::new(aurora_i18n::tr!("common-no-results")).size(12.0).color(p.muted));
        }
        OwnerList::Rows(_) => {
            for (o, name) in &rows {
                line(ui2, p);
                match owner_row(ui2, p, s, v, pics, o, name, most, any, name_w) {
                    Some(OwnerAction::Return(confirm)) => s.dialog = Some(Dialog::Confirm(confirm)),
                    Some(OwnerAction::Show(id)) => world.land.show_objects(aurora_net::land::RT_LIST, vec![id]),
                    None => {}
                }
            }
        }
    }
    card_end(ui, p, c)
}

fn line(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, p.raised.gamma_multiply(0.3)),
    );
}

/// What a button of an owner's row asks for.
enum OwnerAction {
    Return(Confirm),
    /// Highlight their objects.
    Show(Uuid),
}

/// An owner's row; Some when one of its buttons was clicked.
#[allow(clippy::too_many_arguments)]
fn owner_row(
    ui: &mut egui::Ui,
    p: &Palette,
    s: &mut LandUi,
    v: &View,
    pics: &Pictures,
    o: &ObjectOwner,
    name: &str,
    most: i32,
    any: bool,
    name_w: f32,
) -> Option<OwnerAction> {
    const H: f32 = 34.0;
    let mut out = None;
    ui.horizontal(|ui| {
        ui.set_min_height(H);
        ui.spacing_mut().item_spacing.x = 0.0;
        let cell = |ui: &mut egui::Ui, w: f32, layout: egui::Layout, body: &mut dyn FnMut(&mut egui::Ui)| {
            ui.allocate_ui_with_layout(Vec2::new(w, H), layout, |ui| {
                ui.set_min_width(w);
                body(ui);
            });
        };
        let left = egui::Layout::left_to_right(egui::Align::Center);
        cell(ui, COLS[0], left, &mut |ui| {
            ui.add_space(4.0);
            let mut on = s.owners_sel.contains(&o.id);
            if widgets::checkbox(ui, p, &mut on, "").changed() {
                if on {
                    s.owners_sel.insert(o.id);
                } else {
                    s.owners_sel.remove(&o.id);
                }
            }
        });
        cell(ui, name_w, left, &mut |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(6.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            if o.is_group {
                // a group: the square of the group lists
                widgets::avatar_picture(ui, p, rect, None, name, false);
            } else {
                let pic = pics.avatars.get(&o.id);
                if pic.is_none() {
                    s.wanted_pics.insert(o.id);
                }
                widgets::avatar_disc(ui, p, rect, pic, name, false);
            }
            let r = ui
                .add(egui::Label::new(semibold(ui, name, 12.5, p.ink)).truncate().sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.double_clicked() || r.clicked() {
                // onDoubleClickOwner: the profile
                if o.is_group {
                    crate::ui::group_profile::request_open(ui.ctx(), o.id);
                } else {
                    crate::ui::profile::request_open_in(ui.ctx(), NameScope::Roster, o.id);
                }
            }
            let tag = if o.id == v.agent {
                Some((aurora_i18n::tr!("ui-land-people-you"), p.teal))
            } else if o.is_group {
                Some((aurora_i18n::tr!("ui-land-people-group-tag"), p.muted))
            } else {
                None
            };
            if let Some((text, color)) = tag {
                let g = ui.painter().layout_job(semibold(ui, text, 10.5, color));
                let (rect, _) = ui.allocate_exact_size(g.size() + Vec2::new(12.0, 2.0), Sense::hover());
                ui.painter()
                    .rect_filled(rect, ui.visuals().window_corner_radius, color.gamma_multiply(0.14));
                ui.painter().galley(rect.min + Vec2::new(6.0, 1.0), g, color);
            }
        });
        cell(ui, COLS[1], egui::Layout::top_down(egui::Align::Max), &mut |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add_space(8.0);
            ui.label(semibold(ui, &aurora_i18n::integer(i64::from(o.count)), 12.5, p.ink));
            let (bar, _) = ui.allocate_exact_size(Vec2::new(56.0, 4.0), Sense::hover());
            ui.painter().rect_filled(bar, widgets::TRACK_RADIUS, p.bar);
            let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * o.count as f32 / most as f32, bar.height()));
            ui.painter().rect_filled(fill, widgets::TRACK_RADIUS, p.violet_light);
        });
        cell(ui, COLS[2], left, &mut |ui| {
            ui.add_space(12.0);
            if o.most_recent > 0 {
                ui.label(RichText::new(when(i64::from(o.most_recent), v.now)).size(11.5).color(p.muted))
                    .on_hover_text(super::claim_date(i64::from(o.most_recent)));
            }
        });
        cell(ui, COLS[3], egui::Layout::right_to_left(egui::Align::Center), &mut |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(4.0);
            if widgets::action_button_if(
                ui,
                p,
                "",
                aurora_i18n::tr!("ui-land-people-return"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, 24.0),
                any,
            )
            .clicked()
            {
                out = Some(OwnerAction::Return(Confirm::ReturnList(o.clone())));
            }
            // clickShowCore(RT_LIST): the simulator highlights their objects
            if widgets::action_button_if(
                ui,
                p,
                "",
                aurora_i18n::tr!("common-show"),
                widgets::ActionKind::Flat,
                Vec2::new(0.0, 24.0),
                any,
            )
            .on_hover_text(aurora_i18n::tr!("ui-land-people-show-tip"))
            .clicked()
            {
                out = Some(OwnerAction::Show(o.id));
            }
        });
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_takes_back_only_what_it_did() {
        let e = |n: u128, time: i32| AccessEntry {
            id: Uuid::from_u128(n),
            time,
            flags: 0,
        };
        let ids = |l: &[AccessEntry]| -> Vec<(u128, i32)> { l.iter().map(|e| (e.id.as_u128(), e.time)).collect() };
        // 2 (banned with a time) removed, then the reply brought 3 and 4
        let two = [Uuid::from_u128(2)];
        assert_eq!(
            ids(&undone(&[e(1, 0), e(3, 0), e(4, 0)], &two, &[e(2, 50)])),
            vec![(1, 0), (3, 0), (4, 0), (2, 50)]
        );
        // 5 allowed, then banned: the ban leaves, the allowed entry comes back
        let five = [Uuid::from_u128(5)];
        assert_eq!(ids(&undone(&[e(1, 0), e(5, 0), e(6, 0)], &five, &[])), vec![(1, 0), (6, 0)]);
        assert_eq!(ids(&undone(&[e(7, 0)], &five, &[e(5, 0)])), vec![(7, 0), (5, 0)]);
        // a list already full: no undo past the limit
        let full: Vec<AccessEntry> = (100..100 + PARCEL_MAX_ACCESS_LIST as u128).map(|n| e(n, 0)).collect();
        assert!(fits(&full, &[]));
        assert!(!fits(&undone(&full, &five, &[e(5, 0)]), &[]));
    }

    #[test]
    fn time_left_of_the_entries() {
        assert_eq!(time_left(0, 100), None);
        assert_eq!(time_left(4 * 3600 + 100, 0).as_deref(), Some("4 h"));
        assert_eq!(time_left(24 * 60 + 30, 0).as_deref(), Some("24 min"));
        assert_eq!(time_left(30, 0).as_deref(), Some("30 s"));
        assert_eq!(time_left(10, 100).as_deref(), Some("0 s"));
    }

    #[test]
    fn suggestions_put_who_is_around_first() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let c = Uuid::from_u128(3);
        let near = vec![
            (a, "Nova Example".to_owned(), "4 m".to_owned()),
            (b, "Tess".to_owned(), "9 m".to_owned()),
        ];
        let found = vec![
            (c, "Nova Two".to_owned(), "nova.two".to_owned()),
            (a, "Nova Example".to_owned(), "nova.example".to_owned()),
        ];
        // nearby first, then the search, without doubles
        let rows = suggestions("nov", &near, &[], Some(&found), &[]);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![a, c]);
        assert_eq!(rows[0].2, "4 m");
        // who is already on the list is not offered
        let rows = suggestions("nov", &near, &[], Some(&found), &[a]);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![c]);
        // nothing typed, nothing offered; the search alone before it answers
        assert!(suggestions("  ", &near, &[], Some(&found), &[]).is_empty());
        assert_eq!(suggestions("tess", &near, &[], None, &[]).len(), 1);
    }

    #[test]
    fn suggestions_put_friends_between_nearby_and_the_search() {
        let row = |n: u128, name: &str, extra: &str| (Uuid::from_u128(n), name.to_owned(), extra.to_owned());
        let near = vec![row(1, "Nova Example", "4 m")];
        let friends = vec![row(1, "Nova Example", "nova.example"), row(2, "Nova Friend", "nova.friend")];
        let found = vec![row(2, "Nova Friend", "nova.friend"), row(3, "Nova Two", "nova.two")];
        let ids = |rows: Vec<(Uuid, String, String)>| rows.iter().map(|r| r.0.as_u128()).collect::<Vec<_>>();
        // each once, and a friend before the search answers
        assert_eq!(ids(suggestions("nov", &near, &friends, Some(&found), &[])), [1, 2, 3]);
        assert_eq!(ids(suggestions("no", &near, &friends, None, &[])), [1, 2]);
        // a friend already on the list is not offered
        assert_eq!(ids(suggestions("no", &near, &friends, None, &[Uuid::from_u128(2)])), [1]);
    }

    #[test]
    fn suggestions_stop_at_six() {
        let near: Vec<_> = (0..10u128)
            .map(|i| (Uuid::from_u128(i + 1), format!("Ann {i}"), String::new()))
            .collect();
        assert_eq!(suggestions("ann", &near, &[], None, &[]).len(), MAX_SUGGESTIONS);
    }

    #[test]
    fn ban_durations() {
        assert_eq!(ban_time(0, 1000), 0, "always");
        assert_eq!(ban_time(1, 1000), 1000 + 3600);
        assert_eq!(ban_time(2, 1000), 1000 + 86_400);
        assert_eq!(ban_time(3, 1000), 1000 + 7 * 86_400);
        assert_eq!(ban_time(9, 1000), 0, "an unknown pick bans for good, like Always");
        assert_eq!(ban_time(3, i64::from(i32::MAX)), i32::MAX, "no overflow");
    }

    #[test]
    fn owners_sort_and_return() {
        let o = |n: u128, count: i32, recent: u32, is_group: bool| ObjectOwner {
            id: Uuid::from_u128(n),
            is_group,
            count,
            online: false,
            most_recent: recent,
        };
        let mut rows = vec![
            (o(1, 47, 30, false), "Aurora Demo".to_owned()),
            (o(2, 12, 20, true), "Aurora Builders".to_owned()),
            (o(3, 2, 10, false), "Orion".to_owned()),
        ];
        sort_owners(&mut rows, DEFAULT_SORT);
        assert_eq!(rows.iter().map(|r| r.0.count).collect::<Vec<_>>(), [47, 12, 2]);
        sort_owners(&mut rows, (1, true));
        assert_eq!(rows[0].1, "Aurora Builders");
        sort_owners(&mut rows, (3, true));
        assert_eq!(rows[0].1, "Orion");
        assert!(return_selection(Vec::new()).is_none());
        assert!(matches!(return_selection(vec![o(3, 2, 0, false)]), Some(Confirm::ReturnList(_))));
        assert!(matches!(
            return_selection(vec![o(3, 2, 0, false), o(2, 12, 0, true)]),
            Some(Confirm::ReturnOwners(v)) if v.len() == 2
        ));
    }

    #[test]
    fn newest_object_in_words() {
        // 2025-03-12 18:00 UTC = 11:00 PDT
        let now = 1_741_802_400;
        assert_eq!(
            when(now - 3600, now),
            aurora_i18n::tr!("ui-land-people-today", time = "10:00".to_string())
        );
        assert_eq!(when(now - 86_400, now), aurora_i18n::tr!("ui-land-people-yesterday"));
        assert_eq!(when(now - 40 * 86_400, now), super::super::overview::day(now - 40 * 86_400));
    }
}
