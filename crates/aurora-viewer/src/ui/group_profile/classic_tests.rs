// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llpanelgroup.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llgroupactions.cpp, newview/llpanelgrouproles.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @setgroup greying, @startim
//     checks)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Tests of the classic window's parts shared with the Aurora look: the
//! member list everyone gets, Call, Leave, and the active group's switch.

use super::tests::{MEMBER, has, opened, win, world};
use super::*;
use crate::demo::DEMO_GROUP1;
use crate::ui::context::{self, CtxAction};
use aurora_net::groups::powers;
use egui::{Event, PointerButton, Pos2, Rect, Shape};

/// What a frame of the classic window showed and asked.
#[derive(Default)]
struct Shown {
    /// The texts, with their place and what they are clipped to.
    texts: Vec<(String, Rect, Rect)>,
    /// The faces as large as a switch.
    switches: Vec<Rect>,
    actions: Vec<GroupAction>,
    asked: Vec<CtxAction>,
}

impl Shown {
    fn names(&self) -> Vec<String> {
        self.texts.iter().map(|t| t.0.clone()).collect()
    }

    fn has(&self, key: &'static str) -> bool {
        has(&self.names(), key)
    }

    /// Where a text is (a heading too, in capitals), all of it in view.
    fn at(&self, key: &'static str) -> Rect {
        let want = aurora_i18n::text(key);
        let (_, rect, clip) = self
            .texts
            .iter()
            .find(|t| t.0 == *want || t.0 == want.to_uppercase())
            .unwrap_or_else(|| panic!("{key} in {:?}", self.names()));
        assert!(clip.expand(0.5).contains_rect(*rect), "{key} is clipped: {rect:?} in {clip:?}");
        *rect
    }

    /// The switch on the row of a text.
    fn switch(&self, key: &'static str) -> Pos2 {
        let y = self.at(key).center().y;
        let row = self.switches.iter().find(|r| (r.center().y - y).abs() < 6.0);
        row.unwrap_or_else(|| panic!("the switch of {key} in {:?}", self.switches)).center()
    }
}

/// The classic window in its frame at a size, frame after frame.
struct Window {
    ctx: egui::Context,
    st: GroupProfileUi,
    time: f64,
}

impl Window {
    fn new(world: &mut World, size: Vec2) -> Window {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut st = opened(world);
        widgets::place_floater(&ctx, &win(&mut st).win_id, Pos2::new(40.0, 40.0), size);
        Window { ctx, st, time: 0.0 }
    }

    /// The window as it shows after its first frames.
    fn settled(world: &mut World, size: Vec2) -> (Window, Shown) {
        let mut w = Window::new(world, size);
        for _ in 0..5 {
            w.frame(world, Vec::new());
        }
        let shown = w.frame(world, Vec::new());
        (w, shown)
    }

    /// Where the window is on the screen.
    fn rect(&mut self) -> Rect {
        let id = egui::Id::unique(win(&mut self.st).win_id.as_str());
        self.ctx.memory(|m| m.area_rect(id)).expect("the window is shown")
    }

    /// The window with its members section unfolded and scrolled to.
    fn members(world: &mut World, size: Vec2) -> (Window, Shown) {
        let mut w = Window::new(world, size);
        w.st.show_member(crate::demo::DEMO_LOUP);
        for _ in 0..REVEAL_FRAMES + 5 {
            w.frame(world, Vec::new());
        }
        let shown = w.frame(world, Vec::new());
        (w, shown)
    }

    fn frame(&mut self, world: &World, events: Vec<Event>) -> Shown {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let p = crate::theme::Theme::default().palette();
        let pics = HashMap::new();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
        let env = Env {
            avatar_pics: &pics,
            classic: true,
            now: self.time,
            group_calls: world.calls.voice_enabled,
        };
        let mut shown = Shown::default();
        let st = &mut self.st;
        let mut output = self.ctx.run_ui(input, |ui| {
            let mut c = Ctx {
                p: &p,
                world,
                images: &pics,
                emoji: &mut emoji,
                want_names: &mut names,
                wanted_images: &mut wanted,
                want_groups: &mut groups,
            };
            shown.actions = st.show(ui.ctx(), &mut c, &env);
        });
        output.textures_delta.clear();
        for s in &output.shapes {
            collect(&s.shape, s.clip_rect, &mut shown);
        }
        shown.asked = context::take_requests(&self.ctx);
        shown
    }

    /// A click, and what it asked.
    fn click(&mut self, world: &World, at: Pos2) -> Shown {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(world, vec![Event::PointerMoved(at)]);
        self.frame(world, vec![button(true)]);
        self.frame(world, vec![button(false)])
    }
}

fn collect(shape: &Shape, clip: Rect, out: &mut Shown) {
    match shape {
        Shape::Text(t) => {
            let ink = widgets::ink_rect(&t.galley).translate(t.pos.to_vec2());
            out.texts.push((t.galley.text().to_owned(), ink, clip));
        }
        Shape::Rect(r) if (r.rect.size() - widgets::SWITCH_SIZE).length() < 1.0 => out.switches.push(r.rect),
        Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, out)),
        _ => {}
    }
}

/// The size the window opens at, its smallest width, and one tall enough to
/// show the whole general pane.
const DEFAULT: Vec2 = Vec2::new(430.0, 640.0);
const NARROW: Vec2 = Vec2::new(320.0, 640.0);
const TALL: Vec2 = Vec2::new(430.0, 960.0);
const SCREEN: Vec2 = Vec2::new(1280.0, 1100.0);

fn setgroup(world: &mut World) {
    world.rlva_configure(true);
    world.rlva_console_input("@setgroup=n");
    assert!(!world.rlva_can_change_group(), "@setgroup holds");
}

/// LLPanelGroupMembersSubTab is one list for all: an ordinary member had
/// names, titles and statuses only, with no filter, order or button.
#[test]
fn everyone_gets_the_full_member_list() {
    let officer = MEMBER | powers::MEMBER_INVITE | powers::MEMBER_EJECT | powers::ROLE_ASSIGN_MEMBER;
    for (member, abilities, manages) in [(false, 0, false), (true, MEMBER, false), (true, officer, true)] {
        let mut world = world(member, abilities);
        let (mut w, shown) = Window::members(&mut world, DEFAULT);
        for key in ["common-all", "ui-group-profile-online-filter", "ui-group-profile-by-role"] {
            shown.at(key);
        }
        // the managers keep their columns, the others have the title
        assert_eq!(shown.has("ui-group-profile-col-title"), !manages, "{:?}", shown.names());
        assert_eq!(shown.has("ui-group-profile-col-donation"), manages);
        for key in ["ui-group-profile-invite", "ui-group-admin-eject"] {
            assert_eq!(shown.has(key), manages, "{key} needs its ability");
        }
        assert!(!shown.has("ui-group-admin-ban"), "banning needs its own ability");

        // a heading sorts the list, a pill filters it
        let heading = shown.at("ui-group-profile-col-member").center();
        w.click(&world, heading);
        assert_eq!(win(&mut w.st).members.sort, members::Sort::Name);
        let online = shown.at("ui-group-profile-online-filter").center();
        w.click(&world, online);
        assert_eq!(win(&mut w.st).members.show, members::Show::Online);
    }
}

/// An ordinary member's list has the window's height, as it had before: the
/// cards about a member come after it.
#[test]
fn the_members_list_has_the_height_of_the_window() {
    let mut world = world(true, MEMBER);
    let data = world.group_data.groups.get_mut(&DEMO_GROUP1).expect("the group's data");
    data.members = (0..40)
        .map(|i| aurora_net::groups::GroupMember {
            id: Uuid::from_u128(0x9000 + i),
            contribution: 0,
            powers: 0,
            title: format!("Rank {i:02}"),
            last_seen: aurora_net::groups::LastSeen::Date(2026, 10, 20),
            is_owner: false,
        })
        .map(|m| (m.id, m))
        .collect();
    for size in [DEFAULT, NARROW] {
        let (_, shown) = Window::members(&mut world, size);
        let rows = shown
            .texts
            .iter()
            .filter(|(t, rect, clip)| t.starts_with("Rank ") && clip.contains_rect(*rect))
            .count();
        assert!(rows >= 10, "{size:?}: {rows} rows in view");
    }
}

/// At its smallest width, nothing of the list or of the buttons is cut and
/// the headings stay apart.
#[test]
fn the_classic_window_holds_at_its_smallest_width() {
    let mut world = world(true, MEMBER);
    let (mut w, shown) = Window::members(&mut world, NARROW);
    // no wider than asked, but for the outline it has at any size
    let outline = Window::members(&mut world, DEFAULT).0.rect().width() - DEFAULT.x;
    assert_eq!(w.rect().width(), NARROW.x + outline, "the body does not widen the window");
    for key in ["common-all", "ui-group-profile-online-filter", "ui-group-profile-by-role"] {
        shown.at(key);
    }
    let member = shown.at("ui-group-profile-col-member");
    let title = shown.at("ui-group-profile-col-title");
    let status = shown
        .texts
        .iter()
        .find(|t| t.0 == aurora_i18n::text("ui-group-profile-col-status").to_uppercase())
        .expect("the status heading")
        .1;
    assert!(
        member.right() < title.left() && title.right() < status.left(),
        "{member:?} {title:?} {status:?}"
    );
    assert!(status.right() <= w.rect().right(), "{status:?}");

    let (_, shown) = Window::settled(&mut world, NARROW);
    for key in [
        "search-refresh",
        "search-group-chat",
        "ui-group-profile-call",
        "ui-group-profile-leave",
    ] {
        shown.at(key);
    }
}

/// Call and Leave are the members' (`LLPanelGroup::setGroupID`, `update`),
/// Join the others'.
#[test]
fn a_member_calls_and_leaves_from_the_classic_window() {
    let mut guest = self::world(false, 0);
    let (_, shown) = Window::settled(&mut guest, TALL);
    shown.at("search-group-join");
    for key in ["ui-group-profile-call", "ui-group-profile-leave", "ui-group-profile-active"] {
        assert!(!shown.has(key), "{key} is for members");
    }

    let mut world = self::world(true, MEMBER);
    let (mut w, shown) = Window::settled(&mut world, TALL);
    assert!(!shown.has("search-group-join"), "no join for a member");
    let call = shown.at("ui-group-profile-call").center();
    let leave = shown.at("ui-group-profile-leave").center();

    // Call waits for voice, and says so
    assert!(!world.calls.voice_enabled);
    w.frame(&world, vec![Event::PointerMoved(call)]);
    let tip = (0..90).any(|_| w.frame(&world, Vec::new()).has("ui-call-voice-off"));
    assert!(tip, "the greyed Call says why");
    assert!(w.click(&world, call).asked.is_empty());
    world.calls.voice_enabled = true;
    let asked = w.click(&world, call).asked;
    assert!(matches!(asked[..], [CtxAction::Call(DEMO_GROUP1)]), "{asked:?}");

    let asked = w.click(&world, leave).asked;
    assert!(matches!(asked[..], [CtxAction::LeaveGroup(DEMO_GROUP1)]), "{asked:?}");

    // RLVa @setgroup keeps the active group only
    setgroup(&mut world);
    let asked = w.click(&world, leave).asked;
    assert!(matches!(asked[..], [CtxAction::LeaveGroup(DEMO_GROUP1)]), "{asked:?}");
    world.groups.active = DEMO_GROUP1;
    let asked = w.click(&world, leave).asked;
    assert!(asked.is_empty(), "@setgroup: {asked:?}");
}

/// RLVa @startim refuses the call where it starts, with its notice.
#[test]
fn startim_refuses_the_group_call() {
    let mut world = world(true, MEMBER);
    world.calls.voice_enabled = true;
    world.rlva_configure(true);
    world.rlva_console_input("@startim=n");
    world.start_call(DEMO_GROUP1);
    assert!(world.calls.active.is_none(), "@startim holds");
    world.rlva_console_input("@startim=y");
    world.start_call(DEMO_GROUP1);
    assert!(world.calls.active.is_some());
}

#[test]
fn the_classic_window_shows_and_sets_the_active_group() {
    let mut world = world(true, MEMBER);
    let (mut w, shown) = Window::settled(&mut world, TALL);
    let switch = shown.switch("ui-group-profile-active");
    let activated = |shown: Shown| {
        shown.actions.into_iter().find_map(|a| match a {
            GroupAction::Activate(id) => Some(id),
            _ => None,
        })
    };
    assert_eq!(activated(w.click(&world, switch)), Some(DEMO_GROUP1));
    world.groups.active = DEMO_GROUP1;
    assert_eq!(activated(w.click(&world, switch)), Some(Uuid::nil()), "none");

    setgroup(&mut world);
    assert_eq!(activated(w.click(&world, switch)), None, "@setgroup holds it");
    world.groups.active = Uuid::nil();
    assert_eq!(activated(w.click(&world, switch)), None);
}

/// The groups tab of "Search" keeps its own buttons, a member's too.
#[test]
fn the_search_pane_has_no_call_and_no_leave() {
    let world = world(true, MEMBER);
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let images = HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut shown = Shown::default();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, TALL)),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let mut c = Ctx {
            p: &p,
            world: &world,
            images: &images,
            emoji: &mut emoji,
            want_names: &mut names,
            wanted_images: &mut wanted,
            want_groups: &mut groups,
        };
        super::super::search::group_details(ui, &mut c, DEMO_GROUP1, "Aurora Builders", false, &mut Vec::new());
    });
    output.textures_delta.clear();
    for s in &output.shapes {
        collect(&s.shape, s.clip_rect, &mut shown);
    }
    for key in ["search-refresh", "search-group-chat", "search-group-join", "search-show-profile"] {
        shown.at(key);
    }
    for key in ["ui-group-profile-call", "ui-group-profile-leave"] {
        assert!(!shown.has(key), "{key}");
    }
}
