// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/llavatarlistitem.cpp, newview/llavatarlistitem.h,
//   llui/llscrolllistctrl.cpp, llui/llscrolllistctrl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! People › Friends in Aurora's look (the People mock-up v2): the friend
//! list of Conversations › Contacts (FSFloaterContacts, fsfloatercontacts.cpp,
//! panel_fs_contacts_friends.xml) as rich rows, online and offline apart.
//! Each row carries the three rights we grant, clickable as the list's
//! boxes are (applyRightsToFriends: the map goes with the online status,
//! the right to modify our objects is confirmed first), and after a line
//! the two we receive. Ctrl / Shift choose several for the menu of several;
//! a long press opens the sheet. Search, pictures and rights stay available;
//! Legacy column options apply only to the contact table. The sort is in
//! pills (FriendsSortOrder), and a contact set can filter the list. In
//! Conversations › Contacts the list's head is one line (`pane_header`),
//! the sort in a single pill and its menu.

use super::rows::{self, RICH_GAP, RICH_H};
use super::{Ctx, PeopleUi, SORT_NAME, SORT_STATUS, SORT_USERNAME};
use crate::ui::context::{self, AvatarList, CtxAction};
use crate::ui::{menu, widgets};
use crate::world::names::NameScope;
use crate::world::social::{Friend, rights};
use egui::{Pos2, Rect, Sense, Vec2};
use std::collections::HashMap;
use uuid::Uuid;

/// Icon of a sort of the friends in the menus.
pub(super) const fn sort_icon(sort: u8) -> &'static str {
    match sort {
        SORT_STATUS => "user-check",
        SORT_USERNAME => "at",
        _ => "sort-ascending-letters",
    }
}

/// One right's cell on a row, and the gap between two.
const CELL: Vec2 = Vec2::new(20.0, 22.0);
const CELL_GAP: f32 = 2.0;
/// The rights we grant, then the ones we receive (after their line).
const GRANTED_W: f32 = CELL.x * 3.0 + CELL_GAP * 2.0;
const RECEIVED_W: f32 = 9.0 + CELL.x * 2.0 + CELL_GAP;
/// Gap between the parts of a row's right end.
const PARTS_GAP: f32 = 8.0;

/// The rights we grant: the bit, its icon, what it says.
const GRANTED: [(i32, &str, &str); 3] = [
    (
        rights::ONLINE_STATUS,
        "eye-filled",
        "ui-contacts-this-person-can-see-when-you-are-online",
    ),
    (rights::MAP_LOCATION, "map-pin-filled", "ui-contacts-this-person-can-locate-you"),
    (
        rights::MODIFY_OBJECTS,
        "pencil-filled",
        "ui-contacts-this-person-can-modify-delete-or-take-your-objects",
    ),
];
/// The ones the friend grants us that the list shows (as Contacts does).
const RECEIVED: [(i32, &str, &str); 2] = [
    (rights::MAP_LOCATION, "map-pin-filled", "ui-contacts-you-can-locate-this-person"),
    (
        rights::MODIFY_OBJECTS,
        "pencil-filled",
        "ui-contacts-you-can-edit-delete-or-take-this-person-s",
    ),
];

/// The friends tab: the list, and the sheet of the friend held.
pub(super) fn tab(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi) {
    super::split(ui, c, data, st, "people-friends-list", list, friend_sheet);
}

/// The sheet of the friend held: it names them as the list does.
fn friend_sheet(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi, id: Uuid) -> bool {
    super::sheet::show(
        ui,
        c.p,
        c.world,
        data,
        st,
        id,
        NameScope::Roster,
        false,
        !c.contact_sheet_on_click,
        c.actions,
    )
}

/// A friend's place in the list, as the row shows it.
struct Line {
    friend: Friend,
    /// The first line: the name the view options choose.
    name: String,
    /// The full name in its chosen format (on hover).
    full: String,
    username: String,
    /// The second line: their status and where they are, when known.
    status: String,
    /// Their contact set's symbol (the highest-priority set with one), else
    /// the color of their first contact set.
    set: Option<rows::SetMark>,
}

fn lines(c: &Ctx, filter: &str, set: Option<&str>) -> Vec<Line> {
    let world = c.world;
    let names = &world.social.avatar_names;
    let o = names.options;
    let regions = regions_around(world);
    let mut out: Vec<Line> = world
        .social
        .friends
        .iter()
        .filter(|f| set.is_none_or(|s| world.contact_sets.friend_sets(&f.id).iter().any(|x| x == s)))
        .map(|f| {
            let (name, full, username) = match names.get_in(NameScope::Roster, &f.id) {
                Some(n) => {
                    let username = n.user_name_for_display(&o);
                    (n.display(&o), n.complete(&o), username)
                }
                None => {
                    let legacy = world.social.name_in(NameScope::Roster, &f.id);
                    (legacy.clone(), legacy.clone(), legacy)
                }
            };
            let status = crate::ui::presence::of_in(world, NameScope::Roster, &f.id);
            let state = if f.online {
                status.label()
            } else {
                aurora_i18n::tr!("common-offline")
            };
            let status = match (f.online, regions.get(&f.id)) {
                (true, Some(region)) if status.pill() => format!("{state} · {region}"),
                (true, Some(region)) => region.clone(),
                _ => state.to_owned(),
            };
            let icon = world.rlva_contact_appearance(&f.id).icons.first().map(|i| {
                rows::SetMark::Icon(
                    crate::world::contact_sets::appearance::ICONS[i.icon],
                    crate::ui::colors::set_color(i.color),
                )
            });
            let set = icon.or_else(|| {
                world
                    .contact_sets
                    .friend_color(&f.id, |id| world.social.is_friend(id))
                    .or_else(|| {
                        let first = world.contact_sets.friend_sets(&f.id).into_iter().next()?;
                        Some(world.contact_sets.set(&first)?.color)
                    })
                    .map(|c| rows::SetMark::Dot(crate::ui::contacts::color32(c)))
            });
            Line {
                friend: f.clone(),
                name,
                full,
                username,
                status,
                set,
            }
        })
        .filter(|l| super::matches_name(world, NameScope::Roster, &l.friend.id, &l.full, filter))
        .collect();
    let sort = c.friends.sort;
    let mut friends: Vec<Friend> = out.iter().map(|l| l.friend.clone()).collect();
    let by_name: HashMap<Uuid, (String, String)> = out.iter().map(|l| (l.friend.id, (l.name.clone(), l.username.clone()))).collect();
    super::sort_friends(
        &mut friends,
        sort,
        |id| by_name.get(id).map(|n| n.0.clone()).unwrap_or_default(),
        |id| by_name.get(id).map(|n| n.1.clone()).unwrap_or_default(),
    );
    let order: HashMap<Uuid, usize> = friends.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    out.sort_by_key(|l| order.get(&l.friend.id).copied().unwrap_or(usize::MAX));
    out
}

/// Where the friends around us are (the radar's sightings), for the second
/// line of their row. A friend RLVa's `@shownames` hides around us has it
/// like any other: the Legacy Viewer's friends list has no `@shownames` test
/// (FSFloaterContacts, indra/newview/fsfloatercontacts.cpp), and its menu
/// tells who stands around. Under `@showloc` the region is the hidden one's
/// label, as every region name shown (RlvActions::canShowLocation).
/// Under `@shownearby` the line says nothing: who stands around is what
/// RlvActions::canShowNearbyAgents (indra/newview/rlvactions.cpp) hides from
/// the nearby list and the radar, the closest Legacy rule for this line.
fn regions_around(world: &crate::world::World) -> HashMap<Uuid, String> {
    if world.rlva.has("shownearby") {
        return HashMap::new();
    }
    let hidden = world.rlva.has("showloc");
    crate::world::radar::sightings(world)
        .into_iter()
        .filter_map(|s| {
            let region = world.regions.get(&s.region)?;
            let name = if hidden {
                aurora_i18n::tr!("rlva-hidden-region").to_owned()
            } else {
                region.name.clone()
            };
            Some((s.id, name))
        })
        .collect()
}

/// The list side: toolbar, pills, then the friends.
fn list(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi, beside_sheet: bool) {
    if beside_sheet {
        ui.set_max_width(ui.max_rect().width() - 10.0);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    // the search field's id, kept here: the head of Conversations › Contacts
    // lays the field out in one row or in another with the list's width
    let search = ui.make_persistent_id("people-friends-search");
    if c.embedded_contacts {
        pane_header(ui, c, st, search);
    } else {
        toolbar(ui, c, st, search);
        ui.add_space(4.0);
        pills(ui, c, st);
    }
    ui.add_space(7.0);
    let filter = st.filter.trim().to_lowercase();
    if st.friend_set.as_deref().is_some_and(|s| !c.world.contact_sets.is_valid(s)) {
        st.friend_set = None;
    }
    let all = lines(c, &filter, st.friend_set.as_deref());
    let order: Vec<Uuid> = all.iter().map(|l| l.friend.id).collect();
    st.sel.retain(|id| order.contains(id));
    // A click anywhere in the list takes the keyboard, then the first letters
    // of a name jump to that friend (LLScrollListCtrl::handleUnicodeCharHere).
    let focus = ui.make_persistent_id("people-friends-type-ahead");
    let current = st.sel.first().copied().or(st.sheet);
    let navigation = super::type_ahead::Navigation::new(ui, focus, current, || {
        all.iter()
            .map(|l| super::type_ahead::Entry {
                id: l.friend.id,
                names: [l.name.as_str(), l.username.as_str(), l.full.as_str()],
            })
            .collect()
    });
    if let Some(id) = navigation.chosen {
        st.sel = vec![id];
        st.anchor = Some(id);
        if c.contact_sheet_on_click {
            st.sheet = Some(id);
            st.sheet_grow = false;
        }
    }
    if c.contact_sheet_on_click {
        let selected = st
            .sheet
            .filter(|id| order.contains(id))
            .or_else(|| st.sel.first().copied())
            .or_else(|| order.first().copied());
        if let Some(id) = selected {
            if st.sheet != Some(id) {
                super::nearby::open_sheet(st, id);
                st.sheet_grow = false;
            }
            if st.sel.is_empty() {
                st.sel.push(id);
                st.anchor = Some(id);
            }
        } else {
            super::nearby::close_sheet(st);
        }
    }
    let sections = c.friends.sort == SORT_STATUS;
    let online = all.iter().filter(|l| l.friend.online).count();
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("people-friends-rows")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = RICH_GAP;
            if all.is_empty() {
                rows::empty(ui, c.p, aurora_i18n::tr!("ui-contacts-no-friends"));
            }
            let mut section = None;
            for line in &all {
                if sections && section != Some(line.friend.online) {
                    section = Some(line.friend.online);
                    let title = if line.friend.online {
                        aurora_i18n::tr!("people-friends-online", count = online as i64)
                    } else {
                        aurora_i18n::tr!("people-friends-offline", count = (all.len() - online) as i64)
                    };
                    super::nearby::section_header(ui, c.p, &title);
                }
                row(ui, c, data, st, line, &order, navigation);
            }
        });
}

/// The head of the list in Conversations › Contacts, on one line when the
/// list is wide enough: the Friends and Groups pills, the search, the sort
/// in its menu, "Add" (its icon alone when its name does not fit) and the
/// sheet's button. A narrower list breaks it in two: the pills with the sort
/// and the sheet's button at their end, then the search and "Add". One too
/// narrow for the sort beside the pills keeps the line of the sort and of
/// the contact sets under the search, as People has it. Otherwise the
/// contact sets are in the sort's menu, and the pill names the one that
/// filters the list. The sheet's button always ends the first line, on the
/// spot of the one in the sheet's head (`sheet::toggle_ui`). An Aurora
/// layout, which leaves the height to the rows (the human's request of
/// 2026-12-10): Firestorm's Contacts (FSFloaterContacts) has its tabs over
/// the list and its buttons beside it.
fn pane_header(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi, search: egui::Id) {
    let width = ui.available_width();
    let toggle = c.embedded_contacts && !c.contact_sheet_on_click;
    let toggle_w = if toggle { rows::TOOLBAR_H + 6.0 } else { 0.0 };
    let sets = sets_by_size(c);
    let pills_w = super::pane_pills_width(ui, c.world, false);
    let sort_w = widgets::filter_pill_width(ui, "chevron-down", &sort_label(c.friends.sort, &sets, st.friend_set.as_deref()));
    // what the single line holds beside "Add": the pills, the least search
    // field, the sort and the sheet's button, with their gaps
    let fixed = pills_w + 6.0 + super::PANE_SEARCH_MIN + 6.0 + sort_w + 6.0 + toggle_w;
    let add_label = [aurora_i18n::tr!("common-add"), ""]
        .into_iter()
        .find(|label| fixed + widgets::action_button_fit(ui, "user-plus", label) <= width);
    let sort_in_head = add_label.is_some() || pills_w + 6.0 + sort_w + toggle_w <= width;
    let line = Vec2::new(width, rows::TOOLBAR_H);
    ui.allocate_ui_with_layout(line, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        super::pane_pills(ui, c.p, c.world, st);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let slot = sheet_toggle_slot(ui, toggle);
            if let Some(add_label) = add_label {
                add_button(ui, c, add_label);
            }
            if sort_in_head {
                sort_menu(ui, c, &sets, &mut st.friend_set);
            }
            if add_label.is_some() {
                search_box(ui, c, &mut st.filter, search);
            }
            if let Some(slot) = slot {
                ui.scope_builder(egui::UiBuilder::new().max_rect(slot), |ui| sheet_toggle(ui, c, false));
            }
        });
    });
    if add_label.is_none() {
        ui.add_space(super::PANE_PILLS_BELOW);
        toolbar(ui, c, st, search);
    }
    if !sort_in_head {
        ui.add_space(4.0);
        pills(ui, c, st);
    }
}

/// The search and "Add" on a line of their own, "Add" as its icon alone in
/// a narrow list.
fn toolbar(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi, search: egui::Id) {
    let line = Vec2::new(ui.available_width(), rows::TOOLBAR_H);
    let add_label = aurora_i18n::tr!("common-add");
    let add_label = if line.x < widgets::action_button_fit(ui, "user-plus", add_label) + 6.0 + 100.0 {
        ""
    } else {
        add_label
    };
    ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        add_button(ui, c, add_label);
        search_box(ui, c, &mut st.filter, search);
    });
}

/// "Add": the friendship offer to a resident chosen in the picker.
fn add_button(ui: &mut egui::Ui, c: &mut Ctx, label: &str) {
    let add = widgets::action_button(
        ui,
        c.p,
        "user-plus",
        label,
        widgets::ActionKind::Flat,
        Vec2::new(0.0, rows::TOOLBAR_H),
    )
    .on_hover_text(aurora_i18n::tr!("people-friends-add"));
    if add.clicked() {
        c.contacts.pick_new_friend();
    }
}

/// The search in what is left of a row, under the id `list` keeps for it.
fn search_box(ui: &mut egui::Ui, c: &Ctx, filter: &mut String, id: egui::Id) {
    let w = ui.available_width();
    widgets::clearable_search_box_with_id(ui, c.p, filter, aurora_i18n::tr!("people-friends-filter"), w, id);
}

/// The place of the sheet's button of Conversations › Contacts at the end of
/// a row laid out from the right (none unless `shown`), kept before the
/// row's other controls. The button itself (`sheet_toggle`) is drawn in it
/// after them, so that its coming and going does not shift their automatic
/// ids: the sort's menu would close under the pointer.
pub(super) fn sheet_toggle_slot(ui: &mut egui::Ui, shown: bool) -> Option<Rect> {
    shown.then(|| {
        let right = ui.max_rect().right();
        let top = ui.max_rect().center().y - rows::TOOLBAR_H / 2.0;
        ui.add_space(rows::TOOLBAR_H + 6.0);
        Rect::from_min_size(Pos2::new(right - rows::TOOLBAR_H, top), Vec2::splat(rows::TOOLBAR_H))
    })
}

/// The button that collapses and expands the sheet of Conversations ›
/// Contacts, a friend's or a group's (`groups`), kept with the friends'
/// options (`FriendsSettings::sheet_collapsed`, one choice for both pills):
/// in the sheet's head while it is shown, at the end of the list's toolbar
/// otherwise. An Aurora addition, the right-hand twin of the conversation
/// list's button (`chat::sidebar::column_toggle`): the Legacy Viewer's
/// contact list has no sheet. Greyed out in a pane too narrow for the list
/// and the sheet.
pub(super) fn sheet_toggle(ui: &mut egui::Ui, c: &mut Ctx, groups: bool) {
    let collapsed = c.friends.sheet_collapsed;
    let room = c.contact_sheet_room;
    let (icon, tip) = match (room, collapsed, groups) {
        (false, _, false) => (
            "layout-sidebar-right-expand-filled",
            aurora_i18n::tr!("people-contact-sheet-no-room"),
        ),
        (false, _, true) => ("layout-sidebar-right-expand-filled", aurora_i18n::tr!("people-group-sheet-no-room")),
        (true, true, false) => (
            "layout-sidebar-right-expand-filled",
            aurora_i18n::tr!("people-contact-sheet-expand"),
        ),
        (true, true, true) => ("layout-sidebar-right-expand-filled", aurora_i18n::tr!("people-group-sheet-expand")),
        (true, false, false) => (
            "layout-sidebar-right-collapse-filled",
            aurora_i18n::tr!("people-contact-sheet-collapse"),
        ),
        (true, false, true) => (
            "layout-sidebar-right-collapse-filled",
            aurora_i18n::tr!("people-group-sheet-collapse"),
        ),
    };
    let resp = widgets::action_button_if(ui, c.p, icon, "", widgets::ActionKind::Flat, Vec2::splat(rows::TOOLBAR_H), room);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, room, tip));
    if resp.on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
        c.friends.sheet_collapsed = !collapsed;
    }
}

/// The friends' sorts and the catalogue keys of their names.
const SORTS: [(u8, &str); 3] = [
    (SORT_STATUS, "people-sort-online-first"),
    (SORT_NAME, "common-name"),
    (SORT_USERNAME, "common-username"),
];

/// The name of the sort in use.
fn sort_name(sort: u8) -> &'static str {
    let key = SORTS.iter().find(|(s, _)| *s == sort).unwrap_or(&SORTS[0]).1;
    aurora_i18n::text(key)
}

/// The longest name of a contact set the sort's pill shows whole: a longer
/// one is cut there (the menu has it in full), so that choosing a set does
/// not push the head of the list onto another line.
const SET_NAME_MAX: usize = 16;

/// What the sort's pill says: the sort in use, then the contact set that
/// filters the list where the pill's menu is the place to choose it (`sets`
/// not empty).
fn sort_label(sort: u8, sets: &[String], chosen: Option<&str>) -> String {
    let Some(set) = chosen.filter(|_| !sets.is_empty()) else {
        return sort_name(sort).to_owned();
    };
    if set.chars().count() <= SET_NAME_MAX {
        return format!("{} · {set}", sort_name(sort));
    }
    let cut: String = set.chars().take(SET_NAME_MAX - 1).collect();
    format!("{} · {}…", sort_name(sort), cut.trim_end())
}

/// The sort in use in one pill, which opens the menu of the three. With
/// `sets` (the head of Conversations › Contacts, which has no line for the
/// contact sets) the menu lists them too: clicking one chooses it as the
/// list's filter (again: none), and the pill names it after the sort.
fn sort_menu(ui: &mut egui::Ui, c: &mut Ctx, sets: &[String], chosen: &mut Option<String>) {
    let p = c.p;
    let label = sort_label(c.friends.sort, sets, chosen.as_deref());
    let pill = widgets::filter_pill(ui, p, "chevron-down", &label, true);
    menu::dropdown(&pill, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        for (sort, key) in SORTS {
            if menu::check(ui, p, sort_icon(sort), aurora_i18n::text(key), c.friends.sort == sort, true) {
                c.friends.sort = sort;
            }
        }
        if sets.is_empty() {
            return;
        }
        menu::separator(ui, p);
        menu::section(ui, p, aurora_i18n::tr!("people-tab-sets"));
        for set in sets {
            let on = chosen.as_deref() == Some(set.as_str());
            if menu::check(ui, p, "users-group", set, on, true) {
                *chosen = (!on).then(|| set.clone());
            }
        }
    });
}

/// The contact sets, those with the most friends first: the ones the list
/// filters best.
fn sets_by_size(c: &Ctx) -> Vec<String> {
    let mut sets = c.world.contact_sets.set_names();
    let friends_in = |s: &String| {
        c.world
            .contact_sets
            .set(s)
            .map_or(0, |set| set.friends.iter().filter(|id| c.world.social.is_friend(id)).count())
    };
    sets.sort_by_key(|s| std::cmp::Reverse(friends_in(s)));
    sets
}

/// "Set" and the contact sets on a line of their own.
fn sets_line(ui: &mut egui::Ui, c: &Ctx, sets: &[String], chosen: &mut Option<String>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        label(ui, c.p, aurora_i18n::tr!("people-set"));
        set_pills(ui, c, sets, chosen);
    });
}

/// "Sort" and its three pills (one pill and its menu where they do not
/// fit), then "Set" and the contact sets that fit (the others in "+2"): a
/// lit set shows its members only.
fn pills(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi) {
    let p = c.p;
    let sets = sets_by_size(c);
    let sets_below = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            label(ui, p, aurora_i18n::tr!("people-sort"));
            let width: f32 = SORTS
                .iter()
                .map(|(_, key)| widgets::filter_pill_width(ui, "", aurora_i18n::text(key)))
                .sum::<f32>()
                + 10.0;
            if width <= ui.available_width() {
                for (sort, key) in SORTS {
                    if widgets::filter_pill(ui, p, "", aurora_i18n::text(key), c.friends.sort == sort).clicked() {
                        c.friends.sort = sort;
                    }
                }
            } else {
                // the contact sets have their pills on this line
                sort_menu(ui, c, &[], &mut None);
            }
            if sets.is_empty() {
                return false;
            }
            let label_width = ui
                .painter()
                .layout_no_wrap(
                    aurora_i18n::tr!("people-set").to_owned(),
                    egui::FontId::proportional(11.0),
                    p.muted_dim,
                )
                .size()
                .x;
            let needed = 6.0 + label_width + 5.0 + widgets::filter_pill_width(ui, "", "+00");
            if ui.available_width() < needed {
                return true;
            }
            ui.add_space(6.0);
            label(ui, p, aurora_i18n::tr!("people-set"));
            set_pills(ui, c, &sets, &mut st.friend_set);
            false
        })
        .inner;
    if sets_below {
        sets_line(ui, c, &sets, &mut st.friend_set);
    }
}

/// The small muted word before a row of pills.
pub(super) fn label(ui: &mut egui::Ui, p: &crate::theme::Palette, text: &str) {
    ui.label(egui::RichText::new(text).size(11.0).color(p.muted_dim));
}

/// The contact sets as dot pills in what is left of the line, the others
/// in a "+2" that lists them; clicking one chooses it (again: none).
pub(super) fn set_pills(ui: &mut egui::Ui, c: &Ctx, sets: &[String], chosen: &mut Option<String>) {
    let p = c.p;
    let mut room = ui.available_width();
    let more_w = widgets::filter_pill_width(ui, "", "+00");
    for (i, set) in sets.iter().enumerate() {
        let w = widgets::dot_pill_width(ui, set, None, false);
        let rest = sets.len() - i - 1;
        if w + if rest > 0 { 5.0 + more_w } else { 0.0 } > room {
            let more = widgets::filter_pill(ui, p, "", &format!("+{}", sets.len() - i), false);
            menu::dropdown(&more, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                for set in &sets[i..] {
                    if menu::check(ui, p, "users-group", set, chosen.as_deref() == Some(set.as_str()), true) {
                        *chosen = (chosen.as_deref() != Some(set.as_str())).then(|| set.clone());
                    }
                }
            });
            return;
        }
        let color = c
            .world
            .contact_sets
            .set(set)
            .map_or(p.muted, |s| crate::ui::contacts::color32(s.color));
        let on = chosen.as_deref() == Some(set.as_str());
        if widgets::dot_pill(ui, p, color, set, None, on, false).0.clicked() {
            *chosen = (!on).then(|| set.clone());
        }
        room -= w + 5.0;
    }
}

/// One friend: picture, names, set dot, rights, and the quick actions
/// under the pointer.
fn row(
    ui: &mut egui::Ui,
    c: &mut Ctx,
    data: &super::RadarData,
    st: &mut PeopleUi,
    line: &Line,
    order: &[Uuid],
    navigation: super::type_ahead::Navigation,
) {
    let p = c.p;
    let f = &line.friend;
    let width = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left()).max(0.0);
    let bounds = Rect::from_min_size(ui.cursor().min, Vec2::new(width, RICH_H));
    let widths = [RECEIVED_W, GRANTED_W];
    // the room of the hover actions: one more while pokes are on
    let most = 6 + usize::from(c.world.pokes.enabled);
    let end = rows::end_before(
        bounds,
        rows::names_left(bounds) + rows::actions_width_for(most, 18.0) + PARTS_GAP,
        &widths,
        PARTS_GAP,
        false,
    );
    let right = end.items.last().map_or(bounds.right(), |r| r.left()) - PARTS_GAP;
    // like the teleport offer, only for a friend online
    let poke = crate::ui::poke::button(ui.ctx(), c.world, &f.id).filter(|_| f.online);
    let count = action_count(f, poke.is_some());
    let (rect, resp) = rows::allocate(ui, f.id, Vec2::new(width, RICH_H));
    widgets::reveal_search_selection(
        ui,
        &resp,
        st.anchor
            .filter(|id| st.sel.contains(id))
            .or_else(|| st.sel.last().copied())
            .or(st.sheet)
            == Some(f.id),
    );
    navigation.row(ui, &resp, rect, f.id);
    if !ui.is_rect_visible(rect) {
        rows::person_menu(&resp, p, c.world, NameScope::Roster, &st.sel, f.id);
        return;
    }
    if !data.pics.contains_key(&f.id) {
        st.want_pic(f.id, ui.input(|i| i.time));
    }
    let selected = st.sel.contains(&f.id) || st.sheet == Some(f.id);
    let hot = (ui.rect_contains_pointer(rect) && !resp.dragged()) || st.row_menu == Some(f.id) || st.demo_hover == Some(f.id);
    let opacity = ui.opacity();
    if !f.online {
        ui.set_opacity(opacity * 0.75);
    }
    rows::face(ui, p, rect, selected, hot);
    let identity = rect;
    let left = rows::names_left(rect);
    // Keep the permission cells anchored when hover actions appear, as
    // LLAvatarListItem::showPermissions / updateChildren reserve their slots.
    let slot = rows::actions_slot(rect, left, right, count, rows::BUTTON);
    let actions = hot.then(|| (quick_actions(f, poke.as_ref()), slot));
    rows::picture(
        ui,
        p,
        c.world,
        NameScope::Roster,
        identity,
        data.pics.get(&f.id),
        f.id,
        &line.name,
        false,
    );
    let mut clicked_right = false;
    if let Some(cell) = end.items.first() {
        received(ui, p, f, *cell);
    }
    if let Some(cell) = end.items.get(1) {
        clicked_right = granted(ui, c, f, &st.sel, *cell);
    }
    let color = crate::ui::colors::resident_name(c.world, &f.id, p.ink);
    let cut = if end.names_right > left {
        rows::person_names(
            ui,
            p,
            identity,
            left,
            end.names_right,
            &line.name,
            color,
            &line.status,
            line.set,
            None,
            crate::world::staff::mark(c.world, &f.id),
        )
    } else {
        true
    };
    // The requested hover strip covers the text without taking any of its width.
    if let Some((buttons, slot)) = &actions {
        hover_actions(ui, c, st, f, *slot, buttons);
    }
    ui.set_opacity(opacity);
    let action = if clicked_right {
        rows::RowAction::default()
    } else {
        rows::select(ui, &resp, &mut st.sel, &mut st.anchor, order, f.id)
    };
    let click_sheet =
        c.contact_sheet_on_click && !clicked_right && resp.clicked() && ui.input(|i| !i.modifiers.command && !i.modifiers.shift);
    if action.sheet || click_sheet {
        show_sheet(c, st, f.id);
    }
    if action.activate {
        c.actions.push(super::PeopleAction::OpenIm(f.id));
    }
    rows::person_menu(&resp, p, c.world, NameScope::Roster, &st.sel, f.id);
    let on_names = resp.hover_pos().is_some_and(|at| at.x >= left && at.x <= end.names_right);
    rows::contact_tip(
        resp,
        (on_names && (cut || line.full != line.name)).then_some(line.full.as_str()),
        || None,
    );
}

/// Show `id`'s contact sheet. In Conversations › Contacts, a sheet the
/// button collapsed is expanded again when there is room, rather than opened
/// beside the list without its collapse button.
fn show_sheet(c: &mut Ctx, st: &mut PeopleUi, id: Uuid) {
    if c.embedded_contacts && c.contact_sheet_room && c.friends.sheet_collapsed {
        c.friends.sheet_collapsed = false;
    }
    super::nearby::open_sheet(st, id);
    if c.embedded_contacts {
        st.sheet_grow = false;
    }
}

/// The buttons `quick_actions` gives this friend, known before the row is hot
/// so that the rights do not move when they appear.
fn action_count(f: &Friend, poke: bool) -> usize {
    4 + 2 * usize::from(f.online) + usize::from(poke)
}

/// Profile, IM, a poke (`ui/poke.rs`, its tooltip saying why when it
/// cannot go now), a teleport offered to or requested from a friend online,
/// the contact sheet, then the whole menu.
fn quick_actions(f: &Friend, poke: Option<&crate::ui::poke::Button>) -> Vec<(&'static str, &'static str)> {
    let mut b = vec![
        ("user-filled", aurora_i18n::tr!("common-view-profile")),
        ("message-circle-filled", aurora_i18n::tr!("ui-context-send-im")),
    ];
    if let Some(poke) = poke {
        b.push((crate::ui::poke::ICON, poke.tip));
    }
    if f.online {
        b.push(("send-filled", aurora_i18n::tr!("common-offer-teleport")));
        b.push(("car-filled", aurora_i18n::tr!("common-request-teleport")));
    }
    b.push(("info-circle-filled", aurora_i18n::tr!("people-show-contact-sheet")));
    b.push(("dots-filled", aurora_i18n::tr!("ui-chat-more")));
    b
}

fn hover_actions(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi, f: &Friend, slot: Rect, buttons: &[(&str, &str)]) {
    let mut menu_open = false;
    // the poke greyed out while it cannot go (just poked): its tooltip says why
    let poke_on = crate::ui::poke::button(ui.ctx(), c.world, &f.id).is_some_and(|b| b.enabled);
    let enabled = |i: usize| buttons.get(i).is_none_or(|(icon, _)| *icon != crate::ui::poke::ICON || poke_on);
    for ((icon, _), resp) in buttons
        .iter()
        .zip(rows::actions_if(ui, c.p, slot, buttons, ("people-friend-act", f.id), enabled))
    {
        match *icon {
            "user-filled" if resp.clicked() => c.actions.push(super::PeopleAction::RosterProfile(f.id)),
            "message-circle-filled" if resp.clicked() => c.actions.push(super::PeopleAction::OpenIm(f.id)),
            // greyed out, its clicks are only caught (not the row's)
            crate::ui::poke::ICON if resp.clicked() && poke_on => context::request(ui.ctx(), CtxAction::Poke(f.id)),
            "send-filled" if resp.clicked() => c.actions.push(super::PeopleAction::OfferTeleport(f.id)),
            "car-filled" if resp.clicked() => context::request(ui.ctx(), CtxAction::RequestTeleport(f.id)),
            "info-circle-filled" if resp.clicked() => {
                st.sel = vec![f.id];
                st.anchor = Some(f.id);
                show_sheet(c, st, f.id);
            }
            "dots-filled" => {
                let (p, world) = (c.p, c.world);
                menu_open = menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    context::avatar_roster_menu(ui, p, world, f.id, AvatarList::Friend);
                });
            }
            _ => {}
        }
    }
    super::keep_row_menu(st, f.id, menu_open);
}

/// The three rights we grant, each a click to change (lit in the accent
/// when granted); true when one was clicked. On a row of the selection the
/// click sets every selected friend, as the Contacts list's boxes do
/// (`contacts::rights_for_selection`).
fn granted(ui: &mut egui::Ui, c: &mut Ctx, f: &Friend, sel: &[Uuid], slot: Rect) -> bool {
    let p = c.p;
    let mut clicked = false;
    for (i, (bit, icon, tip)) in GRANTED.into_iter().enumerate() {
        let cell = Rect::from_min_size(
            Pos2::new(slot.left() + i as f32 * (CELL.x + CELL_GAP), slot.center().y - CELL.y / 2.0),
            CELL,
        );
        let on = f.rights_given & bit != 0;
        let resp = ui.interact(cell, ui.scope_id().with(("people-right", f.id, i)), Sense::click());
        let face = if on {
            Some(p.violet.gamma_multiply(if resp.hovered() { 0.5 } else { 0.32 }))
        } else {
            resp.hovered().then(|| p.raised.gamma_multiply(0.6))
        };
        if let Some(face) = face {
            ui.painter()
                .rect_filled(cell.shrink2(Vec2::new(1.0, 2.0)), widgets::inner_radius(ui.visuals()), face);
        }
        super::radar::icon(ui, icon, cell, 13.0, if on { p.violet_pale } else { p.muted_dim });
        let resp = resp
            .on_hover_text(aurora_i18n::text(tip))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            clicked = true;
            let changes = crate::ui::contacts::rights_for_selection(&c.world.social.friends, sel, f.id, bit, !on);
            if bit == rights::MODIFY_OBJECTS {
                c.contacts.ask_modify_rights_of(changes, !on);
            } else {
                for (friend, rights) in changes {
                    context::request(ui.ctx(), CtxAction::GrantRights { friend, rights });
                }
            }
        }
    }
    clicked
}

/// What the friend grants us, read only: after a faint line, turquoise when
/// granted.
fn received(ui: &mut egui::Ui, p: &crate::theme::Palette, f: &Friend, slot: Rect) {
    let y = slot.center().y;
    ui.painter()
        .vline(slot.left() + 1.0, (y - 9.0)..=(y + 9.0), widgets::divider_stroke(p));
    for (i, (bit, icon, tip)) in RECEIVED.into_iter().enumerate() {
        let cell = Rect::from_min_size(
            Pos2::new(slot.left() + 9.0 + i as f32 * (CELL.x + CELL_GAP), y - CELL.y / 2.0),
            CELL,
        );
        let on = f.rights_has & bit != 0;
        super::radar::icon(ui, icon, cell, 12.0, if on { p.teal } else { p.muted_dim.gamma_multiply(0.7) });
        ui.interact(cell, ui.scope_id().with(("people-received", f.id, i)), Sense::hover())
            .on_hover_text(aurora_i18n::text(tip));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Legacy Viewer's friends list has no `@shownames` test: a friend
    /// the restriction hides around us keeps the second line of their row.
    /// `@showloc` hides the region's name there as everywhere.
    #[test]
    fn a_friend_around_keeps_their_region_under_shownames_and_loses_its_name_under_showloc() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let near = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        let region = world.region_name();
        assert!(!region.is_empty());
        assert_eq!(regions_around(&world).get(&near), Some(&region));
        world.rlva.configure(true);
        let restrict = |world: &mut crate::world::World, command: &str| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Friends fixture".into(),
                source_id: Uuid::from_u128(4),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: command.into(),
            }));
            world.refresh_rlva_privacy();
        };
        restrict(&mut world, "@shownames=n");
        assert!(!world.rlva_shows_name(NameScope::World, near));
        assert_eq!(regions_around(&world).get(&near), Some(&region));
        restrict(&mut world, "@showloc=n");
        let shown = regions_around(&world).get(&near).cloned().unwrap();
        assert_ne!(shown, region);
    }

    /// A click on a friend takes the keyboard, then the first letters of
    /// another name jump to that friend (LLScrollListCtrl::handleUnicodeCharHere).
    #[test]
    fn typing_jumps_to_the_first_friend_whose_name_matches() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        frames.ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let ids: Vec<Uuid> = ["Alice", "Bob", "Carol"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let id = Uuid::from_u128(0xF000 + i as u128);
                world.social.friends.push(Friend {
                    id,
                    online: true,
                    rights_given: 3,
                    rights_has: 7,
                });
                world.social.names.insert(id, name.to_owned());
                id
            })
            .collect();
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = super::super::RadarSettings::default();
        let (voice, pics) = (HashMap::new(), HashMap::new());
        let data = super::super::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut settings = super::super::FriendsSettings {
            sort: SORT_NAME,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut st = PeopleUi::default();
        let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(420.0, 400.0));
        let mut draw = |ui: &mut egui::Ui, st: &mut PeopleUi| {
            let mut child = super::super::nearby::list_ui(ui, bounds, "type-ahead-test", false);
            let mut c = Ctx {
                p: &p,
                world: &world,
                contacts: &mut contacts,
                friends: &mut settings,
                images: &pics,
                actions: &mut actions,
                embedded_contacts: false,
                contact_sheet_on_click: false,
                contact_sheet_room: false,
            };
            list(&mut child, &mut c, &data, st, false);
        };
        // Without a click the list does not own the keyboard.
        frames.run(vec![egui::Event::Text("b".into())], |ui| draw(ui, &mut st));
        assert!(st.sel.is_empty(), "typing with the keyboard elsewhere leaves the list alone");

        frames.run(Vec::new(), |ui| draw(ui, &mut st));
        let row = frames
            .ctx
            .viewport(|v| {
                v.this_pass
                    .widgets
                    .layers()
                    .flat_map(|(_, widgets)| widgets)
                    .filter(|w| w.sense.senses_drag() && (w.rect.height() - RICH_H).abs() < 0.5)
                    .map(|w| w.rect)
                    .min_by(|a, b| a.top().total_cmp(&b.top()))
            })
            .expect("the friend rows are drawn");
        let pos = row.center();
        frames.run(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            |ui| draw(ui, &mut st),
        );
        frames.run(vec![egui::Event::Text("b".into())], |ui| draw(ui, &mut st));
        assert_eq!(st.sel, vec![ids[1]], "typing B jumps to Bob");
        assert_eq!(st.anchor, Some(ids[1]));
        frames.run(vec![egui::Event::Text("o".into())], |ui| draw(ui, &mut st));
        assert_eq!(st.sel, vec![ids[1]], "a longer prefix keeps the match");
        frames.run(vec![egui::Event::Text("b".into())], |ui| draw(ui, &mut st));
        assert_eq!(st.sel, vec![ids[1]], "a prefix with no match keeps the selection");
    }

    #[test]
    fn inline_controls_fit_the_list_at_transition_widths() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        // Compare hover states without the scroll bar's width animation.
        frames.ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for index in 0..20 {
            let id = Uuid::from_u128(0xF000 + index);
            world.social.friends.push(Friend {
                id,
                online: true,
                rights_given: 3,
                rights_has: 7,
            });
            world.social.names.insert(id, format!("Friend {index:02} with a long display name"));
        }
        for name in ["Family and close friends", "Work and projects", "A circle with a very long name"] {
            world.contact_sets.add_set(name);
        }
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = super::super::RadarSettings::default();
        let (voice, pics) = (HashMap::new(), HashMap::new());
        let data = super::super::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut settings = super::super::FriendsSettings::default();
        let mut actions = Vec::new();
        let mut st = PeopleUi {
            demo_hover: Some(Uuid::from_u128(0xF000)),
            ..PeopleUi::default()
        };
        for width in [
            240.0, 254.0, 255.0, 256.0, 259.0, 260.0, 261.0, 280.0, 300.0, 320.0, 340.0, 360.0, 380.0, 400.0, 450.0, 510.0, 640.0,
        ] {
            for sort in [SORT_STATUS, SORT_NAME, SORT_USERNAME] {
                for embedded in [false, true] {
                    settings.sort = sort;
                    let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(width, 500.0));
                    let mut fixed_rights = None;
                    let mut fixed_name = None;
                    for hot in [false, true] {
                        st.demo_hover = hot.then_some(Uuid::from_u128(0xF000));
                        let mut layer = None;
                        let mut shapes = Vec::new();
                        for _ in 0..3 {
                            shapes = frames.shapes(Vec::new(), |ui| {
                                let mut child = super::super::nearby::list_ui(ui, bounds, "bounded-friends-test", true);
                                layer = Some(child.layer_id());
                                let mut c = Ctx {
                                    p: &p,
                                    world: &world,
                                    contacts: &mut contacts,
                                    friends: &mut settings,
                                    images: &pics,
                                    actions: &mut actions,
                                    embedded_contacts: embedded,
                                    contact_sheet_on_click: embedded,
                                    contact_sheet_room: embedded,
                                };
                                list(&mut child, &mut c, &data, &mut st, true);
                            });
                        }
                        let rects: Vec<_> = frames
                            .ctx
                            .viewport(|v| v.this_pass.widgets.get_layer(layer.expect("drawn")).cloned().collect());
                        for widget in &rects {
                            if widget.sense.senses_click()
                                && widget.rect.height() <= 64.0
                                && widget.rect.top() >= bounds.top()
                                && widget.rect.bottom() <= bounds.bottom()
                            {
                                assert!(
                                    widget.rect.left() >= bounds.left() - 0.5 && widget.rect.right() <= bounds.right() + 0.5,
                                    "{width}, sort {sort}: a control leaves the list: {:?} outside {bounds:?}",
                                    widget.rect
                                );
                            }
                        }
                        let rights: Vec<_> = rects.iter().filter(|w| w.rect.size() == CELL).map(|w| (w.id, w.rect)).collect();
                        if width >= 300.0 {
                            assert!(!rights.is_empty(), "the test exercises visible permissions");
                        }
                        if let Some(fixed) = &fixed_rights {
                            assert_eq!(&rights, fixed, "{width}, sort {sort}: hover must not hide or move permission cells");
                        } else {
                            fixed_rights = Some(rights.clone());
                        }
                        let quick: Vec<_> = rects
                            .iter()
                            .filter(|w| w.sense.senses_click() && w.rect.height() == 24.0 && w.rect.width() <= 26.0)
                            .collect();
                        let (name_index, name) = shapes
                            .iter()
                            .enumerate()
                            .find_map(|(i, shape)| match shape {
                                egui::Shape::Text(t) if t.galley.text() == "Friend 00 with a long display name" => Some((i, t)),
                                _ => None,
                            })
                            .expect("the first friend's name is painted");
                        let shown: String = name.galley.rows.iter().flat_map(|r| r.row.glyphs.iter().map(|g| g.chr)).collect();
                        let layout = (shown, name.pos, name.galley.size());
                        if let Some(fixed) = &fixed_name {
                            assert_eq!(&layout, fixed, "hover actions do not change the name's layout");
                        } else {
                            fixed_name = Some(layout);
                        }
                        if hot {
                            assert_eq!(quick.len(), 7, "{width}: every quick action remains visible (Poke included)");
                            if width <= 400.0 {
                                assert!(
                                    name.pos.x + name.galley.size().x > quick[0].rect.right(),
                                    "the name uses the space underneath the hover actions"
                                );
                            }
                            let pill_index = shapes
                                .iter()
                                .position(|shape| matches!(shape, egui::Shape::Rect(r) if r.fill == p.raised && quick.iter().all(|w| r.rect.contains_rect(w.rect))))
                                .expect("the action strip is painted");
                            assert!(pill_index > name_index, "the hover strip is painted over the name");
                            for action in quick {
                                let row = rects
                                    .iter()
                                    .filter(|w| w.sense.senses_drag() && w.rect.contains_rect(action.rect))
                                    .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                                    .expect("the action belongs to a row");
                                assert_eq!(
                                    row.rect.height(),
                                    RICH_H,
                                    "{width}: shrinking the list must not make its rows taller"
                                );
                                assert_eq!(action.rect.center().y, row.rect.center().y, "every action stays on one line");
                                assert!(action.rect.left() >= rows::names_left(row.rect), "the avatar remains clickable");
                                for (_, permission) in &rights {
                                    if row.rect.contains(permission.center()) {
                                        assert!(
                                            action.rect.right() < permission.left(),
                                            "{width}: hover actions stay left of permissions"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Conversations › Contacts: the button in the sheet's head collapses
    /// the sheet, so the list takes the whole pane, and the one that takes its
    /// place at the end of the list's first line expands it again on the
    /// friend held; the setting keeps the choice. In a pane too narrow for
    /// both it does nothing.
    #[test]
    fn the_toolbar_button_collapses_and_expands_the_contact_sheet() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for index in 0..3 {
            let id = Uuid::from_u128(0xF100 + index);
            world.social.friends.push(Friend {
                id,
                online: true,
                rights_given: 3,
                rights_has: 7,
            });
            world.social.names.insert(id, format!("Friend {index}"));
        }
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = super::super::RadarSettings::default();
        let (voice, pics) = (HashMap::new(), HashMap::new());
        let data = super::super::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut settings = super::super::FriendsSettings::default();
        let mut st = PeopleUi::default();
        let ctx = frames.ctx.clone();
        // the widgets drawn in the pane, after `events`
        let mut frame = |width: f32, events: Vec<egui::Event>, settings: &mut super::super::FriendsSettings, st: &mut PeopleUi| {
            let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(width, 500.0));
            let mut layer = None;
            frames.shapes(events, |ui| {
                let mut child = super::super::nearby::list_ui(ui, bounds, "friends-pane-test", true);
                layer = Some(child.layer_id());
                let pane = super::super::FriendsPane {
                    st: &mut *st,
                    data: &data,
                    settings: &mut *settings,
                    images: &pics,
                };
                super::super::friends_pane(&mut child, &p, &world, pane, &mut contacts);
            });
            let rects: Vec<_> = frames
                .ctx
                .viewport(|v| v.this_pass.widgets.get_layer(layer.expect("drawn")).cloned().collect());
            rects
        };
        // the button at the end of the pane's first line: the sheet's head
        // has it, or the list's own line with the Friends | Groups pills
        let toggle_of = |rects: &[egui::WidgetRect]| {
            rects
                .iter()
                .filter(|w| w.rect.size() == Vec2::splat(rows::TOOLBAR_H) && w.rect.top() < 20.0 + 3.0 * rows::TOOLBAR_H)
                .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
                .map(|w| w.rect)
        };
        let click = |at: Pos2| {
            [true, false].map(|pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            })
        };
        let mut button = None;
        for _ in 0..3 {
            button = toggle_of(&frame(640.0, Vec::new(), &mut settings, &mut st));
        }
        let button = button.expect("the toggle is drawn");
        let toolbar = button.top();
        let first = Some(Uuid::from_u128(0xF100));
        assert_eq!(st.sheet, first, "a wide pane shows the sheet beside the list");
        for events in click(button.center()) {
            frame(640.0, events, &mut settings, &mut st);
        }
        let mut expand = None;
        for _ in 0..2 {
            expand = toggle_of(&frame(640.0, Vec::new(), &mut settings, &mut st));
        }
        assert!(settings.sheet_collapsed, "the click collapses the sheet");
        assert_eq!(st.sheet, None, "the list takes the whole pane");
        let expand = expand.expect("the toolbar has the expand button");
        assert_eq!(expand, button, "the button does not move when it is used");
        for events in click(button.center()) {
            frame(640.0, events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            frame(640.0, Vec::new(), &mut settings, &mut st);
        }
        assert!(!settings.sheet_collapsed, "a second click expands it");
        assert_eq!(st.sheet, first, "on the friend held");

        // collapsed again, a friend's "Show contact details" expands the sheet
        // on that friend rather than opening it beside the list without its
        // collapse button
        for events in click(button.center()) {
            frame(640.0, events, &mut settings, &mut st);
        }
        let mut rects = Vec::new();
        for _ in 0..2 {
            rects = frame(640.0, Vec::new(), &mut settings, &mut st);
        }
        assert!(settings.sheet_collapsed);
        let mut rows_at: Vec<Rect> = rects
            .iter()
            .filter(|w| w.rect.height() == RICH_H && w.rect.width() > 300.0 && w.rect.top() > toolbar + rows::TOOLBAR_H)
            .map(|w| w.rect)
            .collect();
        rows_at.sort_by(|a, b| a.top().total_cmp(&b.top()));
        rows_at.dedup_by(|a, b| a.top() == b.top());
        let second = rows_at.get(1).copied().expect("the second friend's row");
        for _ in 0..2 {
            rects = frame(640.0, vec![egui::Event::PointerMoved(second.center())], &mut settings, &mut st);
        }
        let mut quick: Vec<Rect> = rects
            .iter()
            .filter(|w| w.rect.size() == rows::BUTTON && second.contains(w.rect.center()))
            .map(|w| w.rect)
            .collect();
        quick.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert_eq!(quick.len(), 7, "an online friend's quick actions, Poke included");
        for events in click(quick[quick.len() - 2].center()) {
            frame(640.0, events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            frame(640.0, Vec::new(), &mut settings, &mut st);
        }
        assert!(!settings.sheet_collapsed, "the contact details expand the sheet");
        assert_eq!(st.sheet, Some(Uuid::from_u128(0xF101)), "on the friend asked for");

        // the search field keeps its focus when the pane narrows past the
        // sheet and the head of the list is laid out again around the expand
        // button. Beside the sheet the list is too narrow for a single line:
        // the search is on the second one, under the pills
        let search = Pos2::new(
            100.0,
            toolbar + rows::TOOLBAR_H + super::super::PANE_PILLS_BELOW + rows::TOOLBAR_H / 2.0,
        );
        for events in click(search) {
            frame(640.0, events, &mut settings, &mut st);
        }
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_some(), "the click focuses the search field");
        for _ in 0..3 {
            frame(300.0, Vec::new(), &mut settings, &mut st);
        }
        assert_eq!(ctx.memory(|m| m.focused()), focused, "the search field keeps its focus");
        ctx.memory_mut(|m| m.surrender_focus(focused.expect("focused")));

        let mut narrow = None;
        for _ in 0..3 {
            narrow = toggle_of(&frame(300.0, Vec::new(), &mut settings, &mut st));
        }
        let narrow = narrow.expect("the toggle is drawn greyed out");
        for events in click(narrow.center()) {
            frame(300.0, events, &mut settings, &mut st);
        }
        assert!(!settings.sheet_collapsed, "a pane too narrow for both leaves the setting alone");
    }

    /// Conversations › Contacts under the Groups pill: the same button
    /// collapses the group sheet and expands it again, with the same setting
    /// as the contact sheet, and a group's info button expands a collapsed
    /// sheet on that group.
    #[test]
    fn the_toolbar_button_collapses_and_expands_the_group_sheet() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let ids = [Uuid::from_u128(0x6000), Uuid::from_u128(0x6001)];
        for (id, name) in ids.into_iter().zip(["Builders Guild", "Night Owls"]) {
            world.groups.groups.push(aurora_net::GroupMembership {
                id,
                name: name.to_owned(),
                insignia: Uuid::nil(),
                powers: 0,
                accept_notices: true,
                list_in_profile: true,
                contribution: 0,
            });
        }
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = super::super::RadarSettings::default();
        let (voice, pics) = (HashMap::new(), HashMap::new());
        let data = super::super::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut settings = super::super::FriendsSettings::default();
        let mut st = PeopleUi {
            pane_groups: true,
            ..PeopleUi::default()
        };
        // the widgets drawn in the pane, after `events`
        let mut frame = |events: Vec<egui::Event>, settings: &mut super::super::FriendsSettings, st: &mut PeopleUi| {
            let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(640.0, 500.0));
            let mut layer = None;
            frames.shapes(events, |ui| {
                let mut child = super::super::nearby::list_ui(ui, bounds, "groups-pane-test", true);
                layer = Some(child.layer_id());
                let pane = super::super::FriendsPane {
                    st: &mut *st,
                    data: &data,
                    settings: &mut *settings,
                    images: &pics,
                };
                super::super::friends_pane(&mut child, &p, &world, pane, &mut contacts);
            });
            let rects: Vec<_> = frames
                .ctx
                .viewport(|v| v.this_pass.widgets.get_layer(layer.expect("drawn")).cloned().collect());
            rects
        };
        // the button at the end of the pane's first line, as on the friends
        let toggle_of = |rects: &[egui::WidgetRect]| {
            rects
                .iter()
                .filter(|w| w.rect.size() == Vec2::splat(rows::TOOLBAR_H) && w.rect.top() < 20.0 + 3.0 * rows::TOOLBAR_H)
                .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
                .map(|w| w.rect)
        };
        let click = |at: Pos2| {
            [true, false].map(|pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            })
        };
        let mut button = None;
        for _ in 0..3 {
            button = toggle_of(&frame(Vec::new(), &mut settings, &mut st));
        }
        assert!(st.pane_groups, "the Groups pill stays open");
        let button = button.expect("the group sheet's head has the toggle");
        for events in click(button.center()) {
            frame(events, &mut settings, &mut st);
        }
        let mut rects = Vec::new();
        for _ in 0..2 {
            rects = frame(Vec::new(), &mut settings, &mut st);
        }
        assert!(settings.sheet_collapsed, "the click collapses the group sheet");
        assert_eq!(
            toggle_of(&rects),
            Some(button),
            "the expand button ends the list's line, in the same place"
        );
        for events in click(button.center()) {
            frame(events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            frame(Vec::new(), &mut settings, &mut st);
        }
        assert!(!settings.sheet_collapsed, "a second click expands it");

        // collapsed again, a group's info button expands the sheet on it
        for events in click(button.center()) {
            frame(events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            rects = frame(Vec::new(), &mut settings, &mut st);
        }
        assert!(settings.sheet_collapsed);
        let row = rects
            .iter()
            .filter(|w| w.rect.height() == RICH_H && w.rect.width() > 300.0)
            .max_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))
            .map(|w| w.rect)
            .expect("the last group's row");
        for _ in 0..2 {
            rects = frame(vec![egui::Event::PointerMoved(row.center())], &mut settings, &mut st);
        }
        let info = rects
            .iter()
            .find(|w| w.rect.size() == rows::BUTTON && row.contains(w.rect.center()))
            .map(|w| w.rect)
            .expect("the row's info button");
        for events in click(info.center()) {
            frame(events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            frame(Vec::new(), &mut settings, &mut st);
        }
        assert!(!settings.sheet_collapsed, "the group's info button expands the sheet");
        assert!(
            st.sheet_group && st.sheet.is_some_and(|id| ids.contains(&id)),
            "on the group asked for"
        );
    }

    /// Where the test panes of Conversations › Contacts stand.
    const PANE: Pos2 = Pos2::new(20.0, 20.0);

    /// Three friends online, the second one in the contact set "Family", and
    /// two groups.
    fn pane_world() -> crate::world::World {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for index in 0..3 {
            let id = Uuid::from_u128(0xF200 + index);
            world.social.friends.push(Friend {
                id,
                online: true,
                rights_given: 3,
                rights_has: 7,
            });
            world.social.names.insert(id, format!("Friend {index}"));
        }
        world.contact_sets.add_set("Family");
        world.contact_sets.add_to_set(&[Uuid::from_u128(0xF201)], "Family", |_| true);
        for (index, name) in ["Builders Guild", "Night Owls"].into_iter().enumerate() {
            world.groups.groups.push(aurora_net::GroupMembership {
                id: Uuid::from_u128(0x6100 + index as u128),
                name: name.to_owned(),
                insignia: Uuid::nil(),
                powers: 0,
                accept_notices: true,
                list_in_profile: true,
                contribution: 0,
            });
        }
        world
    }

    /// One frame of Conversations › Contacts in a pane `width` wide at
    /// `PANE`, after `events`: the texts painted and the widgets of the
    /// pane's layer.
    fn pane_frame(
        frames: &mut crate::ui::widgets::elide_tests::Frames,
        world: &crate::world::World,
        width: f32,
        events: Vec<egui::Event>,
        settings: &mut super::super::FriendsSettings,
        st: &mut PeopleUi,
    ) -> (Vec<crate::ui::widgets::elide_tests::Text>, Vec<egui::WidgetRect>) {
        let p = crate::theme::Theme::default().palette();
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = super::super::RadarSettings::default();
        let (voice, pics) = (HashMap::new(), HashMap::new());
        let data = super::super::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let bounds = Rect::from_min_size(PANE, Vec2::new(width, 500.0));
        let mut layer = None;
        let texts = frames.run(events, |ui| {
            let mut child = super::super::nearby::list_ui(ui, bounds, "contacts-head-test", true);
            layer = Some(child.layer_id());
            let pane = super::super::FriendsPane {
                st: &mut *st,
                data: &data,
                settings: &mut *settings,
                images: &pics,
            };
            super::super::friends_pane(&mut child, &p, world, pane, &mut contacts);
        });
        let rects = frames
            .ctx
            .viewport(|v| v.this_pass.widgets.get_layer(layer.expect("drawn")).cloned().collect());
        (texts, rects)
    }

    /// A press then a release of the main button at `at`, one frame each.
    fn pane_click(at: Pos2) -> [Vec<egui::Event>; 2] {
        [true, false].map(|pressed| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        })
    }

    /// The sheet's button on the first line of a test pane: the square at
    /// the line's end.
    fn pane_toggle(rects: &[egui::WidgetRect]) -> Option<Rect> {
        rects
            .iter()
            .filter(|w| w.rect.size() == Vec2::splat(rows::TOOLBAR_H) && w.rect.top() < PANE.y + rows::TOOLBAR_H / 2.0)
            .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
            .map(|w| w.rect)
    }

    /// The top of the first row of a test pane's list.
    fn first_row_top(rects: &[egui::WidgetRect]) -> f32 {
        rects
            .iter()
            .filter(|w| w.rect.height() == RICH_H && w.rect.width() > 300.0)
            .map(|w| w.rect.top())
            .fold(f32::INFINITY, f32::min)
    }

    /// Whether the text painted for `source` stands on the first line of a
    /// test pane, or lower.
    fn on_first_line(texts: &[crate::ui::widgets::elide_tests::Text], source: &str) -> bool {
        let y = crate::ui::widgets::elide_tests::painted(texts, source).rect.center().y;
        assert!(y > PANE.y, "{source:?} is in the pane");
        y < PANE.y + rows::TOOLBAR_H
    }

    /// Conversations › Contacts, the friends: a list wide enough has its
    /// whole head on one line (the pills, the search, the sort, the sheet's
    /// button), a narrower one keeps the pills, the sort and the button on
    /// the first and has the search on a second. The contact sets take no
    /// line: the sort's menu lists them, and the one clicked filters the
    /// list and is named in the pill.
    #[test]
    fn the_contacts_head_is_one_line_with_the_contact_sets_in_the_sort_menu() {
        use crate::ui::widgets::elide_tests::painted;
        let theme = crate::theme::Theme::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let world = pane_world();
        // collapsed, the sheet leaves the whole pane to the list
        let mut settings = super::super::FriendsSettings {
            sheet_collapsed: true,
            ..Default::default()
        };
        let mut st = PeopleUi::default();
        let friends = aurora_i18n::tr!("common-friends");
        let hint = aurora_i18n::tr!("people-friends-filter");
        let sort = aurora_i18n::tr!("people-sort-online-first");

        let (mut texts, mut rects) = (Vec::new(), Vec::new());
        for _ in 0..3 {
            (texts, rects) = pane_frame(&mut frames, &world, 800.0, Vec::new(), &mut settings, &mut st);
        }
        for source in [friends, hint, sort] {
            assert!(on_first_line(&texts, source), "a wide list has {source:?} on its single line");
        }
        let toggle = pane_toggle(&rects).expect("the sheet's button is on the line");
        assert!(toggle.left() > painted(&texts, sort).rect.right(), "and ends it");
        let first_row = first_row_top(&rects);
        assert!(first_row.is_finite(), "the friends' rows are drawn");
        assert!(texts.iter().any(|t| t.source == "Friend 0"), "every friend is listed");
        assert!(texts.iter().all(|t| t.source != "Family"), "no pill for the contact set");

        // the sort's menu lists the contact set; clicking it filters the list
        for events in pane_click(painted(&texts, sort).rect.center()) {
            pane_frame(&mut frames, &world, 800.0, events, &mut settings, &mut st);
        }
        for _ in 0..2 {
            (texts, _) = pane_frame(&mut frames, &world, 800.0, Vec::new(), &mut settings, &mut st);
        }
        for events in pane_click(painted(&texts, "Family").rect.center()) {
            pane_frame(&mut frames, &world, 800.0, events, &mut settings, &mut st);
        }
        for _ in 0..3 {
            (texts, rects) = pane_frame(&mut frames, &world, 800.0, Vec::new(), &mut settings, &mut st);
        }
        assert_eq!(st.friend_set.as_deref(), Some("Family"), "the set clicked filters the list");
        let named = format!("{sort} · Family");
        assert!(on_first_line(&texts, &named), "the pill names the set, on the same line");
        assert!(on_first_line(&texts, hint), "the search stays on it");
        assert!(pane_toggle(&rects).is_some(), "the sheet's button too");
        assert_eq!(first_row_top(&rects), first_row, "choosing a set moves no row");
        assert!(texts.iter().any(|t| t.source == "Friend 1"), "the set's friend is listed");
        assert!(texts.iter().all(|t| t.source != "Friend 0"), "the others are filtered out");
        st.friend_set = None;

        // a narrow list: the search goes to a second line
        for _ in 0..3 {
            (texts, rects) = pane_frame(&mut frames, &world, 380.0, Vec::new(), &mut settings, &mut st);
        }
        for source in [friends, sort] {
            assert!(on_first_line(&texts, source), "a narrow list keeps {source:?} on its first line");
        }
        assert!(!on_first_line(&texts, hint), "and has the search under it");
        let toggle = pane_toggle(&rects).expect("the sheet's button stays on the first line");
        assert!(toggle.left() > painted(&texts, sort).rect.right(), "at its end");
        assert!(texts.iter().all(|t| t.source != "Family"), "still no line for the contact sets");
        assert_eq!(
            first_row_top(&rects),
            first_row + rows::TOOLBAR_H + super::super::PANE_PILLS_BELOW,
            "the narrow head is one line taller than the wide one, the search's: nothing else stands over the rows"
        );
    }

    /// Conversations › Contacts, the groups: the same single line (the
    /// pills, the search, the sheet's button) in a wide list, the search on
    /// a second line in a narrow one.
    #[test]
    fn the_groups_head_of_contacts_is_one_line() {
        use crate::ui::widgets::elide_tests::painted;
        let theme = crate::theme::Theme::default();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let world = pane_world();
        let mut settings = super::super::FriendsSettings {
            sheet_collapsed: true,
            ..Default::default()
        };
        let mut st = PeopleUi {
            pane_groups: true,
            ..PeopleUi::default()
        };
        let groups = aurora_i18n::tr!("common-groups");
        let hint = aurora_i18n::tr!("people-groups-filter");
        for (width, one_line) in [(800.0, true), (380.0, false)] {
            let (mut texts, mut rects) = (Vec::new(), Vec::new());
            for _ in 0..3 {
                (texts, rects) = pane_frame(&mut frames, &world, width, Vec::new(), &mut settings, &mut st);
            }
            assert!(st.pane_groups, "the Groups pill stays open");
            assert!(on_first_line(&texts, groups), "{width}: the pills open the list");
            assert_eq!(on_first_line(&texts, hint), one_line, "{width}: the search's line");
            let toggle = pane_toggle(&rects).expect("the sheet's button is on the first line");
            assert!(toggle.left() > painted(&texts, groups).rect.right(), "{width}: at its end");
            assert!(texts.iter().any(|t| t.source == "Builders Guild"), "{width}: the groups' rows");
        }
    }

    /// The right end of a friend's row, at every width, with or without the
    /// rights and the quick actions: nothing overlaps (the generic rule of
    /// `rows::end`, with the friends' own parts).
    #[test]
    fn rights_and_actions_never_cover_each_other() {
        let overlap = |a: &Rect, b: &Rect| a.left() < b.right() - 0.01 && b.left() < a.right() - 0.01;
        for width in (160..=640).step_by(2) {
            let row = Rect::from_min_size(Pos2::ZERO, Vec2::new(width as f32, RICH_H));
            for widths in [
                vec![RECEIVED_W, GRANTED_W],
                vec![RECEIVED_W, GRANTED_W, rows::actions_width(4)],
                vec![rows::actions_width(3)],
            ] {
                let end = rows::end(row, rows::names_left(row), &widths, PARTS_GAP, false);
                for (i, a) in end.items.iter().enumerate() {
                    assert!(a.right() <= row.right());
                    for b in &end.items[i + 1..] {
                        assert!(!overlap(a, b), "{width}: {a:?} over {b:?}");
                    }
                }
            }
        }
        // the mock-up's list (510 points) shows the rights and the actions
        let row = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, RICH_H));
        let end = rows::end(
            row,
            rows::names_left(row),
            &[RECEIVED_W, GRANTED_W, rows::actions_width(4)],
            PARTS_GAP,
            false,
        );
        assert_eq!(end.items.len(), 3);
    }

    /// Both teleport directions need the friend online, and the row reserves
    /// a slot for each button it shows.
    #[test]
    fn a_friend_online_has_both_teleport_buttons() {
        let friend = |online| Friend {
            id: Uuid::from_u128(1),
            online,
            rights_given: 0,
            rights_has: 0,
        };
        let icons = |online| {
            quick_actions(&friend(online), None)
                .iter()
                .map(|(icon, _)| *icon)
                .collect::<Vec<_>>()
        };
        for icon in ["send-filled", "car-filled"] {
            assert!(icons(true).contains(&icon), "{icon} online");
            assert!(!icons(false).contains(&icon), "{icon} offline");
        }
        assert_eq!(quick_actions(&friend(true), None).len(), action_count(&friend(true), false));
        assert_eq!(quick_actions(&friend(false), None).len(), action_count(&friend(false), false));
        let poke = crate::ui::poke::Button { enabled: true, tip: "" };
        assert_eq!(quick_actions(&friend(true), Some(&poke)).len(), action_count(&friend(true), true));
    }

    #[test]
    fn view_settings_default_to_the_mockup() {
        // online first, with the online and offline parts
        assert_eq!(super::super::FriendsSettings::default().sort, SORT_STATUS);
    }
    /// The second line tells who stands around: `@shownearby` hides it, as
    /// RlvActions::canShowNearbyAgents hides the nearby list and the radar.
    #[test]
    fn a_friend_around_loses_their_region_under_shownearby() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let near = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        assert!(regions_around(&world).contains_key(&near));
        world.rlva.configure(true);
        world.rlva_console_input("@shownearby=n");
        assert!(regions_around(&world).is_empty(), "nobody around is told");
        world.rlva_console_input("@shownearby=y");
        assert!(regions_around(&world).contains_key(&near));
    }
}
