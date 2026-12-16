// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The enable rules of a group link's menu (`GroupLinkItems`, ported from
//! the group cases of FSCommon::checkIsActionEnabled, fscommon.cpp, originally
//! LGPL 2.1).

use super::*;
use crate::demo::{DEMO_GROUP1, DEMO_GROUP2};
use aurora_net::NetEvent;
use aurora_net::search::GroupProfile;

fn membership(id: Uuid) -> aurora_net::GroupMembership {
    aurora_net::GroupMembership {
        id,
        name: "Aurora Builders".into(),
        insignia: Uuid::nil(),
        powers: 0,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    }
}

fn profile(id: Uuid, open_enrollment: bool) -> NetEvent {
    NetEvent::GroupProfile(Box::new(GroupProfile {
        id,
        name: "Aurora Builders".into(),
        open_enrollment,
        ..Default::default()
    }))
}

/// A world where we belong to `ours`, with the data of `known` groups.
fn world(ours: &[Uuid], known: &[(Uuid, bool)]) -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.agent_id = crate::demo::DEMO_AGENT;
    world.apply(NetEvent::Groups(ours.iter().copied().map(membership).collect()));
    for (id, open) in known {
        world.apply(profile(*id, *open));
    }
    world
}

fn setgroup(world: &mut World) {
    world.rlva.configure(true);
    assert!(world.rlva.receive(&aurora_net::ChatMessage {
        from_name: "Test lock".into(),
        source_id: Uuid::from_u128(99),
        owner_id: Uuid::nil(),
        source_type: aurora_net::ChatSourceType::Object,
        chat_type: aurora_net::ChatType::OwnerSay,
        region: None,
        position: glam::Vec3::ZERO,
        message: "@setgroup=n".into(),
    }));
}

#[test]
fn group_link_member_activates_and_leaves_but_does_not_join() {
    let world = world(&[DEMO_GROUP1], &[(DEMO_GROUP1, true)]);
    let items = GroupLinkItems::of(&world, DEMO_GROUP1, true);
    assert_eq!(
        items,
        GroupLinkItems {
            activate: true,
            join: false,
            leave: true,
            copy_name: true,
        }
    );
}

#[test]
fn group_link_active_group_is_not_activated_again() {
    let mut world = world(&[DEMO_GROUP1], &[]);
    world.groups.active = DEMO_GROUP1;
    let items = GroupLinkItems::of(&world, DEMO_GROUP1, true);
    assert!(!items.activate);
    assert!(items.leave);
}

#[test]
fn group_link_non_member_joins_only_once_the_open_group_is_known() {
    let mut world = world(&[], &[]);
    assert!(!GroupLinkItems::of(&world, DEMO_GROUP1, true).join, "no data yet");
    world.apply(profile(DEMO_GROUP1, true));
    let items = GroupLinkItems::of(&world, DEMO_GROUP1, true);
    assert!(items.join);
    assert!(!items.activate && !items.leave, "not one of ours");
}

#[test]
fn group_link_closed_enrollment_greys_join() {
    let world = world(&[], &[(DEMO_GROUP1, false)]);
    assert!(!GroupLinkItems::of(&world, DEMO_GROUP1, true).join);
}

#[test]
fn group_link_setgroup_greys_activate_join_and_leaving_the_active_group() {
    let mut world = world(&[DEMO_GROUP1, DEMO_GROUP2], &[(Uuid::from_u128(5), true)]);
    world.groups.active = DEMO_GROUP1;
    setgroup(&mut world);
    let active = GroupLinkItems::of(&world, DEMO_GROUP1, true);
    assert!(!active.activate && !active.leave);
    let other = GroupLinkItems::of(&world, DEMO_GROUP2, true);
    assert!(!other.activate, "canChangeActiveGroup");
    assert!(other.leave, "only the active group is held");
    assert!(!GroupLinkItems::of(&world, Uuid::from_u128(5), true).join);
}

#[test]
fn group_link_group_limit_greys_join() {
    let mut world = world(&[DEMO_GROUP2], &[(DEMO_GROUP1, true)]);
    let mut login = crate::demo::events()
        .into_iter()
        .find_map(|ev| match ev {
            NetEvent::LoggedIn(login) => Some(login),
            _ => None,
        })
        .expect("demo login");
    std::sync::Arc::make_mut(&mut login)
        .raw
        .insert("max-agent-groups", aurora_llsd::Llsd::from(1));
    world.login = Some(login);
    assert!(!GroupLinkItems::of(&world, DEMO_GROUP1, true).join, "LLAgent::canJoinGroups");
}

#[test]
fn group_link_copy_name_waits_for_the_name() {
    let world = world(&[DEMO_GROUP1], &[]);
    assert!(!GroupLinkItems::of(&world, DEMO_GROUP1, false).copy_name);
    assert!(GroupLinkItems::of(&world, DEMO_GROUP1, true).copy_name);
}

/// FSCommon::requestGroupData: opening the menu asks for missing data only.
#[test]
fn group_link_menu_asks_for_missing_group_data_when_it_opens() {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let p = crate::theme::Theme::default().palette();
    for (known, asked) in [(false, true), (true, false)] {
        let data: &[(Uuid, bool)] = if known { &[(DEMO_GROUP1, true)] } else { &[] };
        let world = world(&[], data);
        let mut frames = Frames::new();
        let body = |ui: &mut egui::Ui| {
            let resp = ui.add(egui::Label::new("Aurora Builders").sense(egui::Sense::click()));
            group_link_menu(&resp, &p, &world, DEMO_GROUP1, Some("Aurora Builders"));
        };
        let texts = frames.run(Vec::new(), body);
        let point = painted(&texts, "Aurora Builders").rect.center();
        for pressed in [true, false] {
            frames.run(
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                body,
            );
        }
        let requested = take_requests(&frames.ctx)
            .iter()
            .any(|a| matches!(a, CtxAction::RequestGroupData(id) if *id == DEMO_GROUP1));
        assert_eq!(requested, asked, "data known: {known}");
    }
}

/// The texts the Legacy People menu of group `of` draws, with their
/// centres, for the input `events`.
fn group_menu_texts(ctx: &egui::Context, world: &World, of: Uuid, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
    let p = crate::theme::Theme::default().palette();
    let out = crate::ui::login::test_output(ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 800.0))),
            events,
            ..Default::default()
        },
        |ui| {
            egui::Area::new(egui::Id::unique("test_people_group_menu")).show(ui.ctx(), |ui| {
                ui.set_width(260.0);
                group_menu(ui, &p, world, of);
            });
        },
    ));
    let mut texts = Vec::new();
    for s in &out.shapes {
        if let egui::Shape::Text(t) = &s.shape {
            texts.push((t.galley.text().to_owned(), t.pos + t.galley.rect.center().to_vec2()));
        }
    }
    texts
}

#[test]
fn the_people_group_menu_lists_the_group_in_our_profile_or_not() {
    let mut world = world(&[DEMO_GROUP1], &[]);
    let ctx = egui::Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let label = |key: &'static str| aurora_i18n::text(key);
    let profile = label("people-groups-in-profile");

    // a group we are not in has no settings row
    let texts = group_menu_texts(&ctx, &world, DEMO_GROUP2, Vec::new());
    assert!(!texts.iter().any(|(t, _)| *t == profile), "{texts:?}");

    // ours: the listing only, the row's bell and "Block group chat" being
    // the notices and chat switches of this list
    let texts = group_menu_texts(&ctx, &world, DEMO_GROUP1, Vec::new());
    assert_eq!(texts.iter().filter(|(t, _)| *t == profile).count(), 1, "{texts:?}");
    for other in ["people-groups-receive-notices", "people-groups-receive-chat"] {
        assert!(!texts.iter().any(|(t, _)| *t == label(other)), "{other} in {texts:?}");
    }
    assert!(texts.iter().any(|(t, _)| *t == label("ui-context-block-group-chat")), "{texts:?}");

    let at = texts.iter().find(|(t, _)| *t == profile).map(|(_, at)| *at).expect("the row");
    take_requests(&ctx);
    let click = vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        },
    ];
    group_menu_texts(&ctx, &world, DEMO_GROUP1, click);
    let asked = take_requests(&ctx);
    assert!(
        matches!(asked[..], [CtxAction::GroupInProfile(g, false)] if g == DEMO_GROUP1),
        "{asked:?}"
    );

    // applied as the app does: the notices flag travels as it is
    world.groups.take_commands();
    world.groups.set_list_in_profile(DEMO_GROUP1, false);
    let g = world.groups.group(&DEMO_GROUP1).expect("still a member");
    assert_eq!((g.accept_notices, g.list_in_profile), (true, false));
    let sent = world.groups.take_commands();
    assert!(
        matches!(sent[..], [aurora_net::NetCommand::SetGroupFlags { group, accept_notices: true, list_in_profile: false }]
            if group == DEMO_GROUP1),
        "{sent:?}"
    );
}
