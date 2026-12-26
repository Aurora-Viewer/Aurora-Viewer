// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloaterland.cpp, newview/llfloaterland.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, group access kept) and
//     PanteraPolnocy (FS:PP, ban and access lists to CSV)
//   [Firestorm] llui/llspinctrl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Access" (LLPanelLandAccess::refresh / refresh_ui / onCommitPublicAccess /
//! onCommitGroupCheck / onCommitAny, access and ban lists, FS:PP export and
//! import as CSV).

use super::general::set;
use super::{Dialog, LandUi, PickFor, View, check, dim};
use crate::theme::Palette;
use crate::ui::widgets;
use crate::world::World;
use crate::world::land::{add_entry, powers};
use aurora_net::land::{AL_ACCESS, AL_BAN, AccessEntry, PARCEL_MAX_ACCESS_LIST};
use aurora_net::parcel_flags as pf;
use egui::{RichText, Vec2};
use std::collections::HashSet;
use uuid::Uuid;

/// Ban list duration column (parent floater strings Hours / Minutes...).
pub(super) fn ban_duration(time: i32, now: i64) -> String {
    if time == 0 {
        return aurora_i18n::tr!("common-always").into();
    }
    let s = (time as i64 - now).max(0);
    if s >= 7200 {
        aurora_i18n::tr!("status-hrs", value0 = format!("{}", s / 3600))
    } else if s >= 3600 {
        aurora_i18n::tr!("land-access-one-hour").into()
    } else {
        minutes_left(s)
    }
}

/// "10 min", "1 min" or "30 s" (the floater's Minutes, Minute and Seconds),
/// in the language's words: 10分, 1分, 30秒 in Japanese.
fn minutes_left(s: i64) -> String {
    if s >= 120 {
        aurora_i18n::tr!("land-access-minutes", minutes = (s / 60).to_string())
    } else if s >= 60 {
        aurora_i18n::tr!("land-access-one-minute").into()
    } else {
        aurora_i18n::tr!("land-access-seconds", seconds = s.to_string())
    }
}

/// Prefix of a temporary access entry: " (12 min remaining) ".
pub(super) fn access_prefix(time: i32, now: i64) -> String {
    if time == 0 {
        return String::new();
    }
    let left = minutes_left((time as i64 - now).max(0));
    aurora_i18n::tr!("status-left-remaining", left = left.to_string())
}

/// callbackAvatarCBAccess: add one resident (and take them off the ban list).
pub(super) fn add_allowed(world: &mut World, ids: &[Uuid]) {
    let Some(id) = ids.first().copied() else {
        return;
    };
    let Some(sel) = world.land.sel.as_mut() else {
        return;
    };
    let Some(owner) = sel.parcel.as_ref().map(|p| p.owner_id) else {
        return;
    };
    if add_entry(&mut sel.access, &owner, id, 0) {
        let mut which = AL_ACCESS;
        let before = sel.bans.len();
        sel.bans.retain(|e| e.id != id);
        if sel.bans.len() != before {
            which |= AL_BAN;
        }
        sel.revision += 1;
        world.land.send_lists(which);
    }
}

/// callbackAvatarCBBanned2: ban the residents until `time` (0 = always),
/// taking them off the access list.
pub(super) fn add_banned(world: &mut World, ids: &[Uuid], time: i32) {
    let Some(sel) = world.land.sel.as_mut() else {
        return;
    };
    let Some(owner) = sel.parcel.as_ref().map(|p| p.owner_id) else {
        return;
    };
    let mut which = 0;
    for id in ids {
        if add_entry(&mut sel.bans, &owner, *id, time) {
            which |= AL_BAN;
            let before = sel.access.len();
            sel.access.retain(|e| e.id != *id);
            if sel.access.len() != before {
                which |= AL_ACCESS;
            }
        }
    }
    if which != 0 {
        sel.revision += 1;
        world.land.send_lists(which);
    }
}

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, s: &mut LandUi, v: &View, world: &mut World) {
    let Some(parcel) = v.parcel.clone() else {
        super::no_selection(ui, p);
        return;
    };
    let f = |b: u32| parcel.flags & b != 0;
    let override_ok = parcel.region_allow_access_override;
    let can_banned = v.can(powers::LAND_MANAGE_BANNED);
    // the estate owner may not let parcel owners manage access
    let can_allowed = override_ok && v.can(powers::LAND_MANAGE_ALLOWED);
    let groups = world.groups.groups.clone();
    let group_name = world.land.group_name(&parcel.group_id, &groups);

    // refresh: what the controls show
    let public = !override_ok || !f(pf::USE_ACCESS_LIST);
    let use_group = override_ok && f(pf::USE_ACCESS_GROUP);
    let payment = parcel.region_deny_anonymous || f(pf::DENY_ANONYMOUS);
    let age = parcel.region_deny_age_unverified || f(pf::DENY_AGEUNVERIFIED);
    let use_pass = f(pf::USE_PASS_LIST);
    if public || !use_pass {
        s.pass_to_group = false;
    }
    let mut now = AccessState {
        public,
        group: use_group,
        payment,
        age,
        pass: use_pass,
        pass_group: s.pass_to_group,
        price: parcel.pass_price,
        hours: parcel.pass_hours,
    };
    let before = now;

    let estate = aurora_i18n::tr!("ui-land-access-set-by-the-estate");
    let (r, on) = check(ui, p, can_allowed, now.public, aurora_i18n::tr!("ui-land-access-anyone-can-visit"));
    r.on_hover_text(aurora_i18n::tr!("ui-land-access-ban-lines-will-appear-if-this-box-is-not"));
    if on != now.public {
        now.public = on;
        // FIRE-12551: allow the group when public access goes, or we may ban ourselves
        if !on && group_name.is_some() {
            now.group = true;
        }
    }
    ui.indent("land_access_public", |ui| {
        let (r, on) = check(
            ui,
            p,
            now.public && can_allowed && !parcel.region_deny_age_unverified,
            now.age,
            &aurora_i18n::tr!(
                "ui-land-access-must-be-over-18",
                value0 = (if parcel.region_deny_age_unverified { estate } else { "" }).to_string()
            ),
        );
        r.on_hover_text(aurora_i18n::tr!("ui-land-access-residents-must-be-at-least-18-to-access-this"));
        now.age = on;
        let (r, on) = check(
            ui,
            p,
            now.public && can_allowed && !parcel.region_deny_anonymous,
            now.payment,
            &aurora_i18n::tr!(
                "ui-land-access-payment-info-must-be-on-file",
                value0 = (if parcel.region_deny_anonymous { estate } else { "" }).to_string()
            ),
        );
        r.on_hover_text(aurora_i18n::tr!(
            "ui-land-access-residents-must-have-payment-info-on-file-to-access"
        ));
        now.payment = on;
    });
    let can_allow_group = !now.public || (now.payment ^ now.age);
    let (r, on) = check(
        ui,
        p,
        group_name.is_some() && can_allowed && can_allow_group,
        now.group,
        &aurora_i18n::tr!(
            "ui-land-access-allow-group-without-restrictions",
            value0 = group_name.clone().unwrap_or_default().to_string()
        ),
    );
    r.on_hover_text(aurora_i18n::tr!("ui-land-access-set-the-group-on-the-general-tab"));
    if on != now.group {
        now.group = on;
        // onCommitGroupCheck: passes "to the group" make no sense with group access
        if on && !now.public {
            now.pass_group = false;
        }
    }
    ui.horizontal(|ui| {
        let (r, on) = check(
            ui,
            p,
            !now.public && can_allowed,
            now.pass,
            aurora_i18n::tr!("ui-land-access-sell-passes-to"),
        );
        r.on_hover_text(aurora_i18n::tr!("ui-land-access-allow-temporary-access-to-this-parcel"));
        now.pass = on;
        let pass_on = !now.public && now.pass && can_allowed;
        ui.add_enabled_ui(pass_on, |ui| {
            egui::ComboBox::from_id_salt("land_pass_to")
                .selected_text(if now.pass_group {
                    aurora_i18n::tr!("common-group")
                } else {
                    aurora_i18n::tr!("common-everyone")
                })
                .width(120.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(!now.pass_group, aurora_i18n::tr!("common-everyone")).clicked() {
                        now.pass_group = false;
                    }
                    if ui.selectable_label(now.pass_group, aurora_i18n::tr!("common-group")).clicked() {
                        now.pass_group = true;
                    }
                });
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let pass_on = !now.public && now.pass && can_allowed;
        // spinners send their value once released or typed (Firestorm wires
        // them to the group check by mistake: they only went out with
        // another change)
        let (mut price, mut hours) = s.pass_edit.unwrap_or((now.price, now.hours));
        dim(ui, p, aurora_i18n::tr!("ui-land-access-price-in-l"));
        let before = (price, hours);
        let mut r = ui.add_enabled(
            pass_on,
            egui::DragValue::new(&mut price)
                .custom_parser(aurora_i18n::parse_number)
                .range(0..=500)
                // what the region has stays until it is edited
                // (LLSpinCtrl::setValue does not clamp, #5700)
                .clamp_existing_to_range(false),
        );
        ui.add_space(16.0);
        dim(ui, p, aurora_i18n::tr!("ui-land-access-duration-in-hours"));
        let mut r2 = ui.add_enabled(
            pass_on,
            egui::DragValue::new(&mut hours)
                .custom_parser(aurora_i18n::parse_number)
                .range(0.0..=24.0)
                // what the region has stays until it is edited
                // (LLSpinCtrl::setValue does not clamp, #5700)
                .clamp_existing_to_range(false)
                .speed(0.1)
                .fixed_decimals(2),
        );
        widgets::keep_edit_in(&mut r, &mut price, before.0, 0..=500);
        widgets::keep_edit_in(&mut r2, &mut hours, before.1, 0.0..=24.0);
        let active = r.dragged() || r.has_focus() || r2.dragged() || r2.has_focus();
        if active {
            s.pass_edit = Some((price, hours));
        } else if s.pass_edit.take().is_some() || r.changed() || r2.changed() {
            now.price = price;
            now.hours = hours;
        }
    });
    dim(
        ui,
        p,
        aurora_i18n::tr!("ui-land-access-the-estate-owner-may-have-restricted-these-choices"),
    );
    s.pass_to_group = now.pass_group;
    if now != before {
        commit(world, &parcel, &now, group_name.is_some());
    }

    // the two lists
    let sel = world.land.sel.clone();
    let (access, bans) = sel
        .as_ref()
        .map_or((Vec::new(), Vec::new()), |s| (s.access.clone(), s.bans.clone()));
    ui.add_space(4.0);
    let half = (ui.available_width() - 12.0) / 2.0;
    let mut add_access = false;
    let mut add_ban = false;
    let mut remove: Option<(u32, HashSet<Uuid>)> = None;
    let mut export: Option<(&str, Vec<AccessEntry>)> = None;
    let mut import: Option<u32> = None;
    ui.horizontal_top(|ui| {
        for (kind, list) in [(AL_ACCESS, &access), (AL_BAN, &bans)] {
            let can = if kind == AL_ACCESS { can_allowed } else { can_banned };
            let sel_set = if kind == AL_ACCESS { &mut s.access_sel } else { &mut s.ban_sel };
            sel_set.retain(|id| list.iter().any(|e| e.id == *id));
            ui.allocate_ui_with_layout(
                Vec2::new(half, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let title = if kind == AL_ACCESS {
                        aurora_i18n::tr!(
                            "ui-land-access-always-allowed-max",
                            value0 = format!("{}", list.len()),
                            PARCEL_MAX_ACCESS_LIST = format!("{}", PARCEL_MAX_ACCESS_LIST)
                        )
                    } else {
                        aurora_i18n::tr!(
                            "extra-banned-max",
                            value0 = format!("{}", list.len()),
                            PARCEL_MAX_ACCESS_LIST = format!("{}", PARCEL_MAX_ACCESS_LIST)
                        )
                    };
                    ui.label(RichText::new(title).size(12.0).color(p.ink));
                    let list_h = (ui.available_height() - 60.0).max(80.0);
                    let mut rows: Vec<(AccessEntry, String)> = list
                        .iter()
                        .map(|e| {
                            world.social.want_name(e.id);
                            (*e, world.social.name_in(crate::world::names::NameScope::Roster, &e.id))
                        })
                        .collect();
                    rows.sort_by_key(|r| crate::natural_order::key(&r.1));
                    egui::Frame::new().fill(p.field).show(ui, |ui| {
                        ui.set_width(half);
                        ui.set_min_height(list_h);
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt(("land_list", kind))
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add_enabled_ui(can, |ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    for (e, name) in &rows {
                                        let selected = sel_set.contains(&e.id);
                                        let label = if kind == AL_ACCESS {
                                            format!("{}{name}", access_prefix(e.time, v.now))
                                        } else {
                                            name.clone()
                                        };
                                        let (rect, r) = ui.allocate_exact_size(Vec2::new(half - 14.0, 20.0), egui::Sense::click());
                                        let fill = if selected {
                                            p.violet.gamma_multiply(0.6)
                                        } else if r.hovered() {
                                            p.raised
                                        } else {
                                            p.field
                                        };
                                        ui.painter().rect_filled(rect, 0.0, fill);
                                        let dur_w = if kind == AL_BAN { 70.0 } else { 0.0 };
                                        let mut job =
                                            egui::text::LayoutJob::simple_singleline(label, egui::FontId::proportional(12.0), p.ink);
                                        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - dur_w - 10.0);
                                        let g = ui.painter().layout_job(job);
                                        let at = crate::ui::widgets::row_text_origin(ui.painter(), &g, rect.left() + 5.0, rect.center().y);
                                        ui.painter().galley(at, g, p.ink);
                                        if kind == AL_BAN {
                                            ui.painter().text(
                                                egui::pos2(rect.right() - dur_w, rect.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                ban_duration(e.time, v.now),
                                                egui::FontId::proportional(11.5),
                                                p.muted,
                                            );
                                        }
                                        if r.clicked() {
                                            // multi-select with Ctrl, like the name lists
                                            if !ui.input(|i| i.modifiers.ctrl || i.modifiers.command) {
                                                sel_set.clear();
                                            }
                                            if !sel_set.insert(e.id) {
                                                sel_set.remove(&e.id);
                                            }
                                        }
                                        if r.double_clicked() {
                                            super::super::profile::request_open_in(ui.ctx(), crate::world::names::NameScope::Roster, e.id);
                                        }
                                    }
                                });
                            });
                    });
                    ui.horizontal(|ui| {
                        if super::button(ui, p, aurora_i18n::tr!("common-add"), can && list.len() < PARCEL_MAX_ACCESS_LIST).clicked() {
                            if kind == AL_ACCESS {
                                add_access = true;
                            } else {
                                add_ban = true;
                            }
                        }
                        if super::button(ui, p, aurora_i18n::tr!("common-delete"), can && !sel_set.is_empty()).clicked() {
                            remove = Some((kind, sel_set.clone()));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if super::button(
                                ui,
                                p,
                                aurora_i18n::tr!("ui-land-access-import"),
                                can && list.len() < PARCEL_MAX_ACCESS_LIST,
                            )
                            .on_hover_text(aurora_i18n::tr!("ui-land-access-import-a-csv-file-containing-only-valid-uuids-one"))
                            .clicked()
                            {
                                import = Some(kind);
                            }
                            if super::button(ui, p, aurora_i18n::tr!("ui-land-access-export"), can && !list.is_empty()).clicked() {
                                let file = if kind == AL_ACCESS {
                                    "land_access_list.csv"
                                } else {
                                    "land_banned_list.csv"
                                };
                                export = Some((file, list.clone()));
                            }
                        });
                    });
                },
            );
            ui.add_space(12.0);
        }
    });
    if add_access {
        s.pick_for = Some(PickFor::Access);
        s.picker.open("land_avatar_picker", false);
    }
    if add_ban {
        s.pick_for = Some(PickFor::Ban);
        s.picker.open("land_avatar_picker", true);
    }
    if let Some((kind, ids)) = remove
        && let Some(sel) = world.land.sel.as_mut()
    {
        if kind == AL_ACCESS {
            sel.access.retain(|e| !ids.contains(&e.id));
            s.access_sel.clear();
        } else {
            sel.bans.retain(|e| !ids.contains(&e.id));
            s.ban_sel.clear();
        }
        sel.revision += 1;
        world.land.send_lists(kind);
    }
    // one file job at a time: a second one would drop the first's result
    let busy = s.file_job.is_some() || s.import_waiting.is_some();
    if let Some((file, list)) = export.filter(|_| !busy) {
        let csv = export_csv(&list, |id| world.social.name_in(crate::world::names::NameScope::Roster, id));
        s.file_job = Some(super::files::save(file, csv));
    }
    if let Some(kind) = import.filter(|_| !busy) {
        s.file_job = Some(super::files::open(kind));
        s.file_for = world.land.sel.as_ref().and_then(|sel| sel.local_id().map(|id| (sel.handle, id)));
    }
    poll_files(s, world, false);
}

/// The CSV dialogs of export / import: their result once they close.
/// `preview`: People shows "View as": an export's result shows, an
/// import's list waits for the preview to end.
pub(super) fn poll_files(s: &mut LandUi, world: &mut World, preview: bool) {
    if !preview && let Some((kind, text)) = s.import_waiting.take() {
        apply_import(s, world, kind, &text);
    }
    if let Some(done) = s.file_job.as_ref().and_then(|j| j.try_take()) {
        s.file_job = None;
        match done {
            super::files::Done::Saved(path) => {
                s.dialog = Some(Dialog::Message(aurora_i18n::tr!(
                    "ui-land-access-export-completed-and-saved-to",
                    path = path.to_string()
                )));
            }
            super::files::Done::Opened(kind, text) if preview => s.import_waiting = Some((kind, text)),
            super::files::Done::Opened(kind, text) => apply_import(s, world, kind, &text),
            super::files::Done::Failed(e) => s.dialog = Some(Dialog::Message(e)),
            super::files::Done::Cancelled => {}
        }
    }
}

/// An imported list goes to the parcel it was started for only.
fn apply_import(s: &mut LandUi, world: &mut World, kind: u32, text: &str) {
    let here = world.land.sel.as_ref().and_then(|sel| sel.local_id().map(|id| (sel.handle, id)));
    if here.is_some() && std::mem::take(&mut s.file_for) == here {
        import_list(s, world, kind, text);
    } else {
        log::info!("land: an import for another parcel was dropped");
    }
}

/// The access controls as the panel shows them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct AccessState {
    pub public: bool,
    pub group: bool,
    pub payment: bool,
    pub age: bool,
    pub pass: bool,
    pub pass_group: bool,
    pub price: i32,
    pub hours: f32,
}

impl AccessState {
    /// LLPanelLandAccess::refresh: what the controls show of the parcel;
    /// `pass_group` is the combo's own value (the parcel does not keep it).
    pub(super) fn of(parcel: &aurora_net::ParcelInfo, pass_group: bool) -> AccessState {
        let f = |b: u32| parcel.flags & b != 0;
        let override_ok = parcel.region_allow_access_override;
        let public = !override_ok || !f(pf::USE_ACCESS_LIST);
        let pass = f(pf::USE_PASS_LIST);
        AccessState {
            public,
            group: override_ok && f(pf::USE_ACCESS_GROUP),
            payment: parcel.region_deny_anonymous || f(pf::DENY_ANONYMOUS),
            age: parcel.region_deny_age_unverified || f(pf::DENY_AGEUNVERIFIED),
            pass,
            pass_group: pass_group && !public && pass,
            price: parcel.pass_price,
            hours: parcel.pass_hours,
        }
    }
}

/// onCommitAny: the access flags and pass settings.
pub(super) fn commit(world: &mut World, parcel: &aurora_net::ParcelInfo, a: &AccessState, group_known: bool) {
    let mut use_group = a.group && group_known;
    let (mut payment, mut age, mut access_list, mut pass) = (false, false, false, false);
    if a.public {
        payment = a.payment && !parcel.region_deny_anonymous;
        age = a.age && !parcel.region_deny_age_unverified;
    } else {
        access_list = true;
        pass = a.pass;
        if use_group && pass && a.pass_group {
            use_group = false;
        }
    }
    let (price, hours) = (a.price, a.hours);
    world.land.update(|u| {
        let mut f = u.flags;
        f = set(f, pf::USE_ACCESS_GROUP, use_group);
        f = set(f, pf::USE_ACCESS_LIST, access_list);
        f = set(f, pf::USE_PASS_LIST, pass);
        f = set(f, pf::USE_BAN_LIST, true);
        f = set(f, pf::DENY_ANONYMOUS, payment);
        f = set(f, pf::DENY_AGEUNVERIFIED, age);
        u.flags = f;
        u.pass_price = price;
        u.pass_hours = hours;
    });
}

/// exportListCallback: "Name,UUID" then one line per entry.
pub(super) fn export_csv(list: &[AccessEntry], name: impl Fn(&Uuid) -> String) -> String {
    let mut out = String::from("Name,UUID\n");
    for e in list {
        out.push_str(&format!("{},{}\n", csv_field(&name(&e.id)), e.id));
    }
    out
}

/// A field of an exported list, quoted when it holds a comma ("Example,
/// Inc."), which Firestorm's export leaves to shift the columns.
pub(crate) fn csv_field(text: &str) -> String {
    // (read back line by line)
    let line = text.replace(['\n', '\r'], " ");
    crate::world::chat_log::service::csv::quote_csv(&line).into_owned()
}

/// The fields of a line, quoted ones without their quotes.
fn csv_line(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let field = fields.last_mut().expect("never empty");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.trim().is_empty() => {
                field.clear();
                quoted = true;
            }
            ',' if !quoted => fields.push(String::new()),
            c => field.push(c),
        }
    }
    if quoted {
        // never closed: a quote of the name, in a file written without any
        return line.split(',').map(str::to_owned).collect();
    }
    fields
}

/// An id in any form where the row says which field it is; as the viewers
/// write it (`strict`) where it is looked for: the bare 32 digits would fit
/// in a group's name (35 characters), which could then pass for the row's id.
fn csv_id(field: &str, strict: bool) -> Option<Uuid> {
    let field = field.trim();
    (!strict || field.len() == 36).then(|| Uuid::parse_str(field).ok()).flatten()
}

/// ll_sd_from_csv + the "UUID" column of each row. In a row whose name has
/// commas and no quotes (Firestorm's files, our earlier ones) the id is as
/// many columns further, at most, as the row has too many; a row where two
/// fields could be it is left out, never guessed.
pub(crate) fn import_csv(text: &str) -> Vec<Uuid> {
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let header = csv_line(header);
    let Some(at) = header.iter().position(|c| c.trim() == "UUID") else {
        return Vec::new();
    };
    lines
        .filter_map(|l| {
            let fields = csv_line(l);
            let extra = fields.len().saturating_sub(header.len());
            let mut ids = fields.iter().skip(at).take(extra + 1).filter_map(|f| csv_id(f, extra > 0));
            ids.next().filter(|_| ids.next().is_none())
        })
        .filter(|id| !id.is_nil())
        .collect()
}

/// importListCallback.
fn import_list(s: &mut LandUi, world: &mut World, kind: u32, text: &str) {
    let ids = import_csv(text);
    if ids.is_empty() {
        s.dialog = Some(Dialog::Message(
            aurora_i18n::tr!("ui-land-access-no-valid-uuid-found-in-the-file").into(),
        ));
        return;
    }
    let Some(sel) = world.land.sel.as_mut() else {
        return;
    };
    let Some(owner) = sel.parcel.as_ref().map(|p| p.owner_id) else {
        return;
    };
    let list = if kind == AL_BAN { &mut sel.bans } else { &mut sel.access };
    let available = PARCEL_MAX_ACCESS_LIST.saturating_sub(list.len());
    if ids.len() > available {
        s.dialog = Some(Dialog::Message(aurora_i18n::tr!(
            "ui-land-access-the-imported-list-contains-entries-but-only-slots-are",
            value0 = format!("{}", ids.len()),
            available = format!("{}", available)
        )));
        return;
    }
    for id in &ids {
        add_entry(list, &owner, *id, 0);
    }
    sel.revision += 1;
    world.land.send_lists(kind);
    s.dialog = Some(Dialog::Message(aurora_i18n::tr!(
        "ui-land-access-entries-imported",
        value0 = format!("{}", ids.len())
    )));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_like_the_floater() {
        assert_eq!(ban_duration(0, 0), aurora_i18n::tr!("common-always"));
        // (the catalogue's text: "3 hrs." in English and French)
        assert_eq!(ban_duration(3 * 3600 + 5, 0), aurora_i18n::tr!("status-hrs", value0 = "3"));
        assert_eq!(ban_duration(3700, 0), aurora_i18n::tr!("land-access-one-hour"));
        assert_eq!(ban_duration(600, 0), aurora_i18n::tr!("land-access-minutes", minutes = "10"));
        assert_eq!(ban_duration(90, 0), aurora_i18n::tr!("land-access-one-minute"));
        assert_eq!(ban_duration(30, 0), aurora_i18n::tr!("land-access-seconds", seconds = "30"));
        assert_eq!(ban_duration(10, 100), aurora_i18n::tr!("land-access-seconds", seconds = "0"));
        let five = aurora_i18n::tr!("land-access-minutes", minutes = "5");
        assert_eq!(access_prefix(300, 0), aurora_i18n::tr!("status-left-remaining", left = five));
        // English keeps the French skin's words (LLPanelLandAccess)
        assert_eq!(aurora_i18n::tr_in!("en", "land-access-minutes", minutes = "10"), "10 min");
        assert_eq!(aurora_i18n::tr_in!("ja", "land-access-minutes", minutes = "10"), "10分");
    }

    #[test]
    fn csv_round_trip() {
        let id = Uuid::from_u128(0x1234);
        let list = [AccessEntry { id, time: 0, flags: 0 }];
        let csv = export_csv(&list, |_| "Tess Touch".into());
        assert_eq!(csv, format!("Name,UUID\nTess Touch,{id}\n"));
        assert_eq!(import_csv(&csv), vec![id]);
        assert!(import_csv("nothing\nhere").is_empty());
    }

    #[test]
    fn a_name_with_a_comma_keeps_its_row() {
        let id = Uuid::from_u128(0x1234);
        let list = [AccessEntry { id, time: 0, flags: 0 }];
        for name in ["Example, Inc.", "The \"Best\", really", "Two\nlines"] {
            let csv = export_csv(&list, |_| name.into());
            assert_eq!(csv.lines().count(), 2, "{csv}");
            assert_eq!(import_csv(&csv), vec![id], "{csv}");
        }
        // Firestorm's files quote nothing
        assert_eq!(import_csv(&format!("Name,UUID\nExample, Inc.,{id}\n")), vec![id]);
        assert_eq!(import_csv(&format!("\"Name\",\"UUID\"\n\"Jane Doe\",\"{id}\"\n")), vec![id]);
        // the estate's export of bans; another column's id is never taken
        let bans = "Name,UUID,Last Login,Ban Date,Banned By\n";
        let other = Uuid::from_u128(0x5678);
        assert_eq!(import_csv(&format!("{bans}Example, Inc.,{id},a,b,{other}\n")), vec![id]);
        assert!(import_csv(&format!("{bans}{other},damaged,a,b,{other}\n")).is_empty());
        assert!(import_csv(&format!("Name,UUID\na,b,{other},{id}\n")).is_empty());
        // a name that holds an id: whose row it is cannot be told
        assert!(import_csv(&format!("Name,UUID\na,{other},{id}\n")).is_empty());
        // the bare digits, which fit in a group's name, are never one
        assert_eq!(import_csv(&format!("Name,UUID\na,{},{id}\n", other.simple())), vec![id]);
        // (they are, in a row that says which field it is)
        assert_eq!(import_csv(&format!("Name,UUID\nJane Doe,{}\n", id.simple())), vec![id]);
        // quotes in a name of a file that quotes nothing
        for name in ["\"Best\" of all", "\"Never closed", "\"Never, closed", "6\" heels"] {
            assert_eq!(import_csv(&format!("Name,UUID\n{name},{id}\n")), vec![id], "{name}");
        }
    }
}
