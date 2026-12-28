// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llcallingcard.cpp, newview/llimprocessing.cpp,
//   newview/llimprocessing.h, newview/llinspectremoteobject.cpp,
//   newview/llinspectremoteobject.h, newview/llviewermessage.cpp,
//   newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @shownames on object names)
//     and PanteraPolnocy (FS:PP, keyword alerts in nearby chat, object IMs
//     and friends' online lines after a patch by Manami Hokkigai)
//   [Firestorm] newview/fskeywords.cpp, newview/fskeywords.h
//     Copyright (C) 2011, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, keyword alerts)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! #741: with the option on, the lines no person sent (objects, their IMs,
//! the viewer's notices) neither count as unread nor ask for attention;
//! people's lines still do. Off, the objects' lines count too, but never the
//! viewer's notices. A keyword in them still alerts with the second option
//! on, as in Firestorm (#6291).

use super::*;
use aurora_net::{ChatMessage, ChatSourceType, InstantMessage, NetEvent};

const ME: Uuid = Uuid::from_u128(1);
const TOM: Uuid = Uuid::from_u128(3);
const VENDOR: Uuid = Uuid::from_u128(0x0B1E);
const OWNER: Uuid = Uuid::from_u128(0x0B1F);

fn world(quiet: bool) -> World {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.agent_id = ME;
    w.notifications.started = true;
    w.quiet_automated_chat = quiet;
    w
}

fn said(from: Uuid, source_type: ChatSourceType, chat_type: ChatType) -> NetEvent {
    NetEvent::Chat(ChatMessage {
        from_name: "Someone".into(),
        source_id: from,
        owner_id: OWNER,
        source_type,
        chat_type,
        region: Some(crate::demo::HANDLE),
        position: glam::Vec3::new(128.0, 128.0, 25.0),
        message: "hello".into(),
    })
}

fn object_im() -> NetEvent {
    NetEvent::InstantMessage(InstantMessage {
        from_agent_id: VENDOR,
        from_name: "Plaza Vendor".into(),
        to_agent_id: ME,
        dialog: 19,
        session_id: Uuid::from_u128(0x0B20),
        message: "Your gift is ready".into(),
        offline: false,
        from_group: false,
        binary_bucket: b"Aurora Demo/128/128/25\0".to_vec(),
        timestamp: 0,
    })
}

/// The location kept with the newest chat line of object `id`.
fn origin(w: &World, id: Uuid) -> String {
    let line = w.chat.iter().rev().find(|l| l.source == id).expect("a line of the object");
    w.chat_object(line).expect("the line's origin").slurl.clone()
}

/// Everything the nearby chat receives in the scenario: a person, an
/// object's line, owner-say and llRegionSayTo, an object's IM, a notice.
fn receive_all(w: &mut World) {
    w.apply(said(TOM, ChatSourceType::Agent, ChatType::Normal));
    w.apply(said(VENDOR, ChatSourceType::Object, ChatType::Normal));
    w.apply(said(VENDOR, ChatSourceType::Object, ChatType::OwnerSay));
    w.apply(said(VENDOR, ChatSourceType::Object, ChatType::Other(9)));
    w.apply(object_im());
    w.system_notice("Teleporting…", notice_topics::Topic::Teleport);
}

#[test]
fn with_the_option_only_peoples_lines_count_and_alert() {
    let mut w = world(true);
    receive_all(&mut w);
    // every line is in the chat, one person's counts
    assert_eq!(w.chat.len(), 6);
    assert_eq!(w.chat_unread, 6, "the New line still finds where reading stopped");
    assert_eq!(w.chat_badge, 1);
    // the object's IM asked for nothing (no flash, no system notification)
    assert!(
        !w.attention.iter().any(|a| a.cause == attention::Cause::ObjectIm),
        "{:?}",
        w.attention
    );
    assert!(w.alerts(ChatKind::Local(ChatType::Normal)) && w.alerts(ChatKind::Im) && w.alerts(ChatKind::Invite(1)));
    for kind in [
        ChatKind::Object(ChatType::Normal),
        ChatKind::Object(ChatType::OwnerSay),
        ChatKind::ObjectIm,
        ChatKind::System,
    ] {
        assert!(!w.alerts(kind), "{kind:?}");
    }
    // read: nothing left
    assert_eq!(w.nearby_read(), 6);
    assert_eq!((w.chat_unread, w.chat_badge), (0, 0));
}

#[test]
fn without_the_option_all_but_notices_count_and_an_objects_im_flashes() {
    let mut w = world(false);
    receive_all(&mut w);
    assert_eq!(w.chat_unread, 6, "the New line still finds where reading stopped");
    assert_eq!(w.chat_badge, 5, "all but the notice");
    assert!(w.attention.iter().any(|a| a.cause == attention::Cause::ObjectIm));
    assert!(w.alerts(ChatKind::Object(ChatType::Normal)) && w.alerts(ChatKind::System));
}

/// The three cases of #6291: (quiet, keyword option, the objects' keywords
/// alert).
const KEYWORD_CASES: [(bool, bool, bool); 3] = [(false, false, true), (true, false, false), (true, true, true)];

/// #6291: a keyword in an object's line, its owner-say, its llRegionSayTo
/// and its IM alerts (sound, "Keyword alert") as in Firestorm
/// (FSKeywords::notify from process_chat_from_simulator and
/// processNewMessage), unless #741's option keeps them quiet without its
/// keyword option. The person's keyword alerts always; the quiet option
/// still keeps the object's IM from flashing and the objects out of the
/// unread badge, keyword option or not.
#[test]
fn an_objects_keyword_alerts_unless_kept_quiet_without_the_keyword_option() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_chat: true,
        words: "hello, gift".into(),
        play_sound: true,
        ..Default::default()
    }));
    for (quiet, keyword_option, objects) in KEYWORD_CASES {
        let mut w = world(quiet);
        w.compact_keyword_alerts = keyword_option;
        receive_all(&mut w);
        let keywords = w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
        // the person, then the object's three lines and its IM
        let case = format!("quiet: {quiet}, keyword option: {keyword_option}");
        assert_eq!(keywords, if objects { 5 } else { 1 }, "{case}");
        let object_im = w.attention.iter().any(|a| a.cause == attention::Cause::ObjectIm);
        assert_eq!(object_im, !quiet, "{case}");
        assert_eq!(w.chat_badge, if quiet { 1 } else { 5 }, "{case}");
    }
    crate::keywords::set_for_this_thread(None);
}

/// #6291: a friend's online line of nearby chat holding a keyword alerts as
/// in Firestorm (FSKeywords::notify from LLAvatarTracker::processNotify,
/// llcallingcard.cpp), unless #741 keeps notices quiet without its keyword
/// option.
#[test]
fn a_keyword_in_a_friends_online_line_follows_the_keyword_option() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_chat: true,
        // what the line says after the name, in the language of the run
        words: aurora_i18n::tr!("world-social-is-online", n = ""),
        ..Default::default()
    }));
    for (quiet, keyword_option, alerts) in KEYWORD_CASES {
        let mut w = world(quiet);
        w.compact_keyword_alerts = keyword_option;
        w.social.names.insert(TOM, "Tom Smith".into());
        w.notifications.toasts.presence_in_chat = true;
        w.social.form_friendship(TOM);
        w.social.set_online(&[TOM], true);
        w.flush_online_notices();
        let case = format!("quiet: {quiet}, keyword option: {keyword_option}");
        assert!(w.chat.iter().any(|l| l.kind == ChatKind::System), "{case}: the online line");
        let keywords = w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
        assert_eq!(keywords, usize::from(alerts), "{case}");
    }
    crate::keywords::set_for_this_thread(None);
}

/// A friend's online and offline lines, the radar's and the simulator's are
/// in the nearby chat without raising its unread count, option or not; the
/// next resident's line does (`World::counts_as_unread`).
#[test]
fn presence_and_radar_lines_never_count_as_unread() {
    for quiet in [false, true] {
        let mut w = world(quiet);
        w.social.names.insert(TOM, "Tom Smith".into());
        w.notifications.toasts.presence_in_chat = true;
        w.social.form_friendship(TOM);
        for online in [true, false] {
            w.social.set_online(&[TOM], online);
            w.flush_online_notices();
        }
        w.system_notice(
            format!("secondlife:///app/agent/{TOM}/about entered the region."),
            notice_topics::Topic::Radar,
        );
        // the simulator's own line
        w.apply(said(Uuid::nil(), ChatSourceType::System, ChatType::Normal));
        assert_eq!(w.chat.len(), 4, "quiet: {quiet}: the lines are shown");
        assert_eq!((w.chat_unread, w.chat_badge), (4, 0), "quiet: {quiet}");
        w.apply(said(TOM, ChatSourceType::Agent, ChatType::Normal));
        assert_eq!(w.chat_badge, 1, "quiet: {quiet}: a resident's line counts");
    }
}

/// The notice keeps the topic it was said with, for its icon.
#[test]
fn a_notice_is_told_with_its_topic() {
    let mut w = world(true);
    w.system_notice("Teleporting…", notice_topics::Topic::Teleport);
    w.system_message("Settings reset");
    let topics: Vec<_> = w.chat.iter().map(|l| w.notice_topics.of(l)).collect();
    assert_eq!(topics, [notice_topics::Topic::Teleport, notice_topics::Topic::Info]);
}

/// IM_FROM_TASK (LLIMProcessing::processNewMessage): an object's IM line
/// belongs to the object, its IM's session id, not to its owner; the
/// inspector of its name gets the owner and the bucket's location. With the
/// owner's id, Inspect showed no object and Block muted the owner.
#[test]
fn an_object_ims_line_belongs_to_the_object_and_names_its_owner() {
    let mut w = world(false);
    w.apply(object_im());
    let object = Uuid::from_u128(0x0B20);
    let line = w.chat.back().expect("the object's IM line");
    assert_eq!((line.kind, line.source), (ChatKind::ObjectIm, object));
    let o = w.chat_object(line).expect("the line's origin");
    assert_eq!((o.id, o.owner, o.group_owned), (object, VENDOR, false));
    assert_eq!(o.name, "Plaza Vendor");
    assert_eq!(o.slurl, format!("{}/128/128/25", crate::slurl::encode("Aurora Demo")));
    // a region without the task id: no object to inspect or block
    let NetEvent::InstantMessage(mut older) = object_im() else {
        unreachable!()
    };
    older.session_id = Uuid::nil();
    w.apply(NetEvent::InstantMessage(older));
    assert!(w.chat.back().unwrap().source.is_nil());
    assert_eq!(w.chat_objects.len(), 1);
}

/// RLVa @shownames: the inspector of an object's name shows a resident
/// owner anonymous, with no profile link, when the line said so as it
/// arrived (`rlv_shownames` in its link, LLInspectRemoteObject); a group
/// owner stays named, and so does the owner of a line that came before the
/// restriction.
#[test]
fn an_objects_owner_is_anonymous_in_its_inspector_under_shownames() {
    let mut w = world(false);
    w.rlva_configure(true);
    let mut o = crate::slapp::RemoteObject {
        id: Uuid::from_u128(0x0B20),
        name: "Plaza Vendor".into(),
        owner: VENDOR,
        group_owned: false,
        owner_hidden: false,
        slurl: String::new(),
    };
    assert_eq!(crate::ui::remote_object::hidden_owner(&w, &o), None);
    let restriction = ChatMessage {
        from_name: "RLVa test object".into(),
        source_id: Uuid::from_u128(0x0C01),
        owner_id: ME,
        source_type: ChatSourceType::Object,
        chat_type: ChatType::OwnerSay,
        region: None,
        position: glam::Vec3::ZERO,
        message: "@shownames=n".into(),
    };
    assert!(w.rlva.receive(&restriction));
    assert_eq!(crate::ui::remote_object::hidden_owner(&w, &o), None);
    o.owner_hidden = true;
    assert_eq!(
        crate::ui::remote_object::hidden_owner(&w, &o).as_deref(),
        Some(w.rlva_anonymous(VENDOR).display_name.as_str())
    );
    o.group_owned = true;
    assert_eq!(crate::ui::remote_object::hidden_owner(&w, &o), None);
}

/// RLVa @showloc: the location of an object's IM or nearby chat line from
/// one of our regions is masked when it arrives, as in the Legacy Viewer.
/// The decision stays with the kept origin: neither a region change nor the
/// restriction's end reveals it; a line from elsewhere keeps its location.
#[test]
fn an_objects_location_masked_under_showloc_stays_masked_after_a_region_change() {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    for event in crate::demo::events() {
        w.apply(event);
    }
    w.rlva_configure(true);
    let here = w.region_name();
    assert!(!here.is_empty());
    let owner_say = |w: &World, message: &str| {
        NetEvent::Chat(ChatMessage {
            from_name: "RLVa test object".into(),
            source_id: Uuid::from_u128(0x0C01),
            owner_id: w.agent_id,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            region: w.main_region,
            position: glam::Vec3::ZERO,
            message: message.into(),
        })
    };
    w.apply(owner_say(&w, "@showloc=n"));
    assert!(w.rlva_private_region(&here));
    let im = |session: u128, region: &str| {
        NetEvent::InstantMessage(InstantMessage {
            from_agent_id: VENDOR,
            from_name: "Plaza Vendor".into(),
            to_agent_id: w.agent_id,
            dialog: 19,
            session_id: Uuid::from_u128(session),
            message: "Your gift is ready".into(),
            offline: false,
            from_group: false,
            binary_bucket: format!("{region}/128/128/25\0").into_bytes(),
            timestamp: 0,
        })
    };
    let (nearby_im, far_im, speaker) = (Uuid::from_u128(0x0B21), Uuid::from_u128(0x0B22), Uuid::from_u128(0x0B23));
    let (a, b) = (im(0x0B21, &here), im(0x0B22, "Far Away"));
    w.apply(a);
    w.apply(b);
    w.apply(said(speaker, ChatSourceType::Object, ChatType::Normal));
    assert_eq!(origin(&w, nearby_im), "", "an object IM from our region");
    assert_eq!(origin(&w, speaker), "", "an object's nearby chat");
    assert_eq!(
        origin(&w, far_im),
        format!("{}/128/128/25", crate::slurl::encode("Far Away")),
        "a region we are not in stays shown"
    );
    // the old region leaves the list while the restriction holds
    w.regions.clear();
    assert!(!w.rlva_private_region(&here));
    assert_eq!(origin(&w, nearby_im), "");
    assert_eq!(origin(&w, speaker), "");
    // nor does the end of the restriction bring it back
    w.apply(owner_say(&w, "@clear"));
    assert!(!w.rlva.has("showloc"));
    assert_eq!(origin(&w, nearby_im), "");
    assert_eq!(origin(&w, speaker), "");
}

/// Like LLWorld::getRegionFromPosAgent, a position outside its origin region
/// can resolve into a known neighbour. The offset is relative to the sending
/// circuit, as specified by ChatFromSimulator, not necessarily our region.
#[test]
fn an_objects_chat_origin_is_the_region_under_its_position() {
    let mut w = world(false);
    let here: RegionHandle = (1000 * 256) << 32 | (1000 * 256);
    let east: RegionHandle = (1001 * 256) << 32 | (1000 * 256);
    w.set_main_region(here);
    w.ensure_region(here, (256, 256)).name = "Home Region".into();
    w.ensure_region(east, (256, 256)).name = "East Region".into();
    let at = |id: u128, x: f32| {
        NetEvent::Chat(ChatMessage {
            from_name: "Speaker".into(),
            source_id: Uuid::from_u128(id),
            owner_id: OWNER,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::Normal,
            region: Some(here),
            position: glam::Vec3::new(x, 40.0, 22.0),
            message: "hello".into(),
        })
    };
    w.apply(at(1, 100.0));
    w.apply(at(2, 270.0));
    w.apply(at(3, 600.0));
    let slurl = |id: u128| origin(&w, Uuid::from_u128(id));
    assert_eq!(slurl(1), format!("{}/100/40/22", crate::slurl::encode("Home Region")));
    assert_eq!(slurl(2), format!("{}/14/40/22", crate::slurl::encode("East Region")));
    assert_eq!(slurl(3), "", "no region known there");
}

/// #2009: the same region-local coordinates belong to different places in
/// the main and neighbouring circuits. Scene lookup must not be required:
/// the neighbour's speaker may not have loaded, or may already have moved.
#[test]
fn an_objects_chat_origin_keeps_the_sending_region_for_loaded_and_unloaded_speakers() {
    let mut w = world(false);
    let here: RegionHandle = (1000 * 256) << 32 | (1000 * 256);
    let east: RegionHandle = (1001 * 256) << 32 | (1000 * 256);
    w.set_main_region(here);
    w.ensure_region(here, (256, 256)).name = "Home Region".into();
    w.ensure_region(east, (256, 256)).name = "East Region".into();
    let position = Vec3::new(14.0, 40.0, 22.0);
    let mut object = crate::demo::action_avatar(false);
    object.full_id = VENDOR;
    object.local_id = 0x0B1E;
    object.parent_id = 0;
    object.pcode = aurora_prim::params::LL_PCODE_VOLUME;
    object.position = position;
    object.owner_id = OWNER;
    let message = |region, chat_type| {
        NetEvent::Chat(ChatMessage {
            from_name: "Neighbour Speaker".into(),
            source_id: VENDOR,
            owner_id: OWNER,
            source_type: ChatSourceType::Object,
            chat_type,
            region: Some(region),
            position,
            message: "hello from the neighbour".into(),
        })
    };
    for loaded in [false, true] {
        if loaded {
            w.apply(NetEvent::ObjectUpdates {
                handle: east,
                objects: vec![object.clone()],
            });
            let index = w.objects.index_of_uuid(&VENDOR).expect("loaded speaker");
            assert_eq!(w.objects.get(index).unwrap().key.region, east);
        } else {
            assert!(w.objects.index_of_uuid(&VENDOR).is_none());
        }
        for chat_type in [ChatType::Whisper, ChatType::Normal, ChatType::Shout] {
            w.apply(message(east, chat_type));
            assert_eq!(origin(&w, VENDOR), "East%20Region/14/40/22");
        }
    }
    // Queued messages keep their arrival frame across a region crossing,
    // even if the loaded speaker is now in a different region.
    let queued = message(here, ChatType::Normal);
    w.set_main_region(east);
    w.apply(queued);
    assert_eq!(origin(&w, VENDOR), "Home%20Region/14/40/22");
}

#[test]
fn an_objects_chat_origin_never_guesses_a_region_for_unknown_or_invalid_positions() {
    let mut w = world(false);
    // Region handle zero is a valid origin, not an unknown-region sentinel.
    w.set_main_region(0);
    w.ensure_region(0, (512, 256)).name = "Wide Region".into();
    let at = |region, position| {
        NetEvent::Chat(ChatMessage {
            from_name: "Speaker".into(),
            source_id: VENDOR,
            owner_id: OWNER,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::Normal,
            region,
            position,
            message: "hello".into(),
        })
    };
    w.apply(at(Some(0), Vec3::new(300.0, 40.0, 22.0)));
    assert_eq!(origin(&w, VENDOR), "Wide%20Region/300/40/22");
    for (region, position) in [
        (None, Vec3::new(14.0, 40.0, 22.0)),
        (Some(1024 << 32), Vec3::new(14.0, 40.0, 22.0)),
        (Some(0), Vec3::new(512.0, 40.0, 22.0)),
        (Some(0), Vec3::new(-1.0, 40.0, 22.0)),
        (Some(0), Vec3::new(f32::NAN, 40.0, 22.0)),
        (Some(0), Vec3::new(14.0, 40.0, f32::INFINITY)),
    ] {
        w.apply(at(region, position));
        assert_eq!(origin(&w, VENDOR), "", "region={region:?}, position={position:?}");
        let line = w.chat.back().unwrap();
        assert_eq!(w.chat_object(line).unwrap().owner, OWNER);
    }
}

/// Each line keeps its own origin, as each Legacy Viewer line carries its
/// own `objectim` SLURL: an object that moves and speaks again does not
/// move its earlier line's location.
#[test]
fn each_object_chat_line_keeps_its_own_origin() {
    let mut w = world(false);
    let here: RegionHandle = (1000 * 256) << 32 | (1000 * 256);
    w.set_main_region(here);
    w.ensure_region(here, (256, 256)).name = "Home Region".into();
    for x in [10.0, 200.0] {
        w.apply(NetEvent::Chat(ChatMessage {
            from_name: "Walker".into(),
            source_id: VENDOR,
            owner_id: OWNER,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::Normal,
            region: Some(here),
            position: glam::Vec3::new(x, 50.0, 21.0),
            message: "step".into(),
        }));
    }
    let lines: Vec<_> = w.chat.iter().filter(|l| l.source == VENDOR).collect();
    assert_eq!(lines.len(), 2);
    assert_ne!(lines[0].time, lines[1].time);
    let at = |line: &ChatLine| w.chat_object(line).unwrap().slurl.clone();
    assert_eq!(at(lines[0]), format!("{}/10/50/21", crate::slurl::encode("Home Region")));
    assert_eq!(at(lines[1]), format!("{}/200/50/21", crate::slurl::encode("Home Region")));
}
