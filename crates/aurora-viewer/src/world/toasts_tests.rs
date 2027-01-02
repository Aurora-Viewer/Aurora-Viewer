// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llimview.cpp, newview/lltoastimpanel.cpp, newview/lltoastimpanel.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Toasts of friends online / offline and of messages out of sight, and
//! their entries under the bell (`World::flush_online_notices`,
//! `World::notify_message`, `World::open_from_notification`).

use super::notifications::{Data, Kind, ToastPrefs};
use super::*;

const ME: Uuid = Uuid::from_u128(1);
const JANE: Uuid = Uuid::from_u128(2);
const TOM: Uuid = Uuid::from_u128(3);
const GROUP: Uuid = Uuid::from_u128(0x6200);

fn world() -> World {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.agent_id = ME;
    w.social.names.insert(JANE, "Jane Doe".into());
    w.social.names.insert(TOM, "Tom Smith".into());
    w.notifications.toasts = ToastPrefs::default();
    // the world is shown, past the login
    w.notifications.started = true;
    w
}

/// A message from `from` in `session`, as `on_im` / a group chat leaves it:
/// the line in the conversation, unread, and the message for the app.
fn receive(w: &mut World, session: Uuid, from: Uuid, text: &str, kind: ImKind, in_sight: bool) {
    let name = w.social.name_of(&from);
    w.session_lines(session);
    w.conversation_push(
        session,
        ChatLine {
            time: SystemTime::now(),
            from: name,
            text: text.into(),
            kind: ChatKind::Im,
            source: from,
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        },
        true,
    );
    let m = ImMessage {
        kind,
        session,
        new_session: false,
        mention: false,
    };
    w.notify_message(&m, in_sight);
}

/// A friend's online / offline line in the nearby chat: their name is a link
/// to them.
fn nearby_line_of(w: &World, who: Uuid) -> bool {
    let link = format!("secondlife:///app/agent/{who}/about");
    w.chat.iter().any(|l| l.kind == ChatKind::System && l.text.starts_with(&link))
}

fn messages(w: &World) -> Vec<(Uuid, usize, String)> {
    w.notifications
        .list
        .iter()
        .filter_map(|n| match n.data {
            Data::Message { session, count, .. } => Some((session, count, n.body.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn nearby_chat_does_not_raise_the_conversations_button_count() {
    let mut w = world();
    w.push_chat(ChatLine {
        time: SystemTime::now(),
        from: "Tom Smith".into(),
        text: "hello everyone".into(),
        kind: ChatKind::Local(aurora_net::ChatType::Normal),
        source: TOM,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    });
    // the conversation list still counts it on its nearby chat row
    assert_eq!(w.chat_unread, 1);
    assert_eq!(w.conversations_badge(), 0);
    receive(&mut w, JANE, JANE, "hi", ImKind::Private, false);
    receive(&mut w, GROUP, TOM, "meeting", ImKind::Group, false);
    assert_eq!(w.conversations_badge(), 2);
}

/// The minimized Conversations floater's outline (#293) follows the pill of
/// its button: off with unread nearby chat only, on for an IM.
#[test]
fn nearby_chat_alone_lights_neither_the_outline_nor_the_pill() {
    let mut w = world();
    w.push_chat(ChatLine {
        time: SystemTime::now(),
        from: "Tom Smith".into(),
        text: "hello everyone".into(),
        kind: ChatKind::Local(aurora_net::ChatType::Normal),
        source: TOM,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    });
    assert!(w.chat_unread > 0);
    assert_eq!(w.conversations_badge(), 0);
    assert!(!crate::ui::chat::conversations_waiting(&w));
    receive(&mut w, JANE, JANE, "hi", ImKind::Private, false);
    assert!(crate::ui::chat::conversations_waiting(&w));
}

#[test]
fn a_friend_online_is_a_toast_that_never_enters_the_bell() {
    let mut w = world();
    w.social.form_friendship(JANE);
    w.social.set_online(&[JANE], true);
    w.flush_online_notices();
    // the toast is there, waiting for the interface to show it
    let n = w
        .notifications
        .list
        .iter()
        .find(|n| n.kind == Kind::Presence)
        .expect("a presence toast");
    assert!(n.transient && n.opens());
    // but nothing is listed nor counted under the bell
    assert_eq!(w.notifications.unread(), 0);
    assert_eq!(w.notifications.listed().count(), 0);
    w.notifications.mark_all_read();
    assert_eq!(w.notifications.listed().count(), 0);
    // and no line of nearby chat by default (OnlineOfflinetoNearbyChat off)
    assert!(!nearby_line_of(&w, JANE));
    assert!(!w.chat.iter().any(|l| l.kind == ChatKind::System && l.text.contains("Jane Doe")));
    // going offline: a toast that opens nothing
    w.social.set_online(&[JANE], false);
    w.flush_online_notices();
    let off = w.notifications.list.iter().rev().find(|n| n.kind == Kind::Presence).unwrap();
    assert!(matches!(off.data, Data::Presence { online: false, .. }) && !off.opens());
    assert_eq!(w.notifications.unread(), 0);
}

#[test]
fn a_friend_online_or_offline_is_a_line_of_their_open_conversation_only() {
    let mut w = world();
    w.social.form_friendship(JANE);
    w.social.form_friendship(TOM);
    receive(&mut w, JANE, JANE, "hi", ImKind::Private, true);
    w.social.session_mut(JANE).unread = 0;
    let system = |w: &World, who: Uuid| -> Vec<String> {
        w.social
            .ims
            .iter()
            .filter(|s| s.other == who)
            .flat_map(|s| s.lines.iter())
            .filter(|l| l.kind == ChatKind::System)
            .map(|l| l.text.clone())
            .collect()
    };
    w.social.set_online(&[JANE], true);
    w.flush_online_notices();
    w.social.set_online(&[JANE], false);
    w.flush_online_notices();
    let lines = system(&w, JANE);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l.contains("Jane Doe")));
    // an announcement, not a message to read
    assert_eq!(w.social.total_unread(), 0);
    // no conversation is opened for a friend we were not talking to
    w.social.set_online(&[TOM], true);
    w.flush_online_notices();
    assert!(!w.social.has_session(&TOM));
}

#[test]
fn friends_announced_during_login_get_no_toast_but_keep_their_line() {
    let mut w = world();
    w.notifications.toasts.presence_in_chat = true;
    w.notifications.started = false;
    w.social.form_friendship(JANE);
    w.social.form_friendship(TOM);
    // the friends already online, announced while the loading screen shows
    w.social.set_online(&[JANE], true);
    w.flush_online_notices();
    assert!(!w.notifications.list.iter().any(|n| n.kind == Kind::Presence));
    assert!(nearby_line_of(&w, JANE));
    // once the world is shown, a friend logging in gets their toast
    w.notifications.started = true;
    w.social.set_online(&[TOM], true);
    w.flush_online_notices();
    let toasts: Vec<_> = w.notifications.list.iter().filter(|n| n.kind == Kind::Presence).collect();
    assert_eq!(toasts.len(), 1);
    assert!(matches!(toasts[0].data, Data::Presence { who: TOM, online: true }));
}

#[test]
fn the_nearby_chat_line_of_a_friend_follows_its_own_preference() {
    // off by default, the toast on by default: they do not depend on each other
    let d = crate::settings::Settings::default();
    assert!(d.toast_friends_online && !d.friends_online_in_chat);
    assert!(ToastPrefs::default().presence && !ToastPrefs::default().presence_in_chat);
    for (toast, in_chat) in [(true, false), (true, true), (false, true), (false, false)] {
        let mut w = world();
        w.notifications.toasts.presence = toast;
        w.notifications.toasts.presence_in_chat = in_chat;
        w.social.form_friendship(JANE);
        w.social.set_online(&[JANE], true);
        w.flush_online_notices();
        let line = nearby_line_of(&w, JANE);
        let toast_shown = w.notifications.list.iter().any(|n| n.kind == Kind::Presence);
        assert_eq!((toast_shown, line), (toast, in_chat), "toast {toast}, in chat {in_chat}");
    }
}

#[test]
fn friend_toasts_follow_the_preference_dnd_and_blocks() {
    for (pref, dnd, blocked) in [(false, false, false), (true, true, false), (true, false, true)] {
        let mut w = world();
        w.notifications.toasts.presence = pref;
        w.status.dnd = dnd;
        w.social.form_friendship(JANE);
        if blocked {
            let _ = w.block(JANE, "Jane Doe", mutes::MuteType::Agent);
        }
        w.social.set_online(&[JANE], true);
        w.flush_online_notices();
        assert!(
            !w.notifications.list.iter().any(|n| n.kind == Kind::Presence),
            "pref {pref}, dnd {dnd}, blocked {blocked}"
        );
    }
}

#[test]
fn messages_of_one_conversation_fill_one_entry_until_read() {
    let mut w = world();
    w.notifications.toasts.im_in_bell = true;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    receive(&mut w, JANE, JANE, "are you there?", ImKind::Private, false);
    receive(&mut w, TOM, TOM, "hi", ImKind::Private, false);
    let m = messages(&w);
    assert_eq!(m.len(), 2, "{m:?}");
    // the newest message of Jane, and how many came since it was read
    assert!(m.contains(&(JANE, 2, "are you there?".into())), "{m:?}");
    assert!(m.contains(&(TOM, 1, "hi".into())), "{m:?}");
    // listed and counted under the bell, unlike a friend's notice
    assert_eq!(w.notifications.unread(), 2);
    // Jane's conversation read in the Conversations window
    w.social.ims.iter_mut().find(|s| s.other == JANE).unwrap().unread = 0;
    w.acknowledge_read_messages();
    assert_eq!(messages(&w), vec![(TOM, 1, "hi".into())]);
}

/// By default a message is a toast only, as the Legacy Viewer's
/// notification well never lists IMs (#752): one card per conversation
/// still, neither listed nor counted, never in the history once read.
#[test]
fn by_default_a_message_toasts_without_staying_under_the_bell() {
    let mut w = world();
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    receive(&mut w, JANE, JANE, "are you there?", ImKind::Private, false);
    assert_eq!(messages(&w), vec![(JANE, 2, "are you there?".into())]);
    assert!(w.notifications.list.iter().all(|n| n.transient));
    assert_eq!((w.notifications.listed().count(), w.notifications.unread()), (0, 0));
    // kept under the bell, then read: the history does not keep it either
    let mut w = world();
    w.notifications.toasts.im_in_bell = true;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    assert!(w.notifications.take_departures().is_empty());
    w.social.ims.iter_mut().find(|s| s.other == JANE).unwrap().unread = 0;
    w.acknowledge_read_messages();
    assert!(messages(&w).is_empty());
    assert!(w.notifications.take_departures().is_empty());
}

#[test]
fn an_emote_toasts_with_its_sender_name_not_its_me() {
    // LLToastIMPanel: "/me waves" reads "Jane Doe waves"
    let mut w = world();
    receive(&mut w, JANE, JANE, "/me waves", ImKind::Private, false);
    assert_eq!(messages(&w), vec![(JANE, 1, "Jane Doe waves".into())]);
    let mut w = world();
    w.notifications.toasts.group_im = true;
    receive(&mut w, GROUP, TOM, "/me's late", ImKind::Group, false);
    assert_eq!(messages(&w), vec![(GROUP, 1, "Tom Smith's late".into())]);
}

#[test]
fn no_message_entry_in_sight_in_dnd_from_a_blocked_resident_or_when_turned_off() {
    // the conversation shown in the window
    let mut w = world();
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, true);
    assert!(messages(&w).is_empty());
    // do not disturb (notify_of_message)
    let mut w = world();
    w.status.dnd = true;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    assert!(messages(&w).is_empty());
    // Aurora's paused bell keeps it in "To do", silently, when messages
    // stay under it; a toast alone has nothing to show
    let mut w = world();
    w.notifications.aurora = true;
    w.notifications.toasts.im_in_bell = true;
    w.status.dnd = true;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    assert_eq!(messages(&w).len(), 1);
    w.notifications.toasts.im_in_bell = false;
    receive(&mut w, TOM, TOM, "hi", ImKind::Private, false);
    assert_eq!(messages(&w).len(), 1);
    // a blocked resident in a group chat
    let mut w = world();
    w.notifications.toasts.group_im = true;
    let _ = w.block(TOM, "Tom Smith", mutes::MuteType::Agent);
    receive(&mut w, GROUP, TOM, "spam", ImKind::Group, false);
    assert!(messages(&w).is_empty());
    // IM toasts turned off
    let mut w = world();
    w.notifications.toasts.im = false;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    assert!(messages(&w).is_empty());
}

#[test]
fn group_chats_toast_only_when_their_preference_is_on() {
    // off by default (EnableGroupChatPopups)
    let mut w = world();
    receive(&mut w, GROUP, TOM, "meeting at 9", ImKind::Group, false);
    assert!(messages(&w).is_empty());
    let mut w = world();
    w.notifications.toasts.group_im = true;
    receive(&mut w, GROUP, TOM, "meeting at 9", ImKind::Group, false);
    // the card names the sender in its text
    assert_eq!(messages(&w), vec![(GROUP, 1, "Tom Smith: meeting at 9".into())]);
    // conferences follow the IM preference
    let mut w = world();
    w.notifications.toasts.im = false;
    w.notifications.toasts.group_im = true;
    receive(&mut w, TOM, TOM, "conference", ImKind::Conference, false);
    assert!(messages(&w).is_empty());
}

#[test]
fn clicking_a_message_card_reads_its_conversation_and_focuses_its_tab() {
    let mut w = world();
    w.notifications.toasts.group_im = true;
    receive(&mut w, JANE, JANE, "hello", ImKind::Private, false);
    receive(&mut w, GROUP, TOM, "meeting at 9", ImKind::Group, false);
    for session in [GROUP, JANE] {
        let id = w
            .notifications
            .list
            .iter()
            .find(|n| matches!(n.data, Data::Message { session: s, .. } if s == session))
            .unwrap()
            .id;
        assert_eq!(w.open_from_notification(id), Some(session));
        // acknowledged: gone from the bell, the conversation read, its tab asked
        assert!(!w.notifications.list.iter().any(|n| n.id == id));
        assert_eq!(w.social.ims.iter().find(|s| s.other == session).unwrap().unread, 0);
        assert!(w.social.focus_im_to_type, "the click leaves it ready to type in");
        assert_eq!(w.social.focus_im.take(), Some(session));
    }
    assert_eq!(w.notifications.unread(), 0);
}

#[test]
fn clicking_a_friend_online_starts_an_im_and_offline_opens_nothing() {
    let mut w = world();
    let on = w.notifications.push_presence(JANE, "Jane Doe is online.", true);
    let off = w.notifications.push_presence(TOM, "Tom Smith is offline.", false);
    assert_eq!(w.open_from_notification(on), Some(JANE));
    assert!(w.social.has_session(&JANE));
    assert!(w.social.focus_im_to_type);
    assert_eq!(w.social.focus_im.take(), Some(JANE));
    assert_eq!(w.open_from_notification(off), None);
    assert!(w.social.focus_im.is_none());
}

/// A contact set with "Show notifications" brings its members' notices
/// when the global choices are off, as its own two choices say
/// (FSContactSetsNotificationToast off, ...NearbyChat on by default).
#[test]
fn a_contact_set_with_notifications_brings_its_members_notices() {
    let shown = |w: &World, who: Uuid| {
        (
            w.notifications.list.iter().any(|n| n.kind == Kind::Presence),
            nearby_line_of(w, who),
        )
    };
    for (toast, in_chat) in [(false, true), (true, true), (true, false), (false, false)] {
        let mut w = world();
        w.notifications.toasts.presence = false;
        w.notifications.toasts.presence_in_chat = false;
        w.social.form_friendship(JANE);
        w.social.form_friendship(TOM);
        w.contact_sets.add_set("Close");
        w.contact_sets.add_to_set(&[JANE], "Close", |_| true);
        w.contact_sets.set_notify("Close", true);
        w.contact_sets.set_notices_toast(toast);
        w.contact_sets.set_notices_chat(in_chat);
        // Tom is in no set: nothing
        w.social.set_online(&[TOM], true);
        w.flush_online_notices();
        assert_eq!(shown(&w, TOM), (false, false));
        w.social.set_online(&[JANE], true);
        w.flush_online_notices();
        assert_eq!(shown(&w, JANE), (toast, in_chat), "toast {toast}, in chat {in_chat}");
    }
    // a set without "Show notifications" brings nothing
    let mut w = world();
    w.notifications.toasts.presence = false;
    w.social.form_friendship(JANE);
    w.contact_sets.add_set("Quiet");
    w.contact_sets.add_to_set(&[JANE], "Quiet", |_| true);
    w.contact_sets.set_notices_toast(true);
    w.social.set_online(&[JANE], true);
    w.flush_online_notices();
    assert_eq!(shown(&w, JANE), (false, false));
}

#[test]
fn a_friend_online_or_offline_is_told_to_the_system_as_presence() {
    let mut w = world();
    w.social.form_friendship(JANE);
    w.social.set_online(&[JANE], true);
    w.flush_online_notices();
    w.social.set_online(&[JANE], false);
    w.flush_online_notices();
    let causes: Vec<_> = w.attention.iter().filter(|a| a.notice.is_some()).map(|a| a.cause).collect();
    assert_eq!(causes, [attention::Cause::Presence(true), attention::Cause::Presence(false)]);
}

#[test]
fn an_offer_is_told_to_the_system_as_one_and_an_alert_notice_or_answer_as_a_notice() {
    use super::notifications::im as d;
    use attention::Cause::{Message, Offer};
    let cases = [
        (d::LURE_USER, Offer),
        (d::GODLIKE_LURE_USER, Offer),
        (d::TELEPORT_REQUEST, Offer),
        (d::FRIENDSHIP_OFFERED, Offer),
        (d::INVENTORY_OFFERED, Offer),
        (d::TASK_INVENTORY_OFFERED, Offer),
        (d::GROUP_INVITATION, Offer),
        (d::FRIENDSHIP_ACCEPTED, Message),
        (d::INVENTORY_ACCEPTED, Message),
        (d::INVENTORY_DECLINED, Message),
        (d::GROUP_NOTICE, Message),
        (d::MESSAGEBOX, Message),
        (d::FROM_TASK_AS_ALERT, Message),
        (d::GOTO_URL, Message),
    ];
    for (dialog, cause) in cases {
        let mut w = world();
        let group = matches!(dialog, d::GROUP_NOTICE | d::GROUP_INVITATION);
        w.apply(NetEvent::InstantMessage(InstantMessage {
            from_agent_id: if group { GROUP } else { JANE },
            from_name: "Jane Doe".into(),
            to_agent_id: ME,
            dialog,
            session_id: Uuid::from_u128(0x7A20),
            message: "Subject|Text".into(),
            offline: false,
            from_group: group,
            // an invitation shows only with its invite_bucket_t
            binary_bucket: if dialog == d::GROUP_INVITATION { vec![0; 20] } else { vec![7] },
            timestamp: 0,
        }));
        let causes: Vec<_> = w.attention.iter().map(|a| a.cause).collect();
        assert_eq!(causes, [cause], "dialog {dialog}");
    }
}

/// The radio played for days, its songs changed, stopped and started again:
/// every other notice is where it was, in "To do" as in the history, one
/// that reads like a song included (#7765).
#[test]
fn songs_leave_every_other_notice_alone() {
    let mut w = world();
    // read: in the history
    let read = ["Group notice", "Lune paid you L$50", "Low Tide - Lanterns"];
    for body in read {
        w.notifications.push(Kind::Info, "Notice", body, Data::None);
    }
    w.record_notification_history();
    w.notifications.read_all();
    w.record_notification_history();
    // waiting: in "To do"
    w.notifications.push(Kind::Info, "Notice", "Kite Season - Open Skies", Data::None);
    w.notifications
        .push(Kind::Url, "Page", "A page", Data::Url("https://example.com".into()));
    let offer = Data::RlvaQuery {
        from: Uuid::from_u128(0x7A21),
        exceptions: false,
    };
    w.notifications.push(Kind::Friendship, "Jane Doe", "An offer", offer);
    let waiting = |w: &World| {
        w.notifications
            .listed()
            .filter(|n| !matches!(n.data, Data::Song))
            .map(|n| (n.id, n.body.clone(), n.read))
            .collect::<Vec<_>>()
    };
    let past = |w: &World| {
        w.notification_history
            .entries()
            .filter(|e| !e.song)
            .map(|e| e.body.clone())
            .collect::<Vec<_>>()
    };
    let before = (waiting(&w), past(&w), w.notifications.unread());
    assert_eq!((before.0.len(), before.1.len(), before.2), (3, 3, 3));
    for i in 0..700 {
        let song = match i % 3 {
            0 => "Low Tide - Lanterns".to_owned(),
            1 => "Kite Season - Open Skies".to_owned(),
            _ => format!("Song {i}"),
        };
        // half the time within one frame, half with the music stopped between
        w.play_song(&song);
        if i % 2 == 0 {
            w.record_notification_history();
            w.notifications.end_song();
            w.record_notification_history();
            w.play_song(&song);
        }
        assert_eq!((waiting(&w), past(&w), w.notifications.unread()), before, "after {i} songs");
    }
}

/// The music stopped and started over and over leaves one entry in the
/// history, none while the song plays; the song that comes back after
/// another one keeps both (#7765).
#[test]
fn a_song_stopped_and_started_again_is_in_the_history_once() {
    let mut w = world();
    let past = |w: &World| w.notification_history.entries().map(|e| e.body.clone()).collect::<Vec<_>>();
    let now = |w: &World| w.notifications.listed().map(|n| n.body.clone()).collect::<Vec<_>>();
    for _ in 0..5 {
        w.play_song("Low Tide - Lanterns");
        w.record_notification_history();
        assert_eq!((now(&w), past(&w)), (vec!["Low Tide - Lanterns".to_owned()], vec![]));
        w.notifications.end_song();
        w.record_notification_history();
        assert_eq!((now(&w), past(&w)), (vec![], vec!["Low Tide - Lanterns".to_owned()]));
    }
    // both started before the next look, then the first song comes back
    for song in ["Low Tide - Lanterns", "Kite Season - Open Skies", "Low Tide - Lanterns"] {
        w.play_song(song);
    }
    w.record_notification_history();
    assert_eq!(now(&w), vec!["Low Tide - Lanterns".to_owned()]);
    assert_eq!(
        past(&w),
        vec!["Kite Season - Open Skies".to_owned(), "Low Tide - Lanterns".to_owned()]
    );
    w.notifications.end_song();
    w.record_notification_history();
    assert_eq!(
        past(&w),
        vec![
            "Low Tide - Lanterns".to_owned(),
            "Kite Season - Open Skies".to_owned(),
            "Low Tide - Lanterns".to_owned()
        ]
    );
}

/// A station that falls silent takes its song out of "To do" (#7765). The
/// same song heard again is back there without a second announcement, and
/// leaves no entry of its own; one the user closed stays closed.
#[test]
fn a_song_leaves_to_do_while_its_station_is_silent() {
    let mut w = world();
    let song = "Low Tide - Lanterns";
    let past = |w: &World| w.notification_history.entries().map(|e| e.body.clone()).collect::<Vec<_>>();
    let now = |w: &World| w.notifications.listed().map(|n| (n.body.clone(), n.quiet)).collect::<Vec<_>>();
    w.play_song(song);
    w.record_notification_history();
    for _ in 0..3 {
        // the app says it again at each frame of the silence, and of the song
        for _ in 0..2 {
            w.notifications.pause_song();
            w.record_notification_history();
            assert_eq!((now(&w), past(&w)), (vec![], vec![song.to_owned()]));
        }
        for _ in 0..2 {
            w.resume_song();
            w.record_notification_history();
            assert_eq!((now(&w), past(&w)), (vec![(song.to_owned(), true)], vec![]));
        }
    }
    // closed by the user: the next silence does not bring it back
    w.notifications.clear_all();
    w.record_notification_history();
    w.notifications.pause_song();
    w.resume_song();
    assert!(now(&w).is_empty());
    // another station, or the music stopped, during the silence
    w.play_song(song);
    w.notifications.pause_song();
    w.notifications.end_song();
    w.resume_song();
    assert!(now(&w).is_empty());
}
