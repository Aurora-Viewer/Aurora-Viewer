use super::*;
use crate::{demo, scene::avatar::AvatarLibrary};
use aurora_net::{
    NetEvent,
    bridge::query::{
        POSE_ALWAYS_BYTES, POSE_LABEL_BYTES, POSE_MESSAGE_BYTES, POSE_NOTICE_BYTES, POSE_QUESTION_BYTES, POSE_TELL_BYTES, Reply,
    },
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
    session(9)
}
/// The query service of one start of the bridge's script: its token changes
/// with each.
fn session(token: u128) -> Endpoint {
    Endpoint {
        url: "https://simhost.example:12043/cap/00000000-0000-0000-0000-000000000001".into(),
        token: Uuid::from_u128(token),
    }
}
/// One query sent to the bridge: its own id, the consent's request, the
/// resident, and what it asks for ("tell": a consent held with the notice
/// that it is in use).
#[derive(Debug)]
struct Sent {
    query: Uuid,
    request: Uuid,
    peer: Uuid,
    what: &'static str,
}
fn queries(state: &mut State, world: &World, endpoint: Endpoint, now: Instant) -> Vec<Sent> {
    state
        .commands(world, Some(endpoint), now)
        .into_iter()
        .map(|command| match command {
            NetCommand::BridgeQuery {
                request: query,
                query: Query::Pose { request, target, action },
                ..
            } => Sent {
                query,
                request,
                peer: target,
                what: match action {
                    PoseAction::Ask(_) => "ask",
                    PoseAction::Hold(hold) if hold.notice.is_empty() => "hold",
                    PoseAction::Hold(_) => "tell",
                    PoseAction::Forget => "forget",
                },
            },
            other => panic!("not a pose query: {other:?}"),
        })
        .collect()
}
/// The bridge queries sent, which the bridge takes: (request, resident, what).
fn sent(state: &mut State, world: &World) -> Vec<(Uuid, Uuid, &'static str)> {
    let now = Instant::now();
    let sent = queries(state, world, endpoint(), now);
    for s in &sent {
        state.reply(s.query, true, now);
    }
    sent.into_iter().map(|s| (s.request, s.peer, s.what)).collect()
}
/// The notice sent with the only query to the bridge.
fn notice(state: &mut State, world: &World, now: Instant) -> (Uuid, Uuid, String) {
    let commands = state.commands(world, Some(endpoint()), now);
    let [
        NetCommand::BridgeQuery {
            request: query,
            query: Query::Pose {
                request,
                action: PoseAction::Hold(hold),
                ..
            },
            ..
        },
    ] = commands.as_slice()
    else {
        panic!("one notice: {commands:?}")
    };
    (*query, *request, hold.notice.clone())
}
/// `peer` answers "Yes, always" to a request of ours.
fn always(state: &mut State, world: &World, peer: Uuid, now: Instant) -> Uuid {
    assert!(state.request(world, peer, now));
    let id = state.outgoing[&peer].id;
    assert_eq!(sent(state, world), [(id, peer, "ask")]);
    state.receive(world, &wire(id, PoseKind::Always, peer), now);
    id
}
/// Both arrive in another region, `peer` in sight or not yet.
fn region(world: &mut World, state: &mut State, now: Instant) {
    state.sync(world, now);
    world.teleporting = true;
    state.sync(world, now);
    world.teleporting = false;
    state.sync(world, now);
}
#[test]
fn outgoing_consent_requires_matching_nonce_and_expires_on_withdraw_departure_or_region_change() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    sent(&mut state, &world);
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
    sent(&mut state, &world);
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.remove_idx(index);
    state.sync(&world, now);
    assert!(!state.can_pose(&world, peer));
    // the resident left: our bridge forgets their consent
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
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
    assert_eq!(sent(&mut state, &world), [(id, peer, "ask")]);
    state.sync(&world, now + TIMEOUT);
    assert!(matches!(state.status(peer), Status::NoAnswer));
    // an answer after the timeout is not taken, and the bridge forgets the ask
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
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
    assert!(state.commands(&world, None, now).is_empty(), "no bridge, nothing sent");
    assert!(state.request(&world, peer, now));
    let commands = state.commands(&world, Some(endpoint()), now);
    let [
        NetCommand::BridgeQuery {
            query: Query::Pose {
                target,
                action: PoseAction::Ask(ask),
                ..
            },
            ..
        },
    ] = commands.as_slice()
    else {
        panic!("one dialog: {commands:?}");
    };
    assert_eq!(*target, peer);
    assert_eq!(**ask, dialog());
    // both texts tell the resident how to stop
    let command = format!("/{POSE_STOP_CHANNEL} stop");
    assert!(
        [&ask.question, &ask.granted, &ask.always_granted]
            .iter()
            .all(|t| t.contains(&command))
    );
    // the question names the answer that is kept as its button does
    assert!(ask.question.contains(&ask.always));
    assert_ne!(POSE_STOP_CHANNEL, 99, "99 is taken by many HUDs");
    // a cancel once the ask went out has the bridge forget it; before, it
    // sends nothing
    let (query, id) = match &commands[0] {
        NetCommand::BridgeQuery {
            request: query,
            query: Query::Pose { request, .. },
            ..
        } => (*query, *request),
        _ => unreachable!(),
    };
    state.reply(query, true, now);
    state.cancel(peer);
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
    state.sync(&world, now + COOLDOWN);
    assert!(state.request(&world, peer, now + COOLDOWN));
    state.cancel(peer);
    assert!(sent(&mut state, &world).is_empty());
    // once accepted, our cancel tells the bridge to forget it
    state.sync(&world, now + COOLDOWN * 2);
    assert!(state.request(&world, peer, now + COOLDOWN * 2));
    let id = state.outgoing[&peer].id;
    sent(&mut state, &world);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now + COOLDOWN * 2);
    state.cancel(peer);
    assert!(!state.can_pose(&world, peer));
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
}
#[test]
fn the_dialog_texts_fit_the_script_dialog_in_every_language() {
    let mut args = aurora_i18n::Args::new();
    args.set("channel", POSE_STOP_CHANNEL.to_string());
    args.set("name", "あ".repeat(NAME_BYTES / 3 + 1));
    args.set("meters", CHAT_RANGE as i32);
    // the community languages too, which show English until they catch up: a
    // text cut to the dialog's size would lose how to stop
    for (language, _) in aurora_i18n::available_languages() {
        args.set(
            "always",
            aurora_i18n::format_in(language, "poser-consent-dialog-always", &aurora_i18n::Args::new()),
        );
        let text = |key| aurora_i18n::format_in(language, key, &args);
        for (key, limit) in [
            ("poser-consent-dialog-ask", POSE_QUESTION_BYTES),
            ("poser-consent-dialog-granted", POSE_MESSAGE_BYTES),
            ("poser-consent-dialog-always-granted", POSE_ALWAYS_BYTES),
            ("poser-consent-dialog-again", POSE_TELL_BYTES),
            ("poser-consent-dialog-who", POSE_TELL_BYTES),
            ("poser-consent-dialog-who-always", POSE_TELL_BYTES),
        ] {
            let t = text(key);
            assert!(t.len() <= limit, "{language} {key}: {} bytes", t.len());
            assert!(t.contains(&format!("/{POSE_STOP_CHANNEL} stop")), "{language} {key}");
        }
        assert!(
            text("poser-consent-dialog-always-granted").contains(&format!("/{POSE_STOP_CHANNEL} who")),
            "{language}: they are told how to see who may pose them"
        );
        assert!(text("poser-consent-dialog-stopped").len() <= POSE_NOTICE_BYTES, "{language}");
        let labels = [
            "poser-consent-dialog-yes",
            "poser-consent-dialog-always",
            "poser-consent-dialog-no",
            "poser-consent-dialog-stop",
        ]
        .map(text);
        assert!(labels.iter().all(|l| l.len() <= POSE_LABEL_BYTES), "{language}: {labels:?}");
        let [yes, always, no, _] = &labels;
        assert!(
            yes != no && always != yes && always != no,
            "{language}: the bridge tells the answers apart by their label"
        );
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
        action: PoseAction::Ask(Box::new(dialog())),
    };
    assert!(query.valid());
    assert_eq!(query.decode(b"[]"), Some(Reply::Pose));
    assert!(query.decode(b"[1]").is_none());
    let lsl = include_str!("../bridge/query.lsl");
    for guard in [
        "llDialog(target,",
        "[gYes, gAlways, gNo], POSE_DIALOG_CHANNEL)",
        "llDialog(sender, how, [gStop], POSE_DIALOG_CHANNEL)",
        "llDialog(target, notice, [gStop], POSE_DIALOG_CHANNEL)",
        &format!("integer STOP_CHANNEL = {POSE_STOP_CHANNEL};"),
        "llListFindList(gAsked, [sender])",
        "llListFindList(gGranted, [sender])",
        // the IM names the poser: its history shows who they said yes to
        "llInstantMessage(sender, llKey2Name(gOwner) + \"\\n\" + how)",
        "if (channel == STOP_CHANNEL && word == \"who\")",
        "|who|\" + (string)sender",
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
#[test]
fn yes_always_is_saved_and_a_plain_yes_is_not() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    assert!(state.status(peer) == Status::Accepted && state.saved.people().is_empty());

    let (world, peer, mut state) = fixture();
    always(&mut state, &world, peer, now);
    assert!(state.status(peer) == Status::Always && state.can_pose(&world, peer));
    let [person] = state.saved.people() else {
        panic!("one permission saved")
    };
    assert_eq!((person.id, person.name.as_str()), (peer, name(&world, peer).as_str()));
    assert!(person.since > 0);
    // they were just told how to stop: using it says nothing more
    state.in_use([peer], now);
    assert!(sent(&mut state, &world).is_empty());
}
#[test]
fn a_saved_permission_serves_in_the_next_region_once_the_bridge_holds_it() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    always(&mut state, &world, peer, now);
    region(&mut world, &mut state, now);
    // no bridge yet: their Stop would not be heard, so nobody is posed
    assert!(state.commands(&world, None, now).is_empty());
    assert!(state.status(peer) == Status::AlwaysWaiting && !state.can_pose(&world, peer));
    assert!(!state.request(&world, peer, now), "nothing to ask again");
    let handed = queries(&mut state, &world, session(10), now);
    let [hold] = handed.as_slice() else {
        panic!("one consent: {handed:?}")
    };
    assert_eq!((hold.peer, hold.what), (peer, "hold"));
    assert!(!state.can_pose(&world, peer), "not before the bridge answers");
    assert!(queries(&mut state, &world, session(10), now).is_empty(), "handed once");
    assert!(state.reply(hold.query, true, now));
    assert!(state.status(peer) == Status::Always && state.can_pose(&world, peer));
    assert!(!state.reply(hold.query, true, now) && !state.reply(Uuid::new_v4(), true, now));
}
#[test]
fn a_consent_the_bridge_did_not_take_is_handed_again_later() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    always(&mut state, &world, peer, now);
    region(&mut world, &mut state, now);
    let first = queries(&mut state, &world, session(10), now).remove(0);
    assert!(state.reply(first.query, false, now));
    assert!(state.status(peer) == Status::AlwaysWaiting);
    assert!(queries(&mut state, &world, session(10), now).is_empty(), "not at once");
    let again = queries(&mut state, &world, session(10), now + HOLD_RETRY).remove(0);
    assert!(state.reply(again.query, true, now + HOLD_RETRY));
    assert!(state.can_pose(&world, peer));
}
#[test]
fn a_restarted_bridge_is_handed_every_consent_in_force() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    sent(&mut state, &world);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    assert!(sent(&mut state, &world).is_empty(), "the bridge holds what it just heard");
    // a plain Yes keeps its request, which their Stop will name
    let handed = queries(&mut state, &world, session(10), now).remove(0);
    assert_eq!((handed.request, handed.peer, handed.what), (id, peer, "hold"));
    assert!(state.can_pose(&world, peer), "the pose goes on meanwhile");
    state.reply(handed.query, true, now);
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now);
    assert!(!state.can_pose(&world, peer));
}
#[test]
fn a_saved_permission_waits_and_then_ends_while_the_bridge_does_not_hold_it() {
    let (world, peer, mut state) = fixture();
    let start = Instant::now();
    always(&mut state, &world, peer, start);
    state.in_use([peer], start);
    // the script restarted: nothing new with it, what is posed goes on
    let handed = queries(&mut state, &world, session(10), start).remove(0);
    assert!(state.status(peer) == Status::AlwaysWaiting && state.can_pose(&world, peer));
    assert!(state.can_serve(&world, peer, true) && !state.can_serve(&world, peer, false));
    state.reply(handed.query, true, start);
    assert!(queries(&mut state, &world, session(10), start).is_empty());
    assert!(state.status(peer) == Status::Always);
    // the bridge taken off: the pose ends once their Stop was unheard for long
    let half = start + Duration::from_secs(15);
    assert!(state.commands(&world, None, start).is_empty() && state.commands(&world, None, half).is_empty());
    assert!(state.status(peer) == Status::AlwaysWaiting && state.can_pose(&world, peer) && state.notice.is_none());
    let late = start + Duration::from_secs(30);
    assert!(state.commands(&world, None, late).is_empty());
    assert!(!state.can_pose(&world, peer) && state.notice == Some("poser-consent-ended"));
    // still saved: it serves again once a bridge holds it
    assert!(state.status(peer) == Status::AlwaysWaiting);
    let mut now = late;
    for _ in 0..3 {
        now += Duration::from_millis(100);
        for query in queries(&mut state, &world, session(11), now) {
            state.reply(query.query, true, now);
        }
    }
    assert!(state.status(peer) == Status::Always && state.can_serve(&world, peer, false));
}
#[test]
fn a_plain_yes_outlives_a_bridge_taken_off() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    sent(&mut state, &world);
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    state.commands(&world, None, now);
    state.commands(&world, None, now + Duration::from_secs(300));
    assert!(state.status(peer) == Status::Accepted && state.can_pose(&world, peer));
}
#[test]
fn the_bridge_is_asked_one_thing_at_a_time_about_a_resident() {
    // its queries are separate HTTP requests, which may arrive in another order
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    assert!(state.request(&world, peer, now));
    let first = state.outgoing[&peer].id;
    let ask = queries(&mut state, &world, endpoint(), now).remove(0);
    state.cancel(peer);
    assert!(state.request(&world, peer, now));
    let second = state.outgoing[&peer].id;
    assert!(
        queries(&mut state, &world, endpoint(), now).is_empty(),
        "the first ask is on its way"
    );
    state.reply(ask.query, true, now);
    let forget = queries(&mut state, &world, endpoint(), now);
    assert!(
        matches!(forget.as_slice(), [s] if s.request == first && s.what == "forget"),
        "{forget:?}"
    );
    // not heard: it is said again, not at once, and still before the new ask
    state.reply(forget[0].query, false, now);
    assert!(queries(&mut state, &world, endpoint(), now).is_empty());
    assert!(state.crowd() == 1, "the script may still keep her");
    let later = now + HOLD_RETRY;
    let forget = queries(&mut state, &world, endpoint(), later);
    assert!(
        matches!(forget.as_slice(), [s] if s.request == first && s.what == "forget"),
        "{forget:?}"
    );
    state.reply(forget[0].query, true, later);
    let again = queries(&mut state, &world, endpoint(), later);
    assert!(
        matches!(again.as_slice(), [s] if s.request == second && s.what == "ask"),
        "{again:?}"
    );
}
/// Residents whose saved permission the bridge holds, all used at once: a
/// notice waits for each.
fn used_at_once<const N: usize>(state: &mut State, now: Instant) -> [Uuid; N] {
    // (a bridge already known: a new one starts from nothing)
    state.bridge = Some(endpoint().token);
    let residents: [Uuid; N] = std::array::from_fn(|n| Uuid::from_u128(5000 + n as u128));
    for id in residents {
        let grant = Grant {
            id: Uuid::new_v4(),
            always: true,
            used: false,
            unheard: None,
        };
        state.accepted.insert(id, grant);
        state.held.insert(id);
    }
    state.in_use(residents, now);
    residents
}
#[test]
fn the_bridge_shows_one_dialog_at_a_time() {
    // each keeps its script a second: the last of a burst would be answered
    // too late, and shown again
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    let [first, second, third, fourth, gone] = used_at_once(&mut state, now);
    let told = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(told.as_slice(), [s] if s.peer == first && s.what == "tell"), "{told:?}");
    // what shows nothing does not wait for it: a consent that ended, and a
    // saved one handed to the bridge
    state.cancel(gone);
    state.saved.add(saved::Person {
        id: peer,
        name: String::new(),
        since: 1,
    });
    let silent = queries(&mut state, &world, endpoint(), now);
    assert!(
        matches!(silent.as_slice(), [f, h] if (f.peer, f.what) == (gone, "forget") && (h.peer, h.what) == (peer, "hold")),
        "{silent:?}"
    );
    for s in &silent {
        state.reply(s.query, true, now);
    }
    assert!(queries(&mut state, &world, endpoint(), now).is_empty(), "the first is still shown");
    // shown or not, the next one goes with the bridge's reply
    state.reply(told[0].query, true, now);
    let told = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(told.as_slice(), [s] if s.peer == second && s.what == "tell"), "{told:?}");
    state.reply(told[0].query, false, now);
    let told = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(told.as_slice(), [s] if s.peer == third && s.what == "tell"), "{told:?}");
    // no reply at all: the others wait no longer than for any query
    let tells = |state: &mut State, at| {
        let mut sent = queries(state, &world, endpoint(), at);
        sent.retain(|s| s.what == "tell");
        sent.into_iter().map(|s| s.peer).collect::<Vec<_>>()
    };
    assert!(tells(&mut state, now + BUSY - Duration::from_millis(1)).is_empty());
    assert_eq!(tells(&mut state, now + BUSY), [fourth]);
}
#[test]
fn a_question_and_a_notice_wait_for_the_bridge_not_for_the_resident() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    state.bridge = Some(endpoint().token);
    assert!(state.request(&world, peer, now));
    let [first, second] = used_at_once(&mut state, now);
    // in the order they came
    let ask = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(ask.as_slice(), [s] if s.peer == peer && s.what == "ask"), "{ask:?}");
    assert!(queries(&mut state, &world, endpoint(), now).is_empty());
    // the bridge showed the question: nobody waits for its answer
    state.reply(ask[0].query, true, now);
    assert!(state.status(peer) == Status::Pending);
    let told = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(told.as_slice(), [s] if s.peer == first && s.what == "tell"), "{told:?}");
    // cancelled: the bridge forgets it at once
    state.cancel(peer);
    let forget = queries(&mut state, &world, endpoint(), now);
    assert!(
        matches!(forget.as_slice(), [s] if s.peer == peer && s.what == "forget"),
        "{forget:?}"
    );
    state.reply(forget[0].query, true, now);
    // cancelled before its turn: it is never shown
    assert!(state.request(&world, peer, now));
    assert!(queries(&mut state, &world, endpoint(), now).is_empty());
    state.cancel(peer);
    state.reply(told[0].query, true, now);
    let told = queries(&mut state, &world, endpoint(), now);
    assert!(matches!(told.as_slice(), [s] if s.peer == second && s.what == "tell"), "{told:?}");
    state.reply(told[0].query, true, now);
    assert!(queries(&mut state, &world, endpoint(), now).is_empty());
}
#[test]
fn the_bridge_is_never_handed_more_residents_than_it_keeps() {
    // a full script drops its oldest consent for one more: that resident's
    // Stop would not be heard
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    let full = |state: &mut State, count: u128| {
        state.accepted = (0..count)
            .map(|n| {
                let grant = Grant {
                    id: Uuid::from_u128(1000 + n),
                    always: false,
                    used: false,
                    unheard: None,
                };
                (Uuid::from_u128(5000 + n), grant)
            })
            .collect();
        state.held = state.accepted.keys().copied().collect();
    };
    state.saved.add(saved::Person {
        id: peer,
        name: String::new(),
        since: 1,
    });
    // (a bridge already known: a new one starts from nothing)
    state.bridge = Some(session(10).token);
    full(&mut state, KEPT as u128 - 1);
    let hold = queries(&mut state, &world, session(10), now);
    assert!(
        matches!(hold.as_slice(), [s] if s.peer == peer && s.what == "hold"),
        "room for one: {hold:?}"
    );
    state.reply(hold[0].query, false, now);
    state.retry.clear();
    full(&mut state, KEPT as u128);
    assert!(queries(&mut state, &world, session(10), now).is_empty());
    assert!(state.status(peer) == Status::AlwaysWaiting);
    // someone leaves: there is room once the script forgot them, not before
    let gone = *state.accepted.keys().next().unwrap();
    state.cancel(gone);
    let forget = queries(&mut state, &world, session(10), now);
    assert!(
        matches!(forget.as_slice(), [s] if s.peer == gone && s.what == "forget"),
        "{forget:?}"
    );
    state.reply(forget[0].query, true, now);
    let hold = queries(&mut state, &world, session(10), now);
    assert!(matches!(hold.as_slice(), [s] if s.peer == peer && s.what == "hold"), "{hold:?}");
    state.reply(hold[0].query, true, now);
    // what the script keeps: pairs, in lists of this many entries
    let lsl = include_str!("../bridge/query.lsl");
    for list in ["gGranted", "gAsked"] {
        assert!(lsl.contains(&format!("if (llGetListLength({list}) >= {})", KEPT * 2)), "{list}");
    }
    assert!(state.crowd() == KEPT);
    state.forget_always(peer);
    full(&mut state, KEPT as u128);
    state.saved.remove(peer);
    assert!(!state.request(&world, peer, now), "nor asked");
}
#[test]
fn the_first_use_of_a_meeting_is_told_and_the_next_ones_are_not() {
    let (mut world, peer, mut state) = fixture();
    let start = Instant::now();
    always(&mut state, &world, peer, start);
    let hold = |state: &mut State, world: &World, token, now| {
        let handed = queries(state, world, session(token), now).remove(0);
        assert_eq!(handed.what, "hold");
        state.reply(handed.query, true, now);
    };
    // the same meeting, in another region: they know
    region(&mut world, &mut state, start);
    hold(&mut state, &world, 10, start);
    state.in_use([peer], start);
    assert!(queries(&mut state, &world, session(10), start).is_empty());
    // away for longer than a meeting's pause
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.remove_idx(index);
    let later = start + MEETING;
    state.sync(&world, later);
    world.apply(NetEvent::ObjectUpdates {
        handle: 1,
        objects: vec![demo::poser::peer()],
    });
    region(&mut world, &mut state, later);
    hold(&mut state, &world, 11, later);
    // being there is not using it: nothing is shown to them
    assert!(queries(&mut state, &world, session(11), later).is_empty());
    state.in_use([peer], later);
    let told = queries(&mut state, &world, session(11), later).remove(0);
    assert_eq!((told.peer, told.what), (peer, "tell"));
    state.in_use([peer], later);
    assert!(queries(&mut state, &world, session(11), later).is_empty(), "told once");
    // a notice the bridge did not show is given again, not at once
    state.reply(told.query, false, later);
    state.in_use([peer], later);
    assert!(queries(&mut state, &world, session(11), later).is_empty());
    state.in_use([peer], later + HOLD_RETRY);
    let again = queries(&mut state, &world, session(11), later + HOLD_RETRY);
    assert!(matches!(again.as_slice(), [s] if s.what == "tell"), "{again:?}");
}
#[test]
fn their_stop_deletes_the_saved_permission_wherever_they_stand() {
    // posed, then stopped
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    let id = always(&mut state, &world, peer, now);
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now);
    assert!(state.saved.people().is_empty() && !state.can_pose(&world, peer));
    assert!(state.status(peer) == Status::Ask);
    assert_eq!(state.notice, Some("poser-consent-ended"));
    // held for another request, and out of our sight
    let (mut world, peer, mut state) = fixture();
    always(&mut state, &world, peer, now);
    let index = world.objects.index_of_uuid(&peer).unwrap();
    world.objects.remove_idx(index);
    state.sync(&world, now);
    assert!(state.saved.contains(peer), "leaving is not stopping");
    state.receive(&world, &wire(Uuid::new_v4(), PoseKind::Withdraw, peer), now);
    assert!(state.saved.people().is_empty());
}
#[test]
fn who_is_answered_with_our_name_and_how_long_the_consent_lasts() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    let own = aurora_net::AvatarNameData {
        id: world.agent_id,
        username: "jane.doe".into(),
        display_name: "Janey".into(),
        legacy_first: "Jane".into(),
        legacy_last: "Doe".into(),
        ..Default::default()
    };
    world.social.avatar_names.on_display_names(&[own], &[], None);
    // nothing accepted yet: nothing to answer
    assert!(state.request(&world, peer, now));
    let id = state.outgoing[&peer].id;
    sent(&mut state, &world);
    state.receive(&world, &wire(id, PoseKind::Who, peer), now);
    assert!(sent(&mut state, &world).is_empty());
    state.receive(&world, &wire(id, PoseKind::Accept, peer), now);
    // another consent's id is not theirs
    state.receive(&world, &wire(Uuid::new_v4(), PoseKind::Who, peer), now);
    assert!(sent(&mut state, &world).is_empty());
    state.receive(&world, &wire(id, PoseKind::Who, peer), now);
    let (query, request, plain) = notice(&mut state, &world, now);
    assert_eq!((request, plain.as_str()), (id, who("Janey (jane.doe)".into(), false).as_str()));
    assert!(plain.contains("Janey (jane.doe)"));
    assert!(state.reply(query, true, now) && state.can_pose(&world, peer));
    // typed again at once, it is answered once
    state.receive(&world, &wire(id, PoseKind::Who, peer), now);
    assert!(sent(&mut state, &world).is_empty());
    let later = now + WHO_PAUSE;
    state.receive(&world, &wire(id, PoseKind::Who, peer), later);
    assert_eq!(notice(&mut state, &world, later).2, plain);

    // "Yes, always" says so, and the first pose of a meeting is still told
    let (mut world, peer, mut state) = fixture();
    always(&mut state, &world, peer, now);
    region(&mut world, &mut state, now);
    let hold = queries(&mut state, &world, endpoint(), now).remove(0);
    state.reply(hold.query, true, now);
    state.told.clear();
    state.receive(&world, &wire(hold.request, PoseKind::Who, peer), now);
    let (query, _, kept) = notice(&mut state, &world, now);
    assert_eq!(kept, who(own_name(&world), true));
    assert_ne!(kept, who(own_name(&world), false));
    state.reply(query, true, now);
    state.in_use([peer], now);
    assert_eq!(notice(&mut state, &world, now).2, again());
}
#[test]
fn a_stop_right_after_who_leaves_nothing_held() {
    let (world, peer, mut state) = fixture();
    let now = Instant::now();
    let id = always(&mut state, &world, peer, now);
    state.receive(&world, &wire(id, PoseKind::Who, peer), now);
    let (query, ..) = notice(&mut state, &world, now);
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now);
    assert!(sent(&mut state, &world).is_empty(), "a forget could overtake the answer on its way");
    assert!(!state.reply(query, true, now) && !state.can_pose(&world, peer));
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
    // both heard before the answer left: there is no answer
    state.sync(&world, now + WHO_PAUSE);
    let id = always(&mut state, &world, peer, now + WHO_PAUSE);
    state.receive(&world, &wire(id, PoseKind::Who, peer), now + WHO_PAUSE);
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), now + WHO_PAUSE);
    assert!(sent(&mut state, &world).is_empty());
    // the notice of a use, waiting behind the answer to `who`, goes too: it
    // would hand the consent back after their Stop
    let later = now + WHO_PAUSE * 2;
    state.sync(&world, later);
    let id = always(&mut state, &world, peer, later);
    state.told.clear();
    state.receive(&world, &wire(id, PoseKind::Who, peer), later);
    let (query, ..) = notice(&mut state, &world, later);
    state.in_use([peer], later);
    assert!(sent(&mut state, &world).is_empty(), "one thing at a time");
    state.receive(&world, &wire(id, PoseKind::Withdraw, peer), later);
    state.reply(query, true, later);
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
    assert!(sent(&mut state, &world).is_empty());
}
#[test]
fn a_very_long_name_is_given_as_the_user_name() {
    let (mut world, ..) = fixture();
    let own = aurora_net::AvatarNameData {
        id: world.agent_id,
        username: "jane.doe".into(),
        display_name: "あ".repeat(NAME_BYTES / 3),
        legacy_first: "Jane".into(),
        legacy_last: "Doe".into(),
        ..Default::default()
    };
    world.social.avatar_names.on_display_names(&[own], &[], None);
    assert_eq!(own_name(&world), "Jane Doe");
}
/// The other side: `peer` asks us, through their bridge.
mod given {
    use super::super::given::{Entry, Given, Standing, dialog_channel};
    use super::*;
    use aurora_net::{ChatMessage, ChatSourceType, ChatType};

    const BRIDGE: Uuid = Uuid::from_u128(0x0727_b71d_u128 << 96 | 7);

    /// A dialog of `owner`'s bridge.
    fn dialog(owner: Uuid, buttons: &[&str]) -> NetEvent {
        NetEvent::ScriptDialog {
            sender: std::net::SocketAddr::from(([127, 0, 0, 1], 13000)),
            object_id: BRIDGE,
            object_name: crate::world::bridge::NAME.into(),
            owner_name: "Nova Resident".into(),
            owner_id: owner,
            message: "Texts are not read.".into(),
            channel: dialog_channel(BRIDGE),
            buttons: buttons.iter().map(|b| (*b).to_owned()).collect(),
        }
    }
    fn line(owner: Uuid, chat_type: ChatType) -> ChatMessage {
        ChatMessage {
            from_name: crate::world::bridge::NAME.into(),
            source_id: BRIDGE,
            owner_id: owner,
            source_type: ChatSourceType::Object,
            chat_type,
            region: Some(1),
            position: glam::Vec3::ZERO,
            message: "Posing stopped.".into(),
        }
    }
    fn press(label: &str) -> NetCommand {
        NetCommand::ScriptDialogReply {
            sender: None,
            object_id: BRIDGE,
            channel: dialog_channel(BRIDGE),
            index: 1,
            label: label.into(),
        }
    }
    const ASK: [&str; 3] = ["Oui", "Oui, toujours", "Non"];

    fn fixture() -> (World, Uuid, Given) {
        let (world, peer, _) = super::fixture();
        let mut given = Given::default();
        given.sync(&world, Instant::now());
        (world, peer, given)
    }
    /// `peer` asks, we press `label`, and their bridge tells us how to stop.
    fn accept(given: &mut Given, world: &World, peer: Uuid, label: &str, now: Instant) {
        given.heard(world, &dialog(peer, &ASK), now);
        given.sent(&press(label), now);
        given.heard(world, &dialog(peer, &["Arrêter"]), now);
    }
    fn only(given: &Given, world: &World, now: Instant) -> Entry {
        let entries = given.entries(world, now);
        let [entry] = entries.as_slice() else {
            panic!("one row: {entries:?}")
        };
        entry.clone()
    }

    #[test]
    fn yes_always_is_listed_once_their_bridge_confirms_it() {
        let (world, peer, mut given) = fixture();
        let now = Instant::now();
        given.heard(&world, &dialog(peer, &ASK), now);
        given.sent(&press("Oui, toujours"), now);
        assert!(given.is_empty(), "their bridge has not taken it yet");
        given.heard(&world, &dialog(peer, &["Arrêter"]), now);
        let entry = only(&given, &world, now);
        assert!(entry.id == peer && entry.since.is_some() && entry.standing == Standing::Here);
        assert_eq!(entry.name, "Nova Resident");
        // and the first pose of a later meeting changes nothing
        given.heard(&world, &dialog(peer, &["Arrêter"]), now + Duration::from_secs(600));
        assert_eq!(given.saved.people().len(), 1);
    }
    #[test]
    fn a_plain_yes_lasts_while_both_stay_in_the_region_and_a_no_gives_nothing() {
        let (mut world, peer, mut given) = fixture();
        let now = Instant::now();
        accept(&mut given, &world, peer, "Oui", now);
        assert!(only(&given, &world, now).since.is_none() && given.saved.people().is_empty());
        given.sync(&world, Instant::now());
        assert!(!given.is_empty());
        // we go to another region, and come back
        world.main_region = Some(2);
        given.sync(&world, Instant::now());
        assert!(given.is_empty());
        world.main_region = Some(1);
        given.sync(&world, Instant::now());
        // they leave
        accept(&mut given, &world, peer, "Oui", now);
        let index = world.objects.index_of_uuid(&peer).unwrap();
        world.objects.remove_idx(index);
        given.sync(&world, Instant::now());
        assert!(given.is_empty());
        // No: whatever comes next is not the reply to a Yes
        let (world, peer, mut given) = fixture();
        given.heard(&world, &dialog(peer, &ASK), now);
        given.sent(&press("Non"), now);
        assert!(given.is_empty());
        // a bridge before "Yes, always": two buttons, a plain Yes
        given.heard(&world, &dialog(peer, &["Yes", "No"]), now);
        given.sent(&press("Yes"), now);
        given.heard(&world, &dialog(peer, &["Stop"]), now);
        assert!(only(&given, &world, now).since.is_none());
    }
    #[test]
    fn stop_presses_their_button_and_the_row_goes_only_when_they_say_so() {
        let (world, peer, mut given) = fixture();
        let now = Instant::now();
        accept(&mut given, &world, peer, "Oui, toujours", now);
        let command = given.stop(&world, peer, now);
        let Some(NetCommand::ScriptDialogReply {
            object_id, channel, label, ..
        }) = command
        else {
            panic!("their Stop button: {command:?}")
        };
        assert_eq!((object_id, channel, label.as_str()), (BRIDGE, dialog_channel(BRIDGE), "Arrêter"));
        assert_eq!(only(&given, &world, now).standing, Standing::Stopping);
        // their script's errors are not that line, nor is anyone else's chat
        for chat in [
            line(peer, ChatType::Debug),
            line(Uuid::from_u128(5), ChatType::Other(9)),
            ChatMessage {
                from_name: "A hat".into(),
                ..line(peer, ChatType::Other(9))
            },
        ] {
            given.heard(&world, &NetEvent::Chat(chat), now);
            assert!(!given.is_empty());
        }
        // unanswered: the row stays and says so, and the next try is `stop`
        // in nearby chat, that button being perhaps an old bridge's
        let later = now + Duration::from_secs(9);
        assert_eq!(only(&given, &world, later).standing, Standing::NoAnswer { near: true });
        assert!(matches!(
            given.stop(&world, peer, later),
            Some(NetCommand::Chat { message, channel: POSE_STOP_CHANNEL, .. }) if message == "stop"
        ));
        given.heard(&world, &NetEvent::Chat(line(peer, ChatType::Other(9))), later);
        assert!(given.is_empty() && given.saved.people().is_empty());
    }
    #[test]
    fn a_new_stop_button_after_an_unanswered_stop_can_be_pressed() {
        // their bridge was off; worn again, it tells us that they use the
        // permission, with a button that is heard farther than chat
        let (mut world, peer, mut given) = fixture();
        let now = Instant::now();
        accept(&mut given, &world, peer, "Oui, toujours", now);
        let since = only(&given, &world, now).since;
        assert!(given.stop(&world, peer, now).is_some());
        let index = world.objects.index_of_uuid(&peer).unwrap();
        world.objects.get_mut(index).unwrap().position += glam::Vec3::splat(30.0);
        let later = now + Duration::from_secs(60);
        assert_eq!(only(&given, &world, later).standing, Standing::NoAnswer { near: false });
        given.heard(&world, &dialog(peer, &["Arrêter"]), later);
        let row = only(&given, &world, later);
        assert!(row.standing == Standing::Here && row.since == since, "{row:?}");
        assert!(matches!(
            given.stop(&world, peer, later),
            Some(NetCommand::ScriptDialogReply { .. })
        ));
    }
    #[test]
    fn a_teleport_inside_the_region_or_one_that_fails_takes_nobody_off_the_list() {
        // the poser did not move: their bridge holds our consent all along
        let (mut world, peer, mut given) = fixture();
        let now = Instant::now();
        accept(&mut given, &world, peer, "Oui", now);
        world.teleporting = true;
        given.sync(&world, now);
        assert_eq!(only(&given, &world, now).standing, Standing::Here);
        world.teleporting = false;
        given.sync(&world, now);
        let row = only(&given, &world, now);
        assert!(row.since.is_none() && row.standing == Standing::Here);
        assert!(given.stop(&world, peer, now).is_some());
        // a request on our screen meanwhile is still answered for what it is
        let (mut world, peer, mut given) = fixture();
        given.heard(&world, &dialog(peer, &ASK), now);
        world.teleporting = true;
        given.sync(&world, now);
        world.teleporting = false;
        given.sent(&press("Oui"), now);
        given.heard(&world, &dialog(peer, &["Arrêter"]), now);
        assert!(given.saved.people().is_empty() && only(&given, &world, now).since.is_none());
    }
    #[test]
    fn a_saved_permission_waits_for_the_next_meeting_to_be_stopped() {
        let (mut world, peer, mut given) = fixture();
        let now = Instant::now();
        accept(&mut given, &world, peer, "Oui, toujours", now);
        // another region: the button of before is dropped, nearby chat is left
        world.main_region = Some(2);
        given.sync(&world, Instant::now());
        world.main_region = Some(1);
        given.sync(&world, Instant::now());
        assert_eq!(only(&given, &world, now).standing, Standing::Near);
        let index = world.objects.index_of_uuid(&peer).unwrap();
        world.objects.get_mut(index).unwrap().position += glam::Vec3::splat(30.0);
        assert_eq!(only(&given, &world, now).standing, Standing::Far);
        assert!(given.stop(&world, peer, now).is_none(), "they would not hear it");
        assert_eq!(only(&given, &world, now).standing, Standing::Far, "nothing is waited for");
        world.objects.remove_idx(index);
        given.sync(&world, Instant::now());
        assert_eq!(only(&given, &world, now).standing, Standing::Away);
        assert!(given.stop(&world, peer, now).is_none());
        // on the map only: still in the region
        world.coarse.insert(1, vec![(peer, glam::Vec3::ZERO)]);
        assert_eq!(only(&given, &world, now).standing, Standing::Far);
        given.forget(peer);
        assert!(given.is_empty());
    }
    #[test]
    fn being_told_out_of_the_blue_is_a_saved_permission_and_the_reply_to_who_is_not() {
        let now = Instant::now();
        // answered on another computer, or on another viewer
        let (world, peer, mut given) = fixture();
        given.heard(&world, &dialog(peer, &["Arrêter"]), now);
        assert!(only(&given, &world, now).since.is_some());
        // we asked who: it does not say how long the permission lasts
        let (world, peer, mut given) = fixture();
        let who = NetCommand::Chat {
            message: " WHO".into(),
            channel: POSE_STOP_CHANNEL,
            chat_type: ChatType::Normal,
        };
        given.sent(&who, now);
        given.heard(&world, &dialog(peer, &["Arrêter"]), now);
        assert!(only(&given, &world, now).since.is_none());
        // an unanswered request is no "Yes, always" either
        let (world, peer, mut given) = fixture();
        given.heard(&world, &dialog(peer, &ASK), now);
        given.heard(&world, &dialog(peer, &["Arrêter"]), now);
        assert!(only(&given, &world, now).since.is_none());
    }
    #[test]
    fn only_another_residents_bridge_is_listened_to() {
        let (world, peer, mut given) = fixture();
        let now = Instant::now();
        let mut other_name = dialog(peer, &["Stop"]);
        let mut other_channel = dialog(peer, &["Stop"]);
        if let NetEvent::ScriptDialog { object_name, .. } = &mut other_name {
            *object_name = "Posing HUD".into();
        }
        if let NetEvent::ScriptDialog { channel, .. } = &mut other_channel {
            *channel += 1;
        }
        for event in [
            other_name,
            other_channel,
            dialog(world.agent_id, &["Stop"]),
            dialog(Uuid::nil(), &["Stop"]),
            dialog(peer, &[]),
            dialog(peer, &["1", "2", "3", "4"]),
        ] {
            given.heard(&world, &event, now);
        }
        assert!(given.is_empty());
        // the script's own channel, by the same rule
        let lsl = include_str!("../bridge/query.lsl");
        assert!(lsl.contains("POSE_DIALOG_CHANNEL = -0x40000000 - (integer)(\"0x\" + llGetSubString((string)llGetKey(), 0, 6));"));
        assert_eq!(dialog_channel(BRIDGE), -0x4000_0000 - 0x0072_7b71);
        // the one line it says to another resident is that posing stopped
        assert_eq!(lsl.matches("llRegionSayTo(").count(), 1);
        assert!(lsl.contains("llRegionSayTo(sender, 0, gStopped)"));
    }
    #[test]
    fn the_world_hears_them_whatever_the_viewer_shows() {
        let (mut world, peer, _) = super::fixture();
        world.apply(dialog(peer, &["Stop"]));
        assert_eq!(world.poser_given.saved.people().len(), 1);
        world.apply(NetEvent::Chat(line(peer, ChatType::Other(9))));
        assert!(world.poser_given.is_empty());
    }
    #[test]
    fn a_request_that_comes_with_our_arrival_is_answered_for_this_region_only() {
        let (mut world, peer, mut given) = fixture();
        let now = Instant::now();
        given.sync(&world, Instant::now());
        // the arrival and the request in the same batch of events: no frame
        // between them
        world.main_region = Some(2);
        given.heard(&world, &dialog(peer, &["Yes", "Yes, always", "No"]), now);
        given.sync(&world, Instant::now());
        given.sent(&press("Yes"), now);
        given.heard(&world, &dialog(peer, &["Stop"]), now);
        assert!(given.saved.people().is_empty() && !given.is_empty());
        // still not in sight: listed, and their Stop button is there
        given.sync(&world, now);
        assert_eq!(only(&given, &world, now).standing, Standing::Here);
        assert!(given.stop(&world, peer, now).is_some());
        // never seen: they were gone already
        given.sync(&world, now + Duration::from_secs(30));
        assert!(given.is_empty());
    }
}
#[test]
fn a_removed_permission_ends_the_pose_and_the_bridge_forgets_it() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    let id = always(&mut state, &world, peer, now);
    state.forget_always(peer);
    assert!(state.saved.people().is_empty() && !state.can_pose(&world, peer));
    assert_eq!(sent(&mut state, &world), [(id, peer, "forget")]);
    // removed while the bridge has not answered: forgotten too, and the late
    // answer gives nothing back
    always(&mut state, &world, peer, now);
    region(&mut world, &mut state, now);
    let handed = queries(&mut state, &world, session(10), now).remove(0);
    state.forget_always(peer);
    assert!(!state.reply(handed.query, true, now));
    let forgotten = queries(&mut state, &world, session(10), now).remove(0);
    assert_eq!((forgotten.request, forgotten.what), (handed.request, "forget"));
    assert!(!state.can_pose(&world, peer) && state.status(peer) == Status::Ask);
}
#[test]
fn a_muted_resident_or_another_account_gets_no_saved_permission() {
    let (mut world, peer, mut state) = fixture();
    let now = Instant::now();
    always(&mut state, &world, peer, now);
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
    region(&mut world, &mut state, now);
    assert!(queries(&mut state, &world, session(10), now).is_empty());
    assert!(!state.can_pose(&world, peer));
    // the next account's own file replaces the list at its login
    let (mut world, peer, mut state) = fixture();
    always(&mut state, &world, peer, now);
    world.agent_id = Uuid::from_u128(5);
    state.saved = saved::Permissions::default();
    state.sync(&world, now);
    assert!(state.status(peer) == Status::Ask && state.told.is_empty());
}
#[test]
fn saved_permissions_survive_the_file_and_a_removal_is_written() {
    let dir = std::env::temp_dir().join(format!("aurora-posing-{}", Uuid::new_v4()));
    let path = dir.join(saved::file_name("agni"));
    let person = |n: u128| saved::Person {
        id: Uuid::from_u128(n),
        name: format!("Resident {n}"),
        since: 1_790_000_000,
    };
    let mut list = saved::Permissions::load(path.clone());
    assert!(list.people().is_empty(), "no file yet");
    list.add(person(1));
    list.add(person(2));
    list.add(person(1));
    let mut list = saved::Permissions::load(path.clone());
    assert_eq!(list.people(), [person(2), person(1)]);
    assert!(list.remove(person(2).id) && !list.remove(person(2).id));
    assert_eq!(saved::Permissions::load(path.clone()).people(), [person(1)]);
    // a removal still not written: the file would give them back
    let mut list = saved::Permissions::load(path.clone());
    let (go, held) = std::sync::mpsc::channel::<()>();
    crate::saves::in_turn(path.clone(), move || {
        let _ = held.recv();
    });
    list.remove(person(1).id);
    let early = saved::Permissions::load_within(path.clone(), Duration::from_millis(20));
    assert!(early.people().is_empty());
    drop(go);
    assert!(saved::Permissions::load(path.clone()).people().is_empty(), "written since");
    // a damaged file asks everyone again rather than failing
    std::fs::write(&path, b"{").unwrap();
    assert!(saved::Permissions::load(path).people().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
