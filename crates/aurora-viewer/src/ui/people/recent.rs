// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llavatarlist.cpp, newview/llavatarlist.h,
//   newview/llavatarlistitem.cpp, newview/llavatarlistitem.h,
//   newview/llpanelpeople.cpp, newview/llpanelpeople.h,
//   newview/llrecentpeople.cpp, newview/llrecentpeople.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/skins/default/xui/en/menu_people_recent_view.xml,
//   newview/skins/default/xui/en/panel_people.xml,
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! People › Recent in Aurora's look (the People mock-up v2): the residents
//! we dealt with lately (`world/recent.rs`, LLRecentPeople; the recent tab
//! of LLPanelPeople, panel_people.xml) as Near you's rows, newest first,
//! with how long ago and the region we were in. The menu is the avatar
//! list's (menu_people_recent.xml has the same entries); a plain click
//! opens the sheet, Ctrl / Shift choose several.
//!
//! In the Legacy look (`legacy_tab`) the same people are a simple list, as
//! its Friends tab: one line each, with the view and sort options of
//! Firestorm's menu_people_recent_view.xml (`RecentSettings`), the Second
//! Life viewer's. Alchemy's menu adds Clear History, which neither look of
//! Aurora has: it would have to clear the saved list too
//! (`world/social_history.rs`).

use super::rows::{self, RICH_GAP, RICH_H};
use super::{Ctx, PeopleAction, PeopleUi, radar};
use crate::theme::Palette;
use crate::ui::context::{self, AvatarList, CtxAction};
use crate::ui::{menu, widgets};
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::recent::Met;
use egui::{FontId, Rect, Vec2};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Options of the Legacy look's list (menu_people_recent_view.xml), with
/// the defaults the three reference viewers share (settings.xml).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentSettings {
    /// RecentPeopleSortOrder: by name (0) instead of by most recent (2).
    pub by_name: bool,
    /// RecentListShowIcons: the profile pictures.
    pub pictures: bool,
}

impl Default for RecentSettings {
    fn default() -> Self {
        RecentSettings {
            by_name: false,
            pictures: true,
        }
    }
}

/// The recent tab: the list, and the sheet of the person clicked.
pub(super) fn tab(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi) {
    super::split(ui, c, data, st, "people-recent-list", list, super::person_sheet);
}

/// LLAvatarListItem::formatSeconds (indra/newview/llavatarlistitem.cpp):
/// use the largest whole unit, with fixed 30-day months and 365-day years.
fn elapsed_text(seconds: u64) -> String {
    const DAY: u64 = 86_400;
    let days = seconds / DAY;
    if days >= 365 {
        aurora_i18n::tr!("profile-age-years", count = (days / 365) as i64)
    } else if days >= 30 {
        aurora_i18n::tr!("profile-age-months", count = (days / 30) as i64)
    } else if days >= 7 {
        aurora_i18n::tr!("profile-age-weeks", count = (days / 7) as i64)
    } else if days >= 1 {
        aurora_i18n::tr!("profile-age-days", count = days as i64)
    } else if seconds >= 3600 {
        aurora_i18n::tr!("people-recent-hours", count = (seconds / 3600) as i64)
    } else if seconds >= 60 {
        aurora_i18n::tr!("people-recent-minutes", count = (seconds / 60) as i64)
    } else {
        aurora_i18n::tr!("people-recent-seconds", count = seconds as i64)
    }
}

fn interaction_time(when: std::time::SystemTime, zone: crate::settings::ClockZone, twelve: bool) -> Option<String> {
    use crate::ui::bars::clock;
    let unix = i64::try_from(when.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()).ok()?;
    let (year, month, day, _, hour, minute, second) = crate::ui::land::parts_at(unix, clock::offset(zone, unix));
    Some(aurora_i18n::tr!(
        "people-recent-last-interaction",
        date = format!("{year:04}-{month:02}-{day:02}"),
        time = clock::hour_text(hour, minute, &format!(":{second:02}"), twelve),
        zone = clock::zone_name(zone, unix)
    ))
}

/// "12 min ago · Ahern". Under RLVa @showloc a region the agent is
/// connected to is "(Hidden region)", as every list names it
/// (RlvUtil::isNearbyRegion, rlvcommon.cpp); one met there under the
/// restriction was kept without its name (`World::met`).
fn ago(met: &Met, world: &crate::world::World) -> String {
    let seconds = met.when.elapsed().map_or(0, |d| d.as_secs());
    let when = aurora_i18n::tr!("people-recent-ago", when = elapsed_text(seconds));
    if met.region.is_empty() {
        when
    } else if world.rlva_hides_region(&met.region) {
        format!("{when} · {}", aurora_i18n::tr!("rlva-hidden-region"))
    } else {
        format!("{when} · {}", met.region)
    }
}

/// The recent people the filter keeps, in the order of `world.recent`, each
/// with the `name` its row gives. LLPanelPeople never sets
/// `setRlvCheckShowNames` on its recent list, in any of the three viewers:
/// `NameScope::Roster`.
fn found(world: &World, filter: &str, name: impl Fn(&Uuid) -> String) -> Vec<(Met, String)> {
    let filter = filter.trim().to_lowercase();
    world
        .recent
        .list()
        .iter()
        .map(|m| (m.clone(), name(&m.id)))
        .filter(|(met, name)| super::matches_name(world, NameScope::Roster, &met.id, name, &filter))
        .collect()
}

fn list(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi, beside_sheet: bool) {
    let p = c.p;
    if beside_sheet {
        ui.set_max_width(ui.max_rect().width() - 10.0);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(w, rows::TOOLBAR_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            widgets::clearable_search_box(ui, p, &mut st.filter, aurora_i18n::tr!("people-filter-short"), w);
        },
    );
    ui.add_space(7.0);
    let world = c.world;
    let people = found(world, &st.filter, |id| rows::display_name(world, NameScope::Roster, id));
    let order: Vec<Uuid> = people.iter().map(|(m, _)| m.id).collect();
    st.sel.retain(|id| order.contains(id));
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("people-recent-rows")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = RICH_GAP;
            if world.recent.is_empty() {
                rows::empty(ui, p, aurora_i18n::tr!("people-recent-empty"));
            } else if people.is_empty() {
                rows::empty(ui, p, aurora_i18n::tr!("ui-people-nobody-here-yet"));
            }
            for (met, name) in &people {
                row(ui, c, data, st, met, name, &order);
            }
        });
}

fn row(ui: &mut egui::Ui, c: &mut Ctx, data: &super::RadarData, st: &mut PeopleUi, met: &Met, name: &str, order: &[Uuid]) {
    let p = c.p;
    let world = c.world;
    let id = met.id;
    let (rect, resp) = rows::allocate(ui, id, Vec2::new(ui.available_width(), RICH_H));
    widgets::reveal_search_selection(
        ui,
        &resp,
        st.anchor
            .filter(|id| st.sel.contains(id))
            .or_else(|| st.sel.last().copied())
            .or(st.sheet)
            == Some(id),
    );
    if !ui.is_rect_visible(rect) {
        rows::person_menu(&resp, p, world, NameScope::Roster, &st.sel, id);
        return;
    }
    if !data.pics.contains_key(&id) {
        st.want_pic(id, ui.input(|i| i.time));
    }
    let selected = st.sel.contains(&id) || st.sheet == Some(id);
    let hot = (ui.rect_contains_pointer(rect) && !resp.dragged()) || st.row_menu == Some(id) || st.demo_hover == Some(id);
    rows::face(ui, p, rect, selected, hot);
    let left = rows::picture(ui, p, world, NameScope::Roster, rect, data.pics.get(&id), id, name, false);
    let friend = world.social.is_friend(&id);
    // Near you's quick actions: profile, IM, a friendship offer, the menu
    let buttons: Option<Vec<(&str, &str)>> = hot.then(|| {
        let mut b = vec![
            ("user-filled", aurora_i18n::tr!("common-view-profile")),
            ("message-circle-filled", aurora_i18n::tr!("ui-context-send-im")),
        ];
        // LLPanelPeople::updateButtons (llpanelpeople.cpp): no friendship
        // offer from this list to a resident `@shownames` hides
        if !friend && world.rlva_can_name(id) {
            b.push(("user-plus", aurora_i18n::tr!("radar-add-friend")));
        }
        b.push(("dots-filled", aurora_i18n::tr!("ui-chat-more")));
        b
    });
    let widths: Vec<f32> = match &buttons {
        Some(b) => vec![rows::actions_width(b.len())],
        None if friend => vec![13.0],
        None => Vec::new(),
    };
    let end = rows::end(rect, left, &widths, 8.0, false);
    match (&buttons, end.items.first()) {
        (Some(buttons), Some(slot)) => hover_actions(ui, c, st, id, *slot, buttons),
        (None, Some(cell)) => super::radar::icon(ui, "heart-filled", *cell, 13.0, p.success),
        _ => {}
    }
    let cut = rows::person_names(
        ui,
        p,
        rect,
        left,
        end.names_right,
        name,
        crate::ui::colors::resident_name(world, &id, p.ink),
        &ago(met, world),
        None,
        None,
        crate::world::staff::mark(world, &id),
    );
    let action = rows::select(ui, &resp, &mut st.sel, &mut st.anchor, order, id);
    if action.sheet {
        super::nearby::open_sheet(st, id);
    }
    if action.activate {
        c.actions.push(PeopleAction::OpenIm(id));
    }
    rows::person_menu(&resp, p, world, NameScope::Roster, &st.sel, id);
    let detail = (cut && resp.hover_pos().is_some_and(|at| at.x <= end.names_right)).then_some(name);
    rows::contact_tip(resp, detail, || {
        use crate::ui::bars::clock;
        interaction_time(met.when, clock::zone(), clock::chat_twelve_hours())
    });
}

fn hover_actions(ui: &mut egui::Ui, c: &mut Ctx, st: &mut PeopleUi, id: Uuid, slot: Rect, buttons: &[(&str, &str)]) {
    let p = c.p;
    let world = c.world;
    let mut menu_open = false;
    for ((icon, _), resp) in buttons.iter().zip(rows::actions(ui, p, slot, buttons, ("people-recent-act", id))) {
        match *icon {
            "user-filled" if resp.clicked() => c.actions.push(PeopleAction::RosterProfile(id)),
            "message-circle-filled" if resp.clicked() => c.actions.push(PeopleAction::OpenIm(id)),
            "user-plus" if resp.clicked() => context::request(ui.ctx(), CtxAction::AddFriend(id)),
            "dots-filled" => {
                menu_open = menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    context::avatar_roster_menu(ui, p, world, id, AvatarList::Nearby);
                });
            }
            _ => {}
        }
    }
    super::keep_row_menu(st, id, menu_open);
}

/// The Legacy look's tab: the filter and the view / sort options, then one
/// line per person (LLPanelPeople's recent list).
#[allow(clippy::too_many_arguments)]
pub(super) fn legacy_tab(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut PeopleUi,
    pics: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    settings: &mut RecentSettings,
    actions: &mut Vec<PeopleAction>,
) {
    // laid out from the right, the filter takes what the button leaves
    let line = Vec2::new(ui.available_width(), radar::TOOL);
    ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        radar::tool_menu(ui, p, "arrows-sort", aurora_i18n::tr!("people-view-sort-options"), true, |ui| {
            legacy_view_menu(ui, p, settings);
        });
        widgets::search_field(ui, p, &mut st.filter, aurora_i18n::tr!("ui-people-filter"), ui.available_width());
    });
    ui.add_space(4.0);
    let mut people = found(world, &st.filter, |id| world.social.name_in(NameScope::Roster, id));
    if settings.by_name {
        people.sort_by_cached_key(|(_, name)| crate::natural_order::key(name));
    } else {
        // by date, not by arrival in the list (LLAvatarItemRecentComparator)
        people.sort_by_key(|(met, _)| std::cmp::Reverse(met.when));
    }
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("people-recent-legacy")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if world.recent.is_empty() {
                rows::empty(ui, p, aurora_i18n::tr!("people-recent-empty"));
            } else if people.is_empty() {
                rows::empty(ui, p, aurora_i18n::tr!("ui-people-nobody-here-yet"));
            }
            for (met, name) in &people {
                legacy_row(ui, p, world, st, pics, settings.pictures, met, name, actions);
            }
        });
}

/// menu_people_recent_view.xml.
fn legacy_view_menu(ui: &mut egui::Ui, p: &Palette, s: &mut RecentSettings) {
    for (by_name, icon, label) in [
        (false, "clock-filled", aurora_i18n::tr!("people-recent-sort-recent")),
        (
            true,
            super::friends::sort_icon(super::SORT_NAME),
            aurora_i18n::tr!("people-friends-sort-name"),
        ),
    ] {
        if menu::check(ui, p, icon, label, s.by_name == by_name, true) {
            s.by_name = by_name;
        }
    }
    menu::separator(ui, p);
    menu::toggle(
        ui,
        p,
        "photo-filled",
        aurora_i18n::tr!("people-friends-view-pictures"),
        &mut s.pictures,
    );
}

/// One line: the picture, the name, how long ago and where, and the IM and
/// profile buttons of the Friends tab. A double click opens the IM
/// (LLPanelPeople::onAvatarListDoubleClicked).
#[allow(clippy::too_many_arguments)]
fn legacy_row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut PeopleUi,
    pics: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    pictures: bool,
    met: &Met,
    name: &str,
    actions: &mut Vec<PeopleAction>,
) {
    let id = met.id;
    let (name_font, ago_font) = (FontId::proportional(13.0), FontId::proportional(11.0));
    // the Friends tab's rows, taller only for a larger text
    let height = ui.fonts_mut(|f| f.row_height(&name_font)).max(22.0);
    let (rect, resp) = rows::allocate(ui, id, Vec2::new(ui.available_width(), height));
    rows::person_menu(&resp, p, world, NameScope::Roster, &[], id);
    if !ui.is_rect_visible(rect) {
        return;
    }
    let mut left = rect.left();
    if pictures {
        let cell = Rect::from_center_size(
            egui::pos2(left + radar::PICTURE / 2.0, rect.center().y),
            Vec2::splat(radar::PICTURE),
        );
        let pic = pics.get(&id);
        if pic.is_none() {
            st.want_pic(id, ui.input(|i| i.time));
        }
        widgets::avatar_picture(ui, p, cell, pic, name, false);
        left = cell.right() + 8.0;
    }
    let mut end = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("people-recent-buttons", id))
            .max_rect(rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    end.spacing_mut().item_spacing.x = 4.0;
    if widgets::icon_button(
        &mut end,
        p,
        "message-circle-filled",
        aurora_i18n::tr!("ui-people-instant-message-im"),
        true,
    ) {
        actions.push(PeopleAction::OpenIm(id));
    }
    if widgets::icon_button(&mut end, p, "user-filled", aurora_i18n::tr!("common-view-profile"), true) {
        actions.push(PeopleAction::RosterProfile(id));
    }
    // two columns up to the buttons, so that the times line up
    let right = end.min_rect().left() - 8.0;
    let middle = (left + right) / 2.0;
    let at = |x: f32| egui::pos2(x, rect.center().y);
    let color = crate::ui::colors::resident_name(world, &id, p.ink);
    let name_cut = widgets::paint_elided(ui, name, at(left), middle - 8.0 - left, name_font, color);
    let ago = ago(met, world);
    let ago_cut = widgets::paint_elided(ui, &ago, at(middle), right - middle, ago_font, p.muted);
    // three clicks when one elsewhere came just before (as in `rows::select`)
    if resp.double_clicked() || resp.triple_clicked() {
        actions.push(PeopleAction::OpenIm(id));
    }
    resp.on_hover_ui(|ui| {
        use crate::ui::bars::clock;
        if name_cut {
            ui.label(name);
        }
        if ago_cut {
            ui.label(&ago);
        }
        if let Some(last) = interaction_time(met.when, clock::zone(), clock::chat_twelve_hours()) {
            ui.label(last);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_age_uses_the_largest_complete_unit() {
        let day = 86_400;
        for (seconds, expected) in [
            (59, aurora_i18n::tr!("people-recent-seconds", count = 59)),
            (60, aurora_i18n::tr!("people-recent-minutes", count = 1)),
            (3600, aurora_i18n::tr!("people-recent-hours", count = 1)),
            (day - 1, aurora_i18n::tr!("people-recent-hours", count = 23)),
            (day, aurora_i18n::tr!("profile-age-days", count = 1)),
            (7 * day, aurora_i18n::tr!("profile-age-weeks", count = 1)),
            (30 * day - 1, aurora_i18n::tr!("profile-age-weeks", count = 4)),
            (30 * day, aurora_i18n::tr!("profile-age-months", count = 1)),
            (2_332 * 3600, aurora_i18n::tr!("profile-age-months", count = 3)),
            (365 * day - 1, aurora_i18n::tr!("profile-age-months", count = 12)),
            (365 * day, aurora_i18n::tr!("profile-age-years", count = 1)),
        ] {
            assert_eq!(elapsed_text(seconds), expected, "{seconds} seconds");
        }
    }

    #[test]
    fn recent_hover_uses_the_saved_instant_and_its_zone_date() {
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(3661);
        let stamp = interaction_time(when, crate::settings::ClockZone::Slt, false).expect("valid date");
        assert!(
            stamp.contains("1969-12-31") && stamp.contains("17:01:01") && stamp.contains("SLT"),
            "{stamp}"
        );
    }

    /// RLVa @showloc: a region the agent is connected to is "(Hidden
    /// region)" in the list, another keeps its name.
    #[test]
    fn showloc_hides_a_connected_region_of_the_list() {
        let world = crate::world::rlva_location_tests::showloc_world();
        let met = |region: &str| Met {
            id: Uuid::from_u128(5),
            when: std::time::SystemTime::now(),
            region: region.to_owned(),
        };
        let here = world.region_name();
        assert!(ago(&met(&here), &world).ends_with(aurora_i18n::tr!("rlva-hidden-region")));
        assert!(ago(&met("Far Away"), &world).ends_with("Far Away"));
    }

    use crate::ui::widgets::elide_tests::{Frames, Text};
    use crate::world::mutes::{Mute, MuteType};
    use std::collections::HashMap;

    /// The People window in the Legacy look, on its Recent tab.
    struct Window {
        frames: Frames,
        world: World,
        panels: crate::ui::Panels,
        contacts: crate::ui::contacts::ContactsUi,
        friends: crate::ui::people::FriendsSettings,
        st: PeopleUi,
        actions: Vec<PeopleAction>,
    }

    const ZOE: Uuid = Uuid::from_u128(1);
    const ANNA: Uuid = Uuid::from_u128(2);
    const BOB: Uuid = Uuid::from_u128(3);

    impl Window {
        /// Bob met an hour ago, then Anna, then Zoe a minute ago.
        fn new() -> Window {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for (id, name, minutes) in [(BOB, "Bob", 60), (ANNA, "Anna", 5), (ZOE, "Zoe", 1)] {
                world.social.names.insert(id, name.into());
                let when = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60);
                world.recent.add(Uuid::from_u128(99), id, false, "Far Away", when);
            }
            Window::with(world)
        }

        fn with(world: World) -> Window {
            let frames = Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            let mut panels = crate::ui::Panels::from_settings(&crate::settings::Settings::default());
            panels.people = true;
            panels.people_tab = super::super::TAB_RECENT;
            Window {
                frames,
                world,
                panels,
                contacts: Default::default(),
                friends: Default::default(),
                st: PeopleUi::default(),
                actions: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<Text> {
            let p = crate::theme::Theme::default().palette();
            let (voice, pics) = (HashMap::new(), HashMap::new());
            let radar = crate::world::radar::Radar::default();
            let mut radar_settings = super::super::RadarSettings::default();
            self.frames.run(events, |ui| {
                let mut data = super::super::RadarData {
                    radar: &radar,
                    settings: &mut radar_settings,
                    voice: &voice,
                    draw_distance: 64.0,
                    second_life: true,
                    now: 0.0,
                    pics: &pics,
                };
                self.actions.extend(super::super::people_window(
                    ui.ctx(),
                    &p,
                    &self.world,
                    &mut self.panels,
                    &mut self.st,
                    &mut data,
                    &mut self.friends,
                    super::super::ContactsParts {
                        ui: &mut self.contacts,
                        settings: &mut Default::default(),
                        images: &pics,
                    },
                    &mut |_, _| {},
                    false,
                ));
            })
        }

        fn settle(&mut self) -> Vec<Text> {
            (0..4).map(|_| self.frame(Vec::new())).last().unwrap()
        }

        fn press(&mut self, at: egui::Pos2, button: egui::PointerButton) {
            for pressed in [true, false] {
                let event = egui::Event::PointerButton {
                    pos: at,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                self.frame(vec![egui::Event::PointerMoved(at), event]);
            }
        }

        fn click(&mut self, label: &str) {
            let at = rect(&self.settle(), label).center();
            self.press(at, egui::PointerButton::Primary);
        }

        /// The names listed, from the top.
        fn names(&mut self) -> Vec<String> {
            let mut rows: Vec<_> = self
                .settle()
                .into_iter()
                .filter(|t| ["Zoe", "Anna", "Bob"].contains(&t.source.as_str()))
                .collect();
            rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
            rows.into_iter().map(|t| t.source).collect()
        }
    }

    fn rect(texts: &[Text], source: &str) -> Rect {
        texts
            .iter()
            .find(|t| t.source == source)
            .unwrap_or_else(|| panic!("{source} is not drawn"))
            .rect
    }

    fn shows(texts: &[Text], part: &str) -> bool {
        texts.iter().any(|t| t.source.contains(part))
    }

    /// Newest first, each with how long ago and the region; by name when
    /// chosen (RecentPeopleSortOrder).
    #[test]
    fn legacy_recent_lists_the_newest_first_or_by_name() {
        let mut w = Window::new();
        assert_eq!(w.names(), ["Zoe", "Anna", "Bob"]);
        let texts = w.settle();
        for elapsed in [
            aurora_i18n::tr!("people-recent-minutes", count = 5),
            aurora_i18n::tr!("people-recent-hours", count = 1),
        ] {
            let ago = aurora_i18n::tr!("people-recent-ago", when = elapsed);
            assert!(shows(&texts, &format!("{ago} · Far Away")), "{ago}");
        }
        // added last with an older date (a clock set back): still by date
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(1_800);
        w.world.recent.add(Uuid::from_u128(99), BOB, false, "Far Away", when);
        assert_eq!(w.names(), ["Zoe", "Anna", "Bob"]);
        w.friends.recent.by_name = true;
        assert_eq!(w.names(), ["Anna", "Bob", "Zoe"]);
    }

    #[test]
    fn legacy_recent_filters_and_says_when_it_is_empty() {
        let mut w = Window::new();
        w.st.filter = " ANN ".into();
        assert_eq!(w.names(), ["Anna"]);
        w.st.filter = "nobody".into();
        assert!(shows(&w.settle(), aurora_i18n::tr!("ui-people-nobody-here-yet")));
        w.st.filter.clear();
        w.world.recent = Default::default();
        assert!(shows(&w.settle(), aurora_i18n::tr!("people-recent-empty")));
    }

    /// Each tab is reached by a click and draws its own list (Recent used
    /// to be greyed out, over the block list).
    #[test]
    fn legacy_recent_and_blocked_each_show_their_own_list() {
        let mut w = Window::new();
        let blocked = Mute {
            id: Uuid::from_u128(7),
            name: "Noisy Seller".into(),
            kind: MuteType::Agent,
            flags: 0,
        };
        w.world.mutes.add(blocked, 0).expect("blocked");
        w.click(aurora_i18n::tr!("common-blocked"));
        assert_eq!(w.panels.people_tab, super::super::TAB_BLOCKED);
        let texts = w.settle();
        assert!(shows(&texts, "Noisy Seller") && !shows(&texts, "Zoe"));
        w.click(aurora_i18n::tr!("common-recent"));
        assert_eq!(w.panels.people_tab, super::super::TAB_RECENT);
        let texts = w.settle();
        assert!(!shows(&texts, "Noisy Seller") && shows(&texts, "Zoe"));
    }

    /// RLVa as in Aurora's look: `@showloc` hides the region the agent is
    /// in, `@shownames` hides nobody here (LLPanelPeople never sets
    /// setRlvCheckShowNames on its recent list).
    #[test]
    fn legacy_recent_follows_showloc_and_not_shownames() {
        let mut world = crate::world::rlva_location_tests::showloc_world();
        let here = world.region_name();
        world.recent = Default::default();
        world.social.names.insert(ZOE, "Zoe".into());
        world
            .recent
            .add(Uuid::from_u128(99), ZOE, false, &here, std::time::SystemTime::now());
        let mut w = Window::with(world);
        let hidden = aurora_i18n::tr!("rlva-hidden-region");
        let texts = w.settle();
        assert!(shows(&texts, hidden) && !shows(&texts, &here) && shows(&texts, "Zoe"));
        w.world.rlva_console_input("@showloc=y");
        let texts = w.settle();
        assert!(!shows(&texts, hidden) && shows(&texts, &here));
        w.world.rlva_console_input("@shownames=n");
        assert!(w.world.rlva.has("shownames"));
        assert_eq!(w.names(), ["Zoe"]);
        w.world.rlva_console_input("@shownames=y");
        assert_eq!(w.names(), ["Zoe"]);
    }

    /// A double click writes to the person; the right click opens the
    /// avatar menu of that row.
    #[test]
    fn legacy_recent_rows_open_the_im_and_the_menu() {
        let mut w = Window::new();
        let at = rect(&w.settle(), "Anna").center();
        w.press(at, egui::PointerButton::Primary);
        assert!(w.actions.is_empty(), "one click opens nothing");
        w.press(at, egui::PointerButton::Primary);
        assert!(matches!(&w.actions[..], [PeopleAction::OpenIm(id)] if *id == ANNA));
        w.press(at, egui::PointerButton::Secondary);
        w.click(aurora_i18n::tr!("common-view-profile"));
        let requests = context::take_requests(&w.frames.ctx);
        assert!(
            matches!(&requests[..], [CtxAction::RosterProfile(id)] if *id == ANNA),
            "{requests:?}"
        );
    }

    /// A double click right after a click elsewhere (the tab's own label):
    /// egui counts it as a triple click.
    #[test]
    fn legacy_recent_double_click_right_after_the_tab_opens_the_im() {
        let mut w = Window::new();
        let texts = w.settle();
        let tab = rect(&texts, aurora_i18n::tr!("common-recent")).center();
        let row = rect(&texts, "Anna").center();
        w.press(tab, egui::PointerButton::Primary);
        w.press(row, egui::PointerButton::Primary);
        w.press(row, egui::PointerButton::Primary);
        assert!(
            matches!(&w.actions[..], [PeopleAction::OpenIm(id)] if *id == ANNA),
            "{}",
            w.actions.len()
        );
    }

    /// Settings saved before the tab existed keep their values and get the
    /// reference's defaults for it.
    #[test]
    fn legacy_recent_settings_default_to_most_recent_with_pictures() {
        let old: crate::ui::people::FriendsSettings = serde_json::from_str(r#"{"sort":0,"pictures":false}"#).expect("old settings");
        assert!(old.sort == 0 && !old.pictures);
        assert!(!old.recent.by_name && old.recent.pictures);
    }
}
