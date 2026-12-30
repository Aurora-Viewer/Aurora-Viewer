use super::*;
use crate::{demo, scene::avatar::AvatarLibrary};
use aurora_net::{
    NetEvent,
    bridge::query::{POSE_LABEL_BYTES, POSE_MESSAGE_BYTES, POSE_NOTICE_BYTES, Reply},
};
use std::sync::Arc;

fn fixture() -> (World, Uuid, State) {
    let mut world = World::new(Arc::new(AvatarLibrary::load()));
    world.agent_id = demo::DEMO_AGENT;
    world.main_region = Some(1);
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::action_avatar(false)],
    });
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::poser::peer()],
    });
    let peer = world
        .objects
        .iter()
        .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
        .unwrap()
        .1
        .full_id;
    let mut state = State::default();
    state.sync(&world, Instant::now());
    (world, peer, state)
}
fn wire(id: Uuid, kind: PoseKind, peer: Uuid) -> String {
    format!("<auroraPose>{id}|{}|{peer}</auroraPose>", kind.wire())
}
fn endpoint() -> Endpoint {
    Endpoint {
        url: "https://simhost.example:12043/cap/00000000-0000-0000-0000-000000000001".into(),
        token: Uuid::from_u128(9),
    }
}
/// The bridge queries sent: (request, target, whether it shows the dialog).
fn sent(state: &mut State) -> Vec<(Uuid, Uuid, bool)> {
    state
        .commands(Some(endpoint()))
        .into_iter()
        .map(|command| match command {
            NetCommand::BridgeQuery {
                query: Query::Pose { request, target, ask },
                ..
            } => (request, target, ask.is_some()),
            other => panic!("not a pose query: {other:?}"),
        })
        .collect()
}
#[test]
fn outgoing_consent_requires_matching_nonce_and_expires_on_withdraw_departure_or_region_change() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(Uuid::new_v4(), PoseKind::Accept, peer), now);
    assert!(!state.can_pose(&world, peer));
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    assert!(state.can_pose(&world, peer));
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now);
    assert!(!state.can_pose(&world, peer));
    assert_eq!(state.notice, Some("poser-consent-ended"));
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    assert!(state.can_pose(&world, peer));
    sent(&mut state);
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.remove_idx(index);
    state.sync(&world, now);
    assert!(!state.can_pose(&world, peer));
    // the resident left: our bridge forgets their consent
    assert_eq!(sent(&mut state), [(id, peer, false)]);
    world.main_region = Some(2);
    state.sync(&world, now);
    assert!(state.accepted.is_empty() && state.outgoing.is_empty());
}
#[test]
fn request_timeouts_and_refusals_enforce_one_pending_request_and_ten_minute_cooldown() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    assert!(!state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    assert_eq!(sent(&mut state), [(id, peer, true)]);
    state.sync(&world, now + TIMEOUT);
    assert!(matches!(state.status(peer), Status::NoAnswer));
    // an answer after the timeout is not taken, and the bridge forgets the ask
    assert_eq!(sent(&mut state), [(id, peer, false)]);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now + TIMEOUT);
    assert!(!state.can_pose(&world, peer));
    assert!(!state.request(&world, peer, now + TIMEOUT));
    state.sync(&world, now + TIMEOUT + COOLDOWN);
    assert!(state.request(&world, peer, now + TIMEOUT + COOLDOWN));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(id, PoseKind::Refuse, peer), now + TIMEOUT + COOLDOWN);
    assert!(matches!(state.status(peer), Status::Refused));
    assert!(!state.request(&world, peer, now + TIMEOUT + COOLDOWN));
}
#[test]
fn the_bridge_shows_the_dialog_in_our_language_and_is_told_to_forget() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.commands(None).is_empty(), "no bridge, nothing sent");
    assert!(state.request(&world, peer, now));
    let commands = state.commands(Some(endpoint()));
    let [
        NetCommand::BridgeQuery {
            query: Query::Pose {
                target, ask: Some(ask), ..
            },
            ..
        },
    ] = commands.as_slice()
    else {
        panic!("one dialog: {commands:?}");
    };
    assert_eq!(*target, peer);
    assert_eq!(*ask, dialog());
    // both texts tell the resident how to stop
    let command = format!("/{POSE_STOP_CHANNEL} stop");
    assert!(ask.question.contains(&command) && ask.granted.contains(&command));
    assert_ne!(POSE_STOP_CHANNEL, 99, "99 is taken by many HUDs");
    // a cancel once the ask went out has the bridge forget it; before, it
    // sends nothing
    let id = match &commands[0] {
        NetCommand::BridgeQuery {
            query: Query::Pose { request, .. },
            ..
        } => *request,
        _ => unreachable!(),
    };
    state.cancel(peer);
    assert_eq!(sent(&mut state), [(id, peer, false)]);
    state.sync(&world, now + COOLDOWN);
    assert!(state.request(&world, peer, now + COOLDOWN));
    state.cancel(peer);
    assert!(sent(&mut state).is_empty());
    // once accepted, our cancel tells the bridge to forget it
    state.sync(&world, now + COOLDOWN * 2);
    assert!(state.request(&world, peer, now + COOLDOWN * 2));
    let id = state.outgoing[&peer].id;
    sent(&mut state);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now + COOLDOWN * 2);
    state.cancel(peer);
    assert!(!state.can_pose(&world, peer));
    assert_eq!(sent(&mut state), [(id, peer, false)]);
}
#[test]
fn the_dialog_texts_fit_the_script_dialog_in_every_language() {
    let mut args = aurora_i18n::Args::new();
    args.set("channel", POSE_STOP_CHANNEL.to_string());
    for language in ["en", "fr", "ja"] {
        let stop = aurora_i18n::format_in(language, "poser-consent-dialog-stop", &args);
        args.set("stop", stop.clone());
        let text = |key| aurora_i18n::format_in(language, key, &args);
        for key in ["poser-consent-dialog-question", "poser-consent-dialog-accepted"] {
            let t = text(key);
            assert!(t.len() <= POSE_MESSAGE_BYTES, "{language} {key}: {} bytes", t.len());
            assert!(t.contains(&format!("/{POSE_STOP_CHANNEL} stop")), "{language} {key}");
        }
        // once accepted, the way that works from any distance is told too
        let accepted = text("poser-consent-dialog-accepted");
        let (_, by_im) = accepted.split_once(&format!("/{POSE_STOP_CHANNEL} stop")).unwrap();
        // (full width in Japanese, docs/TRANSLATING.md)
        let im = if language == "ja" { "ＩＭ" } else { "IM" };
        assert!(by_im.contains(im) && by_im.contains("stop"), "{language}: {accepted}");
        // both texts name the button as it is written on it
        for key in ["poser-consent-dialog-accepted", "poser-consent-stopped-by-im"] {
            assert!(text(key).contains(&stop), "{language} {key}");
        }
        assert!(text("poser-consent-dialog-stopped").len() <= POSE_NOTICE_BYTES, "{language}");
        let labels = ["poser-consent-dialog-yes", "poser-consent-dialog-no", "poser-consent-dialog-stop"].map(text);
        assert!(labels.iter().all(|l| l.len() <= POSE_LABEL_BYTES), "{language}: {labels:?}");
        assert!(labels[0] != labels[1], "{language}: the bridge tells Yes from No by its label");
    }
}
#[test]
fn malformed_or_untrusted_messages_never_grant_consent_and_no_viewer_is_spoken_to() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    for message in [
        "<auroraPose>bad</auroraPose>".to_owned(),
        wire(Uuid::nil(), PoseKind::Accept, peer),
        wire(Uuid::new_v4(), PoseKind::Accept, peer),
        format!("<auroraPose>{id}|request|{peer}</auroraPose>"),
    ] {
        state.receive(&world, &message, now);
    }
    assert!(state.accepted.is_empty());
    // an owner say from anything but our worn bridge is not read
    let chat = aurora_net::ChatMessage {
        from_name: "Fixture attachment".into(),
        source_id: Uuid::from_u128(800),
        owner_id: world.agent_id,
        source_type: aurora_net::ChatSourceType::Object,
        chat_type: aurora_net::ChatType::OwnerSay,
        region: None,
        position: glam::Vec3::ZERO,
        message: wire(id, PoseKind::Accept, peer),
    };
    let mut bridge = crate::world::bridge::Bridge::default();
    assert!(bridge.receive(&mut world, NetEvent::Chat(chat), now, now).is_none());
    assert!(world.poser_consent.accepted.is_empty());
    let query = Query::Pose {
        request: Uuid::new_v4(),
        target: peer,
        ask: Some(dialog()),
    };
    assert!(query.valid());
    assert_eq!(query.decode(b"[]"), Some(Reply::Pose));
    assert!(query.decode(b"[1]").is_none());
    let lsl = include_str!("../bridge/query.lsl");
    for guard in [
        "llDialog(target,",
        "llDialog(sender, gGrantedText, [gStop], POSE_DIALOG_CHANNEL)",
        &format!("integer STOP_CHANNEL = {POSE_STOP_CHANNEL};"),
        "llListFindList(gAsked, [sender])",
        "llListFindList(gGranted, [sender])",
        "llInstantMessage(sender, gGrantedText)",
        "<auroraPose>",
    ] {
        assert!(lsl.contains(guard), "{guard}");
    }
    // the old viewer-to-viewer protocol is gone
    for gone in ["pose1|", "POSE_CHANNEL =", "-184735220"] {
        assert!(!lsl.contains(gone), "{gone}");
    }
}
#[test]
fn mutes_distance_and_withdrawal_revoke_access() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    let index = world.objects.index_of_uuid(&peer).unwrap();
    let original = world.objects.get(index).unwrap().position;
    world.objects.get_mut(index).unwrap().position += glam::Vec3::splat(100.0);
    assert!(!state.can_pose(&world, peer));
    // Stop is still heard region-wide when the resident is beyond 50 m.
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now);
    assert!(state.accepted.is_empty());
    world.objects.get_mut(index).unwrap().position = original;
    use crate::world::mutes::{Mute, MuteType};
    world
        .mutes
        .add(
            Mute {
                id: peer,
                name: "Fixture resident".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .unwrap();
    assert!(!state.request(&world, peer, now));
}
#[test]
fn a_finished_request_cannot_be_reactivated() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.cancel(peer);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    assert!(!state.can_pose(&world, peer));
    // a withdrawal of an old consent leaves a newer one alone
    state.sync(&world, now + COOLDOWN);
    assert!(state.request(&world, peer, now + COOLDOWN));
    let newer = state.outgoing[&peer].id;
    state.receive(&world, &wire(newer, PoseKind::Accept, peer), now + COOLDOWN);
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now + COOLDOWN);
    assert!(state.can_pose(&world, peer));
}
#[test]
fn the_reply_demo_asks_nothing_and_accepts_what_the_user_asked_two_seconds_later() {
    let (world, peer, mut state) = fixture();
    for frame in [450, 480, 560] {
        state.demo(&world, peer, "consent-reply", frame);
    }
    assert!(state.outgoing.is_empty(), "nothing by itself");
    assert!(state.request(&world, peer, Instant::now()));
    state.demo(&world, peer, "consent-reply", 600);
    assert!(!state.can_pose(&world, peer), "not at once: Waiting shows first");
    if let Some(r) = state.outgoing.get_mut(&peer) {
        r.at -= Duration::from_secs(3);
    }
    state.demo(&world, peer, "consent-reply", 700);
    assert!(state.can_pose(&world, peer), "two seconds later, accepted");
    assert!(state.outgoing.is_empty());
}
/// A world whose `poser_consent` holds the peer's consent, the bridge told
/// about the ask already.
fn accepted() -> (World, Uuid, Uuid) {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    sent(&mut state);
    world.poser_consent = state;
    assert_eq!(world.poser_consent.status(peer), Status::Accepted);
    world.groups.take_commands();
    (world, peer, id)
}
fn im(world: &World, from: Uuid, message: &str) -> InstantMessage {
    InstantMessage {
        from_agent_id: from,
        from_name: "Fixture Resident".into(),
        to_agent_id: world.agent_id,
        dialog: 0,
        session_id: Uuid::from_u128(77),
        message: message.into(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    }
}
/// The instant messages sent: (to, dialog, text).
fn ims_sent(world: &mut World) -> Vec<(Uuid, u8, String)> {
    world
        .groups
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            NetCommand::SendIm { to, message } => Some((to, 0, message)),
            NetCommand::SendImDialog { to, dialog, message, .. } => Some((to, dialog, message)),
            _ => None,
        })
        .collect()
}
#[test]
fn stop_in_an_im_ends_the_consent_from_any_distance_and_is_answered_once() {
    let (mut world, peer, id) = accepted();
    // too far for nearby chat and for the avatar to be loaded
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.remove_idx(index);
    let stop = im(&world, peer, "stop");
    world.apply(NetEvent::InstantMessage(stop.clone()));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
    assert_eq!(world.poser_consent.notice, Some("poser-consent-ended"));
    assert_eq!(sent(&mut world.poser_consent), [(id, peer, false)], "our bridge forgets it");
    // an ordinary message: Firestorm labels an automatic one "busy response"
    let answer = stopped_by_im();
    assert_eq!(ims_sent(&mut world), [(peer, 0, answer.clone())]);
    // their message is shown as any other, then our answer
    let lines: Vec<_> = world.social.session_mut(peer).lines.iter().map(|l| l.text.clone()).collect();
    assert_eq!(lines, ["stop", answer.as_str()]);
    // our answer does not hide their message from the notices
    assert_eq!(world.im_messages.len(), 1, "one message received");
    let received = world.im_messages.remove(0);
    assert!(world.message_flashes_conversations(&received));
    world.attention.clear();
    world.message_attention(&received);
    let notice = world.attention.pop().and_then(|a| a.notice).expect("told to the system");
    assert_eq!(notice.body, "stop");
    // nothing left to stop: an ordinary message
    world.apply(NetEvent::InstantMessage(stop));
    assert!(ims_sent(&mut world).is_empty());
}
#[test]
fn stop_in_an_im_works_past_the_range_of_nearby_chat() {
    let (mut world, peer, _) = accepted();
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.get_mut(index).unwrap().position.x += 40.0;
    assert!(distance(&world, peer).is_some_and(|d| d > 20.0));
    let mut state = std::mem::take(&mut world.poser_consent);
    state.sync(&world, Instant::now());
    world.poser_consent = state;
    assert_eq!(world.poser_consent.status(peer), Status::Accepted, "still held out there");
    let stop = im(&world, peer, "stop");
    world.apply(NetEvent::InstantMessage(stop));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
    assert_eq!(ims_sent(&mut world), [(peer, 0, stopped_by_im())]);
}
#[test]
fn only_the_word_stop_from_the_resident_who_accepted_ends_the_consent() {
    for text in [
        "stop",
        " Stop ",
        "STOP!",
        "\u{201c}stop\u{201d}.",
        "((stop))",
        "/2525 stop",
        "/2525 Stop",
        "\u{ff53}\u{ff54}\u{ff4f}\u{ff50}\u{ff01}",
    ] {
        assert!(says_stop(text), "{text}");
    }
    for text in [
        "",
        "!",
        "don't stop",
        "stop it",
        "stopped",
        "non-stop",
        "/1 stop",
        "/2525",
        "25 stop",
        "s\u{442}op",
    ] {
        assert!(!says_stop(text), "{text}");
    }
    let (mut world, peer, _) = accepted();
    let stop = im(&world, peer, "stop");
    let others = [
        im(&world, peer, "stop by later"),
        im(&world, Uuid::from_u128(5), "stop"),
        im(&world, Uuid::nil(), "stop"),
        // an object's message carries its owner's id
        InstantMessage {
            dialog: 19,
            ..stop.clone()
        },
        // an automatic response of theirs
        InstantMessage {
            dialog: 20,
            ..stop.clone()
        },
        // a group's or a conference's message
        InstantMessage {
            dialog: 17,
            ..stop.clone()
        },
        // a message to the whole region
        InstantMessage {
            to_agent_id: Uuid::nil(),
            ..stop.clone()
        },
        InstantMessage {
            from_group: true,
            ..stop.clone()
        },
        InstantMessage {
            offline: true,
            ..stop.clone()
        },
    ];
    for other in others {
        let (dialog, text) = (other.dialog, other.message.clone());
        world.apply(NetEvent::InstantMessage(other));
        assert_eq!(world.poser_consent.status(peer), Status::Accepted, "{dialog} {text}");
        assert!(world.poser_consent.notice.is_none());
    }
    world.apply(NetEvent::InstantMessage(stop));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
}
#[test]
fn no_filter_nor_rlva_restriction_of_ours_keeps_them_from_stopping() {
    let answer = &*stopped_by_im();
    let lines = |world: &mut World, peer| -> Vec<String> { world.social.session_mut(peer).lines.iter().map(|l| l.text.clone()).collect() };
    // friends only: the message is dropped, not the stop, and what we sent
    // them shows
    let (mut world, peer, _) = accepted();
    world.status.cfg.friends_only = true;
    let stop = im(&world, peer, "stop");
    world.apply(NetEvent::InstantMessage(stop));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
    assert_eq!(lines(&mut world, peer), [answer]);
    // @recvim: their text is hidden from us, not our own message
    let (mut world, peer, _) = accepted();
    world.rlva.configure(true);
    world.rlva_console_input("@recvim=n");
    world.groups.take_commands();
    let stop = im(&world, peer, "stop");
    world.apply(NetEvent::InstantMessage(stop));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
    let shown = lines(&mut world, peer);
    assert!(!shown.iter().any(|l| l == "stop"), "{shown:?}");
    assert_eq!(shown.last().map(String::as_str), Some(answer));
    assert_eq!(ims_sent(&mut world).iter().filter(|(.., text)| text == answer).count(), 1);
    // @sendim: it ends, and nothing is written to them
    let (mut world, peer, _) = accepted();
    world.rlva.configure(true);
    world.rlva_console_input("@sendim=n");
    world.groups.take_commands();
    let stop = im(&world, peer, "stop");
    world.apply(NetEvent::InstantMessage(stop));
    assert_eq!(world.poser_consent.status(peer), Status::Ask);
    assert!(ims_sent(&mut world).is_empty());
}
