//! #6319: a group chat reopened at login ("Reopen conversations at login")
//! that later receives a ChatterBoxInvitation for a message also arriving
//! as IM_SESSION_SEND shows it, sounds it, counts it and writes it once
//! (`world::session_echo`). Everything else arrives as before: a message
//! sent twice, two senders saying the same, a chat opened by its
//! invitation, a snoozed chat reopening, a chat we open ourselves, a
//! conference, offline messages, blocked chats and senders.

use super::groups::dialog;
use super::*;
use aurora_net::{NetCommand, SessionInvite, SessionMethod};

const ME: Uuid = Uuid::from_u128(1);
const TESS: Uuid = Uuid::from_u128(7);
const ROB: Uuid = Uuid::from_u128(8);
const GROUP: Uuid = Uuid::from_u128(0x6E);
const CONFERENCE: Uuid = Uuid::from_u128(0xC0);

fn world() -> World {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.agent_id = ME;
    w.groups.groups.push(aurora_net::GroupMembership {
        id: GROUP,
        name: "Builders".into(),
        insignia: Uuid::nil(),
        powers: 0,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    });
    w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
    w
}

/// The grid's invitation for `session`; its sender's name without the
/// "Resident" the UDP message gives it.
fn invite(session: Uuid, from: Uuid, text: &str) -> SessionInvite {
    SessionInvite {
        session,
        from,
        from_name: if from == TESS { "tess.touch" } else { "Rob Ruby" }.into(),
        message: text.into(),
        session_name: "Builders".into(),
        offline: false,
        timestamp: 0,
    }
}

fn send(session: Uuid, from: Uuid, text: &str) -> InstantMessage {
    InstantMessage {
        from_agent_id: from,
        from_name: if from == TESS { "tess.touch Resident" } else { "Rob Ruby" }.into(),
        to_agent_id: ME,
        dialog: dialog::SESSION_SEND,
        session_id: session,
        message: text.into(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    }
}

/// A group chat rejoined at login: IM_SESSION_GROUP_START, its start reply.
fn reopened() -> World {
    let mut w = world();
    w.restore_saved_group_chat(GROUP);
    assert!(w.groups.sessions.contains_key(&GROUP), "rejoined");
    joined(&mut w, GROUP);
    w
}

fn joined(w: &mut World, session: Uuid) {
    assert!(
        w.on_group_event(NetEvent::SessionStarted {
            temp_session: session,
            session,
            success: true,
            error: String::new(),
            agents: Vec::new(),
        })
        .is_none()
    );
    w.groups.out.clear();
    w.im_messages.clear();
}

fn invited(w: &mut World, inv: SessionInvite) {
    assert!(w.on_group_event(NetEvent::SessionInvite(inv)).is_none());
}

fn texts(w: &World, session: Uuid) -> Vec<String> {
    w.social
        .ims
        .iter()
        .find(|s| s.other == session)
        .map(|s| s.lines.iter().filter(|l| l.kind == ChatKind::Im).map(|l| l.text.clone()).collect())
        .unwrap_or_default()
}

fn unread(w: &World, session: Uuid) -> usize {
    w.social.ims.iter().find(|s| s.other == session).map_or(0, |s| s.unread)
}

#[test]
fn a_reopened_chat_shows_once_a_message_its_invitation_repeats_in_either_order() {
    for invitation_first in [true, false] {
        let mut w = reopened();
        if invitation_first {
            invited(&mut w, invite(GROUP, TESS, "hello all"));
            assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "hello all ")));
        } else {
            assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "hello all")));
            invited(&mut w, invite(GROUP, TESS, " hello all"));
        }
        let order = if invitation_first { "invitation first" } else { "IM first" };
        assert_eq!(texts(&w, GROUP).len(), 1, "{order}: {:?}", texts(&w, GROUP));
        assert_eq!(unread(&w, GROUP), 1, "{order}: one unread");
        // the sound and the taskbar flash both come from this list
        assert_eq!(w.im_messages.len(), 1, "{order}: one sound and one flash");
        // the invitation is still accepted, as before
        assert!(
            w.groups.out.iter().any(|c| matches!(
                c,
                NetCommand::ChatSession {
                    method: SessionMethod::AcceptInvitation,
                    session: GROUP
                }
            )),
            "{order}"
        );
    }
}

#[test]
fn a_dropped_copy_raises_no_second_keyword_alert() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_im: true,
        words: "builders".into(),
        ..Default::default()
    }));
    for invitation_first in [true, false] {
        let mut w = reopened();
        w.attention.clear();
        if invitation_first {
            invited(&mut w, invite(GROUP, TESS, "builders meet now"));
            w.on_session_im_unfiltered(&send(GROUP, TESS, "builders meet now"));
        } else {
            w.on_session_im_unfiltered(&send(GROUP, TESS, "builders meet now"));
            invited(&mut w, invite(GROUP, TESS, "builders meet now"));
        }
        let alerts = w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
        assert_eq!(alerts, 1, "invitation first: {invitation_first}");
    }
    crate::keywords::set_for_this_thread(None);
}

#[test]
fn a_message_sent_twice_is_kept_back_to_back_and_after_its_echo() {
    let mut w = reopened();
    w.on_session_im_unfiltered(&send(GROUP, TESS, "again"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "again"));
    assert_eq!(texts(&w, GROUP), ["again", "again"], "back to back by the same path");
    // the invitation's copy matches one of them only
    invited(&mut w, invite(GROUP, TESS, "again"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "again"));
    assert_eq!(texts(&w, GROUP).len(), 3, "{:?}", texts(&w, GROUP));
    assert_eq!(w.im_messages.len(), 3);
}

#[test]
fn two_senders_with_the_same_text_are_both_kept() {
    let mut w = reopened();
    invited(&mut w, invite(GROUP, TESS, "hi"));
    w.on_session_im_unfiltered(&send(GROUP, ROB, "hi"));
    assert_eq!(texts(&w, GROUP), ["hi", "hi"]);
}

#[test]
fn a_chat_opened_by_its_invitation_is_unchanged() {
    // "Reopen conversations at login" off: the invitation opens the chat
    let mut w = world();
    invited(&mut w, invite(GROUP, TESS, "first"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "first"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "second"));
    assert_eq!(
        texts(&w, GROUP),
        ["first", "first", "second"],
        "nothing compared with the opening message"
    );
    assert!(w.im_messages[0].new_session);
}

#[test]
fn a_conference_invitation_is_unchanged() {
    let mut w = world();
    invited(&mut w, invite(CONFERENCE, ROB, "join us"));
    assert!(w.on_session_im_unfiltered(&send(CONFERENCE, ROB, "join us")));
    assert_eq!(texts(&w, CONFERENCE), ["join us", "join us"]);
}

#[test]
fn a_chat_we_open_ourselves_is_unchanged() {
    let mut w = world();
    w.start_group_chat(GROUP, true);
    joined(&mut w, GROUP);
    for (from, text) in [(TESS, "a"), (TESS, "a"), (ROB, "a"), (TESS, "b")] {
        assert!(w.on_session_im_unfiltered(&send(GROUP, from, text)));
    }
    assert_eq!(texts(&w, GROUP), ["a", "a", "a", "b"]);
    assert_eq!(unread(&w, GROUP), 4);
}

#[test]
fn a_snoozed_chat_reopens_with_its_message_once() {
    let mut w = world();
    invited(&mut w, invite(GROUP, TESS, "hi"));
    // 0 s: closed until its next message
    assert!(w.snooze_group_chat(GROUP, 0));
    w.im_messages.clear();
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "back")));
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "back")));
    assert_eq!(texts(&w, GROUP), ["back", "back"]);
    assert!(w.im_messages[0].new_session, "sounds as a new chat");
}

#[test]
fn offline_group_messages_are_unchanged() {
    let mut w = world();
    let mut offline = invite(GROUP, TESS, "while you were away");
    offline.offline = true;
    offline.timestamp = 1_700_000_000;
    invited(&mut w, offline.clone());
    let mut im = send(GROUP, TESS, "while you were away");
    im.offline = true;
    w.on_session_im_unfiltered(&im);
    invited(&mut w, offline);
    let shown = texts(&w, GROUP);
    assert_eq!(shown.len(), 3, "{shown:?}");
    assert!(
        shown[0].ends_with("while you were away") && shown[0] != "while you were away",
        "saved prefix"
    );
}

#[test]
fn a_blocked_group_chat_and_a_blocked_sender_stay_hidden() {
    let mut w = world();
    w.set_group_chat_blocked(GROUP, true);
    invited(&mut w, invite(GROUP, TESS, "hi"));
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "hi")));
    assert!(
        texts(&w, GROUP).is_empty() && !w.groups.sessions.contains_key(&GROUP),
        "blocked chat"
    );

    let mut w = reopened();
    w.mutes
        .add(
            mutes::Mute {
                id: ROB,
                name: "Rob Ruby".into(),
                kind: mutes::MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .expect("muted");
    invited(&mut w, invite(GROUP, ROB, "hi"));
    w.on_session_im_unfiltered(&send(GROUP, ROB, "hi"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "hi"));
    assert_eq!(texts(&w, GROUP), ["hi"], "only Tess's line");
}

#[test]
fn a_repeated_message_is_written_once_to_the_transcript() {
    use std::time::Duration;
    let root = std::env::temp_dir().join(format!("aurora-group-echo-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("temp folder");
    let mut w = world();
    w.chat_log = chat_log::ChatLog::in_folder(root.clone());
    w.chat_log.set_grid("agni".into());
    w.chat_log.login(w.agent_id);
    w.restore_saved_group_chat(GROUP);
    joined(&mut w, GROUP);
    invited(&mut w, invite(GROUP, TESS, "once"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "once"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "twice"));
    w.on_session_im_unfiltered(&send(GROUP, TESS, "twice"));
    assert!(w.chat_log.flush(Duration::from_secs(10)));
    let path = w.chat_log.file_of(&chat_log::names::group("Builders")).expect("group transcript");
    let log: Vec<String> = chat_log::store::read_tail(&path)
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.text)
        .collect();
    let count = |t: &str| log.iter().filter(|l| l.trim_end().ends_with(t)).count();
    assert_eq!((count("once"), count("twice")), (1, 2), "{log:?}");
    std::fs::remove_dir_all(&root).expect("temp folder removed");
}

/// A saved chat still waiting for the mute list's reply at login
/// (`restoring`) has sent no IM_SESSION_GROUP_START: the grid has not seen
/// us join, so its invitation is the only copy of the message, as for a
/// chat opened by its invitation. A later IM_SESSION_SEND with the same
/// text is a new message, kept.
#[test]
fn an_invitation_while_the_chat_is_restoring_opens_it_as_before() {
    let mut w = world();
    w.prepare_saved_group_chat(GROUP);
    assert!(w.groups.restoring.contains(&GROUP));
    invited(&mut w, invite(GROUP, TESS, "morning"));
    assert!(!w.groups.restoring.contains(&GROUP), "the invitation joined it");
    let starts = w
        .groups
        .out
        .iter()
        .filter(|c| matches!(c, NetCommand::SendImDialog { dialog: d, .. } if *d == dialog::SESSION_GROUP_START))
        .count();
    assert_eq!(starts, 0, "no rejoin of our own");
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "morning")));
    assert_eq!(texts(&w, GROUP), ["morning", "morning"]);
}

/// An invitation for a chat already open, with no IM_SESSION_SEND copy:
/// shown once, one sound, one unread, one keyword alert.
#[test]
fn an_invitation_alone_in_an_open_chat_is_shown_and_alerts_once() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_im: true,
        words: "builders".into(),
        ..Default::default()
    }));
    let mut w = reopened();
    w.attention.clear();
    invited(&mut w, invite(GROUP, TESS, "builders meet now"));
    assert_eq!(texts(&w, GROUP), ["builders meet now"]);
    assert_eq!((unread(&w, GROUP), w.im_messages.len()), (1, 1));
    let alerts = w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
    assert_eq!(alerts, 1);
    crate::keywords::set_for_this_thread(None);
}

/// An OmniFilter rule that replaces two different messages with the same
/// text: they are two messages, both shown, in either order. The copies are
/// matched on the body as received; what is shown is the replacement.
#[test]
fn two_messages_a_filter_replaces_alike_are_both_shown() {
    use crate::omnifilter::{DEFAULT_SET, Engine, Rule, RuleSet};
    let filtered = |w: &mut World| {
        let mut rule = Rule::new("sales");
        rule.enabled = true;
        rule.content = "sale".into();
        rule.chat_replace = "ad".into();
        w.omnifilter = Engine::with_sets(vec![RuleSet {
            name: DEFAULT_SET.into(),
            rules: vec![rule],
        }]);
        w.omnifilter.enabled = true;
    };
    for invitation_first in [true, false] {
        let order = if invitation_first { "invitation first" } else { "IM first" };
        let mut w = reopened();
        filtered(&mut w);
        if invitation_first {
            invited(&mut w, invite(GROUP, TESS, "sale one"));
            w.apply(NetEvent::InstantMessage(send(GROUP, TESS, "sale two")));
        } else {
            w.apply(NetEvent::InstantMessage(send(GROUP, TESS, "sale one")));
            invited(&mut w, invite(GROUP, TESS, "sale two"));
        }
        let shown = texts(&w, GROUP);
        assert_eq!(shown.len(), 2, "{order}: {shown:?}");
        assert!(shown.iter().all(|t| t.contains("ad") && !t.contains("sale")), "{order}: {shown:?}");
        assert_eq!((unread(&w, GROUP), w.im_messages.len()), (2, 2), "{order}");
        // the same message by both paths is still shown once, filtered
        let mut w = reopened();
        filtered(&mut w);
        if invitation_first {
            invited(&mut w, invite(GROUP, TESS, "sale one"));
            w.apply(NetEvent::InstantMessage(send(GROUP, TESS, "sale one")));
        } else {
            w.apply(NetEvent::InstantMessage(send(GROUP, TESS, "sale one")));
            invited(&mut w, invite(GROUP, TESS, "sale one"));
        }
        let shown = texts(&w, GROUP);
        assert_eq!(shown.len(), 1, "{order}: {shown:?}");
        assert!(!shown[0].contains("sale"), "{order}: {shown:?}");
    }
}

/// A keyword that counts the speaker's name and matches only the name the
/// IM_SESSION_SEND path writes ("tess.touch Resident"; the invitation says
/// "tess.touch"): the message alerts once in either order, never twice and
/// never not at all.
#[test]
fn a_speaker_name_keyword_only_the_im_copy_matches_alerts_once() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_im: true,
        speakers_name: true,
        words: "resident".into(),
        ..Default::default()
    }));
    for invitation_first in [true, false] {
        let mut w = reopened();
        w.attention.clear();
        if invitation_first {
            invited(&mut w, invite(GROUP, TESS, "hello all"));
            w.on_session_im_unfiltered(&send(GROUP, TESS, "hello all"));
        } else {
            w.on_session_im_unfiltered(&send(GROUP, TESS, "hello all"));
            invited(&mut w, invite(GROUP, TESS, "hello all"));
        }
        assert_eq!(texts(&w, GROUP), ["hello all"], "invitation first: {invitation_first}");
        let alerts = w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
        assert_eq!(alerts, 1, "invitation first: {invitation_first}");
    }
    crate::keywords::set_for_this_thread(None);
}

/// A snoozed chat reopened by a message asks for its history only once its
/// start reply comes. An invitation copy dropped before that reply still
/// sets where the server's history stops, or the history would bring the
/// message back.
#[test]
fn a_dropped_invitation_still_sets_the_history_cutoff() {
    let mut w = world();
    invited(&mut w, invite(GROUP, TESS, "hi"));
    assert!(w.snooze_group_chat(GROUP, 0));
    w.groups.out.clear();
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "back")));
    invited(&mut w, invite(GROUP, TESS, "back"));
    assert_eq!(texts(&w, GROUP), ["back"], "the invitation copy is dropped");
    let fetches = w
        .groups
        .out
        .iter()
        .filter(|c| {
            matches!(
                c,
                NetCommand::ChatSession {
                    method: SessionMethod::FetchHistory,
                    session: GROUP
                }
            )
        })
        .count();
    assert_eq!(fetches, 1, "the invitation asks for the history");
    assert_eq!(
        w.session_lines(GROUP).log.opener(),
        Some(&transcripts::Opener::Message(TESS, "back".into())),
        "it stops before the message"
    );
}

/// The grid closes the session and the chat is joined again: the record is
/// kept, but the messages of the closed session are never taken for the
/// other copies of the new one's.
#[test]
fn a_session_the_grid_closed_forgets_its_messages() {
    let mut w = reopened();
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "hi")));
    assert!(
        w.on_group_event(NetEvent::SessionClosed {
            session: GROUP,
            reason: String::new(),
        })
        .is_none()
    );
    assert!(w.groups.sessions.contains_key(&GROUP), "the record is kept");
    joined(&mut w, GROUP);
    invited(&mut w, invite(GROUP, TESS, "hi"));
    assert_eq!(texts(&w, GROUP), ["hi", "hi"], "a message of the new session");
}

/// An ad hoc conference already open stays as on main: a message that comes
/// both as IM_SESSION_SEND and in an invitation shows twice, in either
/// order. Only group chats are matched.
#[test]
fn an_open_conference_keeps_both_copies_as_before() {
    for invitation_first in [true, false] {
        let mut w = world();
        invited(&mut w, invite(CONFERENCE, ROB, "join us"));
        assert!(w.groups.sessions.get(&CONFERENCE).is_some_and(|s| !s.group), "a conference");
        w.im_messages.clear();
        if invitation_first {
            invited(&mut w, invite(CONFERENCE, ROB, "see you"));
            assert!(w.on_session_im_unfiltered(&send(CONFERENCE, ROB, "see you")));
        } else {
            assert!(w.on_session_im_unfiltered(&send(CONFERENCE, ROB, "see you")));
            invited(&mut w, invite(CONFERENCE, ROB, "see you"));
        }
        assert_eq!(
            texts(&w, CONFERENCE),
            ["join us", "see you", "see you"],
            "invitation first: {invitation_first}"
        );
        assert_eq!(w.im_messages.len(), 2, "invitation first: {invitation_first}");
    }
}

/// How a group chat's session can end without the grid's
/// ChatterBoxSessionClose, the record kept: the accepted invitation's 404,
/// a failed start reply, the group left.
#[derive(Debug, Clone, Copy)]
enum Ending {
    NotFound,
    StartFailed,
    GroupDropped,
}

fn end_session(w: &mut World, ending: Ending) {
    let ev = match ending {
        Ending::NotFound => NetEvent::ChatSessionReply {
            method: SessionMethod::AcceptInvitation,
            session: GROUP,
            result: None,
            not_found: true,
        },
        Ending::StartFailed => NetEvent::SessionStarted {
            temp_session: GROUP,
            session: GROUP,
            success: false,
            error: String::new(),
            agents: Vec::new(),
        },
        Ending::GroupDropped => NetEvent::GroupDropped(GROUP),
    };
    assert!(w.on_group_event(ev).is_none(), "{ending:?}");
    assert!(
        w.groups.sessions.get(&GROUP).is_some_and(|s| s.closed),
        "{ending:?}: closed, the record kept"
    );
}

/// Every ending forgets the session's messages, not only the grid's close:
/// after a rejoin with the same id, a new message is never taken for the
/// other copy of one the ended session showed.
#[test]
fn a_session_ended_any_way_forgets_its_messages() {
    for ending in [Ending::NotFound, Ending::StartFailed, Ending::GroupDropped] {
        let mut w = reopened();
        assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "hi")));
        end_session(&mut w, ending);
        joined(&mut w, GROUP);
        invited(&mut w, invite(GROUP, TESS, "hi"));
        assert_eq!(texts(&w, GROUP), ["hi", "hi"], "{ending:?}: a message of the new session");
    }
}

/// A message that still comes in once the session ended is not recorded:
/// the rejoined session's own message, by the other path, is shown.
#[test]
fn a_message_after_the_session_ended_is_not_recorded() {
    for ending in [Ending::NotFound, Ending::StartFailed, Ending::GroupDropped] {
        let mut w = reopened();
        end_session(&mut w, ending);
        assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "late")));
        joined(&mut w, GROUP);
        invited(&mut w, invite(GROUP, TESS, "late"));
        assert_eq!(texts(&w, GROUP), ["late", "late"], "{ending:?}");
    }
    let mut w = reopened();
    assert!(
        w.on_group_event(NetEvent::SessionClosed {
            session: GROUP,
            reason: String::new(),
        })
        .is_none()
    );
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "late")));
    joined(&mut w, GROUP);
    invited(&mut w, invite(GROUP, TESS, "late"));
    assert_eq!(texts(&w, GROUP), ["late", "late"], "after the grid's close");
}

/// A snoozed chat's reopening message is recorded before its start reply;
/// the reply keeps it, so its invitation copy after the reply still matches.
#[test]
fn a_snoozed_chat_keeps_its_reopening_message_across_the_start_reply() {
    let mut w = world();
    invited(&mut w, invite(GROUP, TESS, "hi"));
    assert!(w.snooze_group_chat(GROUP, 0));
    assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "back")));
    joined(&mut w, GROUP);
    invited(&mut w, invite(GROUP, TESS, "back"));
    assert_eq!(texts(&w, GROUP), ["back"], "the invitation copy is dropped");
}

/// An invitation into a chat whose session ended is the opening invitation
/// of a new session: as on main, it raises no keyword alert. Both copies of
/// its message show (the matching follows one session), and the one alert
/// comes from the IM_SESSION_SEND copy.
#[test]
fn an_invitation_into_an_ended_session_alerts_as_on_main() {
    crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
        on: true,
        in_im: true,
        words: "builders".into(),
        ..Default::default()
    }));
    let keyword_alerts = |w: &World| w.attention.iter().filter(|a| a.cause == attention::Cause::Keyword).count();
    for ending in [None, Some(Ending::NotFound), Some(Ending::StartFailed), Some(Ending::GroupDropped)] {
        let mut w = reopened();
        match ending {
            Some(ending) => end_session(&mut w, ending),
            None => assert!(
                w.on_group_event(NetEvent::SessionClosed {
                    session: GROUP,
                    reason: String::new(),
                })
                .is_none()
            ),
        }
        w.attention.clear();
        invited(&mut w, invite(GROUP, TESS, "builders meet now"));
        assert_eq!(keyword_alerts(&w), 0, "{ending:?}: the invitation raises none");
        assert!(w.on_session_im_unfiltered(&send(GROUP, TESS, "builders meet now")));
        assert_eq!(keyword_alerts(&w), 1, "{ending:?}: one, from the IM copy");
        assert_eq!(
            texts(&w, GROUP),
            ["builders meet now", "builders meet now"],
            "{ending:?}: both copies, as on main"
        );
    }
    crate::keywords::set_for_this_thread(None);
}
