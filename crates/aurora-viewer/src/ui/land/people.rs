// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbanduration.cpp, newview/llfloaterbanduration.h
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "People" of the Aurora About Land (`aurora.rs`): the banned and allowed
//! residents of LLPanelLandAccess side by side, each list with a name field
//! that suggests who is around and the name search's results (a ban takes
//! one of LLFloaterBanDuration's durations as a quick pick), dense rows with
//! a round picture, how long the entry lasts and ×. The lists go out at once
//! as the panels send them (`Land::send_lists`), with an Undo of a few
//! seconds; the CSV export / import of FS:PP and LLFloaterBanDuration are
//! the classic window's. The object owners of LLPanelLandObjects
//! (`owners_card`) are drawn in Manage › Objects.

use super::aurora::{Pictures, Size, caps_galley, semibold};
use super::dialogs::Confirm;
use super::manage::{card_begin, card_end, missing_power};
use super::overview::{FOOT_H, GAP, card, foot_face, inside};
use super::{Dialog, LandUi, View};
use crate::theme::Palette;
use crate::ui::sheet::names;
use crate::ui::widgets;
use crate::world::World;
use crate::world::land::{OwnerList, powers};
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
/// Height of a resident's row: the dense rows of the mockup.
const ROW: f32 = 34.0;
/// The most suggestions under a name field.
const MAX_SUGGESTIONS: usize = 6;
/// The name search starts once the typing has paused this long (seconds).
const SEARCH_PAUSE: f64 = 0.45;

/// The two lists as they were before a change made on this page, to put
/// them back with "Undo" (the lists go out at once, `Land::send_lists`).
#[derive(Clone, Debug)]
pub(super) struct ListUndo {
    /// The parcel the lists belong to (region, local id).
    pub parcel: (aurora_net::RegionHandle, i32),
    pub access: Vec<AccessEntry>,
    pub bans: Vec<AccessEntry>,
    /// What was done, for the bottom bar.
    pub words: String,
    /// Until when (egui time) it can be undone.
    pub until: f64,
}

/// The suggestions under a name field, in this order: who is around
/// (nearest first), then the name search's results, without the residents
/// in `skip` (already on that list) and without doubles. Rows are (id,
/// name, what is said beside it).
pub(super) fn suggestions(
    query: &str,
    near: &[(Uuid, String, String)],
    found: Option<&[(Uuid, String, String)]>,
    skip: &[Uuid],
) -> Vec<(Uuid, String, String)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(Uuid, String, String)> = Vec::new();
    let near_hits = near.iter().filter(|(_, name, _)| name.to_lowercase().contains(&q));
    for row in near_hits.chain(found.unwrap_or_default().iter()) {
        if out.len() >= MAX_SUGGESTIONS {
            break;
        }
        if !skip.contains(&row.0) && !out.iter().any(|o| o.0 == row.0) {
            out.push(row.clone());
        }
    }
    out
}

/// The expiry time of a ban of `DURATIONS[pick]` from `now` (0 = always).
pub(super) fn ban_time(pick: usize, now: i64) -> i32 {
    match DURATIONS.get(pick).copied().unwrap_or(0) {
        0 => 0,
        secs => i32::try_from(now + secs).unwrap_or(i32::MAX),
    }
}

/// The page: Banned and Always allowed side by side (stacked in a compact
/// window), each with its name field, and the bottom bar that says the
/// changes go out at once and offers Undo. `preview`: "View as" is on,
/// nothing can be changed.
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
    let here = world.land.sel.as_ref().and_then(|sel| sel.local_id().map(|id| (sel.handle, id)));
    if s.list_undo.as_ref().is_some_and(|u| u.until < now_t || Some(u.parcel) != here) {
        s.list_undo = None;
    }
    let avail = ui.available_rect_before_wrap();
    let window = widgets::floater_backdrop(ui).map_or(avail.expand(8.0), |(_, r)| r);
    let foot = Rect::from_min_max(pos2(window.left(), window.bottom() - FOOT_H), window.max);
    let body = Rect::from_min_max(avail.min, pos2(avail.right(), (foot.top() - GAP).max(avail.top())));
    ui.allocate_rect(avail, Sense::hover());
    let (ban_rect, allow_rect) = if size == Size::Compact {
        let h = (body.height() - GAP) / 2.0;
        (
            Rect::from_min_size(body.min, vec2(body.width(), h)),
            Rect::from_min_max(pos2(body.left(), body.top() + h + GAP), body.max),
        )
    } else {
        let w = (body.width() - GAP) / 2.0;
        (
            Rect::from_min_size(body.min, vec2(w, body.height())),
            Rect::from_min_max(pos2(body.left() + w + GAP, body.top()), body.max),
        )
    };
    list_card(ui, p, s, v, world, pics, AL_BAN, preview, ban_rect, now_t);
    list_card(ui, p, s, v, world, pics, AL_ACCESS, preview, allow_rect, now_t);
    footer(ui, p, s, world, foot, avail, now_t);
    super::access::poll_files(s, world);
}

/// The bottom bar: what the page's changes do, or the last change and Undo.
fn footer(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, world: &mut World, foot: Rect, avail: Rect, now_t: f64) {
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
    match s.list_undo.clone() {
        Some(undo) => {
            widgets::glyph(ui, "circle-check-filled", p.teal, 15.0);
            ui.label(semibold(ui, &undo.words, 13.0, p.ink));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64((undo.until - now_t).max(0.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::action_button(
                    ui,
                    p,
                    "arrow-back-up",
                    aurora_i18n::tr!("ui-land-m-undo"),
                    widgets::ActionKind::Flat,
                    vec2(0.0, 32.0),
                )
                .clicked()
                    && let Some(sel) = world.land.sel.as_mut()
                {
                    sel.access = undo.access.clone();
                    sel.bans = undo.bans.clone();
                    sel.revision += 1;
                    world.land.send_lists(AL_ACCESS | AL_BAN);
                    s.list_undo = None;
                }
            });
        }
        None => {
            widgets::glyph(ui, "info-circle-filled", p.muted, 15.0);
            ui.label(RichText::new(aurora_i18n::tr!("ui-land-p-sent")).size(12.5).color(p.muted));
        }
    }
}

/// Keep the two lists as they are now, before a change `words` says.
fn remember(s: &mut LandUi, world: &World, words: String, now_t: f64) {
    let Some(sel) = world.land.sel.as_ref() else {
        return;
    };
    let Some(local) = sel.local_id() else {
        return;
    };
    s.list_undo = Some(ListUndo {
        parcel: (sel.handle, local),
        access: sel.access.clone(),
        bans: sel.bans.clone(),
        words,
        until: now_t + UNDO_SECS,
    });
}

/// A list's card: its head, its name field, its rows, its hint.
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
) {
    let ban = kind == AL_BAN;
    card(ui, p, rect, false);
    if ban {
        // the banned list's red edge (the mockup's danger card)
        let radius = ui.visuals().window_corner_radius;
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0, p.danger.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
    }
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
    let list: Vec<AccessEntry> = world
        .land
        .sel
        .as_ref()
        .map(|sel| if ban { sel.bans.clone() } else { sel.access.clone() })
        .unwrap_or_default();
    let full = list.len() >= PARCEL_MAX_ACCESS_LIST;

    // head: icon, title, count; import and export
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.spacing_mut().item_spacing.x = 8.0;
        if ban {
            widgets::glyph(ui, "ban", p.danger, 17.0);
        } else {
            widgets::glyph(ui, "user-check", p.teal, 17.0);
        }
        let title = if ban {
            aurora_i18n::tr!("ui-land-people-banned")
        } else {
            aurora_i18n::tr!("ui-land-people-allowed")
        };
        ui.label(semibold(ui, title, 17.0, p.ink));
        let count = format!("{} / {PARCEL_MAX_ACCESS_LIST}", list.len());
        ui.label(RichText::new(count).size(12.5).color(if full { p.amber } else { p.muted }));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if widgets::icon_button(ui, p, "file-export", aurora_i18n::tr!("ui-land-access-export"), !list.is_empty()) {
                let file = if ban { "land_banned_list.csv" } else { "land_access_list.csv" };
                let csv = super::access::export_csv(&list, |id| world.social.name_in(crate::world::names::NameScope::Roster, id));
                s.file_job = Some(super::files::save(file, csv));
            }
            if widgets::icon_button(
                ui,
                p,
                "file-import",
                aurora_i18n::tr!("ui-land-access-import-a-csv-file-containing-only-valid-uuids-one"),
                can && !full,
            ) {
                s.file_job = Some(super::files::open(kind));
            }
        });
    });
    ui.add_space(8.0);
    if !can
        && !preview
        && let Some(m) = missing_power(v, power)
    {
        ui.label(RichText::new(m).size(11.5).color(p.amber));
        ui.add_space(6.0);
    }

    // the name field, its suggestions and (bans) the duration
    let on_list: Vec<Uuid> = list.iter().map(|e| e.id).collect();
    if let Some(id) = name_field(ui, p, s, world, pics, kind, can && !full, &on_list, now_t) {
        let (name, _) = names(world, &id);
        if ban {
            remember(s, world, aurora_i18n::tr!("ui-land-p-did-ban", name = name), now_t);
            let time = ban_time(s.ban_pick, v.now);
            super::access::add_banned(world, &[id], time);
        } else {
            remember(s, world, aurora_i18n::tr!("ui-land-p-did-allow", name = name), now_t);
            super::access::add_allowed(world, &[id]);
        }
    }
    if ban {
        ui.add_space(6.0);
        let picks = [
            (aurora_i18n::tr!("common-always"), can),
            (aurora_i18n::tr!("ui-land-p-dur-hour"), can),
            (aurora_i18n::tr!("ui-land-p-dur-day"), can),
            (aurora_i18n::tr!("ui-land-p-dur-week"), can),
        ];
        let w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(w, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_width(w);
            widgets::segmented(ui, p, &mut s.ban_pick, &picks);
        });
    }
    ui.add_space(10.0);

    // the rows
    let mut rows: Vec<(AccessEntry, String)> = list.iter().map(|e| (*e, names(world, &e.id).0)).collect();
    rows.sort_by_key(|r| crate::natural_order::key(&r.1));
    let selected = if ban { &mut s.ban_sel } else { &mut s.access_sel };
    selected.retain(|id| list.iter().any(|e| e.id == *id));
    let picked: Vec<Uuid> = selected.iter().copied().collect();
    let width = ui.available_width();
    head(ui, p, width);
    let hint_h = 26.0;
    let list_h = (ui.available_height() - hint_h - 6.0).max(ROW);
    let mut remove: Vec<Uuid> = Vec::new();
    let mut duration: Option<Vec<Uuid>> = None;
    let mut toggle: Option<Uuid> = None;
    egui::ScrollArea::vertical()
        .id_salt(("land_people", kind))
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
            for (i, (e, name)) in rows.iter().enumerate() {
                let left = time_left(e.time, v.now);
                if !pics.avatars.contains_key(&e.id) {
                    s.wanted_pics.insert(e.id);
                }
                match row(
                    ui,
                    p,
                    world,
                    pics,
                    e,
                    name,
                    left.as_deref(),
                    picked.contains(&e.id),
                    can,
                    ban,
                    i > 0,
                    w,
                ) {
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

    // the hint, or what is selected and what can be done with it
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.set_min_height(hint_h);
        if picked.is_empty() {
            let hint = if ban {
                aurora_i18n::tr!("ui-land-people-banned-hint")
            } else {
                aurora_i18n::tr!("ui-land-people-allowed-hint")
            };
            ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(p.muted)).truncate());
            return;
        }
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

    if !remove.is_empty() {
        remember(
            s,
            world,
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
}

/// The name field of a list: suggestions as the name is typed (who is
/// around, then the name search), Up and Down to move among them, Enter or
/// a click to take one. Returns the resident taken.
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
    let width = ui.available_width();
    let r = ui
        .add_enabled_ui(can, |ui| {
            crate::ui::widgets::search_text_edit(ui, p, query, |edit| {
                edit.hint_text(hint).desired_width(width).min_size(vec2(width, 32.0))
            })
        })
        .inner;
    if ban {
        // the banned list's field takes the card's red edge
        let radius = ui.visuals().widgets.inactive.corner_radius;
        ui.painter().rect_stroke(
            r.rect,
            radius,
            egui::Stroke::new(1.0, p.danger.gamma_multiply(if r.has_focus() { 0.8 } else { 0.45 })),
            egui::StrokeKind::Inside,
        );
    }
    let q = query.trim().to_owned();
    if q != before.trim() {
        s.people_typed = (kind, now_t);
        s.people_hi = 0;
    }
    // the name search, once the typing pauses (AvatarPickerSearch: 3
    // characters at least, LLFloaterAvatarPicker::onBtnFind)
    let searched = world.land.avatar_search.as_ref().map(|(sq, _)| sq.trim().to_owned());
    if q.chars().count() >= 3 && s.people_typed.0 == kind && searched.as_deref() != Some(q.as_str()) {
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
    let rows = suggestions(&q, &near, found.as_deref(), on_list);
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
    if rows.is_empty() || waiting {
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

/// The titles over a list's rows.
fn head(ui: &mut egui::Ui, p: &Palette, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    for (text, x, right) in [
        (aurora_i18n::tr!("ui-land-p-resident"), rect.left() + 8.0 + 24.0 + 10.0, false),
        (aurora_i18n::tr!("ui-land-p-expires"), rect.right() - 8.0 - 28.0 - 8.0, true),
    ] {
        let g = caps_galley(ui, text, 10.0, p.muted_dim);
        let x = if right { x - g.size().x } else { x };
        ui.painter().galley(pos2(x, rect.center().y - g.size().y / 2.0), g, p.muted_dim);
    }
    ui.add_space(2.0);
}

/// What a click on a row asks for.
enum RowAction {
    Toggle,
    Remove,
    Duration,
}

/// A resident's dense row: picture, name, how long the entry lasts (a ban's
/// opens its duration), × to take them off. A click selects the row, a
/// double click opens the profile.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    pics: &Pictures,
    e: &AccessEntry,
    name: &str,
    left: Option<&str>,
    selected: bool,
    can: bool,
    ban: bool,
    divider: bool,
    width: f32,
) -> Option<RowAction> {
    let (rect, r) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    if divider && !selected {
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(rect.left() + 8.0, rect.top()), vec2(rect.width() - 16.0, 1.0)),
            egui::CornerRadius::ZERO,
            p.ink.gamma_multiply(0.05),
        );
    }
    if selected {
        ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.18));
    } else if r.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.35));
    }
    let mut out = None;
    // the picture with its status
    let disc = Rect::from_center_size(pos2(rect.left() + 8.0 + 12.0, rect.center().y), Vec2::splat(24.0));
    let pic = pics.avatars.get(&e.id);
    widgets::avatar_disc(ui, p, disc, pic, name, false);
    let status = crate::ui::presence::of(world, &e.id);
    if status != crate::ui::presence::Status::Unknown {
        crate::ui::presence::paint_dot(ui.painter(), p, disc, status, p.field);
    }
    // ×, at the right end
    let x_rect = Rect::from_center_size(pos2(rect.right() - 8.0 - 14.0, rect.center().y), Vec2::splat(26.0));
    let mut x_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(x_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if widgets::icon_button(&mut x_ui, p, "x", aurora_i18n::tr!("ui-land-p-remove-tip"), can) {
        out = Some(RowAction::Remove);
    }
    // how long it lasts: a pill, amber when it ends
    let words = match left {
        Some(l) => aurora_i18n::tr!("ui-land-people-left", left = l.to_owned()),
        None => aurora_i18n::tr!("common-always").to_owned(),
    };
    let timed = left.is_some();
    let ink = if timed { p.amber } else { p.muted };
    let g = ui.painter().layout_job(semibold(ui, &words, 11.0, ink));
    let pill = Rect::from_min_size(
        pos2(x_rect.left() - 8.0 - g.size().x - 16.0, rect.center().y - 10.0),
        vec2(g.size().x + 16.0, 20.0),
    );
    let pill_r = ui.interact(
        pill,
        ui.scope_id().with(("land_ban_pill", e.id)),
        if ban && can { Sense::click() } else { Sense::hover() },
    );
    let fill = if timed {
        p.amber.gamma_multiply(0.16)
    } else {
        p.raised.gamma_multiply(0.7)
    };
    let fill = if pill_r.hovered() && ban && can {
        fill.gamma_multiply(1.6)
    } else {
        fill
    };
    ui.painter().rect_filled(pill, radius, fill);
    ui.painter()
        .galley(pos2(pill.left() + 8.0, pill.center().y - g.size().y / 2.0), g, ink);
    if ban
        && can
        && pill_r
            .on_hover_text(aurora_i18n::tr!("ui-land-p-duration-tip"))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    {
        out = Some(RowAction::Duration);
    }
    // the name in the room left
    let text_left = disc.right() + 10.0;
    let mut job = semibold(ui, name, 12.5, p.ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((pill.left() - 10.0 - text_left).max(20.0));
    let ng = ui.painter().layout_job(job);
    let at = crate::ui::widgets::row_text_origin(ui.painter(), &ng, text_left, rect.center().y);
    ui.painter().galley(at, ng, p.ink);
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
                    crate::ui::profile::request_open_in(ui.ctx(), crate::world::names::NameScope::Roster, o.id);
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
        let rows = suggestions("nov", &near, Some(&found), &[]);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![a, c]);
        assert_eq!(rows[0].2, "4 m");
        // who is already on the list is not offered
        let rows = suggestions("nov", &near, Some(&found), &[a]);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), vec![c]);
        // nothing typed, nothing offered; the search alone before it answers
        assert!(suggestions("  ", &near, Some(&found), &[]).is_empty());
        assert_eq!(suggestions("tess", &near, None, &[]).len(), 1);
    }

    #[test]
    fn suggestions_stop_at_six() {
        let near: Vec<_> = (0..10u128)
            .map(|i| (Uuid::from_u128(i + 1), format!("Ann {i}"), String::new()))
            .collect();
        assert_eq!(suggestions("ann", &near, None, &[]).len(), MAX_SUGGESTIONS);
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
