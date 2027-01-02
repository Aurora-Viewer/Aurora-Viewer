// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterimnearbychathandler.h, llui/llurlentry.cpp,
//   llui/llurlentry.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The `secondlife:///app/...` commands of a text (`slapp.rs`): the label
//! each one shows, its tooltip and its right-click menu (LLUrlEntryGroup,
//! LLUrlEntryParcel, LLUrlEntryObjectIM, LLUrlEntryInventory,
//! LLUrlEntryExperienceProfile, LLUrlEntryWorldMap, LLUrlEntryChat,
//! FSUrlEntryWear, LLUrlEntrySL; menu_url_group.xml, menu_url_parcel.xml,
//! menu_url_objectim.xml, menu_url_inventory.xml, menu_url_experience.xml,
//! menu_url_map.xml, menu_url_slapp.xml; indra/llui/llurlentry.cpp,
//! originally LGPL 2.1). A click asks the app to run the command
//! (`CtxAction::AppLink`).

use super::super::context::{CtxAction, request};
use super::super::menu;
use crate::slapp::{AgentVerb, AppLink, Blocked, unescape};
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::TextScope;
use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
use uuid::Uuid;

/// Names a label is waiting for, asked by the app at the end of the frame
/// (the texts only see the world, read-only).
#[derive(Debug, Default)]
pub struct Wanted {
    pub groups: BTreeSet<Uuid>,
    pub experiences: BTreeSet<Uuid>,
    pub parcels: BTreeSet<Uuid>,
    /// Avatars named by a text drawn without the chat's set of wanted names
    /// (a notification's or a script dialog's, #898).
    pub agents: BTreeSet<Uuid>,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted {
    groups: BTreeSet::new(),
    experiences: BTreeSet::new(),
    parcels: BTreeSet::new(),
    agents: BTreeSet::new(),
});

fn want(f: impl FnOnce(&mut Wanted)) {
    if let Ok(mut w) = WANTED.lock() {
        f(&mut w);
    }
}

/// Ask the names of these avatars at the end of the frame.
pub(crate) fn want_agents(ids: impl IntoIterator<Item = Uuid>) {
    want(|w| w.agents.extend(ids));
}

/// The lookups asked since the last call.
pub fn take_wanted() -> Wanted {
    WANTED.lock().map(|mut w| std::mem::take(&mut *w)).unwrap_or_default()
}

/// A group's name: ours, then the name cache, else asked (LLUrlEntryGroup:
/// "(none)" for the null group).
pub(crate) fn group_name(world: &World, id: Uuid) -> String {
    if id.is_nil() {
        return aurora_i18n::tr!("status-none").to_owned();
    }
    world
        .groups
        .groups
        .iter()
        .find(|g| g.id == id)
        .map(|g| g.name.clone())
        .or_else(|| world.land.group_names.get(&id).cloned())
        .unwrap_or_else(|| {
            want(|w| {
                w.groups.insert(id);
            });
            "…".to_owned()
        })
}

/// What a command shows in the text (getLabel of its LLUrlEntry; the
/// generic LLUrlEntrySL shows the address, unescaped), under RLVa's
/// `@shownames` and `@showloc` too. A label the viewer finds from the id of
/// the command (`resolved`) is shown as found: LLUrlEntryAgent,
/// LLUrlEntryGroup, LLUrlEntryParcel and LLUrlEntryExperienceProfile
/// (indra/llui/llurlentry.cpp) have no RLVa test, the one RLVa entry being
/// LLUrlEntryAgentRLVAnonymizedName for the `rlvanonym` links the viewer
/// writes itself. A label made of the address (`written`) is rewritten as
/// the text that holds it is (`wording`): RlvUtil::filterNames and
/// filterLocation (indra/newview/rlvcommon.cpp) run over the raw text of a
/// line no resident typed, its addresses included
/// (LLFloaterIMNearbyChatHandler::processChat,
/// indra/newview/llfloaterimnearbychathandler.cpp), and over nothing a
/// resident typed.
pub(super) fn label(world: &World, wording: TextScope, want_names: &mut HashSet<Uuid>, url: &str, link: &AppLink) -> String {
    match resolved(world, want_names, link) {
        Some(label) => label,
        None => world.rlva_filter_text_in(wording, &written(url, link)).into_owned(),
    }
}

/// The label the viewer makes for a command from what its id names (a
/// resident, a group, a parcel, an experience) or from words of its own.
/// None for a command that shows a part of its address (`written`).
fn resolved(world: &World, want_names: &mut HashSet<Uuid>, link: &AppLink) -> Option<String> {
    Some(match link {
        AppLink::Agent { id, .. } => {
            want_names.insert(*id);
            // the name of the avatar the link points at, whatever `@shownames`
            // hides around us (LLUrlEntryAgent has no RLVa test)
            world.social.name_in(crate::world::names::NameScope::Roster, id)
        }
        AppLink::Group(id) => group_name(world, *id),
        // once ParcelInfoReply came: the parcel's name or "Region (x, y, z)"
        // (LLUrlEntryParcel::processParcelInfo)
        AppLink::Parcel(id) => match world.profiles.parcels.get(id)? {
            d if !d.name.is_empty() => d.name.clone(),
            d if !d.sim_name.is_empty() => {
                let (x, y) = world.map.local_xy(d.global.x.round(), d.global.y.round());
                format!(
                    "{} ({}, {}, {})",
                    d.sim_name,
                    x.round() as i64,
                    y.round() as i64,
                    d.global.z.round() as i64
                )
            }
            _ => aurora_i18n::tr!("ui-chat-applink-parcel-error").to_owned(),
        },
        AppLink::Experience(id) if id.is_nil() => aurora_i18n::tr!("ui-chat-applink-experience-none").to_owned(),
        AppLink::Experience(id) => {
            let land = world.land.known_experience(id);
            let fallback = world.experiences.details.get(id);
            let name = land
                .filter(|d| !d.invalid())
                .map(|d| d.name.clone())
                .or_else(|| fallback.filter(|d| !d.invalid()).map(|d| d.name.clone()));
            match name {
                Some(n) if n.trim().is_empty() => aurora_i18n::tr!("ui-chat-applink-experience-untitled").to_owned(),
                Some(n) => n,
                None => {
                    want(|w| {
                        w.experiences.insert(*id);
                    });
                    if land.is_some_and(|d| d.invalid()) || fallback.is_some_and(|d| d.invalid()) {
                        aurora_i18n::tr!("ui-chat-applink-experience-untitled").to_owned()
                    } else {
                        "…".to_owned()
                    }
                }
            }
        }
        AppLink::Blocked(Blocked::WearFolder) => aurora_i18n::tr!("ui-chat-applink-wear-label").to_owned(),
        // Human-requested fallback: an unsupported URI has no destination
        // name to resolve. Keep the actual address in the copy-link menu.
        AppLink::AreaSearch(_) => aurora_i18n::tr!("toolbar-command-area-search").to_owned(),
        AppLink::Preferences(path) => crate::ui::options::setting_link_label(path),
        AppLink::Unsupported => aurora_i18n::tr!("ui-chat-applink-unsupported-label").to_owned(),
        _ => return None,
    })
}

/// The label of a command that shows a part of its address: the name an
/// object's or an inventory link carries, the region of a map link, or the
/// address itself.
fn written(url: &str, link: &AppLink) -> String {
    match link {
        // the address until ParcelInfoReply (`resolved` afterwards)
        AppLink::Parcel(id) => {
            want(|w| {
                w.parcels.insert(*id);
            });
            unescape(url)
        }
        AppLink::ObjectIm(o) if !o.name.is_empty() => o.name.clone(),
        AppLink::Inventory { name: Some(n), .. } => n.clone(),
        // "Show Map for Region (x,y,z)"
        AppLink::WorldMap { region, pos } => aurora_i18n::tr!(
            "ui-chat-applink-show-map-for",
            place = format!("{region} ({},{},{})", pos.x as i32, pos.y as i32, pos.z as i32)
        ),
        _ => unescape(url),
    }
}

/// Describe the actual click action, as LLUrlEntryAgent::getTooltip does
/// for its verbs. Native links do not need a protocol address in the hint.
pub(super) fn tooltip(link: &AppLink) -> &'static str {
    match link {
        AppLink::Agent { verb, .. } => match verb {
            AgentVerb::Im => aurora_i18n::tr!("ui-chat-applink-im-tip"),
            AgentVerb::Pay => aurora_i18n::tr!("ui-chat-applink-pay-tip"),
            AgentVerb::OfferTeleport => aurora_i18n::tr!("ui-chat-applink-offer-teleport-tip"),
            AgentVerb::RequestFriend => aurora_i18n::tr!("ui-chat-applink-request-friend-tip"),
            AgentVerb::RemoveFriend => aurora_i18n::tr!("ui-chat-applink-remove-friend-tip"),
            AgentVerb::Mute => aurora_i18n::tr!("ui-chat-applink-block-resident-tip"),
            AgentVerb::Unmute => aurora_i18n::tr!("ui-chat-applink-unblock-resident-tip"),
            AgentVerb::Block(_) => aurora_i18n::tr!("ui-chat-applink-block-object-tip"),
            AgentVerb::Unblock(_) => aurora_i18n::tr!("ui-chat-applink-unblock-object-tip"),
            AgentVerb::ReportAbuse => aurora_i18n::tr!("ui-chat-applink-report-tip"),
        },
        AppLink::Group(_) => aurora_i18n::tr!("ui-chat-applink-group-tip"),
        AppLink::Parcel(_) => aurora_i18n::tr!("ui-chat-applink-parcel-tip"),
        AppLink::ObjectIm(_) => aurora_i18n::tr!("ui-chat-applink-object-tip"),
        AppLink::Inventory { .. } => aurora_i18n::tr!("ui-chat-applink-inventory-select-tip"),
        AppLink::InventoryShow => aurora_i18n::tr!("ui-chat-applink-inventory-show-tip"),
        AppLink::Experience(_) => aurora_i18n::tr!("ui-chat-applink-experience-tip"),
        AppLink::Classified(_) => aurora_i18n::tr!("ui-chat-applink-classified-tip"),
        AppLink::Event(_) => aurora_i18n::tr!("ui-chat-applink-event-tip"),
        AppLink::WorldMap { .. } => aurora_i18n::tr!("ui-chat-applink-map-tip"),
        AppLink::Chat { .. } => aurora_i18n::tr!("ui-chat-applink-chat-tip"),
        AppLink::Search { .. } | AppLink::AreaSearch(_) => aurora_i18n::tr!("ui-chat-applink-search-tip"),
        AppLink::Preferences(_) => aurora_i18n::tr!("ui-chat-applink-preferences-tip"),
        AppLink::Blocked(_) => aurora_i18n::tr!("ui-chat-applink-blocked-tip"),
        AppLink::Unsupported => aurora_i18n::tr!("ui-chat-applink-unsupported-tip"),
    }
}

/// "Region/x/y/z" of an object link as a place.
fn object_place(slurl: &str) -> Option<crate::slurl::PlaceLink> {
    (!slurl.is_empty())
        .then(|| crate::slurl::place_link(&format!("secondlife:///app/teleport/{slurl}")))
        .flatten()
}

/// The right-click menu of a command, in the order of its menu_url_*.xml.
pub(super) fn menu(r: &egui::Response, p: &Palette, world: &World, url: &str, link: &AppLink, label: &str) {
    if let AppLink::Agent { id, .. } = link {
        super::name_menu(r, p, world, *id, crate::world::names::NameScope::Roster);
        return;
    }
    menu::context_menu(r, p, |ui| {
        let ctx = ui.ctx().clone();
        let run = || request(&ctx, CtxAction::AppLink(link.clone()));
        let copy_label = |ui: &mut egui::Ui, text: &'static str| {
            if menu::item(ui, p, "copy-filled", text) {
                ui.ctx().copy_text(label.to_owned());
            }
        };
        match link {
            AppLink::Group(_) => {
                if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("ui-chat-applink-show-group")) {
                    run();
                }
                copy_label(ui, aurora_i18n::tr!("ui-chat-applink-copy-group"));
            }
            AppLink::Parcel(id) => {
                if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("ui-chat-applink-show-parcel")) {
                    run();
                }
                // Url.ShowParcelOnMap: once the parcel's position is known
                let at = world.profiles.parcels.get(id).filter(|d| !d.sim_name.is_empty());
                if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map"), at.is_some())
                    && let Some(d) = at
                {
                    let g = d.global;
                    let (x, y) = world.map.local_xy(g.x, g.y);
                    let pos = glam::Vec3::new(x as f32, y as f32, g.z as f32);
                    request(&ctx, CtxAction::ShowPlace(d.sim_name.clone(), pos));
                }
            }
            AppLink::ObjectIm(o) => {
                if menu::item(ui, p, "zoom-scan-filled", aurora_i18n::tr!("ui-chat-applink-object-profile")) {
                    run();
                }
                let (icon, text) = if world.object_block_entry(&o.id).is_some() {
                    ("circle-check-filled", aurora_i18n::tr!("common-unblock"))
                } else {
                    ("ban", aurora_i18n::tr!("common-block"))
                };
                if menu::item(ui, p, icon, text) {
                    request(
                        &ctx,
                        CtxAction::ToggleBlockObject {
                            id: o.id,
                            name: o.name.clone(),
                        },
                    );
                }
                let place = object_place(&o.slurl);
                if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map"), place.is_some())
                    && let Some(l) = &place
                {
                    request(&ctx, CtxAction::ShowPlace(l.location.target(), l.location.pos));
                }
                if menu::item_if(
                    ui,
                    p,
                    "location-filled",
                    aurora_i18n::tr!("ui-chat-applink-teleport-object"),
                    place.is_some(),
                ) && let Some(l) = place
                {
                    request(&ctx, CtxAction::TeleportToPlace(l.location.target(), l.location.pos));
                }
                copy_label(ui, aurora_i18n::tr!("ui-chat-applink-copy-object-name"));
            }
            AppLink::Inventory { .. } => {
                if menu::item(ui, p, "briefcase-filled", aurora_i18n::tr!("ui-chat-applink-show-item")) {
                    run();
                }
                copy_label(ui, aurora_i18n::tr!("ui-chat-applink-copy-name"));
            }
            // menu_url_experience.xml: the SLurl only
            AppLink::Experience(_) => {}
            AppLink::WorldMap { region, pos } => {
                if menu::item(ui, p, "map", aurora_i18n::tr!("common-show-on-map")) {
                    run();
                }
                if menu::item(ui, p, "location-filled", aurora_i18n::tr!("ui-chat-teleport-to-this-location")) {
                    request(&ctx, CtxAction::TeleportToPlace(region.clone(), *pos));
                }
            }
            _ => {
                if menu::item(ui, p, "player-play-filled", aurora_i18n::tr!("ui-chat-applink-run")) {
                    run();
                }
            }
        }
        if !matches!(link, AppLink::Experience(_)) {
            menu::separator(ui, p);
        }
        if menu::item_if(
            ui,
            p,
            "link-filled",
            aurora_i18n::tr!("common-copy-slurl"),
            world.rlva_filter_text(url) == url,
        ) {
            ui.ctx().copy_text(url.to_owned());
        }
    });
    super::line_menu::inline(r);
}

/// A command of a wrapping text (conversation, profile…): its label in the
/// link colour, the command run on a click.
pub(super) fn link(ui: &mut egui::Ui, p: &Palette, world: &World, url: &str, link: &AppLink, text: &str, size: f32) {
    link_emphasized(ui, p, world, url, link, text, size, false.into());
}

#[allow(clippy::too_many_arguments)]
pub(super) fn link_emphasized(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    url: &str,
    link: &AppLink,
    text: &str,
    size: f32,
    emphasis: crate::ui::fonts::TextEmphasis,
) {
    // `text` is drawn as given: the label of the command (`label`), or the
    // text the link was written with (`[address text]`), which the line
    // rewrote with its own wording when no resident typed it
    let k = super::super::colors::get();
    let color = if let AppLink::Agent { id, .. } = link {
        super::super::colors::resident_name(world, id, super::super::colors::text(k.chat_slurl))
    } else {
        super::super::colors::text(k.chat_slurl)
    };
    // a resident's link is dragged too (`menu`, `name_menu`)
    let drag =
        matches!(link, AppLink::Agent { id, .. } if crate::ui::context::name_has_menu(world, crate::world::names::NameScope::Roster, *id));
    let r = super::action_marker::link(ui, super::action_marker::Action::app(link), text, size, color, None, emphasis, drag);
    menu(&r, p, world, url, link, text);
    if r.on_hover_text(tooltip(link)).clicked() {
        request(ui.ctx(), CtxAction::AppLink(link.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that drain the process-wide `WANTED` queue hold this for their
    /// whole request-and-assert sequence.
    static WANTED_TEST: Mutex<()> = Mutex::new(());

    #[test]
    fn hovering_the_same_name_distinguishes_profile_im_and_pay_in_text_and_bubbles() {
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = crate::demo::DEMO_LOUP;
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        for bubble in [false, true] {
            for (verb, tip_key) in [
                ("about", "common-view-profile"),
                ("im", "ui-chat-applink-im-tip"),
                ("pay", "ui-chat-applink-pay-tip"),
            ] {
                let ctx = egui::Context::default();
                theme.apply(&ctx, 1.0);
                ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
                let url = format!("secondlife:///app/agent/{id}/{verb}");
                let target = if verb == "about" {
                    super::super::Link::Agent(id)
                } else {
                    super::super::Link::App(url.clone(), crate::slapp::parse(&url).expect("agent action"))
                };
                let mut pos = egui::pos2(80.0, 50.0);
                let mut texts = Vec::new();
                fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
                    match shape {
                        egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                        _ => {}
                    }
                }
                for frame in 0..10 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                            time: Some(frame as f64 * 0.2),
                            events: if frame == 2 {
                                vec![egui::Event::PointerMoved(pos)]
                            } else {
                                Vec::new()
                            },
                            ..Default::default()
                        },
                        |ui| {
                            if bubble {
                                super::super::bubble_link(
                                    ui.ctx(),
                                    &p,
                                    &world,
                                    0,
                                    egui::Rect::from_center_size(pos, egui::vec2(100.0, 20.0)),
                                    &target,
                                    p.violet,
                                );
                            } else {
                                let shown = ui.scope(|ui| match &target {
                                    super::super::Link::Agent(id) => super::super::agent_link(
                                        ui,
                                        &p,
                                        &world,
                                        crate::world::names::NameScope::World,
                                        *id,
                                        "Resident",
                                        14.0,
                                        false.into(),
                                    ),
                                    super::super::Link::App(url, action) => link(ui, &p, &world, url, action, "Resident", 14.0),
                                    _ => unreachable!(),
                                });
                                pos = shown.response.rect.center();
                            }
                        },
                    );
                    output.textures_delta.clear();
                    texts.clear();
                    output.shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
                }
                let expected = aurora_i18n::text(tip_key);
                assert!(
                    texts.iter().any(|text| text == expected),
                    "bubble={bubble}, verb={verb}, texts={texts:?}"
                );
                assert!(
                    !texts.iter().any(|text| text.contains("secondlife:")),
                    "a native action hint has no protocol/UUID: {texts:?}"
                );
            }
        }
    }

    /// LLUrlEntryAgent and LLUrlEntryGroup have no RLVa test: the label
    /// found from an id is shown as found under `@shownames` and `@showloc`;
    /// what a label takes from its address is rewritten like the text
    /// around it.
    #[test]
    fn rlva_leaves_the_labels_found_from_an_id_and_rewrites_those_of_the_address() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let near = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        world.social.avatar_names.on_legacy(near, "Near", "Tester");
        let region = world.region_name();
        assert!(region.len() > 2, "{region}");
        let im = format!("secondlife:///app/agent/{near}/im");
        let object = format!("secondlife:///app/objectim/{}?name=Near%20Tester&slurl=A/1/2/3", Uuid::from_u128(9));
        let map = format!("secondlife:///app/worldmap/{}/1/2/3", crate::slurl::encode(&region));
        let label = |world: &World, url: &str| {
            let link = crate::slapp::parse(url).expect("app link");
            label(world, crate::world::names::NameScope::World.into(), &mut HashSet::new(), url, &link)
        };
        assert!(label(&world, &im).contains("Near Tester"));
        assert_eq!(label(&world, &object), "Near Tester");
        assert!(label(&world, &map).contains(&region));
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Label fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@shownames=n,showloc=n".into(),
        }));
        world.refresh_rlva_privacy();
        assert!(!world.rlva_can_name(near));
        // the resident the link points at: named
        let name = label(&world, &im);
        assert!(name.contains("Near Tester"), "{name}");
        // the name and the region an address carries: rewritten
        let name = label(&world, &object);
        assert!(!name.contains("Tester"), "{name}");
        let place = label(&world, &map);
        assert!(!place.contains(&region), "{place}");
        // in what a resident typed, they are shown as written
        let typed = TextScope::verbatim(crate::world::names::NameScope::World);
        for (url, shown) in [(&object, "Near Tester"), (&map, region.as_str())] {
            let link = crate::slapp::parse(url).expect("app link");
            let label = super::label(&world, typed, &mut HashSet::new(), url, &link);
            assert!(label.contains(shown), "{label}");
        }
    }

    #[test]
    fn labels_of_the_legacy_entries() {
        let _guard = WANTED_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut names = HashSet::new();
        let label = |url: &str, names: &mut HashSet<Uuid>| {
            let link = crate::slapp::parse(url).expect("app link");
            label(&world, crate::world::names::NameScope::World.into(), names, url, &link)
        };
        let obj = "secondlife:///app/objectim/0e346d8b-4433-4d66-a6b0-fd37083abc4c?name=Old%20Sign&slurl=A/1/2/3";
        assert_eq!(label(obj, &mut names), "Old Sign");
        let inv = "secondlife:///app/inventory/0e346d8b-4433-4d66-a6b0-fd37083abc4c/select";
        assert_eq!(label(inv, &mut names), inv);
        assert_eq!(
            label("secondlife:///app/event/12/details", &mut names),
            "secondlife:///app/event/12/details"
        );
        assert_eq!(
            label("secondlife:///app/chat/5/hi%20there", &mut names),
            "secondlife:///app/chat/5/hi there"
        );
        let group = "secondlife:///app/group/00000000-0000-0000-0000-000000000000/about";
        assert_eq!(label(group, &mut names), aurora_i18n::tr!("status-none"));
        // an unknown group waits for its name, asked once the frame ends
        let group = "secondlife:///app/group/3de548e1-57be-cfea-2b78-83ae3ad95998/about";
        assert_eq!(label(group, &mut names), "…");
        let id = Uuid::parse_str("3de548e1-57be-cfea-2b78-83ae3ad95998").expect("id");
        assert!(take_wanted().groups.contains(&id));
        // an agent verb shows the resident's name
        let im = format!("secondlife:///app/agent/{id}/im");
        label(&im, &mut names);
        assert!(names.contains(&id));
    }

    /// A failed GetExperienceInfo leaves an invalid entry in the land's
    /// cache; the link still shows the name the Experiences cache knows.
    #[test]
    fn a_failed_land_experience_falls_back_to_its_known_name() {
        use aurora_net::NetEvent;
        use aurora_net::experience::ExperienceDetails;
        use aurora_net::land::LandEvent;

        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(0xE1);
        world.apply(NetEvent::Land(LandEvent::ExperienceInfo(vec![ExperienceDetails::unknown(id)])));
        world.experiences.details.insert(
            id,
            ExperienceDetails {
                id,
                name: "Known experience".into(),
                ..Default::default()
            },
        );
        let mut wants = HashSet::new();
        assert_eq!(
            resolved(&world, &mut wants, &AppLink::Experience(id)).as_deref(),
            Some("Known experience")
        );
    }

    /// An experience that cannot be read shows Firestorm's untitled text,
    /// and the link keeps asking for its details.
    #[test]
    fn a_failed_land_experience_without_a_known_name_reads_untitled_and_asks_again() {
        use aurora_net::NetEvent;
        use aurora_net::experience::ExperienceDetails;
        use aurora_net::land::LandEvent;

        let _guard = WANTED_TEST.lock().unwrap_or_else(|e| e.into_inner());
        take_wanted();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(0xE2);
        world.apply(NetEvent::Land(LandEvent::ExperienceInfo(vec![ExperienceDetails::unknown(id)])));
        let mut wants = HashSet::new();
        assert_eq!(
            resolved(&world, &mut wants, &AppLink::Experience(id)).as_deref(),
            Some(aurora_i18n::tr!("ui-chat-applink-experience-untitled"))
        );
        assert!(take_wanted().experiences.contains(&id));
        // an invalid fallback in the Experiences cache is not a name either
        let other = Uuid::from_u128(0xE3);
        world.experiences.details.insert(other, ExperienceDetails::unknown(other));
        world.apply(NetEvent::Land(LandEvent::ExperienceInfo(vec![ExperienceDetails::unknown(other)])));
        assert_eq!(
            resolved(&world, &mut wants, &AppLink::Experience(other)).as_deref(),
            Some(aurora_i18n::tr!("ui-chat-applink-experience-untitled"))
        );
        assert!(take_wanted().experiences.contains(&other));
    }
}
