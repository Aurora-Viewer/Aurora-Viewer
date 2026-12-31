use super::*;
use crate::world::notifications::Kind;
use uuid::Uuid;

#[test]
fn teleport_history_hides_old_destinations_and_actions_under_showloc() {
    use crate::world::notification_history::{Entry, Follow, Look, Outcome};
    let original = Entry {
        time: 0,
        look: Look::Teleport,
        title: "Tess offers a teleport".into(),
        body: "Test Destination (12, 34, 56)".into(),
        name_links: Vec::new(),
        outcome: Outcome::Declined,
        follow: Follow::Place("secondlife://Test%20Destination/12/34/56".into()),
        named: false,
        room: None,
    };
    let mut shown = original.clone();
    hide_teleport_history_location(&mut shown, false);
    assert_eq!(shown, original);
    hide_teleport_history_location(&mut shown, true);
    assert_eq!(shown.body, aurora_i18n::tr!("rlva-hidden-generic"));
    assert_eq!(shown.follow, Follow::None);
    assert!(!shown.body.contains("Test Destination"));
    // Filtering the displayed copy leaves normal history available again
    // when the restriction is lifted.
    assert!(original.body.contains("Test Destination"));
    shown.follow = Follow::Restore;
    hide_teleport_history_location(&mut shown, true);
    assert_eq!(shown.follow, Follow::None);
    shown.follow = Follow::Conversation(Uuid::from_u128(1));
    hide_teleport_history_location(&mut shown, true);
    assert_eq!(shown.follow, Follow::Conversation(Uuid::from_u128(1)));
}

fn info(list: &mut Notifications, title: &str) -> u64 {
    list.push(Kind::Info, title, "", Data::None)
}

fn at(now: f64) -> Moment {
    Moment { now, ..Moment::default() }
}

/// A new card unrolls (not counted yet), runs out, folds into the bell and
/// only then raises the count, with a bounce.
#[test]
fn a_card_unrolls_then_folds_into_the_bell() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let id = info(&mut list, "Lune paid you L$50");
    assert!(update(&list, &mut c, at(0.0), 30.0));
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), vec![id]);
    assert_eq!(bell_count(&list, &c), 0);
    // still out a moment before its time
    update(&list, &mut c, at(SHOW_INFO - 0.1), 30.0);
    assert!(c.peek[0].folding.is_none());
    // runs out: folds
    update(&list, &mut c, at(SHOW_INFO + 0.01), 30.0);
    assert!(c.peek[0].folding.is_some());
    // folded in: counted, the bell bounced and rang
    let t = SHOW_INFO + 0.02 + FOLD;
    update(&list, &mut c, at(t), 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(bell_count(&list, &c), 1);
    assert_eq!(c.bump_at, Some(t));
    assert_eq!(c.ring_at, Some(t));
}

/// The region restart's card (show_toast="false") waits under the bell
/// without unrolling, and the bell counts it at once.
#[test]
fn a_quiet_card_never_unrolls() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let id = list.push(Kind::Alert, "Region restart", "", Data::RegionRestart);
    if let Some(n) = list.list.iter_mut().find(|n| n.id == id) {
        n.quiet = true;
    }
    update(&list, &mut c, at(0.0), 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(bell_count(&list, &c), 1);
}

/// Hovering the panel stops the time; an offer waiting for an answer stays
/// longer than information.
#[test]
fn hovering_pauses_and_answers_stay_longer() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    list.push(
        Kind::Teleport,
        "Tess offers a teleport",
        "",
        Data::Lure {
            from: Uuid::from_u128(1),
            invite: 1,
            change_rating: false,
        },
    );
    update(&list, &mut c, at(0.0), 30.0);
    assert_eq!(c.peek[0].total, SHOW_ANSWER);
    let hovered = |now| Moment {
        now,
        hovered: true,
        ..Moment::default()
    };
    update(&list, &mut c, hovered(5.0), 30.0);
    update(&list, &mut c, hovered(60.0), 30.0);
    assert_eq!(c.peek[0].left, SHOW_ANSWER);
    assert!(c.peek[0].folding.is_none());
    update(&list, &mut c, at(61.0), 30.0);
    assert_eq!(c.peek[0].left, SHOW_ANSWER - 1.0);
}

/// #7166: the pause of ray tracing names other programs and up to two
/// settings, too long for the seconds of a short card, with a setting to
/// open or none.
#[test]
fn the_pause_of_ray_tracing_stays_out_long_enough_to_be_read() {
    use crate::room_setting::RoomSetting;
    for setting in [Some(RoomSetting::RenderScale), None] {
        let mut list = Notifications::default();
        let mut c = CenterUi::default();
        let paused = list.push(Kind::Alert, "Ray tracing is paused", "", Data::GraphicsRoom(setting));
        let back = info(&mut list, "Ray tracing is back");
        let out = |c: &CenterUi, id| c.peek.iter().any(|p| p.id == id && p.folding.is_none());
        update(&list, &mut c, at(0.0), 30.0);
        assert!(out(&c, paused) && out(&c, back));
        update(&list, &mut c, at(24.9), 30.0);
        assert!(out(&c, paused) && !out(&c, back), "{setting:?}");
        update(&list, &mut c, at(25.1), 30.0);
        assert!(!out(&c, paused), "{setting:?}");
    }
}

/// Five at once: the newest three are shown, two wait behind "+ 2 more".
#[test]
fn a_burst_shows_three_and_counts_the_rest() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let ids: Vec<u64> = (0..5).map(|i| info(&mut list, &format!("n{i}"))).collect();
    update(&list, &mut c, at(0.0), 30.0);
    let (shown, behind) = visible(&c);
    assert_eq!(shown.iter().map(|p| p.id).collect::<Vec<_>>(), ids[2..].to_vec());
    assert_eq!(behind, 2);
}

/// Do not disturb pauses the bell: nothing unrolls nor rings, the count
/// still grows (with its bounce).
#[test]
fn do_not_disturb_pauses_the_bell() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    info(&mut list, "A group notice");
    let m = Moment {
        now: 1.0,
        dnd: true,
        ..Moment::default()
    };
    update(&list, &mut c, m, 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(bell_count(&list, &c), 1);
    assert_eq!(c.bump_at, Some(1.0));
    assert_eq!(c.ring_at, None);
    // mouselook or the photo's full frame: the same
    let mut c = CenterUi::default();
    let m = Moment {
        now: 1.0,
        hidden: true,
        ..Moment::default()
    };
    update(&list, &mut c, m, 30.0);
    assert!(c.peek.is_empty());
}

/// A friend online is never in the center: no card, no count.
#[test]
fn a_friend_online_never_enters_the_center() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let id = list.push_presence(Uuid::from_u128(2), "Orion is online.", true);
    update(&list, &mut c, at(0.0), 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(bell_count(&list, &c), 0);
    // its own small toast, gone after a few seconds
    assert_eq!(
        c.presence,
        vec![presence::Toast {
            id,
            arrived: 0.0,
            shown: Some(0.0)
        }]
    );
    update(&list, &mut c, at(PRESENCE + 1.0), 30.0);
    assert!(c.presence.is_empty());
}

/// At the top right a friend's toast waits while a card is rolled out
/// under the bell, and shows once it has folded in, if it waited less than
/// `PRESENCE`; the other places do not wait.
#[test]
fn at_the_top_right_a_friend_waits_for_the_cards_to_fold() {
    let under_bell = |now| Moment {
        now,
        under_bell: true,
        ..Moment::default()
    };
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    info(&mut list, "Lune paid you L$50");
    update(&list, &mut c, under_bell(0.0), 30.0);
    let late = list.push_presence(Uuid::from_u128(2), "Orion is online.", true);
    update(&list, &mut c, under_bell(2.0), 30.0);
    let early = list.push_presence(Uuid::from_u128(3), "Lune is online.", true);
    update(&list, &mut c, under_bell(5.0), 30.0);
    assert_eq!(c.presence.len(), 2);
    assert!(c.presence.iter().all(|t| t.shown.is_none()), "{:?}", c.presence);
    // the first one waited too long: dropped before the card folds
    update(&list, &mut c, under_bell(2.0 + PRESENCE + 0.1), 30.0);
    assert_eq!(c.presence.iter().map(|t| t.id).collect::<Vec<_>>(), vec![early]);
    // the card folds in: the other one shows
    update(&list, &mut c, under_bell(SHOW_INFO + 0.01), 30.0);
    assert!(c.presence[0].shown.is_none(), "still folding");
    let free = SHOW_INFO + 0.01 + FOLD + 0.01;
    update(&list, &mut c, under_bell(free), 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(c.presence[0].shown, Some(free));
    assert!(!c.presence.iter().any(|t| t.id == late));
    // never in the bell's list nor its count
    assert_eq!(bell_count(&list, &c), 1);
    // elsewhere it shows at once, the card out or not
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    info(&mut list, "Lune paid you L$50");
    list.push_presence(Uuid::from_u128(2), "Orion is online.", true);
    update(&list, &mut c, at(0.0), 30.0);
    assert_eq!(c.peek.len(), 1);
    assert_eq!(c.presence[0].shown, Some(0.0));
}

/// At the top right a friend's toast waits while the bell's list is open,
/// shows when it closes within `PRESENCE`, and is dropped after that; one
/// shown when the list opens leaves.
#[test]
fn at_the_top_right_a_friend_waits_for_the_list_to_close() {
    let m = |now, open| Moment {
        now,
        open,
        under_bell: true,
        ..Moment::default()
    };
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let shown = list.push_presence(Uuid::from_u128(2), "Orion is online.", true);
    update(&list, &mut c, m(0.0, false), 30.0);
    assert_eq!(c.presence[0].shown, Some(0.0));
    update(&list, &mut c, m(0.5, true), 30.0);
    assert!(!c.presence.iter().any(|t| t.id == shown), "under the open list");
    let id = list.push_presence(Uuid::from_u128(3), "Lune is online.", true);
    update(&list, &mut c, m(1.0, true), 30.0);
    update(&list, &mut c, m(2.0, false), 30.0);
    assert_eq!(
        c.presence.iter().map(|t| (t.id, t.shown)).collect::<Vec<_>>(),
        vec![(id, Some(2.0))]
    );
    let id = list.push_presence(Uuid::from_u128(4), "Tess is online.", true);
    update(&list, &mut c, m(10.0, true), 30.0);
    update(&list, &mut c, m(10.0 + PRESENCE + 0.1, false), 30.0);
    assert!(!c.presence.iter().any(|t| t.id == id), "waited too long");
}

/// An answered card folds away at once and is not counted.
#[test]
fn an_answered_card_folds_away() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let id = info(&mut list, "n");
    update(&list, &mut c, at(0.0), 30.0);
    list.list.retain(|n| n.id != id);
    update(&list, &mut c, at(0.5), 30.0);
    assert!(c.peek[0].folding.is_some());
    update(&list, &mut c, at(0.5 + FOLD), 30.0);
    assert!(c.peek.is_empty());
    assert_eq!(bell_count(&list, &c), 0);
}

#[test]
fn days_are_named_today_and_yesterday() {
    let now = 1_780_000_000;
    assert_eq!(day_label(now, now), aurora_i18n::tr!("ui-chat-today"));
    assert_eq!(day_label(now - 86_400, now), aurora_i18n::tr!("ui-chat-yesterday"));
    assert!(day_label(now - 5 * 86_400, now).chars().any(|c| c.is_ascii_digit()));
}

/// A script menu stays rolled out until answered, without time running;
/// it keeps its place among the three shown, the other cards go behind
/// "+ N more" first.
#[test]
fn a_script_menu_stays_out_until_answered() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let menu = list.push(
        Kind::Script,
        "Fountain",
        "Pick a colour",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(9),
            object_name: "Fountain".into(),
            own_object: false,
            channel: -5,
            buttons: vec!["Violet".into()],
        },
    );
    let others: Vec<u64> = (0..4).map(|i| info(&mut list, &format!("n{i}"))).collect();
    update(&list, &mut c, at(0.0), 30.0);
    let (shown, behind) = visible(&c);
    assert_eq!(shown.iter().map(|p| p.id).collect::<Vec<_>>(), vec![menu, others[2], others[3]]);
    assert_eq!(behind, 2);
    // long after the others folded in, the menu is still out
    update(&list, &mut c, at(SHOW_ANSWER * 3.0), 30.0);
    update(&list, &mut c, at(SHOW_ANSWER * 3.0 + FOLD + 0.1), 30.0);
    assert_eq!(c.peek.iter().map(|p| (p.id, p.folding)).collect::<Vec<_>>(), vec![(menu, None)]);
    // answered: it folds away
    list.list.retain(|n| n.id != menu);
    update(&list, &mut c, at(SHOW_ANSWER * 4.0), 30.0);
    assert!(c.peek[0].folding.is_some());
}

/// In do not disturb a script menu still rolls out and stays (#491), the
/// other cards wait in the bell.
#[test]
fn do_not_disturb_rolls_out_only_script_menus() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let early = info(&mut list, "before");
    update(&list, &mut c, at(0.0), 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), vec![early]);
    info(&mut list, "Lune paid you L$50");
    let menu = list.push(
        Kind::Script,
        "Fountain",
        "Pick a colour",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(9),
            object_name: "Fountain".into(),
            own_object: false,
            channel: -5,
            buttons: vec!["Violet".into()],
        },
    );
    update(&list, &mut c, Moment { dnd: true, ..at(0.1) }, 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), vec![menu]);
}

/// "Mark all read" empties the bell's count: the information leaves, a
/// script menu and an offer stay in "To do", read.
#[test]
fn mark_all_read_clears_the_count_and_keeps_what_waits() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    info(&mut list, "Lune paid you L$50");
    let menu = list.push(
        Kind::Script,
        "Fountain",
        "Pick a colour",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(9),
            object_name: "Fountain".into(),
            own_object: false,
            channel: -5,
            buttons: vec!["Violet".into()],
        },
    );
    let offer = list.push(
        Kind::Group,
        "Join Aurora Builders?",
        "",
        Data::Group {
            group: Uuid::from_u128(7),
            tx: Uuid::from_u128(8),
            offline: false,
            fee: 0,
            confirming: false,
        },
    );
    update(&list, &mut c, at(0.0), 30.0);
    // the list is open: no card out, everything counted
    update(&list, &mut c, Moment { open: true, ..at(0.1) }, 30.0);
    assert_eq!(bell_count(&list, &c), 3);
    list.read_all();
    assert_eq!(list.listed().map(|n| n.id).collect::<Vec<_>>(), vec![menu, offer]);
    assert!(list.list.iter().all(|n| n.read));
    assert_eq!(bell_count(&list, &c), 0);
}

/// The windows a scripted object sends besides llDialog: llTextBox,
/// llRequestPermissions, llLoadURL and an object's llGiveInventory.
pub(crate) fn scripted_windows(list: &mut Notifications) -> Vec<u64> {
    let object = Uuid::from_u128(9);
    vec![
        list.push(
            Kind::Script,
            "Sign",
            "Your name?",
            Data::TextBox {
                sender: ([127, 0, 0, 1], 13000).into(),
                object,
                channel: -6,
            },
        ),
        list.push(
            Kind::Permissions,
            "Dance ball",
            "Animate your avatar",
            Data::Permissions {
                task: object,
                item: Uuid::from_u128(10),
                questions: 0x10,
                region: 1,
                experience: None,
                caution: None,
            },
        ),
        list.push(Kind::Url, "Kiosk", "Our shop", Data::Url("https://example.invalid/".into())),
        list.push(
            Kind::Inventory,
            "Gift dispenser",
            "A notecard",
            Data::Inventory {
                from: Uuid::from_u128(11),
                tx: Uuid::from_u128(12),
                asset_type: 7,
                object: Uuid::nil(),
                task: true,
                task_offer: None,
            },
        ),
    ]
}

/// Every window of a scripted object stays rolled out until answered, not
/// only llDialog: no time runs, the information arriving after it does not
/// push it away, and it is back once the list closes, the view clears or
/// do not disturb ends, even read in the list meanwhile.
#[test]
fn every_scripted_window_stays_out_until_answered() {
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let windows = scripted_windows(&mut list);
    for i in 0..4 {
        info(&mut list, &format!("n{i}"));
    }
    update(&list, &mut c, at(0.0), 30.0);
    let pinned = |c: &CenterUi| {
        c.peek
            .iter()
            .filter(|p| p.pinned && p.folding.is_none())
            .map(|p| p.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(pinned(&c), windows);
    // the newest three shown, the fourth waits behind "+ N more", the
    // information after them too
    let (shown, _) = visible(&c);
    assert_eq!(shown.iter().map(|p| p.id).collect::<Vec<_>>(), windows[1..].to_vec());
    // long after: still out
    update(&list, &mut c, at(SHOW_ANSWER * 5.0), 30.0);
    update(&list, &mut c, at(SHOW_ANSWER * 5.0 + FOLD + 0.1), 30.0);
    assert_eq!(pinned(&c), windows);
    assert_eq!(c.peek.len(), windows.len());
    // the list opened (everything read), then closed: back out
    update(&list, &mut c, Moment { open: true, ..at(100.0) }, 30.0);
    assert!(c.peek.is_empty());
    list.read_all();
    update(&list, &mut c, at(100.1), 30.0);
    assert_eq!(pinned(&c), windows);
    // the photo's full frame, then back
    update(&list, &mut c, Moment { hidden: true, ..at(101.0) }, 30.0);
    assert!(c.peek.is_empty());
    update(&list, &mut c, at(101.1), 30.0);
    assert_eq!(pinned(&c), windows);
    // do not disturb keeps all but the text box in, until it ends
    update(&list, &mut c, Moment { dnd: true, ..at(102.0) }, 30.0);
    assert_eq!(pinned(&c), vec![windows[0]]);
    update(&list, &mut c, at(102.1), 30.0);
    assert_eq!(pinned(&c), windows);
    // answered: it folds away and stays away
    list.list.retain(|n| n.id != windows[1]);
    update(&list, &mut c, at(103.0), 30.0);
    update(&list, &mut c, at(103.0 + FOLD + 0.1), 30.0);
    assert_eq!(pinned(&c), vec![windows[0], windows[2], windows[3]]);
}

/// A scripted window that arrives while the list is open or in the photo's
/// full frame comes out once they end.
#[test]
fn a_scripted_window_kept_in_comes_out_afterwards() {
    for kept in [Moment { open: true, ..at(0.0) }, Moment { hidden: true, ..at(0.0) }] {
        let mut list = Notifications::default();
        let mut c = CenterUi::default();
        let windows = scripted_windows(&mut list);
        update(&list, &mut c, kept, 30.0);
        assert!(c.peek.is_empty());
        update(&list, &mut c, at(0.1), 30.0);
        assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), windows);
    }
}

#[test]
fn notification_list_closes_only_after_becoming_empty() {
    use super::super::notifications::list_emptied;

    assert!(list_emptied(true, false, Tab::ToDo));
    assert!(!list_emptied(true, true, Tab::ToDo));
    assert!(!list_emptied(false, false, Tab::ToDo));
    assert!(!list_emptied(false, true, Tab::ToDo));
    assert!(!list_emptied(true, false, Tab::History));
}

/// #4363: in mouselook what a scripted object waits an answer to stays
/// rolled out, the permission question included, and one arriving then
/// unrolls there and then (Alt frees the mouse to answer it); the
/// information cards go, new ones wait under the bell.
#[test]
fn mouselook_keeps_only_the_scripted_windows_out() {
    let mouselook = |now| Moment {
        hidden: true,
        scripts_in_view: true,
        ..at(now)
    };
    let mut list = Notifications::default();
    let mut c = CenterUi::default();
    let early = info(&mut list, "Lune paid you L$50");
    update(&list, &mut c, at(0.0), 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), vec![early]);
    // entering mouselook: the information goes, the windows arriving come
    // out
    let windows = scripted_windows(&mut list);
    let later = info(&mut list, "Orion paid you L$10");
    update(&list, &mut c, mouselook(1.0), 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), windows);
    assert!(c.peek.iter().all(|p| p.pinned));
    // long after: still out, the information never unrolled
    update(&list, &mut c, mouselook(SHOW_ANSWER * 5.0), 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), windows);
    assert!(!c.peek.iter().any(|p| p.id == later));
    // do not disturb on top: only the script menu (the text box) stays
    update(
        &list,
        &mut c,
        Moment {
            dnd: true,
            ..mouselook(SHOW_ANSWER * 5.0 + 1.0)
        },
        30.0,
    );
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), vec![windows[0]]);
    // the photo's full frame: nothing
    update(
        &list,
        &mut c,
        Moment {
            hidden: true,
            ..at(SHOW_ANSWER * 6.0)
        },
        30.0,
    );
    assert!(c.peek.is_empty());
    // back in mouselook: all of them out again
    update(&list, &mut c, mouselook(SHOW_ANSWER * 6.0 + 0.1), 30.0);
    assert_eq!(c.peek.iter().map(|p| p.id).collect::<Vec<_>>(), windows);
}

/// #4363: the cards unroll under the bell the bars drew, or under the top
/// right corner while none was drawn (a session started in mouselook).
#[test]
fn the_cards_have_an_anchor_before_the_bell_is_drawn() {
    use egui::{Pos2, Rect, Vec2};
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    let bell = Rect::from_min_size(Pos2::new(900.0, 10.0), Vec2::splat(28.0));
    assert_eq!(bell_anchor(Some(bell), screen), bell);
    let corner = bell_anchor(None, screen);
    assert!(screen.contains_rect(corner));
    assert_eq!(corner.right(), 1272.0);
    assert_eq!(corner.top(), 8.0);
    assert!(corner.bottom() < 60.0, "{corner:?}");
}

#[test]
fn the_center_widens_to_the_left_up_to_the_screen_and_never_narrows() {
    let screen = Rangef::new(0.0, 1920.0);
    let base = Rangef::new(1500.0, 1860.0);
    // the default (0), a narrower or a non-finite wish: the column itself
    for wanted in [0.0, -5.0, 200.0, 360.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(widened(base, wanted, screen, 6.0), base, "{wanted}");
    }
    // wider: its right edge stays under the bell
    assert_eq!(widened(base, 520.0, screen, 6.0), Rangef::new(1340.0, 1860.0));
    // wider than the screen: the screen less its insets
    assert_eq!(widened(base, 5000.0, screen, 6.0), Rangef::new(6.0, 1914.0));
    // the bell near the left side: out of room there, it grows to the right
    let left = Rangef::new(10.0, 370.0);
    assert_eq!(widened(left, 500.0, screen, 6.0), Rangef::new(6.0, 506.0));
    // a window narrower than the column keeps the column
    assert_eq!(widened(base, 900.0, Rangef::new(1400.0, 1700.0), 6.0), base);
}

#[test]
fn a_drag_of_the_grip_widens_and_back_to_the_default_saves_zero() {
    // to the left widens, to the right narrows
    assert_eq!(dragged_width(360.0, -40.0, 360.0), 400.0);
    assert_eq!(dragged_width(500.0, 60.0, 360.0), 440.0);
    // back to the default width or past it: the default again (0), which
    // follows the islands if they change
    assert_eq!(dragged_width(400.0, 40.0, 360.0), 0.0);
    assert_eq!(dragged_width(400.0, 90.0, 360.0), 0.0);
    assert_eq!(dragged_width(400.0, f32::NAN, 360.0), 0.0);
    assert_eq!(dragged_width(f32::INFINITY, -1.0, 360.0), 0.0);
}

#[test]
fn a_broken_saved_center_width_comes_back_to_the_default() {
    for bad in [f32::NAN, f32::INFINITY, -20.0] {
        let s = crate::settings::Settings {
            notification_width: bad,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.notification_width, 0.0, "{bad}");
    }
    let s = crate::settings::Settings {
        notification_width: 540.0,
        ..Default::default()
    }
    .sanitized();
    assert_eq!(s.notification_width, 540.0);
}

#[test]
fn only_dialogs_and_text_boxes_become_floaters() {
    let mut list = Notifications::default();
    let scripted = scripted_windows(&mut list);
    let dialog = list.push(
        Kind::Script,
        "Menu",
        "Choose a button",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(99),
            object_name: "Menu".into(),
            own_object: false,
            channel: -7,
            buttons: vec!["Continue".into()],
        },
    );
    let floated: Vec<u64> = list.list.iter().filter(|n| floats_script_dialog(n, false)).map(|n| n.id).collect();
    assert_eq!(floated, vec![scripted[0], dialog]);
    assert!(list.list.iter().all(|n| !floats_script_dialog(n, true)));
}

#[test]
fn script_dialog_floater_moves_and_collapses_without_answering() {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut frames = super::super::widgets::elide_tests::Frames::new();
    theme.apply(&frames.ctx, 1.0);
    let ctx = frames.ctx.clone();
    let icons = Icons::default();
    let pics = std::collections::HashMap::new();
    let images = std::collections::HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let mut list = Notifications::default();
    let id = list.push(
        Kind::Script,
        "Menu",
        "Choose a button",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(99),
            object_name: "Menu".into(),
            own_object: false,
            channel: -7,
            buttons: vec!["Continue".into()],
        },
    );
    let mut nui = NotifUi::default();
    update(&list, &mut nui.center, at(0.0), 30.0);
    let key = format!("script_dialog_{id}");
    let window = egui::Id::unique(key.as_str());
    let mut frame = |events| {
        let mut answers = Vec::new();
        frames.run(events, |ui| {
            let mut env = ToastEnv {
                pics: &pics,
                images: &images,
                emoji: &mut emoji,
                hidden: false,
                scripts_in_view: false,
                message_seconds: 30.0,
                tip_seconds: 10.0,
                restart: None,
                presence_at: Default::default(),
                classic_bars: false,
                toast_gap: crate::settings::TOAST_GAP,
            };
            show_script_dialogs(
                ui.ctx(),
                &p,
                &icons,
                &world,
                &mut list,
                &mut nui,
                &mut env,
                Rect::from_min_size(egui::pos2(906.0, 200.0), egui::vec2(30.0, 30.0)),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(900.0, 700.0)),
                360.0,
                &mut answers,
            );
        });
        assert!(answers.is_empty(), "Moving or collapsing must not answer a script");
        ctx.memory(|m| m.area_rect(window).expect("script dialog window"))
    };
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let placement_pending = || ctx.data_mut(|d| d.get_temp::<bool>(window.with("initial_place"))).unwrap();
    // A dialog can arrive while a different part of the viewer is being
    // dragged. Its estimated position is corrected when the button is released.
    let outside = egui::pos2(10.0, 10.0);
    frame(vec![egui::Event::PointerMoved(outside), press(outside, true)]);
    assert!(placement_pending());
    frame(vec![]);
    assert!(placement_pending(), "held pointer must not discard measured placement");
    frame(vec![press(outside, false)]);
    assert!(!placement_pending());
    for _ in 0..8 {
        frame(vec![]);
    }
    let before = frame(vec![]);
    assert!((before.right() - 900.0).abs() < 2.0, "actual right edge: {before:?}");
    let minimize = || {
        ctx.read_response(egui::Id::unique(("script_dialog_minimize", id)))
            .unwrap()
            .rect
            .center()
    };
    let from = before.min + egui::vec2(20.0, 20.0);
    // Move inward from the right boundary of the permitted workspace.
    let delta = egui::vec2(-80.0, 60.0);
    frame(vec![egui::Event::PointerMoved(from)]);
    // Exercise a drag while the one-shot placement is still pending.
    ctx.data_mut(|d| d.insert_temp(window.with("initial_place"), true));
    frame(vec![press(from, true)]);
    frame(vec![egui::Event::PointerMoved(from + delta)]);
    assert!(!placement_pending(), "dragging the dialog cancels measured placement");
    frame(vec![press(from + delta, false)]);
    let moved = frame(vec![]);
    assert!((moved.min - before.min - delta).length() < 2.0, "{before:?} -> {moved:?}");
    assert!((moved.width() - before.width()).abs() < 2.0);
    for _ in 0..40 {
        frame(vec![]);
    }
    let pos = minimize();
    frame(vec![egui::Event::PointerMoved(pos)]);
    frame(vec![press(pos, true)]);
    frame(vec![press(pos, false)]);
    let collapsed = frame(vec![]);
    assert!(ctx.data_mut(|d| d.get_temp::<bool>(window.with("minimized"))).unwrap());
    assert!(collapsed.height() < moved.height());
    for _ in 0..40 {
        frame(vec![]);
    }
    let pos = minimize();
    frame(vec![egui::Event::PointerMoved(pos)]);
    frame(vec![press(pos, true)]);
    frame(vec![press(pos, false)]);
    let restored = frame(vec![]);
    assert!(!ctx.data_mut(|d| d.get_temp::<bool>(window.with("minimized"))).unwrap());
    assert!((restored.min - moved.min).length() < 2.0);
    assert!((restored.height() - moved.height()).abs() < 2.0);
    assert!((restored.width() - moved.width()).abs() < 2.0);
    let edge = egui::pos2(restored.right() - 2.0, restored.center().y);
    frame(vec![egui::Event::PointerMoved(edge)]);
    frame(vec![press(edge, true)]);
    frame(vec![egui::Event::PointerMoved(edge + egui::vec2(60.0, 0.0))]);
    frame(vec![press(edge + egui::vec2(60.0, 0.0), false)]);
    let after_edge = frame(vec![]);
    assert!((after_edge.width() - restored.width()).abs() < 2.0, "edge drag must not resize");
}

#[test]
fn script_dialog_width_grows_for_text_and_respects_the_screen() {
    let mut frames = super::super::widgets::elide_tests::Frames::new();
    frames.run(vec![], |ui| {
        let ctx = ui.ctx();
        let short = script_dialog_auto_width(ctx, 360.0, "Choose", 1000.0);
        let medium = script_dialog_auto_width(ctx, 360.0, &"W".repeat(36), 1000.0);
        let long = script_dialog_auto_width(ctx, 360.0, &"W".repeat(300), 1000.0);
        assert_eq!(short, 360.0);
        assert!(medium > short && medium <= long);
        assert_eq!(long, 560.0);
        assert_eq!(script_dialog_auto_width(ctx, 360.0, &"W".repeat(300), 420.0), 420.0);
        assert_eq!(script_dialog_auto_width(ctx, 360.0, "Choose", 200.0), 200.0);
    });
}
#[test]
fn script_dialog_body_makes_room_for_all_four_response_rows() {
    let data = Data::Dialog {
        sender: ([127, 0, 0, 1], 13000).into(),
        object: Uuid::from_u128(99),
        object_name: "Menu".into(),
        own_object: false,
        channel: -7,
        buttons: vec!["Choice".into(); 12],
    };
    assert_eq!(script_dialog_body_limit(&data, 900.0), 300.0);
    let limit = script_dialog_body_limit(&data, 260.0);
    assert!(limit < 100.0);
    assert!(48.0 + script_dialog_controls_height(&data) + limit <= 260.0);
    assert_eq!(script_dialog_body_limit(&data, 140.0), 1.0);
}

#[test]
fn script_menu_scroll_viewport_stays_stable_below_its_natural_height() {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut frames = super::super::widgets::elide_tests::Frames::new();
    theme.apply(&frames.ctx, 1.0);
    let ctx = frames.ctx.clone();
    let icons = Icons::default();
    let pics = std::collections::HashMap::new();
    let images = std::collections::HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let mut list = Notifications::default();
    let id = list.push(
        Kind::Script,
        "A long title with no body wraps across several rows. ".repeat(12),
        "",
        Data::Dialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(99),
            object_name: "Menu".into(),
            own_object: false,
            channel: -7,
            buttons: vec!["Choice".into(); 12],
        },
    );
    let mut nui = NotifUi::default();
    update(&list, &mut nui.center, at(0.0), 30.0);
    let window = egui::Id::unique(format!("script_dialog_{id}"));
    let mut frame = |height| {
        let room = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, height));
        let mut estimate = 0.0;
        let mut answers = Vec::new();
        frames.run(vec![], |ui| {
            estimate = script_dialog_initial_height(ui.ctx(), &list.list[0], 360.0);
            let mut env = ToastEnv {
                pics: &pics,
                images: &images,
                emoji: &mut emoji,
                hidden: false,
                scripts_in_view: false,
                message_seconds: 30.0,
                tip_seconds: 10.0,
                restart: None,
                presence_at: Default::default(),
                classic_bars: false,
                toast_gap: crate::settings::TOAST_GAP,
            };
            show_script_dialogs(
                ui.ctx(),
                &p,
                &icons,
                &world,
                &mut list,
                &mut nui,
                &mut env,
                Rect::from_min_size(egui::pos2(906.0, 200.0), egui::vec2(30.0, 30.0)),
                room,
                360.0,
                &mut answers,
            );
        });
        assert!(answers.is_empty(), "Resizing must not answer a script");
        let measured = ctx.memory(|m| m.area_rect(window).expect("script menu window")).height();
        (estimate, measured)
    };
    for _ in 0..8 {
        frame(700.0);
    }
    let (estimate, natural) = frame(700.0);
    // The title wraps when there is no body; the initial estimate counts
    // only the body and controls. Exercise the gap that used to oscillate.
    assert!(
        estimate + 8.0 < natural && natural < 700.0,
        "estimate: {estimate}, natural: {natural}"
    );
    let short = (estimate + natural) / 2.0;
    for _ in 0..8 {
        frame(short);
    }
    for _ in 0..12 {
        let (_, measured) = frame(short);
        assert!((measured - short).abs() < 2.0, "unstable short room: {short}, measured: {measured}");
    }
    for _ in 0..8 {
        frame(700.0);
    }
    let (_, grown) = frame(700.0);
    assert!(
        (grown - natural).abs() < 2.0,
        "height must recover: {natural} -> {short} -> {grown}"
    );
}

#[test]
fn text_box_scroll_viewport_grows_again_with_the_work_area() {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut frames = super::super::widgets::elide_tests::Frames::new();
    theme.apply(&frames.ctx, 1.0);
    let ctx = frames.ctx.clone();
    let icons = Icons::default();
    let pics = std::collections::HashMap::new();
    let images = std::collections::HashMap::new();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let mut list = Notifications::default();
    let id = list.push(
        Kind::Script,
        "Input",
        "A prompt\n".repeat(48),
        Data::TextBox {
            sender: ([127, 0, 0, 1], 13000).into(),
            object: Uuid::from_u128(99),
            channel: -7,
        },
    );
    let mut nui = NotifUi::default();
    update(&list, &mut nui.center, at(0.0), 30.0);
    let window = egui::Id::unique(format!("script_dialog_{id}"));
    let mut settled = |height| {
        let room = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, height));
        for _ in 0..8 {
            let mut answers = Vec::new();
            frames.run(vec![], |ui| {
                let mut env = ToastEnv {
                    pics: &pics,
                    images: &images,
                    emoji: &mut emoji,
                    hidden: false,
                    scripts_in_view: false,
                    message_seconds: 30.0,
                    tip_seconds: 10.0,
                    restart: None,
                    presence_at: Default::default(),
                    classic_bars: false,
                    toast_gap: crate::settings::TOAST_GAP,
                };
                show_script_dialogs(
                    ui.ctx(),
                    &p,
                    &icons,
                    &world,
                    &mut list,
                    &mut nui,
                    &mut env,
                    Rect::from_min_size(egui::pos2(906.0, 200.0), egui::vec2(30.0, 30.0)),
                    room,
                    360.0,
                    &mut answers,
                );
            });
            assert!(answers.is_empty(), "Resizing must not answer a script");
        }
        ctx.memory(|m| m.area_rect(window).expect("text-box window")).height()
    };
    let before = settled(600.0);
    assert!(before > 350.0 && before <= 602.0, "initial height: {before}");
    let short = settled(260.0);
    assert!(short <= 262.0, "height in the short room: {short}");
    let grown = settled(600.0);
    assert!(
        (grown - before).abs() < 2.0,
        "height must recover after room growth: {before} -> {short} -> {grown}"
    );
}

#[test]
fn new_script_dialog_stays_inside_toolbar_free_room_from_every_edge() {
    let room = Rect::from_min_max(egui::pos2(48.0, 68.0), egui::pos2(1388.0, 850.0));
    let size = egui::vec2(360.0, 220.0);
    let make = |center| Rect::from_center_size(center, egui::vec2(32.0, 32.0));
    for center in [
        egui::pos2(25.0, 45.0),
        egui::pos2(700.0, 45.0),
        egui::pos2(1410.0, 45.0),
        egui::pos2(25.0, 400.0),
        egui::pos2(1410.0, 400.0),
        egui::pos2(25.0, 870.0),
        egui::pos2(700.0, 870.0),
        egui::pos2(1410.0, 870.0),
    ] {
        let bell = make(center);
        let p = script_dialog_position(room, bell, size, &[]);
        let rect = Rect::from_min_size(p - egui::vec2(size.x, 0.0), size);
        assert!(room.contains_rect(rect), "{center:?} -> {rect:?}");
        if center.x < room.left() {
            assert_eq!(rect.left(), room.left());
        }
        if center.x > room.right() {
            assert_eq!(rect.right(), room.right());
        }
        if center.y < room.top() {
            assert_eq!(rect.top(), room.top());
        }
        if center.y > room.bottom() {
            assert_eq!(rect.bottom(), room.bottom());
        }
    }
}

#[test]
fn new_script_dialog_chooses_nearest_free_space_without_moving_old_windows() {
    let room = Rect::from_min_max(egui::pos2(48.0, 68.0), egui::pos2(1388.0, 850.0));
    let size = egui::vec2(360.0, 220.0);
    for center in [egui::pos2(25.0, 45.0), egui::pos2(1410.0, 870.0), egui::pos2(700.0, 45.0)] {
        let bell = Rect::from_center_size(center, egui::vec2(32.0, 32.0));
        let mut occupied = Vec::new();
        for _ in 0..3 {
            let p = script_dialog_position(room, bell, size, &occupied);
            let rect = Rect::from_min_size(p - egui::vec2(size.x, 0.0), size);
            assert!(room.contains_rect(rect), "{rect:?}");
            assert!(
                occupied.iter().all(|other| !rect.intersects(*other)),
                "{rect:?} overlaps {occupied:?}"
            );
            occupied.push(rect);
        }
        // A previously moved window is an obstacle at its real position.
        let moved = occupied[0].translate(egui::vec2(150.0, 120.0));
        let p = script_dialog_position(room, bell, size, &[moved]);
        let rect = Rect::from_min_size(p - egui::vec2(size.x, 0.0), size);
        assert!(!rect.intersects(moved));
    }
}

#[test]
fn new_script_dialog_without_bell_uses_top_right_work_area() {
    let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
    let room = Rect::from_min_max(egui::pos2(48.0, 68.0), egui::pos2(1388.0, 850.0));
    let bell = bell_anchor(None, screen);
    assert_eq!(script_dialog_position(room, bell, egui::vec2(360.0, 220.0), &[]), room.right_top());
}
