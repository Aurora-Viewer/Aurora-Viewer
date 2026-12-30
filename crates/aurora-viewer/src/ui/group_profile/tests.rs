// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfavoritegroups.cpp, newview/fsfavoritegroups.h
//     Copyright (C) 2025, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, group pinning)
//   newview/fsfloatergroup.cpp, newview/fsfloatergroup.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/llpanelgroup.cpp, newview/llpanelgroup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::demo::{DEMO_AGENT, DEMO_GROUP1};
use crate::world::names::NameScope;
use aurora_net::NetEvent;
use aurora_net::groups::powers;
use aurora_net::search::GroupProfile;
use egui::{Pos2, Rect, Shape};

/// The demo's group as a member sees it (a builder), its data answered by
/// the demo group server.
fn world(member: bool, powers: u64) -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.agent_id = DEMO_AGENT;
    if member {
        world.apply(NetEvent::Groups(vec![aurora_net::GroupMembership {
            id: DEMO_GROUP1,
            name: "Aurora Builders".into(),
            insignia: Uuid::nil(),
            powers,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }]));
    }
    world.apply(NetEvent::GroupProfile(Box::new(GroupProfile {
        id: DEMO_GROUP1,
        name: "Aurora Builders".into(),
        charter: "Hello".into(),
        founder: crate::demo::DEMO_LOUP,
        open_enrollment: true,
        membership_fee: 250,
        members: 1248,
        ..Default::default()
    })));
    world.group_data.open(DEMO_GROUP1, member);
    // the pairs go out once the members and roles are in
    for _ in 0..3 {
        for cmd in world.group_data.take_commands() {
            for ev in crate::demo::group::reply(&cmd).unwrap_or_default() {
                world.apply(ev);
            }
        }
    }
    world
}

/// The texts of the window's second frame, top to bottom, and the actions
/// of both frames.
fn texts(st: &mut GroupProfileUi, world: &World, classic: bool) -> (Vec<String>, Vec<GroupAction>) {
    let (texts, actions, _) = frames(st, world, classic);
    (texts, actions)
}

/// The names of the second frame's buttons, an icon alone's included (its
/// name for a screen reader).
fn buttons(st: &mut GroupProfileUi, world: &World) -> Vec<String> {
    frames(st, world, false).2
}

/// `texts` in a window of this size, for a test whose words are too long
/// for the default one in some languages.
fn texts_sized(st: &mut GroupProfileUi, world: &World, classic: bool, size: egui::Vec2) -> (Vec<String>, Vec<GroupAction>) {
    let ctx = egui::Context::default();
    widgets::place_floater(&ctx, &win(st).win_id, Pos2::new(20.0, 20.0), size);
    let (texts, actions, _) = frames_in(&ctx, st, world, classic);
    (texts, actions)
}

fn frames(st: &mut GroupProfileUi, world: &World, classic: bool) -> (Vec<String>, Vec<GroupAction>, Vec<String>) {
    frames_in(&egui::Context::default(), st, world, classic)
}

fn frames_in(ctx: &egui::Context, st: &mut GroupProfileUi, world: &World, classic: bool) -> (Vec<String>, Vec<GroupAction>, Vec<String>) {
    ctx.enable_accesskit();
    crate::theme::Theme::default().apply(ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let images = HashMap::new();
    let pics = HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
    let env = Env {
        avatar_pics: &pics,
        classic,
        now: 0.0,
        group_calls: false,
    };
    let mut actions = Vec::new();
    let mut shapes = Vec::new();
    let mut buttons = Vec::new();
    for _ in 0..2 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::Vec2::new(1400.0, 1300.0))),
                ..Default::default()
            },
            |ui| {
                let mut c = Ctx {
                    p: &p,
                    world,
                    images: &images,
                    emoji: &mut emoji,
                    want_names: &mut names,
                    wanted_images: &mut wanted,
                    want_groups: &mut groups,
                };
                actions.extend(st.show(ui.ctx(), &mut c, &env));
            },
        );
        output.textures_delta.clear();
        shapes = output.shapes;
        buttons = output
            .platform_output
            .accesskit_update
            .map(|u| {
                u.nodes
                    .iter()
                    .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
                    .filter_map(|(_, n)| n.label().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
    }
    fn collect(shape: &Shape, out: &mut Vec<(f32, f32, String)>) {
        match shape {
            Shape::Text(t) => out.push((t.pos.y, t.pos.x, t.galley.text().to_owned())),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| collect(&s.shape, &mut out));
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    (out.into_iter().map(|t| t.2).collect(), actions, buttons)
}

/// A text of the window, or a card title (in capitals).
fn has(texts: &[String], key: &'static str) -> bool {
    let want = aurora_i18n::text(key);
    texts.iter().any(|t| *t == want || *t == aurora_i18n::upper(want))
}

/// The window opened last.
fn win(st: &mut GroupProfileUi) -> &mut GroupWindow {
    st.current().expect("a group window is open")
}

fn opened(world: &mut World) -> GroupProfileUi {
    let mut st = GroupProfileUi::default();
    st.open(world, DEMO_GROUP1);
    st
}

const MEMBER: u64 = powers::NOTICES_RECEIVE | powers::SESSION_JOIN;

#[test]
fn a_member_gets_chat_leave_and_their_settings() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    // wide enough for the header's buttons with their names
    let (texts, actions) = texts_sized(&mut st, &world, false, egui::Vec2::new(1340.0, 1200.0));
    assert!(texts.iter().any(|t| t == "Aurora Builders"));
    for key in [
        "common-chat",
        "ui-group-profile-leave",
        "ui-group-profile-home",
        "ui-group-profile-charter",
        "ui-group-profile-latest-notices",
        "ui-group-profile-me",
        "ui-group-profile-active",
        "ui-group-profile-title-shown",
        "ui-group-profile-receive-notices",
        "ui-group-profile-receive-chat",
        "ui-group-profile-show-in-profile",
        "ui-group-profile-open-enrollment",
    ] {
        assert!(has(&texts, key), "{key} in {texts:?}");
    }
    assert!(!has(&texts, "ui-group-profile-join"), "no join for a member");
    assert!(!has(&texts, "ui-group-profile-invite"), "inviting needs the ability");
    // the data is asked once, as a member
    let loads: Vec<_> = actions.iter().filter(|a| matches!(a, GroupAction::Load { .. })).collect();
    assert!(matches!(loads[..], [GroupAction::Load { member: true, .. }]));
    // the three latest notices of four, and the member count
    let notices = aurora_i18n::tr!("demo-group-notice-photos");
    assert!(!texts.iter().any(|t| t == notices), "the fourth notice waits for the Notices tab");
    assert!(texts.iter().any(|t| t == aurora_i18n::tr!("demo-group-notice-workshop")));
}

#[test]
fn a_guest_can_join_an_open_group_and_has_no_settings() {
    let mut world = world(false, 0);
    let mut st = opened(&mut world);
    let (texts, actions) = texts(&mut st, &world, false);
    let join = aurora_i18n::tr!("ui-group-profile-join-fee", fee = aurora_i18n::integer(250));
    assert!(texts.contains(&join), "{join} in {texts:?}");
    for key in [
        "common-chat",
        "ui-group-profile-leave",
        "ui-group-profile-me",
        "ui-group-profile-latest-notices",
    ] {
        assert!(!has(&texts, key), "{key} is for members");
    }
    assert!(actions.iter().any(|a| matches!(a, GroupAction::Load { member: false, .. })));

    // invitation only: no join button (LLPanelGroup::update)
    let mut closed = world;
    if let Some(g) = closed.search.groups.get_mut(&DEMO_GROUP1) {
        g.open_enrollment = false;
    }
    let (texts, _) = self::texts(&mut st, &closed, false);
    assert!(!texts.contains(&join));
    assert!(has(&texts, "ui-group-profile-invitation-only"));
}

#[test]
fn managing_members_shows_invite_roles_and_donations() {
    let officer = MEMBER | powers::MEMBER_INVITE | powers::ROLE_ASSIGN_MEMBER_LIMITED;
    for (abilities, manages) in [(MEMBER, false), (officer, true)] {
        let mut world = world(true, abilities);
        let mut st = opened(&mut world);
        win(&mut st).tab = Tab::Members;
        let (texts, _) = texts(&mut st, &world, false);
        let column = |key: &'static str| {
            texts
                .iter()
                // the head, maybe with a sort mark after a space (not
                // Japanese 役割ごと, "by role", which starts with 役割)
                .filter(|t| {
                    t.strip_prefix(&aurora_i18n::text(key).to_uppercase())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
                .count()
        };
        assert!(
            column("ui-group-profile-col-member") > 0
                && column("ui-group-profile-col-title") > 0
                && column("ui-group-profile-col-status") > 0
        );
        // "ROLES" is also the title of the card beside the list
        assert_eq!(column("ui-group-profile-col-roles") > 1, manages, "{texts:?}");
        assert_eq!(column("ui-group-profile-col-donation") > 0, manages);
        assert_eq!(has(&texts, "ui-group-profile-invite"), manages);
    }
}

#[test]
fn the_classic_window_keeps_the_general_pane_and_adds_the_members() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    let (texts, _) = texts(&mut st, &world, true);
    for key in [
        "search-group-founder",
        "search-group-charter",
        "search-group-enrollment",
        "ui-group-profile-members-and-roles",
    ] {
        assert!(has(&texts, key), "{key} in {texts:?}");
    }
    assert!(!has(&texts, "ui-group-profile-me"), "the cards are the Aurora look's");
}

/// LLPanelGroupGeneral's "My Group Settings" in the classic window: a
/// member's four settings in Firestorm's order, none for a guest; the title
/// worn is no longer repeated read only above them.
#[test]
fn the_classic_window_has_firestorm_s_group_settings_for_a_member() {
    let mut world = world(true, MEMBER);
    world.search.groups.get_mut(&DEMO_GROUP1).unwrap().member_title = "Group builder".into();
    let mut st = opened(&mut world);
    let (texts, _) = texts(&mut st, &world, true);
    let at = |key: &'static str| {
        let want = aurora_i18n::text(key);
        texts
            .iter()
            .position(|t| *t == want || *t == aurora_i18n::upper(want))
            .unwrap_or_else(|| panic!("{key} in {texts:?}"))
    };
    let order = [
        "ui-group-profile-my-settings",
        "ui-group-profile-show-in-profile",
        "people-groups-receive-notices",
        "ui-group-profile-receive-chat",
        "ui-group-profile-title-shown",
    ]
    .map(at);
    assert!(order.is_sorted(), "{order:?} in {texts:?}");
    assert!(!has(&texts, "ui-group-profile-active"), "Firestorm's General has no active switch");
    assert!(!has(&texts, "search-group-my-title"));

    let mut guest = self::world(false, 0);
    let mut st = opened(&mut guest);
    let (texts, _) = self::texts(&mut st, &guest, true);
    assert!(!has(&texts, "ui-group-profile-my-settings"));
    assert!(!has(&texts, "ui-group-profile-show-in-profile"));
}

#[test]
fn classic_general_flows_past_its_old_height_without_clipping_fields() {
    let mut world = world(true, MEMBER);
    world.social.names.insert(crate::demo::DEMO_LOUP, "Orion Resident".into());
    world.search.groups.get_mut(&DEMO_GROUP1).unwrap().member_title = "Group builder".into();
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    for width in [320.0, 430.0] {
        for scale in [1.0, 2.0] {
            let ctx = egui::Context::default();
            theme.apply(&ctx, scale);
            let mut st = opened(&mut world);
            let images = HashMap::new();
            let mut emoji = crate::ui::emoji::Emoji::load();
            let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
            let env = Env {
                avatar_pics: &images,
                classic: true,
                now: 0.0,
                group_calls: false,
            };
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 1300.0))),
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(width);
                        ui.set_height(1200.0);
                        let mut c = Ctx {
                            p: &p,
                            world: &world,
                            images: &images,
                            emoji: &mut emoji,
                            want_names: &mut names,
                            wanted_images: &mut wanted,
                            want_groups: &mut groups,
                        };
                        let view = view::View::of(&world, DEMO_GROUP1);
                        win(&mut st).classic(ui, &mut c, &env, &view, &mut Vec::new());
                    },
                );
                output.textures_delta.clear();
                shapes = output.shapes;
            }
            let rect = |label: &str| {
                shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        Shape::Text(text) if text.galley.text() == label => {
                            let ink = widgets::ink_rect(&text.galley).translate(text.pos.to_vec2());
                            assert!(
                                !text.galley.elided && shape.clip_rect.contains_rect(ink),
                                "clipped {label} at {width}/{scale}"
                            );
                            assert!(ink.right() <= width, "too wide: {label} at {width}/{scale}");
                            Some(ink)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label} at {width}/{scale}"))
            };
            assert!(!rect(aurora_i18n::tr!("search-group-founder")).intersects(rect("Orion Resident")));
            let fee = rect(aurora_i18n::tr!("search-group-fee"));
            let refresh = rect(aurora_i18n::tr!("search-refresh"));
            // "My Group Settings" between General's buttons and the sections
            let listed = rect(aurora_i18n::tr!("ui-group-profile-show-in-profile"));
            let title = rect(aurora_i18n::tr!("ui-group-profile-title-shown"));
            let members = rect(aurora_i18n::tr!("ui-group-profile-members-and-roles"));
            assert!(fee.bottom() < refresh.top() && refresh.bottom() < listed.top());
            assert!(listed.bottom() < title.top() && title.bottom() < members.top());
        }
    }
}

#[test]
fn classic_requested_section_waits_for_a_late_group_profile() {
    let mut world = world(true, u64::MAX);
    let mut profile = world.search.groups.remove(&DEMO_GROUP1).unwrap();
    profile.charter = "A long group charter.\n".repeat(40);
    let mut st = opened(&mut world);
    st.show_member(crate::demo::DEMO_LOUP);
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let images = HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
    let env = Env {
        avatar_pics: &images,
        classic: true,
        now: 0.0,
        group_calls: false,
    };
    let mut frame = 0;
    let mut draw = |st: &mut GroupProfileUi, world: &World| {
        frame += 1;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 700.0))),
                time: Some(f64::from(frame) / 60.0),
                ..Default::default()
            },
            |ui| {
                ui.set_width(430.0);
                ui.set_height(600.0);
                let mut c = Ctx {
                    p: &p,
                    world,
                    images: &images,
                    emoji: &mut emoji,
                    want_names: &mut names,
                    wanted_images: &mut wanted,
                    want_groups: &mut groups,
                };
                let view = view::View::of(world, DEMO_GROUP1);
                win(st).classic(ui, &mut c, &env, &view, &mut Vec::new());
            },
        );
        output.textures_delta.clear();
        output.shapes
    };
    for _ in 0..REVEAL_FRAMES + 5 {
        draw(&mut st, &world);
    }
    assert_eq!(
        win(&mut st).reveal,
        REVEAL_FRAMES,
        "waiting for the profile must not consume the request"
    );
    world.search.groups.insert(DEMO_GROUP1, profile);
    for _ in 0..REVEAL_FRAMES + 30 {
        draw(&mut st, &world);
    }
    assert_eq!(win(&mut st).reveal, 0);
    let shapes = draw(&mut st, &world);
    let title = aurora_i18n::tr!("ui-group-profile-members-and-roles");
    let (rect, clip) = shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == title => {
                Some((widgets::ink_rect(&text.galley).translate(text.pos.to_vec2()), shape.clip_rect))
            }
            _ => None,
        })
        .expect("the requested Members header is visible after the late reply");
    assert!(
        clip.contains_rect(rect),
        "the requested header must not be clipped: {rect:?} in {clip:?}"
    );
    assert!(
        rect.top() - clip.top() < 30.0,
        "the requested section stays at the top: {rect:?} in {clip:?}"
    );
}

#[test]
fn the_classic_window_manages_members_and_administers_with_the_abilities() {
    // #3522: the classic window had no way to edit roles or settings; eject
    // and assign manage the members but are no administration abilities
    let manager = MEMBER | powers::MEMBER_EJECT | powers::ROLE_ASSIGN_MEMBER;
    // tall enough for every section: one under the fold is not painted
    let tall = egui::Vec2::new(430.0, 1200.0);
    for (abilities, manages, administers) in [(MEMBER, false, false), (manager, true, false), (u64::MAX, true, true)] {
        let mut world = world(true, abilities);
        // the sections folded: Administration with its abilities
        let mut st = opened(&mut world);
        let (shown, _) = texts_sized(&mut st, &world, true, tall);
        assert_eq!(has(&shown, "ui-group-admin-tab"), administers, "{abilities:x}: {shown:?}");
        // the members opened: managed with the abilities
        let mut st = opened(&mut world);
        st.show_member(crate::demo::DEMO_LOUP);
        let (shown, _) = texts_sized(&mut st, &world, true, tall);
        assert_eq!(has(&shown, "ui-group-admin-eject"), manages, "{abilities:x}: {shown:?}");
        // the Legacy panel's columns in the narrow window
        assert!(!manages || !has(&shown, "ui-group-profile-col-title"), "{shown:?}");
        if !administers {
            continue;
        }
        let mut st = opened(&mut world);
        st.show_admin(false);
        let (shown, _) = texts_sized(&mut st, &world, true, tall);
        {
            for key in [
                "ui-group-admin-roles",
                "ui-group-admin-identity",
                "ui-group-admin-bans",
                "ui-group-admin-new-role",
            ] {
                assert!(has(&shown, key), "{key} in {shown:?}");
            }
        }
    }
}

#[test]
fn administration_stacks_its_lists_in_a_narrow_window() {
    let ctx = egui::Context::default();
    for (width, stacked) in [(700.0, false), (400.0, true)] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::Vec2::new(width, 600.0))),
                ..Default::default()
            },
            |ui| {
                let full = ui.max_rect();
                let (list, editor) = administration::split(ui, full, 220.0, 200.0);
                assert_eq!(editor.top() > list.bottom(), stacked, "{width}: {list:?} {editor:?}");
                assert_eq!(editor.left() > list.right(), !stacked);
                assert!(full.contains_rect(list) && full.contains_rect(editor));
            },
        );
        // the fonts' atlas, which epaint asserts is taken
        output.textures_delta.clear();
    }
}

#[test]
fn joining_checks_the_group_limit_and_the_balance() {
    let mut world = world(false, 0);
    let mut st = opened(&mut world);
    let v = view::View::of(&world, DEMO_GROUP1);
    // L$ 250 with L$ 100: cannot afford
    let mut poor = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    poor.balance = Some(100);
    st.ask_join(&poor, &v, DEMO_GROUP1);
    assert!(matches!(st.confirm, Some(Confirm::CannotAfford { fee: 250, .. })));
    poor.balance = Some(1000);
    st.ask_join(&poor, &v, DEMO_GROUP1);
    assert!(matches!(st.confirm, Some(Confirm::Join { fee: 250, .. })));
}

#[test]
fn search_groups_join_confirms_without_opening_a_profile() {
    let mut world = world(false, 0);
    world.balance = Some(1000);
    let mut st = GroupProfileUi::default();
    st.join(&world, DEMO_GROUP1);
    assert!(matches!(
        st.confirm,
        Some(Confirm::Join {
            group: DEMO_GROUP1,
            fee: 250,
            ..
        })
    ));
    assert!(!st.is_shown(DEMO_GROUP1));
    let (drawn, actions) = texts(&mut st, &world, false);
    assert!(
        has(&drawn, "ui-group-profile-join-title"),
        "the confirmation remains visible without a profile"
    );
    assert!(
        !actions.iter().any(|a| matches!(a, GroupAction::Join(_))),
        "no request before confirmation"
    );
    world.balance = Some(100);
    st.join(&world, DEMO_GROUP1);
    assert!(matches!(st.confirm, Some(Confirm::CannotAfford { fee: 250, .. })));
    st.confirm = None;
    world.search.groups.get_mut(&DEMO_GROUP1).expect("profile").open_enrollment = false;
    st.join(&world, DEMO_GROUP1);
    st.join(&world, Uuid::nil());
    assert!(st.confirm.is_none(), "no join without a known open enrollment");

    world.search.groups.get_mut(&DEMO_GROUP1).expect("profile").open_enrollment = true;
    world.search.groups.get_mut(&DEMO_GROUP1).expect("profile").membership_fee = 0;
    world.balance = None;
    st.join(&world, DEMO_GROUP1);
    assert!(
        matches!(st.confirm, Some(Confirm::Join { fee: 0, .. })),
        "free enrollment needs no balance"
    );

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
    world.groups.groups.push(aurora_net::GroupMembership {
        id: crate::demo::DEMO_GROUP2,
        name: "Another group".into(),
        insignia: Uuid::nil(),
        powers: 0,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    });
    st.join(&world, DEMO_GROUP1);
    assert!(matches!(st.confirm, Some(Confirm::TooManyGroups)));
    st.confirm = None;
    world.groups.groups[0].id = DEMO_GROUP1;
    st.join(&world, DEMO_GROUP1);
    assert!(st.confirm.is_none(), "members cannot join again");
}

#[test]
fn members_are_filtered_and_sorted_online_first() {
    let world = world(true, MEMBER);
    let v = view::View::of(&world, DEMO_GROUP1);
    let names = |id: &Uuid| world.social.display_name_of(id);
    let search = |id: &Uuid, filter: &members::NameFilter| members::finds_resident(&world, id, filter);
    let all = members::rows(&v, &names, &search, "", members::Show::All, members::Sort::Status, false);
    assert_eq!(all.len(), 1248);
    let online = members::rows(&v, &names, &search, "", members::Show::Online, members::Sort::Status, false);
    assert_eq!(online.len(), 5);
    let data = v.data.expect("data");
    assert!(
        all[..5]
            .iter()
            .all(|(id, _)| data.members[id].last_seen == aurora_net::groups::LastSeen::Online)
    );
    // by title: the founder's title
    let founders = members::rows(
        &v,
        &names,
        &search,
        aurora_i18n::tr!("demo-group-founder"),
        members::Show::All,
        members::Sort::Name,
        false,
    );
    assert!(founders.iter().any(|(id, _)| *id == crate::demo::DEMO_LOUP));
    // by role
    let owners_role = data.roles.values().find(|r| r.name == "Owners").map(|r| r.id).expect("owners");
    let owners = members::rows(
        &v,
        &names,
        &search,
        "",
        members::Show::Role(owners_role),
        members::Sort::Name,
        false,
    );
    assert_eq!(owners.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [crate::demo::DEMO_LOUP]);
}

/// The name cache's record of a member whose display name says nothing of
/// their account name.
fn rename_member(world: &mut World, id: Uuid) {
    let name = aurora_net::AvatarNameData {
        id,
        username: "different.account".into(),
        display_name: "Wren ✨".into(),
        legacy_first: "Different".into(),
        legacy_last: "Account".into(),
        is_default: false,
        next_update: 0.0,
    };
    world.social.avatar_names.on_display_names(&[name], &[], None);
}

#[test]
fn a_member_is_found_by_any_of_their_names() {
    let mut world = world(true, MEMBER);
    let wren = crate::demo::DEMO_TESS;
    rename_member(&mut world, wren);
    let found = |world: &World, filter: &str| -> Vec<Uuid> {
        let v = view::View::of(world, DEMO_GROUP1);
        members::rows(
            &v,
            &|id| world.social.display_name_in(NameScope::Roster, id),
            &|id, filter| members::finds_resident(world, id, filter),
            filter,
            members::Show::All,
            members::Sort::Name,
            false,
        )
        .into_iter()
        .map(|(id, _)| id)
        .collect()
    };
    // whatever the name options show in the list
    for use_display_names in [true, false] {
        world.social.avatar_names.options.use_display_names = use_display_names;
        for filter in ["wren", "different.account", "Different Account", " DIFFERENT.ACC "] {
            assert_eq!(found(&world, filter), [wren], "{filter:?}, display names {use_display_names}");
        }
        assert!(found(&world, "nobody.here").is_empty());
    }
    // the complete name, as copied from a profile
    world.social.avatar_names.options.use_display_names = true;
    let complete = world
        .social
        .avatar_names
        .complete_in(NameScope::Roster, &wren)
        .expect("a cached name");
    assert_ne!(complete, "Wren ✨");
    assert_eq!(found(&world, &complete), [wren]);
}

#[test]
fn both_looks_find_a_member_by_the_account_name() {
    let mut world = world(true, MEMBER);
    rename_member(&mut world, crate::demo::DEMO_TESS);
    for classic in [false, true] {
        let mut st = opened(&mut world);
        win(&mut st).tab = super::Tab::Members;
        win(&mut st).members.filter = "different.account".into();
        let (shown, _) = texts(&mut st, &world, classic);
        assert!(shown.iter().any(|t| t == "Wren ✨"), "classic {classic}: {shown:?}");
        win(&mut st).members.filter = "nobody.here".into();
        let (shown, _) = texts(&mut st, &world, classic);
        assert!(!shown.iter().any(|t| t == "Wren ✨"), "classic {classic}: {shown:?}");
    }
}

#[test]
fn status_reads_online_recent_days_and_dates() {
    use aurora_net::groups::LastSeen;
    let today = (2026, 10, 14);
    assert_eq!(
        members::status_text(&LastSeen::Online, today),
        aurora_i18n::tr!("ui-group-profile-status-online")
    );
    assert_eq!(
        members::status_text(&LastSeen::Date(2026, 10, 13), today),
        aurora_i18n::tr!("ui-chat-yesterday").to_lowercase()
    );
    assert_eq!(
        members::status_text(&LastSeen::Date(2026, 10, 11), today),
        aurora_i18n::tr!("ui-group-profile-days-ago", count = 3)
    );
    assert_eq!(
        members::status_text(&LastSeen::Date(2026, 9, 12), today),
        aurora_i18n::tr!("profile-date", month = "09", day = "12", year = "2026")
    );
}

#[test]
fn invitations_skip_members_and_ask_before_making_owners() {
    let officer = MEMBER | powers::MEMBER_INVITE | powers::ROLE_ASSIGN_MEMBER_LIMITED;
    let mut world = world(true, officer);
    // the demo group's owners' role
    let owners = world
        .group_data
        .get(&DEMO_GROUP1)
        .and_then(|d| d.roles.values().find(|r| r.name == "Owners").map(|r| r.id));
    if let (Some(g), Some(o)) = (world.search.groups.get_mut(&DEMO_GROUP1), owners) {
        g.owner_role = o;
    }
    let v = view::View::of(&world, DEMO_GROUP1);
    let outsider = Uuid::from_u128(0xD0D0_0000_0000_0000_0000_0000_0000_0064);
    let mut st = invite::InviteUi::default();
    st.open(DEMO_GROUP1, vec![outsider, crate::demo::DEMO_LOUP]);
    // everyone's role: the member is left out and said so
    let w = st.invitation_mut(DEMO_GROUP1).expect("open");
    let (pairs, notice) = w.submit(&v).expect("sent");
    assert_eq!(pairs, vec![(outsider, Uuid::nil())]);
    assert_eq!(notice, Some(invite::Notice::AlreadyInGroup));

    // the owners' role waits for a yes
    st.open(DEMO_GROUP1, vec![outsider]);
    let w = st.invitation_mut(DEMO_GROUP1).expect("open again");
    assert_eq!(w.invitees, [outsider], "a sent invitation's list starts again");
    w.role = owners.expect("owners");
    assert!(w.submit(&v).is_none(), "asks first");
    assert_eq!(w.submit(&v).expect("confirmed"), (vec![(outsider, w.role)], None));

    // more than 100 at once: nothing goes
    st.open(DEMO_GROUP1, (0..101u128).map(|i| Uuid::from_u128(0xABC0_0000 + i)).collect());
    let w = st.invitation_mut(DEMO_GROUP1).expect("open again");
    w.role = Uuid::nil();
    assert_eq!(w.submit(&v), Some((Vec::new(), Some(invite::Notice::TooMany))));
}

#[test]
fn invite_shows_with_the_ability_and_call_waits_for_group_voice() {
    for (abilities, invites) in [(MEMBER, false), (MEMBER | powers::MEMBER_INVITE, true)] {
        let mut world = world(true, abilities);
        let mut st = opened(&mut world);
        // named, or their icons alone in a narrow head (#1089)
        let names = buttons(&mut st, &world);
        assert_eq!(has(&names, "ui-group-profile-invite"), invites, "{names:?}");
        assert!(has(&names, "ui-group-profile-call"), "{names:?}");
    }
}

/// Feed the demo server's answers to the commands of the group data.
fn pump(world: &mut World) {
    for _ in 0..3 {
        let mut cmds = world.group_data.take_commands();
        cmds.extend(world.take_social_commands());
        for cmd in cmds {
            for ev in crate::demo::group::reply(&cmd).unwrap_or_default() {
                world.apply(ev);
            }
        }
    }
}

#[test]
fn a_notice_opens_with_its_attachment_and_is_saved_once() {
    let mut world = world(true, MEMBER);
    let first = world
        .group_data
        .get(&DEMO_GROUP1)
        .and_then(|d| d.notices.as_ref())
        .and_then(|l| l.first().map(|n| n.id))
        .expect("notices");
    world.group_data.open_notice(DEMO_GROUP1, first);
    pump(&mut world);
    let n = world
        .group_data
        .get(&DEMO_GROUP1)
        .and_then(|d| d.notice.clone())
        .expect("notice shown");
    assert_eq!(n.id, first);
    assert_eq!(n.subject, aurora_i18n::tr!("demo-group-notice-workshop"));
    assert_eq!(n.attachment.as_ref().map(|a| a.1), Some(6));
    assert!(world.group_data.is_read(&DEMO_GROUP1, &first));
    world.save_notice_attachment(DEMO_GROUP1);
    let cmds = world.group_data.take_commands();
    assert!(
        matches!(&cmds[..], [aurora_net::NetCommand::SendImDialog { dialog: 33, .. }]),
        "{cmds:?}"
    );
    world.save_notice_attachment(DEMO_GROUP1);
    assert!(world.group_data.take_commands().is_empty(), "saved once");
}

/// A notice just sent is not opened by itself (onClickSendMessage leaves it
/// unselected) and, chosen, shows what was sent instead of waiting for a
/// grid that does not know it (#4325).
#[test]
fn a_notice_just_sent_is_not_asked_for_and_reads_as_sent() {
    let mut world = world(true, MEMBER | powers::NOTICES_SEND);
    let mut st = opened(&mut world);
    pump(&mut world);
    let real = world
        .group_data
        .get(&DEMO_GROUP1)
        .and_then(|d| d.notices.as_ref())
        .and_then(|l| l.first().map(|n| n.id))
        .expect("notices");
    world.group_data.add_sent_notice(
        DEMO_GROUP1,
        crate::world::group_data::SentNotice {
            subject: "Party".into(),
            message: "Tonight at the plaza".into(),
            from: "Ann Resident".into(),
            attachment: None,
        },
    );
    let sent = world
        .group_data
        .get(&DEMO_GROUP1)
        .and_then(|d| d.notices.as_ref())
        .and_then(|l| l.first().map(|n| n.id))
        .expect("listed first");
    assert_ne!(sent, real);
    window_of(&mut st, DEMO_GROUP1).show_tab(Tab::Notices);
    let (_, actions) = texts(&mut st, &world, false);
    let asked: Vec<Uuid> = actions
        .iter()
        .filter_map(|a| match a {
            GroupAction::OpenNotice { notice, .. } => Some(*notice),
            _ => None,
        })
        .collect();
    assert_eq!(asked, vec![real], "the grid's newest notice is read first");
    assert_eq!(window_of(&mut st, DEMO_GROUP1).notices.selected, Some(real));
    window_of(&mut st, DEMO_GROUP1).notices.selected = Some(sent);
    let (texts, _) = texts(&mut st, &world, false);
    assert!(texts.iter().any(|t| t == "Tonight at the plaza"), "{texts:?}");
    assert!(!has(&texts, "common-loading-2"), "{texts:?}");
    // Refresh: the grid's list, the row gone, its newest notice read
    world.group_data.request_notices(DEMO_GROUP1);
    pump(&mut world);
    let (_, actions) = self::texts(&mut st, &world, false);
    assert_eq!(window_of(&mut st, DEMO_GROUP1).notices.selected, Some(real));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, GroupAction::OpenNotice { notice, .. } if *notice == real))
    );
}

/// A notice being read stays chosen while the list comes back a packet at
/// a time (a Refresh): updateSelected re-selects it once the list is in.
#[test]
fn a_chosen_notice_survives_a_list_arriving_in_packets() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    pump(&mut world);
    let list = world.group_data.get(&DEMO_GROUP1).and_then(|d| d.notices.clone()).expect("notices");
    let (newest, older) = (list[0].clone(), list[2].id);
    world.group_data.open_notice(DEMO_GROUP1, older);
    pump(&mut world);
    window_of(&mut st, DEMO_GROUP1).show_tab(Tab::Notices);
    window_of(&mut st, DEMO_GROUP1).notices.selected = Some(older);
    world.group_data.request_notices(DEMO_GROUP1);
    let _ = world.group_data.take_commands();
    world.apply(NetEvent::GroupNotices {
        group: DEMO_GROUP1,
        notices: vec![newest],
    });
    let (_, actions) = texts(&mut st, &world, false);
    assert_eq!(window_of(&mut st, DEMO_GROUP1).notices.selected, Some(older));
    assert!(
        !actions.iter().any(|a| matches!(a, GroupAction::OpenNotice { .. })),
        "nothing else is read"
    );
}

#[test]
fn ejects_bans_and_role_ticks_follow_firestorm() {
    use super::admin_members::{self, Me};
    let world = world(true, MEMBER);
    let d = world.group_data.get(&DEMO_GROUP1).expect("data");
    let role = |name: &str| d.roles.values().find(|r| r.name == name).map(|r| r.id).expect("role");
    let (owners, officers, builders) = (role("Owners"), role("Officers"), role("Builders"));
    let plain = d
        .members
        .keys()
        .copied()
        .find(|m| d.member_roles.get(m).is_some_and(|r| r.iter().all(|r| r.is_nil())))
        .expect("an everyone-only member");
    let founder = crate::demo::DEMO_LOUP;
    let officer = Me {
        id: crate::demo::DEMO_TESS,
        powers: powers::MEMBER_EJECT | powers::GROUP_BAN_ACCESS | powers::ROLE_ASSIGN_MEMBER_LIMITED,
        owner_role: owners,
    };
    // an officer ejects and bans a member in no role but "everyone"
    assert_eq!(admin_members::eject_and_ban(d, &officer, &[plain]), (true, true));
    // not someone in another role, never themselves
    assert!(!admin_members::eject_and_ban(d, &officer, &[founder]).0);
    assert_eq!(admin_members::eject_and_ban(d, &officer, &[officer.id]), (false, false));
    // an owner ejects anyone but another owner
    let owner = Me {
        id: DEMO_AGENT,
        powers: u64::MAX,
        owner_role: owners,
    };
    let mut d2 = d.clone();
    d2.member_roles.entry(DEMO_AGENT).or_default().push(owners);
    assert!(admin_members::eject_and_ban(&d2, &owner, &[crate::demo::DEMO_NOVA]).0);
    assert_eq!(admin_members::eject_and_ban(&d2, &owner, &[founder]), (false, false));

    // ticks: the officer adds to the officers' role (theirs), not the owners'
    let checks = admin_members::role_checks(d, &officer, &[plain], &[]);
    let enabled = |r: Uuid| checks.iter().find(|c| c.role == r).map(|c| c.enabled);
    assert_eq!(enabled(Uuid::nil()), Some(false), "nobody leaves everyone");
    assert_eq!(enabled(officers), Some(true));
    assert_eq!(enabled(owners), Some(false));
    assert_eq!(enabled(builders), Some(false), "not one of the officer's roles");
    // a click adds, a second one cancels the change
    let mut staged = Vec::new();
    admin_members::toggle_role(d, &[plain], &mut staged, officers);
    assert_eq!(
        staged,
        vec![aurora_net::groups::RoleChange {
            role: officers,
            member: plain,
            add: true
        }]
    );
    let (some, _) = admin_members::powers_of(d, &[plain], &staged);
    assert!(some & powers::MEMBER_INVITE != 0, "an officer's abilities once saved");
    admin_members::toggle_role(d, &[plain], &mut staged, officers);
    assert!(staged.is_empty());

    // the export: a title line, then one line per member
    let csv = admin_members::export_csv("Aurora Builders", d, &|_| "Name".into());
    assert!(csv.starts_with("Group membership record for Aurora Builders"));
    assert_eq!(csv.trim_end().lines().count(), 1 + d.members.len());
}

#[test]
fn role_changes_follow_set_role_data() {
    use super::administration::{self, MAX_ROLES};
    use aurora_net::groups::role_change;
    let world = world(true, MEMBER);
    let d = world.group_data.get(&DEMO_GROUP1).expect("data");
    let owners = d.roles.values().find(|r| r.name == "Owners").map(|r| r.id).expect("owners");
    let builders = d.roles.values().find(|r| r.name == "Builders").cloned().expect("builders");
    let mut changes = std::collections::BTreeMap::new();
    // a title: a data change; the abilities too: both; back: no change
    let mut r = builders.clone();
    r.title = "Maker".into();
    administration::set_role(d, &mut changes, r.clone());
    assert_eq!(changes[&builders.id].kind, role_change::DATA);
    r.powers |= powers::MEMBER_INVITE;
    administration::set_role(d, &mut changes, r);
    assert_eq!(changes[&builders.id].kind, role_change::ALL);
    administration::set_role(d, &mut changes, builders.clone());
    assert!(changes.is_empty(), "back to the saved role");
    // a new role and its copy, up to MAX_ROLES
    let new = administration::create_role(d, &mut changes, owners, None).expect("room");
    assert_eq!(changes[&new].kind, role_change::CREATE);
    assert_eq!(changes[&new].name, "New Role");
    let copy = administration::create_role(d, &mut changes, owners, Some(&builders)).expect("room");
    assert_eq!(changes[&copy].name, "Builders(Copy)");
    while administration::create_role(d, &mut changes, owners, None).is_some() {}
    assert_eq!(administration::roles_now(d, &changes, owners).len(), MAX_ROLES);
    // an edit of a new role stays a creation; deleting it forgets it
    let mut n = administration::role_now(d, &changes, &new).expect("new");
    n.title = "T".into();
    administration::set_role(d, &mut changes, n);
    assert_eq!(changes[&new].kind, role_change::CREATE);
    assert!(administration::delete_role(d, &mut changes, owners, new));
    assert!(!changes.contains_key(&new));
    // everyone and the owners stay; another is deleted
    assert!(!administration::delete_role(d, &mut changes, owners, Uuid::nil()));
    assert!(!administration::delete_role(d, &mut changes, owners, owners));
    assert!(administration::delete_role(d, &mut changes, owners, builders.id));
    assert_eq!(changes[&builders.id].kind, role_change::DELETE);
    // the ban ability brings eject and remove-from-roles
    let p = administration::set_power(0, powers::GROUP_BAN_ACCESS.trailing_zeros(), true);
    assert!(p & powers::MEMBER_EJECT != 0 && p & powers::ROLE_REMOVE_MEMBER != 0);
}

#[test]
fn bans_by_name_skip_ourselves_the_banned_and_the_full_list() {
    let mut world = world(true, MEMBER);
    world.apply(NetEvent::GroupBanList {
        group: DEMO_GROUP1,
        bans: vec![(Uuid::from_u128(77), 0.0)],
    });
    let done = world
        .group_data
        .ban_residents(DEMO_GROUP1, vec![DEMO_AGENT, Uuid::from_u128(77), Uuid::from_u128(78)], DEMO_AGENT);
    assert!(done.myself);
    assert_eq!(done.already, vec![Uuid::from_u128(77)]);
    assert_eq!(done.banned, vec![Uuid::from_u128(78)]);
    let cmds = world.group_data.take_commands();
    assert!(cmds.iter().any(|c| matches!(
        c,
        aurora_net::NetCommand::GroupBans {
            action: Some(1),
            refresh: true,
            ..
        }
    )));
    assert!(cmds.iter().any(|c| matches!(c, aurora_net::NetCommand::EjectGroupMembers { .. })));
}

#[test]
fn the_ban_list_sorts_by_name_or_date_and_filters_on_the_name() {
    use administration::{BanSort, ban_rows};
    let id = Uuid::from_u128;
    let list = vec![
        (id(1), 1_790_000_000.0),
        (id(2), 1_770_000_000.0),
        (id(3), 1_780_000_000.0),
        (id(4), 0.0),
    ];
    let names = |i: &Uuid| {
        match i.as_u128() {
            1 => "wren Moonwalker",
            2 => "Resident 10",
            3 => "aria Nordwind",
            _ => "Resident 9",
        }
        .to_owned()
    };
    // the names the filter reads, as the name cache gives them
    let complete = |i: &Uuid, filter: &members::NameFilter| {
        let name = crate::world::names::AvatarName {
            username: if i.as_u128() == 1 { "wren.vale".into() } else { "x".into() },
            display_name: names(i),
            ..Default::default()
        };
        filter.finds_name(&name, &Default::default())
    };
    let order = |filter: &str, sort, reversed| -> Vec<u128> {
        ban_rows(&list, &names, &complete, filter, sort, reversed)
            .iter()
            .map(|(i, ..)| i.as_u128())
            .collect()
    };
    // by name, whatever the case, numbers as numbers; the server's order
    // is never kept
    assert_eq!(order("", BanSort::Name, false), vec![3, 4, 2, 1]);
    assert_eq!(order("", BanSort::Name, true), vec![1, 2, 4, 3]);
    // the latest ban first, an unknown date last
    assert_eq!(order("", BanSort::Date, false), vec![1, 3, 2, 4]);
    assert_eq!(order("", BanSort::Date, true), vec![4, 2, 3, 1]);
    // the filter is on the name, case and outer spaces ignored
    assert_eq!(order("  RESIDENT ", BanSort::Name, false), vec![4, 2]);
    assert_eq!(order("nordwind", BanSort::Date, false), vec![3]);
    assert!(order("zz", BanSort::Name, false).is_empty());
    // an account name finds its resident, whose display name differs
    assert_eq!(order("wren.vale", BanSort::Name, false), vec![1]);
}

#[test]
fn the_ban_filter_reads_the_names_whatever_the_name_options() {
    use crate::world::names::{AvatarName, NameOptions};
    let name = AvatarName {
        username: "different.account".into(),
        display_name: "Wren".into(),
        legacy_first: "Different".into(),
        legacy_last: "Account".into(),
        ..Default::default()
    };
    // the default options write the account as its legacy name in the
    // complete name, and no display name at all once display names are off
    let legacy = NameOptions::default();
    assert!(!name.complete(&legacy).contains("different.account"));
    let no_display = NameOptions {
        use_display_names: false,
        ..legacy
    };
    assert!(!name.complete(&no_display).contains("Wren"));
    let finds = |name: &AvatarName, typed: &str, o: &NameOptions| members::NameFilter::new(typed).finds_name(name, o);
    for options in [&legacy, &no_display] {
        // the filter finds all three
        for want in ["different.account", "wren", "different account", "account"] {
            assert!(finds(&name, want, options), "{want}");
        }
        // never across two names
        assert!(!finds(&name, "wren different", options));
    }
}

#[test]
fn a_filter_reads_the_resident_last_name_only_after_the_first() {
    use crate::world::names::{AvatarName, NameOptions};
    let name = AvatarName {
        username: "tesstouch".into(),
        display_name: "Tess ✨".into(),
        legacy_first: "Tesstouch".into(),
        legacy_last: "Resident".into(),
        ..Default::default()
    };
    let options = NameOptions::default();
    let finds = |typed: &str| members::NameFilter::new(typed).finds_name(&name, &options);
    for typed in ["tesstouch", "Tesstouch Resident", "touch res", "tess ✨", "Tess ✨ (tesstouch)"] {
        assert!(finds(typed), "{typed}");
    }
    // the last name of nearly every account
    for typed in ["resident", "res", "sid", "dent"] {
        assert!(!finds(typed), "{typed}");
    }
}

#[test]
fn the_ban_list_shows_its_headings_its_order_and_the_filtered_rows() {
    let mut world = world(true, u64::MAX);
    let ids = [Uuid::from_u128(71), Uuid::from_u128(72), Uuid::from_u128(73)];
    for (id, name) in ids.iter().zip(["Wren Moonwalker", "Aria Nordwind", "Juno Starlight"]) {
        world.social.names.insert(*id, name.into());
    }
    world.apply(NetEvent::GroupBanList {
        group: DEMO_GROUP1,
        bans: vec![(ids[0], 1_790_000_000.0), (ids[1], 1_770_000_000.0), (ids[2], 1_780_000_000.0)],
    });
    let mut st = opened(&mut world);
    st.show_bans();
    let (shown, _) = texts(&mut st, &world, false);
    for key in ["ui-group-admin-bans-col-resident", "ui-group-admin-bans-col-date"] {
        assert!(has(&shown, key), "{key} in {shown:?}");
    }
    let rows = |shown: &[String]| -> Vec<String> {
        shown
            .iter()
            .filter(|t| ["Wren Moonwalker", "Aria Nordwind", "Juno Starlight"].contains(&t.as_str()))
            .cloned()
            .collect()
    };
    // by name when it opens, as in Firestorm
    assert_eq!(rows(&shown), ["Aria Nordwind", "Juno Starlight", "Wren Moonwalker"]);
    // by date banned, the latest first
    win(&mut st).admin.bans_sort = administration::BanSort::Date;
    let (shown, _) = texts(&mut st, &world, false);
    assert_eq!(rows(&shown), ["Wren Moonwalker", "Juno Starlight", "Aria Nordwind"]);
    // a filter keeps its rows, and drops the ticks it hides so that Unban
    // acts only on what is shown
    win(&mut st).admin.bans_checked = ids.to_vec();
    win(&mut st).admin.bans_filter = "star".into();
    let (shown, _) = texts(&mut st, &world, false);
    assert_eq!(rows(&shown), ["Juno Starlight"]);
    assert_eq!(win(&mut st).admin.bans_checked, vec![ids[2]]);
    win(&mut st).admin.bans_filter = "nobody".into();
    let (shown, _) = texts(&mut st, &world, false);
    assert!(rows(&shown).is_empty(), "{shown:?}");
    assert!(has(&shown, "ui-group-admin-bans-none-found"), "{shown:?}");
}

/// What the "Land and L$" tab asked, answered by the demo group server.
fn answer_land(world: &mut World, actions: &[GroupAction]) {
    for a in actions {
        match a {
            GroupAction::LoadLand { group, ledger } => world.group_money.open(*group, *ledger),
            GroupAction::LandPage { group, ledger } => world.group_money.request(*group, *ledger),
            _ => {}
        }
    }
    for cmd in world.group_money.take_commands() {
        for ev in crate::demo::group::reply(&cmd).unwrap_or_default() {
            world.apply(ev);
        }
    }
}

#[test]
fn the_land_tab_shows_the_totals_the_parcels_and_this_week() {
    use aurora_net::group_money::Ledger;
    let mut world = world(true, MEMBER);
    world.apply(NetEvent::LandHoldings {
        credit: 4096,
        committed: 3584,
    });
    let mut st = opened(&mut world);
    st.show_land(Ledger::Planning);
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(has(&texts, "common-loading-2"), "{texts:?}");
    let loads = actions.iter().filter(|a| matches!(a, GroupAction::LoadLand { .. })).count();
    assert_eq!(loads, 1, "asked once when the tab shows");
    answer_land(&mut world, &actions);
    let (texts, actions) = self::texts(&mut st, &world, false);
    assert!(
        !actions.iter().any(|a| matches!(a, GroupAction::LoadLand { .. })),
        "not again while it shows"
    );
    let area = |n: i64| aurora_i18n::tr!("ui-group-profile-area", area = aurora_i18n::integer(n));
    for want in [
        area(4608),
        area(5120),
        aurora_i18n::tr!("demo-group-land-sandbox").to_owned(),
        aurora_i18n::tr!("demo-group-land-workshop").to_owned(),
        land::lindens(1250),
        land::lindens(-300),
        // our contribution (0 here) and the 512 m² we hold and give to nobody
        aurora_i18n::tr!("ui-group-land-of-max", max = aurora_i18n::integer(512)),
    ] {
        assert!(texts.iter().any(|t| t.contains(&want)), "{want} in {texts:?}");
    }
    assert!(has(&texts, "ui-group-land-money"));
    assert!(has(&texts, "ui-group-land-balance"));

    // the sales page: both packets of this week
    win(&mut st).land.ledger = Ledger::Sales;
    answer_land(
        &mut world,
        &[GroupAction::LandPage {
            group: DEMO_GROUP1,
            ledger: Ledger::Sales,
        }],
    );
    let (texts, _) = self::texts(&mut st, &world, false);
    let lune = format!("Lune {}", aurora_i18n::tr!("demo-example"));
    assert!(texts.iter().any(|t| t.contains(&lune)), "the second packet in {texts:?}");
    assert!(texts.iter().any(|t| t.contains(aurora_i18n::tr!("demo-group-notice-workshop-kit"))));
}

#[test]
fn a_guest_has_no_land_tab() {
    let mut world = world(false, 0);
    let mut st = opened(&mut world);
    st.show_land(aurora_net::group_money::Ledger::Planning);
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(!actions.iter().any(|a| matches!(a, GroupAction::LoadLand { .. })));
    assert!(!has(&texts, "ui-group-land-money"));
}

#[test]
fn the_experiences_tab_lists_what_the_group_owns() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    st.show_experiences();
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(has(&texts, "ui-group-experiences-loading"), "{texts:?}");
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, GroupAction::LoadExperiences(g) if *g == DEMO_GROUP1))
    );
    // the list, then the details of its experience
    world.experiences.request_group(DEMO_GROUP1);
    for _ in 0..2 {
        for cmd in world.experiences.take_commands() {
            for ev in crate::demo::group::reply(&cmd).unwrap_or_default() {
                world.apply(ev);
            }
        }
    }
    let (texts, actions) = self::texts(&mut st, &world, false);
    assert!(
        !actions.iter().any(|a| matches!(a, GroupAction::LoadExperiences(_))),
        "not again while it shows"
    );
    assert!(texts.iter().any(|t| t == aurora_i18n::tr!("demo-group-experience")), "{texts:?}");
    assert!(has(&texts, "ui-group-experiences-profile"));
    let scope = format!(
        "{} · {}",
        aurora_i18n::tr!("ui-group-experiences-owned"),
        aurora_i18n::tr!("ui-group-experiences-land")
    );
    assert!(texts.contains(&scope), "{texts:?}");
    // the tab's count
    assert!(texts.iter().any(|t| t == "1"));
}

#[test]
fn a_guest_has_no_experiences_tab() {
    let mut world = world(false, 0);
    let mut st = opened(&mut world);
    st.show_experiences();
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(!actions.iter().any(|a| matches!(a, GroupAction::LoadExperiences(_))));
    assert!(!has(&texts, "ui-group-experiences-loading"));
}

#[test]
fn the_creation_window_shows_the_identity_cards_and_the_fees() {
    let world = world(true, MEMBER);
    let mut st = GroupProfileUi::default();
    st.create.open(&world);
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(actions.is_empty());
    for key in [
        "ui-group-create-title",
        "ui-group-create-create",
        "ui-group-profile-charter",
        "ui-group-admin-settings",
        "ui-group-create-rating",
        "ui-group-create-rating-to-choose",
        "ui-group-create-fee-title",
        "ui-group-create-members-title",
    ] {
        assert!(has(&texts, key), "{key} in {texts:?}");
    }
    // the insignia is chosen on the header, not in a card
    assert!(!has(&texts, "ui-group-admin-insignia-change"));
}

#[test]
fn the_classic_creation_window_is_firestorm_s_panel() {
    let world = world(true, MEMBER);
    let mut st = GroupProfileUi::default();
    st.create.open(&world);
    let (texts, _) = texts(&mut st, &world, true);
    for key in [
        "ui-group-create-classic-title",
        "ui-group-create-classic-name",
        "ui-group-create-anyone-can-join",
        "ui-group-create-cost-to-join",
        "ui-group-create-select-rating",
        "ui-group-create-classic-note",
    ] {
        assert!(has(&texts, key), "{key} in {texts:?}");
    }
}

#[test]
fn create_asks_the_rating_then_sends_the_trimmed_name() {
    use create::{DemoStart, DemoThen, Draft};
    let world = world(true, MEMBER);
    let mut st = GroupProfileUi::default();
    let draft = Draft {
        name: "  Lagoon Painters ".into(),
        ..Default::default()
    };
    st.create.demo(DemoStart {
        draft: Some(draft.clone()),
        then: DemoThen::Press,
    });
    let (texts, actions) = texts(&mut st, &world, false);
    assert!(has(&texts, "ui-group-create-moderate-question"), "{texts:?}");
    assert!(actions.is_empty(), "nothing leaves before the rating");

    let mut st = GroupProfileUi::default();
    st.create.demo(DemoStart {
        draft: Some(Draft {
            rating: Some(true),
            ..draft
        }),
        then: DemoThen::Send,
    });
    let (texts, actions) = self::texts(&mut st, &world, false);
    let sent: Vec<_> = actions
        .iter()
        .filter_map(|a| match a {
            GroupAction::Create { name, info } => Some((name.clone(), info.mature_publish, info.show_in_list)),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec![("Lagoon Painters".to_owned(), true, true)], "sent once");
    assert!(has(&texts, "ui-group-create-creating"), "Create waits for the reply");
}

/// Draw the group windows with what `Ctx` needs, for the frames tests.
fn show_group(st: &mut GroupProfileUi, world: &World, ctx: &egui::Context, p: &crate::theme::Palette) {
    let images = HashMap::new();
    let pics = HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
    let env = Env {
        avatar_pics: &pics,
        classic: false,
        now: 0.0,
        group_calls: false,
    };
    let mut c = Ctx {
        p,
        world,
        images: &images,
        emoji: &mut emoji,
        want_names: &mut names,
        wanted_images: &mut wanted,
        want_groups: &mut groups,
    };
    st.show(ctx, &mut c, &env);
}

/// The invitation keeps its size with residents to invite and its role.
#[test]
fn the_invitation_keeps_its_size() {
    let world = world(true, MEMBER | powers::MEMBER_INVITE);
    crate::ui::widgets::steady_tests::assert_window_steady(
        &invite::window_id(DEMO_GROUP1),
        &[egui::Vec2::new(380.0, 460.0), egui::Vec2::new(320.0, 360.0)],
        aurora_i18n::tr!("ui-group-invite-send"),
        || {
            let mut st = GroupProfileUi::default();
            st.invite.open(DEMO_GROUP1, (1..6).map(|i| Uuid::from_u128(0x7000 + i)).collect());
            st
        },
        |st, ctx, p| show_group(st, &world, ctx, p),
    );
}

/// The group picker of "Invite to group" keeps its size.
#[test]
fn the_group_picker_keeps_its_size() {
    let world = world(true, MEMBER | powers::MEMBER_INVITE);
    crate::ui::widgets::steady_tests::assert_window_steady(
        "group_invite_choice",
        &[egui::Vec2::new(300.0, 320.0), egui::Vec2::new(240.0, 220.0)],
        aurora_i18n::tr!("common-ok"),
        || {
            let mut st = GroupProfileUi::default();
            st.invite.choose_group(vec![Uuid::from_u128(0x7001)]);
            st
        },
        |st, ctx, p| show_group(st, &world, ctx, p),
    );
}

/// "Post links in chat" is listed only where the region applies it
/// (GroupChatPostLinksEnabled), in the Chat set after "Moderate Group Chat".
#[test]
fn post_links_ability_follows_the_region() {
    let bits = |post_links| -> Vec<u32> {
        abilities::catalogue(post_links)
            .iter()
            .flat_map(|s| s.abilities.iter().map(|a| a.bit))
            .collect()
    };
    assert!(!bits(false).contains(&abilities::POST_LINKS_BIT));
    let chat: Vec<u32> = abilities::catalogue(true)
        .into_iter()
        .find(|s| s.abilities.iter().any(|a| a.bit == 37))
        .expect("the Chat set")
        .abilities
        .iter()
        .map(|a| a.bit)
        .collect();
    assert_eq!(chat, vec![16, 27, 37, abilities::POST_LINKS_BIT]);
    assert_eq!(1u64 << abilities::POST_LINKS_BIT, powers::SESSION_POST_LINKS);

    let mut world = world(true, powers::SESSION_POST_LINKS);
    assert!(!view::View::of(&world, DEMO_GROUP1).post_links);
    let handle = aurora_net::origin_to_handle(256_000, 256_000);
    world.main_region = Some(handle);
    let features = |enabled| NetEvent::SimulatorFeatures {
        handle,
        animated_object_max_tris: 0,
        voice_server_type: String::new(),
        avatar_hover_height: false,
        materials_rate: None,
        materials_max: None,
        lsl_syntax_id: Uuid::nil(),
        lua_scripts: false,
        grid_status_feed: String::new(),
        grid_status_page: String::new(),
        currency_base_uri: String::new(),
        opensim: Default::default(),
        currency_symbol: String::new(),
        export_supported: false,
        group_chat_post_links: enabled,
        game_control: false,
        max_agent_attachments: None,
    };
    world.apply(features(true));
    assert!(view::View::of(&world, DEMO_GROUP1).post_links);
    world.apply(features(false));
    assert!(!view::View::of(&world, DEMO_GROUP1).post_links);
}

/// The window of `group`.
fn window_of(st: &mut GroupProfileUi, group: Uuid) -> &mut GroupWindow {
    st.windows.iter_mut().find(|w| w.group == group).expect("its window is open")
}

#[test]
fn each_group_opens_its_own_window() {
    use crate::demo::DEMO_GROUP2;
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    win(&mut st).tab = Tab::Members;
    st.open(&mut world, DEMO_GROUP2);
    assert!(st.is_shown(DEMO_GROUP1) && st.is_shown(DEMO_GROUP2), "the first one stays open");
    assert_ne!(st.window_id(DEMO_GROUP1), st.window_id(DEMO_GROUP2));
    assert_eq!(window_of(&mut st, DEMO_GROUP2).tab, Tab::Home);
    // FSFloaterGroup::openGroupFloater: the same group raises its window,
    // as it was
    st.open(&mut world, DEMO_GROUP1);
    assert_eq!(st.windows.len(), 2);
    assert_eq!(window_of(&mut st, DEMO_GROUP1).tab, Tab::Members);
    assert!(window_of(&mut st, DEMO_GROUP1).raise);
}

#[test]
fn a_notice_draft_and_an_identity_edit_stay_with_their_group() {
    use crate::demo::DEMO_GROUP2;
    let mut world = world(true, MEMBER | powers::NOTICES_SEND);
    let mut st = opened(&mut world);
    st.show_notices(true);
    win(&mut st).notices.compose.as_mut().expect("a new notice").subject = "Tonight".into();
    st.open(&mut world, DEMO_GROUP2);
    assert!(
        window_of(&mut st, DEMO_GROUP2).notices.compose.is_none(),
        "the other group starts without it"
    );
    assert!(window_of(&mut st, DEMO_GROUP2).admin.identity.is_none());
    let draft = window_of(&mut st, DEMO_GROUP1).notices.compose.as_ref().map(|d| d.subject.clone());
    assert_eq!(draft.as_deref(), Some("Tonight"));
}

/// Another officer's change, met while the identity page is open: it shows,
/// and Save does not undo it; what the user edited stays.
#[test]
fn an_open_identity_page_follows_another_officers_change() {
    use aurora_net::groups::GroupInfo;
    let was = GroupInfo {
        charter: "Welcome".into(),
        membership_fee: 10,
        open_enrollment: true,
        ..Default::default()
    };
    let now = GroupInfo {
        charter: "Welcome back".into(),
        membership_fee: 0,
        ..was.clone()
    };
    // nothing edited: nothing to save
    let mut draft = administration::IdentityDraft::new(&was);
    draft.follow(&now);
    assert!(draft.info == now);
    // the fee and the enrollment edited: only the charter follows
    let mut draft = administration::IdentityDraft::new(&was);
    draft.info.membership_fee = 25;
    draft.info.open_enrollment = false;
    draft.follow(&now);
    let shown = |draft: &administration::IdentityDraft| {
        let info = &draft.info;
        (info.charter.clone(), info.membership_fee, info.open_enrollment)
    };
    assert_eq!(shown(&draft), ("Welcome back".into(), 25, false));
    // and stays through the next frames
    draft.follow(&now);
    assert_eq!(shown(&draft), ("Welcome back".into(), 25, false));
    // the other officer chooses the same fee, then another one: still ours
    for (membership_fee, charter) in [(25, "Hello"), (10, "Hello again")] {
        draft.follow(&GroupInfo {
            membership_fee,
            charter: charter.into(),
            ..now.clone()
        });
        assert_eq!(shown(&draft), (charter.into(), 25, false));
    }
}

/// Cancel stays there for a field kept from following the saved identity,
/// also while both are the same; the insignia picker's Cancel puts back what
/// the user had chosen before it, else the saved insignia of now.
#[test]
fn an_identity_edit_can_always_be_cancelled() {
    use aurora_net::groups::GroupInfo;
    let was = GroupInfo {
        membership_fee: 10,
        insignia: Uuid::from_u128(1),
        ..Default::default()
    };
    let now = GroupInfo {
        membership_fee: 25,
        insignia: Uuid::from_u128(2),
        ..was.clone()
    };
    let mut draft = administration::IdentityDraft::new(&was);
    assert!(!draft.edited());
    draft.info.membership_fee = 25;
    draft.info.insignia = now.insignia;
    draft.follow(&now);
    assert!(draft.info == now && draft.edited());
    // nothing chosen before the picker: the saved one, followed again
    let mut draft = administration::IdentityDraft::new(&was);
    draft.picking();
    draft.info.insignia = Uuid::from_u128(3);
    draft.follow(&now);
    draft.picking_cancelled();
    assert!(draft.info == now && !draft.edited());
    draft.follow(&was);
    assert!(draft.info == was);
    // one chosen before it: that one, still the user's
    draft.info.insignia = Uuid::from_u128(4);
    draft.picking();
    draft.info.insignia = Uuid::from_u128(5);
    draft.follow(&now);
    draft.picking_cancelled();
    assert_eq!(draft.info.insignia, Uuid::from_u128(4));
    assert!(draft.edited());
}

#[test]
fn the_group_data_keeps_the_groups_shown() {
    use crate::demo::DEMO_GROUP2;
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    st.open(&mut world, DEMO_GROUP2);
    // told as the window opens, before its first frame asks for the data
    // (LLPanelGroup::setGroupID adds the observer first)
    assert_eq!(world.group_data.observed(), &HashSet::from([DEMO_GROUP1, DEMO_GROUP2]));
    let observed = |actions: &[GroupAction]| {
        actions
            .iter()
            .filter_map(|a| match a {
                GroupAction::Observe(groups) => Some(groups.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let (_, actions) = texts(&mut st, &world, false);
    assert!(observed(&actions).is_empty(), "not told again");
    // a closed window goes, its group no longer kept
    window_of(&mut st, DEMO_GROUP2).open = false;
    let (_, actions) = texts(&mut st, &world, false);
    assert_eq!(observed(&actions), [HashSet::from([DEMO_GROUP1])]);
    assert!(!st.is_shown(DEMO_GROUP2));
    assert_eq!(st.windows.len(), 1);
}

/// #4964 review: a third copy of 10 put the cache past its 20 groups in the
/// frame its windows first asked for their data, before they were observed.
#[test]
fn a_batch_of_windows_never_evicts_its_own_groups() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    let groups: Vec<Uuid> = (1..=30u128).map(|n| Uuid::from_u128(0x4964_0000 + n)).collect();
    for g in &groups {
        st.open(&mut world, *g);
    }
    // what each window's first frame asks (`GroupAction::Load`)
    for g in &groups {
        world.group_data.open(*g, false);
    }
    for g in &groups {
        assert!(world.group_data.get(g).is_some(), "{g} kept while its window is open");
    }
}

#[test]
fn the_classic_title_names_the_group() {
    let mut world = world(true, MEMBER);
    let mut st = opened(&mut world);
    let _ = texts(&mut st, &world, true);
    let want = aurora_i18n::tr!("ui-group-profile-title-named", name = "Aurora Builders".to_owned());
    assert_eq!(win(&mut st).title.1, want);
}

/// Our groups: (id, name, powers).
fn memberships(world: &mut World, groups: &[(Uuid, &str, u64)]) {
    world.apply(NetEvent::Groups(
        groups
            .iter()
            .map(|(id, name, powers)| aurora_net::GroupMembership {
                id: *id,
                name: (*name).into(),
                insignia: Uuid::nil(),
                powers: *powers,
                accept_notices: true,
                list_in_profile: true,
                contribution: 0,
            })
            .collect(),
    ));
}

#[test]
fn a_notice_copies_to_the_other_groups_we_may_send_notices_to() {
    use crate::demo::DEMO_GROUP2;
    let send = MEMBER | powers::NOTICES_SEND;
    let readers = Uuid::from_u128(0x4788_0001);
    let zebra = Uuid::from_u128(0x4788_0002);
    let mut world = world(true, send);
    memberships(
        &mut world,
        &[
            (DEMO_GROUP1, "Aurora Builders", send),
            (zebra, "zebra club", send),
            (readers, "Readers", MEMBER),
            (DEMO_GROUP2, "Northern Wolves", send),
        ],
    );
    let targets: Vec<Uuid> = notices::copy_targets(&world, DEMO_GROUP1).into_iter().map(|t| t.id).collect();
    assert_eq!(
        targets,
        vec![DEMO_GROUP2, zebra],
        "not this group nor one without the ability, by name"
    );
    // a copy opens its windows in the menu's order, the pinned first, not
    // in id order (#4964 review)
    world.groups.favorites.insert(zebra);
    let ticked = std::collections::BTreeSet::from([DEMO_GROUP2, zebra, readers]);
    assert_eq!(notices::copy_order(&world, DEMO_GROUP1, ticked), vec![zebra, DEMO_GROUP2]);
}

#[test]
fn copying_a_draft_opens_each_group_on_it_and_replaces_a_draft_there() {
    use crate::demo::DEMO_GROUP2;
    let send = MEMBER | powers::NOTICES_SEND;
    let third = Uuid::from_u128(0x4788_0003);
    let readers = Uuid::from_u128(0x4788_0004);
    let mut world = world(true, send);
    memberships(
        &mut world,
        &[
            (DEMO_GROUP1, "Aurora Builders", send),
            (DEMO_GROUP2, "Northern Wolves", send),
            (third, "Third", send),
            (readers, "Readers", MEMBER),
        ],
    );
    let mut st = opened(&mut world);
    st.open(&mut world, DEMO_GROUP2);
    st.show_notices(true);
    window_of(&mut st, DEMO_GROUP2).notices.compose.as_mut().expect("a draft").subject = "Old".into();
    let went: std::collections::BTreeSet<Uuid> = [DEMO_GROUP1, DEMO_GROUP2, third, readers].into();
    let draft = notices::Compose {
        subject: "Live at 8".into(),
        message: "Come and dance".into(),
        copied_to: went.clone(),
        ..Default::default()
    };
    st.copy_notice(&mut world, draft, vec![DEMO_GROUP2, third, readers]);
    for group in [DEMO_GROUP2, third] {
        let w = window_of(&mut st, group);
        assert_eq!(w.tab, Tab::Notices);
        let d = w.notices.compose.as_ref().expect("the copy");
        assert_eq!((d.subject.as_str(), d.message.as_str()), ("Live at 8", "Come and dance"));
        // the next batch can be ticked from this window
        assert_eq!(d.copied_to, went);
    }
    assert!(!st.is_shown(readers), "no window for a group we may not send notices to");
    // raised one per frame in the copy's order, the last one in front
    let order: Vec<u8> = [DEMO_GROUP2, third].iter().map(|g| window_of(&mut st, *g).raise_after).collect();
    assert_eq!(order, vec![1, 2]);
    assert!(!window_of(&mut st, third).raise, "not all raised in one frame");
    assert!(
        window_of(&mut st, DEMO_GROUP1).notices.compose.is_none(),
        "the first window is left as it was"
    );
}

#[test]
fn a_copy_carries_the_attachment_only_with_copy_and_transfer() {
    use crate::world::inventory::actions::{COPY, MODIFY, TRANSFER};
    use aurora_net::inventory::InvItem;
    let mut world = world(true, MEMBER | powers::NOTICES_SEND);
    world.inventory.owner = DEMO_AGENT;
    let cases = [
        (COPY | MODIFY | TRANSFER, true),
        (COPY | TRANSFER, true),
        (MODIFY | TRANSFER, false),
        (COPY | MODIFY, false),
    ];
    for (i, (mask, kept)) in cases.into_iter().enumerate() {
        let id = Uuid::from_u128(0x4788_1000 + i as u128);
        world.inventory.add_items(vec![InvItem {
            id,
            name: "Flyer".into(),
            asset_type: 7,
            inv_type: 7,
            owner: DEMO_AGENT,
            owner_mask: mask,
            ..Default::default()
        }]);
        let draft = notices::Compose {
            subject: "Flyer".into(),
            item: Some(id),
            ..Default::default()
        };
        assert_eq!(notices::copied(&draft, &world).item, kept.then_some(id), "mask {mask:#x}");
    }
}

#[test]
fn a_copy_opens_ten_groups_at_most_once_each() {
    let send = MEMBER | powers::NOTICES_SEND;
    let mut world = world(true, send);
    // 150 groups, the most a resident can join
    let mut groups: Vec<(Uuid, String, u64)> = vec![(DEMO_GROUP1, "Aurora Builders".into(), send)];
    for i in 0..149u128 {
        let powers = if i % 3 == 0 { MEMBER } else { send };
        groups.push((Uuid::from_u128(0x4788_2000 + i), format!("Group {i:03}"), powers));
    }
    let named: Vec<(Uuid, &str, u64)> = groups.iter().map(|(id, name, p)| (*id, name.as_str(), *p)).collect();
    memberships(&mut world, &named);
    let targets = notices::copy_targets(&world, DEMO_GROUP1);
    assert_eq!(targets.len(), 99, "only the groups with the ability, not this one");
    assert!(notices::has_copy_target(&world, DEMO_GROUP1));
    let mut st = opened(&mut world);
    let mut asked: Vec<Uuid> = targets.iter().map(|t| t.id).collect();
    asked.insert(0, asked[0]);
    st.copy_notice(&mut world, notices::Compose::default(), asked);
    let copies = st.windows.iter().filter(|w| w.notices.compose.is_some()).count();
    assert_eq!(copies, notices::MAX_COPY, "the cap, and the group named twice opened once");
    assert_eq!(st.windows.len(), notices::MAX_COPY + 1);
}

#[test]
fn a_group_whose_ability_is_lost_takes_no_copy() {
    use crate::demo::DEMO_GROUP2;
    let send = MEMBER | powers::NOTICES_SEND;
    let mut world = world(true, send);
    memberships(
        &mut world,
        &[(DEMO_GROUP1, "Aurora Builders", send), (DEMO_GROUP2, "Northern Wolves", send)],
    );
    assert!(notices::may_send(&world, DEMO_GROUP2));
    // AgentGroupDataUpdate after a role change: the ability is gone
    memberships(
        &mut world,
        &[(DEMO_GROUP1, "Aurora Builders", send), (DEMO_GROUP2, "Northern Wolves", MEMBER)],
    );
    assert!(!notices::may_send(&world, DEMO_GROUP2));
    assert!(!notices::has_copy_target(&world, DEMO_GROUP1), "the button hides");
    let mut st = opened(&mut world);
    st.copy_notice(&mut world, notices::Compose::default(), vec![DEMO_GROUP2]);
    assert!(!st.is_shown(DEMO_GROUP2));
    assert!(!notices::may_send(&world, Uuid::nil()));
}

#[test]
fn pinned_groups_come_first_in_the_copy_menu_and_tick_at_once() {
    let send = MEMBER | powers::NOTICES_SEND;
    let mut world = world(true, send);
    let mut groups: Vec<(Uuid, String, u64)> = vec![(DEMO_GROUP1, "Aurora Builders".into(), send)];
    for i in 0..30u128 {
        groups.push((Uuid::from_u128(0x4788_3000 + i), format!("Group {i:02}"), send));
    }
    let named: Vec<(Uuid, &str, u64)> = groups.iter().map(|(id, name, p)| (*id, name.as_str(), *p)).collect();
    memberships(&mut world, &named);
    // FSFavoriteGroups: the pins of People's group list, here 12 of them
    let pinned: Vec<Uuid> = (0..12u128).map(|i| Uuid::from_u128(0x4788_3000 + 29 - i)).collect();
    world.groups.favorites.extend(pinned.iter().copied());
    world.groups.favorites.insert(DEMO_GROUP1);
    let targets = notices::copy_targets(&world, DEMO_GROUP1);
    assert!(targets[..12].iter().all(|t| t.pinned), "the pinned groups first");
    assert!(targets[12..].iter().all(|t| !t.pinned));
    assert_eq!(targets[0].name, "Group 18", "by name among the pinned");
    assert!(targets.iter().all(|t| t.id != DEMO_GROUP1), "never the group writing the notice");
    let mut ticked = std::collections::BTreeSet::from([targets[20].id]);
    notices::tick_pinned(&targets, &mut ticked, &std::collections::BTreeSet::new());
    assert_eq!(ticked.len(), notices::MAX_COPY, "the limit holds");
    assert!(ticked.contains(&targets[20].id), "what was ticked stays");
    assert!(targets[..9].iter().all(|t| ticked.contains(&t.id)), "the first pinned ones by name");
    // after that copy, the next click takes the pinned groups not copied to
    let mut next = std::collections::BTreeSet::new();
    notices::tick_pinned(&targets, &mut next, &ticked);
    let rest: std::collections::BTreeSet<Uuid> = targets[9..12].iter().map(|t| t.id).collect();
    assert_eq!(next, rest, "the three pinned groups left, nothing copied again");
}

#[test]
fn a_draft_remembers_the_groups_it_was_copied_to() {
    let draft = notices::Compose {
        subject: "Live".into(),
        copied_to: std::collections::BTreeSet::from([Uuid::from_u128(0x4788_4000)]),
        ..Default::default()
    };
    let world = world(true, MEMBER | powers::NOTICES_SEND);
    let copy = notices::copied(&draft, &world);
    assert_eq!(copy.copied_to, draft.copied_to, "the copy knows where the notice already went");
    // the ticks belong to a draft: a copy, like a new notice, starts with none
    assert!(copy.copy_to.is_empty());
    assert!(notices::Compose::default().copy_to.is_empty());
}
