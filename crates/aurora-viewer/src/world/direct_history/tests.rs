// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llimprocessing.cpp, newview/llimprocessing.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The direct-IM history in a World: the manager on a temporary folder,
//! the transcript thread for real, no network.

use super::*;
use crate::scene::avatar::AvatarLibrary;
use crate::world::chat_log;
use crate::world::chat_log::service::csv::ArchiveScan;
use crate::world::chat_log::service::message::TimeSource;
use crate::world::chat_service::storage::{STATE_NAME, archive_name};
use crate::world::groups::SessionInfo;
use crate::world::mutes::{Mute, MuteType};
use crate::world::status::AUTO_RESPONSE;
use aurora_net::InstantMessage;
use aurora_net::chat_service::{HistoryRow, TimeUuidKey, UUID_EPOCH, direct_conversation_id, format_time_uuid};
use std::path::{Path, PathBuf};

const ME: Uuid = Uuid::from_u128(1);
const JANE: Uuid = Uuid::from_u128(2);

#[test]
fn reopened_history_and_the_im_tab_have_distinct_read_tokens() {
    let mut service = ChatService::default();
    let tab = service.next_read();
    service.views.insert(
        JANE,
        DirectView {
            token: tab,
            loading: true,
            ..DirectView::default()
        },
    );
    let old_preview = service.next_read();
    service.preview = Some((
        JANE,
        DirectView {
            token: old_preview,
            loading: true,
            ..DirectView::default()
        },
    ));
    let new_preview = service.next_read();
    service.preview = Some((
        JANE,
        DirectView {
            token: new_preview,
            loading: true,
            ..DirectView::default()
        },
    ));

    assert!(!service.read_is_current(JANE, old_preview));
    assert!(service.read_is_current(JANE, tab));
    assert!(service.read_is_current(JANE, new_preview));
    service.views.clear();
    assert!(!service.read_is_current(JANE, tab));
    assert!(service.read_is_current(JANE, new_preview));
}

fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aurora-direct-history-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn service_dir(root: &Path) -> PathBuf {
    root.join("chat_service")
}

fn world(root: &Path) -> World {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.chat_log = chat_log::ChatLog::in_folder(root.join("accounts"));
    w.chat_log.set_grid("agni".into());
    w.agent_id = ME;
    w.chat_log.login(ME);
    w.chat_service.enabled = true;
    w.chat_service_start_in(service_dir(root));
    w
}

fn im(text: &str, offline: bool, timestamp: u32) -> InstantMessage {
    InstantMessage {
        from_agent_id: JANE,
        from_name: "Jane Doe".into(),
        to_agent_id: ME,
        dialog: 0,
        session_id: JANE,
        message: text.into(),
        offline,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp,
    }
}

/// 2026-08-12 12:00 UTC.
const BASE: u64 = 1_786_536_000;

/// Jane's automatic response (IM_DO_NOT_DISTURB_AUTO_RESPONSE).
fn auto_response(text: &str) -> InstantMessage {
    InstantMessage {
        dialog: AUTO_RESPONSE,
        ..im(text, false, 0)
    }
}

/// Row `n`, `n` seconds after `BASE`.
fn row(n: u64, text: &str) -> HistoryRow {
    row_at(BASE + n, text, 0)
}

/// A row of Jane's recorded at `secs` (UTC seconds), of IM dialog `dialog`.
fn row_at(secs: u64, text: &str, dialog: u8) -> HistoryRow {
    let key = TimeUuidKey {
        ticks: UUID_EPOCH + secs * 10_000_000,
        tail: [i8::MIN, 0, 0, 0, 0, 0, 0, 0],
    };
    let created = chrono::DateTime::from_timestamp(secs as i64, 0).unwrap();
    HistoryRow {
        conversation_id: direct_conversation_id(ME, JANE),
        msg_id: format_time_uuid(&key),
        key,
        from_id: JANE,
        from_name: "Jane Doe".into(),
        message: text.into(),
        dialog: dialog.into(),
        created_at: created.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    }
}

fn archive(root: &Path, rows: &[HistoryRow]) {
    let mut s = Storage::new(service_dir(root), ME);
    s.publish_rows(JANE, rows, false, ArchiveScan::default()).expect("archive written");
}

fn texts(w: &World) -> Vec<(String, Origin)> {
    w.social.ims[0].lines.iter().map(|l| (l.text.clone(), l.origin)).collect()
}

fn clean(w: &World, root: &Path) {
    assert!(w.chat_log.flush(Duration::from_secs(10)));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_archive_comes_back_as_history_without_touching_unread() {
    let root = temp();
    archive(&root, &[row(1, "from the service"), row(2, "and again")]);
    let mut w = world(&root);
    w.on_im(im("hello", false, 0));
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    assert_eq!(
        texts(&w),
        [
            ("from the service".to_owned(), Origin::Log),
            ("and again".to_owned(), Origin::Log),
            ("hello".to_owned(), Origin::Live)
        ]
    );
    let s = &w.social.ims[0];
    assert_eq!(s.unread, 1, "history is never unread");
    assert_eq!(s.lines[0].source, JANE);
    // a direct conversation's history: its names looked up when drawn
    let private: Vec<bool> = s.lines.iter().map(|l| l.private_history).collect();
    assert_eq!(private, [true, true, false]);
    assert!(!w.chat_service.view_loading(JANE));
    clean(&w, &root);
}

#[test]
fn complete_archive_deduplicates_offline_ims_on_the_next_login() {
    let root = temp();
    let mut rows = Vec::new();
    {
        let mut w = world(&root);
        for i in 0..10 {
            let text = format!("offline message {i}");
            let sent = BASE + i * 60;
            rows.push(row_at(sent, &text, 0));
            w.on_im(im(&text, true, sent as u32));
        }
        w.chat_service_settle();
        assert!(w.chat_log.settle(Duration::from_secs(10)));
        assert!(w.chat_log.flush(Duration::from_secs(10)));
        let path = w.chat_log.file_of("Jane Doe").unwrap();
        let transcript = std::fs::read_to_string(path).unwrap();
        for row in &rows {
            assert!(transcript.contains(&row.message), "offline delivery was logged");
        }
        w.chat_service_logout();
    }
    rows.push(row_at(BASE + 900, "another archived message", 0));
    archive(&root, &rows);
    let mut w = world(&root);
    w.on_im(im("online now", false, 0));
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    let actual = texts(&w);
    assert_eq!(actual.len(), 12, "eleven history rows and one live IM");
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(actual[index], (row.message.clone(), Origin::Log));
    }
    assert_eq!(actual[11], ("online now".to_owned(), Origin::Live));
    clean(&w, &root);
}

/// A history row without a sender id whose name is not recognised takes
/// the other resident for its picture and its profile, never for its name:
/// one we wrote under an earlier account name keeps it.
#[test]
fn a_service_row_under_another_name_keeps_it() {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.agent_id = ME;
    w.social.avatar_names.on_display_names(
        &[aurora_net::AvatarNameData {
            id: JANE,
            username: "jane.doe".into(),
            display_name: "Janie".into(),
            legacy_first: "Jane".into(),
            legacy_last: "Doe".into(),
            ..Default::default()
        }],
        &[],
        Some(3600),
    );
    let message = |from: &str, from_id: Option<Uuid>| HistoryMessage {
        from: from.into(),
        from_id,
        message: "hello".into(),
        timestamp: Some(BASE as i32),
        is_history: true,
        ..Default::default()
    };
    let rows = [
        message("Jane Doe", None),
        message("Myold Name", None),
        message("Jane Doe", Some(JANE)),
    ];
    let lines = w.service_lines(rows.iter(), Some(JANE));
    let sources: Vec<Uuid> = lines.iter().map(|l| l.source).collect();
    assert_eq!(sources, [JANE, JANE, JANE]);
    let senders: Vec<String> = lines.iter().map(|l| crate::ui::chat::sender_name(&w, "Me", l)).collect();
    assert_eq!(senders, ["Janie", "Myold Name", "Janie"]);
}

#[test]
fn history_off_shows_no_rows_and_the_manager_still_runs() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let mut w = world(&root);
    w.chat_log.cfg.show_history = false;
    w.on_im(im("hello", false, 0));
    w.chat_service_settle();
    assert_eq!(texts(&w), [("hello".to_owned(), Origin::Live)]);
    assert!(w.chat_service.running());
    clean(&w, &root);
}

#[test]
fn an_offline_message_is_captured_at_its_send_time_with_its_own_text() {
    let root = temp();
    let mut w = world(&root);
    w.on_im(im("while you were away", true, BASE as u32));
    w.chat_service_settle();
    let line = &w.social.ims[0].lines[0];
    assert!(line.text.ends_with("while you were away") && line.text != "while you were away");
    let c = &w.chat_service.views[&JANE].captures[0];
    assert_eq!(c.context.original_text.as_deref(), Some("while you were away"));
    assert_eq!(c.context.time_source, Some(TimeSource::Sent));
    assert_eq!(c.timing.timestamp, BASE as u32);
    // online: the receipt time, the text as shown
    w.on_im(im("now", false, 0));
    let c = w.chat_service.views[&JANE].captures.last().unwrap();
    assert_eq!(c.context.time_source, Some(TimeSource::Receipt));
    assert_eq!(c.context.original_text.as_deref(), Some("now"));
    assert!(c.timing.timestamp > 0);
    clean(&w, &root);
}

/// A slow login supplies -8 s; the live capture and transcript are made
/// once, before an accepted HTTP Date. The original capture must be
/// corrected in place and an already displayed history recomposed, even
/// without a new archive or preview. One receipt may consume only one
/// service occurrence of the same words (#6215).
#[test]
fn a_provisional_receipt_reconciles_the_same_live_line_after_clock_refinement() {
    use crate::ui::bars::clock::{GridClock, GridReading};

    let root = temp();
    let mut w = world(&root);
    w.chat_service_settle();
    assert!(w.chat_service.manager.service_presentation_allowed());
    let mut clock = GridClock::new();
    let t0 = Instant::now();
    clock.begin_login(t0);
    let correction = clock.login(t0, -8);
    let computer = UNIX_EPOCH + Duration::from_secs(BASE);
    let (captured, provisional_receipt) = clock.capture_receipt(computer, t0, correction);
    let now = unix_secs(captured);
    let text = "hello again";
    let mut timestamp = 0;
    let context = capture_live_message(text, &mut timestamp, &incoming_context(None, true), now);
    w.social.session_mut(JANE).lines.push_back(ChatLine {
        time: computer,
        from: "Jane Doe".into(),
        text: text.into(),
        kind: ChatKind::Im,
        source: JANE,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    });
    w.social.ims[0].unread = 1;
    w.direct_capture(
        JANE,
        computer,
        text,
        context,
        CaptureTiming {
            timestamp,
            logged_at: now,
            provisional_receipt,
        },
    );
    assert!(w.chat_service.provisional_receipts.contains(&JANE));
    let plaintext = HistoryMessage {
        from: "Jane Doe".into(),
        message: text.into(),
        legacy_wall_time: Some(f64::from(now / 60 * 60) - 7.0 * 3600.0),
        is_history: true,
        ..HistoryMessage::default()
    };
    let stored = stitch::service_message(&row(0, text), ME, JANE);
    w.chat_service
        .views
        .get_mut(&JANE)
        .unwrap()
        .history
        .set_loaded(vec![plaintext.clone(), stored.clone()]);
    w.direct_place(JANE);
    assert_eq!(texts(&w).len(), 2, "the service copy is outside the original receipt window");
    assert_eq!(w.direct_live_rows(JANE)[0].timestamp, Some(BASE as i32 - 8));

    let wall_ms = BASE as i64 * 1000;
    let quick = GridReading {
        sent_ms: wall_ms + 12_000,
        received_ms: wall_ms + 12_300,
        round_trip_ms: 300,
        date_ms: wall_ms + 12_000,
        source: aurora_net::caps::GridReply::ChatService,
    };
    let (refined, _) = clock.reply(t0 + Duration::from_millis(12_300), quick).unwrap();
    assert_eq!(refined, 0);
    w.refine_direct_receipts(clock.first_refinement().unwrap());
    let live = w.direct_live_rows(JANE);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].timestamp, Some(BASE as i32));
    assert_eq!(
        live[0].log_timestamp,
        Some(BASE as i32 - 8),
        "the plaintext was written in the previous minute"
    );
    assert_eq!(texts(&w), [(text.to_owned(), Origin::Live)]);
    let repeat = stitch::service_message(&row(1, text), ME, JANE);
    w.chat_service
        .views
        .get_mut(&JANE)
        .unwrap()
        .history
        .set_loaded(vec![plaintext, stored, repeat]);
    w.direct_place(JANE);
    let lines = texts(&w);
    assert_eq!(lines.len(), 2, "one distinct repeated service occurrence must survive: {lines:?}");
    assert_eq!(lines.iter().filter(|(_, origin)| *origin == Origin::Live).count(), 1);
    assert_eq!(lines.iter().filter(|(_, origin)| *origin == Origin::Log).count(), 1);
    assert_eq!(w.social.ims[0].unread, 1);
    assert_eq!(
        w.social.ims[0].lines.iter().find(|line| line.origin == Origin::Live).unwrap().time,
        computer
    );
    assert!(w.chat_service.provisional_receipts.is_empty());
    assert!(w.chat_service.views[&JANE].captures[0].timing.provisional_receipt.is_none());
    clean(&w, &root);
}

#[test]
fn a_receipt_refinement_does_not_cross_a_clock_step_or_change_a_stable_capture() {
    use crate::ui::bars::clock::{GridClock, GridReading};

    let mut clock = GridClock::new();
    let t0 = Instant::now();
    let computer = UNIX_EPOCH + Duration::from_secs(BASE);
    clock.begin_login(t0);
    let correction = clock.login(t0, -8);
    let (captured, provisional_receipt) = clock.capture_receipt(computer, t0, correction);
    let now = unix_secs(captured);
    let mut timing = CaptureTiming {
        timestamp: now,
        logged_at: now,
        provisional_receipt,
    };
    let wall_ms = BASE as i64 * 1000;
    let quick_after_step = GridReading {
        sent_ms: wall_ms + 32_000,
        received_ms: wall_ms + 32_300,
        round_trip_ms: 300,
        date_ms: wall_ms + 12_000,
        source: aurora_net::caps::GridReply::ChatService,
    };
    let (refined, _) = clock.reply(t0 + Duration::from_millis(12_300), quick_after_step).unwrap();
    assert_eq!(refined, -20);
    let first = clock.first_refinement().unwrap();
    assert!(!timing.refine_receipt(first), "the computer's clock stepped by 20 seconds");
    assert_eq!(timing.timestamp, now);
    assert_eq!(timing.logged_at, now);
    assert!(timing.provisional_receipt.is_none());

    let (stable, pending) = clock.capture_receipt(computer + Duration::from_secs(33), t0 + Duration::from_secs(13), refined);
    assert!(pending.is_none(), "the first refinement already arrived");
    let stable = unix_secs(stable);
    let mut stable_timing = CaptureTiming {
        timestamp: stable,
        logged_at: stable,
        provisional_receipt: pending,
    };
    let mut offline = CaptureTiming {
        timestamp: BASE as u32 - 3600,
        logged_at: now,
        provisional_receipt: None,
    };
    assert!(!stable_timing.refine_receipt(first));
    assert!(!offline.refine_receipt(first));
    assert_eq!(stable_timing.timestamp, stable);
    assert_eq!(offline.timestamp, BASE as u32 - 3600);
    clock.begin_login(t0 + Duration::from_secs(60));
    assert!(clock.first_refinement().is_none(), "no refinement from an earlier login");
}

/// An automatic response's live line: `text` after its translated
/// "(auto-response)" prefix.
fn assert_auto_response_line(line: &(String, Origin), text: &str) {
    assert_eq!(line.1, Origin::Live, "{line:?}");
    assert!(line.0.ends_with(text) && line.0 != text, "the prefix is kept: {line:?}");
}

#[test]
fn an_automatic_response_and_its_service_row_show_once() {
    let root = temp();
    // the service records the response a few seconds after it arrived
    let now = u64::from(grid_now());
    archive(&root, &[row(1, "from the service"), row_at(now + 3, "Busy", AUTO_RESPONSE)]);
    let mut w = world(&root);
    w.on_im(auto_response("Busy"));
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    let lines = texts(&w);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0], ("from the service".to_owned(), Origin::Log));
    assert_auto_response_line(&lines[1], "Busy");
    // captured like an ordinary IM: the raw body, the receipt clock
    let c = &w.chat_service.views[&JANE].captures[0];
    assert_eq!(c.context.original_text.as_deref(), Some("Busy"));
    assert_eq!(c.context.time_source, Some(TimeSource::Receipt));
    clean(&w, &root);
}

#[test]
fn an_ordinary_im_and_an_automatic_response_with_the_same_text_take_one_row_each() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[
            // the same words months before: neither takes it
            row(1, "Busy"),
            row_at(now + 2, "Busy", 0),
            row_at(now + 3, "Busy", AUTO_RESPONSE),
        ],
    );
    let mut w = world(&root);
    w.on_im(im("Busy", false, 0));
    w.on_im(auto_response("Busy"));
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    let lines = texts(&w);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], ("Busy".to_owned(), Origin::Log));
    assert_eq!(lines[1], ("Busy".to_owned(), Origin::Live));
    assert_auto_response_line(&lines[2], "Busy");
    clean(&w, &root);
}

#[test]
fn a_blocked_resident_s_automatic_response_is_neither_shown_nor_captured() {
    let root = temp();
    let mut w = world(&root);
    let jane = Mute {
        id: JANE,
        name: "Jane Doe".into(),
        kind: MuteType::Agent,
        flags: 0,
    };
    w.mutes.add(jane, 0).expect("blocked");
    // dropped before its own handling, as LLIMProcessing::processNewMessage
    // returns on is_muted
    w.on_im(auto_response("Busy"));
    w.chat_service_settle();
    assert!(!w.social.has_session(&JANE));
    assert!(!w.chat_service.views.contains_key(&JANE));
    assert!(!w.social.auto_responded.contains(&JANE));
    clean(&w, &root);
}

/// A row of ours recorded at `secs` (UTC seconds), `tail` telling apart
/// rows of the same second.
fn own_row_at(secs: u64, text: &str, tail: i8) -> HistoryRow {
    let mut row = row_at(secs, text, 0);
    row.key.tail[1] = tail;
    row.msg_id = format_time_uuid(&row.key);
    row.from_id = ME;
    row.from_name = "Me Resident".into();
    row
}

/// About 1,428 bytes of words, as in the report of #4875: two IMs.
fn long_text() -> String {
    (0..238).map(|i| format!("w{i:04}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_long_sent_im_and_the_service_rows_of_its_parts_show_once() {
    let root = temp();
    let text = long_text();
    let parts = aurora_net::message_split::message_parts(&text);
    assert_eq!(parts.len(), 2, "{} bytes", text.len());
    // the service records each part a moment after it left
    let now = u64::from(grid_now());
    archive(
        &root,
        &[
            row(1, "from the service"),
            own_row_at(now + 2, parts[0], 1),
            own_row_at(now + 2, parts[1], 2),
        ],
    );
    let mut w = world(&root);
    w.own_im(JANE, &text);
    let c = w.chat_service.views[&JANE].captures.last().unwrap();
    assert_eq!(c.parts, parts);
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    assert_eq!(
        texts(&w),
        [("from the service".to_owned(), Origin::Log), (text, Origin::Live)],
        "the line once, live, and neither part as history"
    );
    clean(&w, &root);
}

#[test]
fn a_sent_im_of_one_full_message_keeps_one_capture_body() {
    let root = temp();
    let text = "x".repeat(aurora_net::message_split::MAX_MESSAGE_BYTES);
    let now = u64::from(grid_now());
    archive(&root, &[row(1, "from the service"), own_row_at(now + 2, &text, 1)]);
    let mut w = world(&root);
    w.own_im(JANE, &text);
    assert!(w.chat_service.views[&JANE].captures.last().unwrap().parts.is_empty());
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    assert_eq!(texts(&w), [("from the service".to_owned(), Origin::Log), (text, Origin::Live)]);
    clean(&w, &root);
}

#[test]
fn an_outgoing_message_names_the_newest_service_id_before_it() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let mut w = world(&root);
    w.on_im(im("hello", false, 0));
    w.chat_service_settle();
    w.own_im(JANE, "hi");
    let c = w.chat_service.views[&JANE].captures.last().unwrap().clone();
    assert_eq!(c.text, "hi");
    assert_eq!(c.context.after_msg_id, Some(row(1, "").msg_id));
    clean(&w, &root);
}

#[test]
fn only_direct_conversations_are_the_services() {
    let root = temp();
    let mut w = world(&root);
    let group = Uuid::from_u128(0x6000);
    w.groups.sessions.insert(group, SessionInfo::default());
    assert!(!w.is_direct(&group));
    assert!(w.is_direct(&JANE));
    assert!(!w.is_direct(&ME));
    w.chat_service_logout();
    assert!(!w.is_direct(&JANE), "not running: the transcript's tail");
    clean(&w, &root);
}

#[test]
fn a_delete_runs_every_step_through_the_transcript_thread() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let mut w = world(&root);
    w.on_im(im("hello", false, 0));
    w.chat_service_settle();
    let transcript = w.chat_log.file_of("Jane Doe").unwrap();
    assert!(transcript.exists());
    assert!(w.request_history_delete());
    w.chat_service_settle();
    assert_eq!(w.chat_service.take_deleted(), Some(true));
    assert!(!transcript.exists(), "the plaintext is swept");
    let dir = service_dir(&root);
    assert!(!dir.join(archive_name(JANE)).exists(), "the archive is swept");
    let state = std::fs::read_to_string(dir.join(STATE_NAME)).unwrap();
    assert!(state.contains("<boolean>0</boolean>"), "cleanup is no longer pending: {state}");
    let s = &w.social.ims[0];
    assert!(s.lines.is_empty());
    assert_eq!(s.unread, 0);
    assert!(w.chat_service.close_preview);
    clean(&w, &root);
}

/// The account's own name, never the resident's: its Legacy Viewer folder
/// is `ada_example`.
const ACCOUNT: Option<(&str, &str)> = Some(("Ada", "Example"));

/// A World logged in with the account's name, sharing on or off, in the
/// app's order: the transcripts' folder, then the service. `placed`: the
/// login's placement taken before the service runs, as a frame does
/// (`poll_transcripts` polls the placement before the service); without
/// it, the service's steps run while the folder is still unknown.
fn named_world_placed(root: &Path, shared: bool, placed: bool) -> World {
    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.chat_log = chat_log::ChatLog::in_folder(root.join("accounts"));
    w.chat_log.set_default_folder(root.join("default"));
    w.chat_log.set_grid("agni".into());
    w.chat_log.set_sharing(shared);
    w.agent_id = ME;
    w.chat_log.login_named(ME, ACCOUNT);
    if placed {
        assert!(w.chat_log.settle(Duration::from_secs(10)), "the placement never came");
    }
    w.chat_service.enabled = true;
    w.chat_service_start_in(service_dir(root));
    w
}

fn named_world(root: &Path, shared: bool) -> World {
    named_world_placed(root, shared, true)
}

/// A delete that did not finish (a crash, or a sweep that failed): the
/// archive and the pending cutoff, written by runDelete's first step.
fn pending_delete(root: &Path) {
    archive(root, &[row(1, "from the service")]);
    let mut s = Storage::new(service_dir(root), ME);
    assert!(s.begin_delete_state(UUID_EPOCH + (BASE + 10) * 10_000_000).is_some());
}

/// What the Legacy Viewer wrote in the account's folder: both spellings of
/// the resident's transcript.
fn legacy_folder(root: &Path) -> PathBuf {
    let dir = root.join("accounts").join("ada_example");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Jane Doe.txt"), "[2026/10/11 09:00]  Jane Doe: the legacy spelling\r\n").unwrap();
    std::fs::write(dir.join("jane_doe.txt"), "[2026/10/12 10:00]  Jane Doe: the username spelling\r\n").unwrap();
    dir
}

/// Every file of a folder with its bytes, by name.
fn listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

/// The delete finished on the service's own files only, without a notice.
fn assert_finished_on_service_files(w: &mut World, root: &Path) {
    assert_eq!(w.chat_service.take_deleted(), Some(true));
    assert_eq!(w.chat_service.swept_files(), 0, "no transcript removed");
    let dir = service_dir(root);
    assert!(!dir.join(archive_name(JANE)).exists(), "the archive is swept");
    let state = std::fs::read_to_string(dir.join(STATE_NAME)).unwrap();
    assert!(state.contains("<boolean>0</boolean>"), "cleanup is no longer pending: {state}");
    let failed = aurora_i18n::tr!("chat-service-delete-failed").to_string();
    assert!(!w.alerts.contains(&failed));
}

#[test]
fn a_delete_resumed_in_a_shared_folder_keeps_every_legacy_transcript() {
    let root = temp();
    pending_delete(&root);
    let legacy = legacy_folder(&root);
    let before = listing(&legacy);
    let mut w = named_world(&root, true);
    assert!(w.chat_log.shared());
    assert_eq!(w.chat_log.dir(), Some(legacy.as_path()));
    w.chat_service_settle();
    assert_finished_on_service_files(&mut w, &root);
    assert_eq!(listing(&legacy), before, "the Legacy Viewer's folder is left as it was");
    clean(&w, &root);
}

#[test]
fn a_delete_that_reaches_a_shared_folder_keeps_every_transcript() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let legacy = legacy_folder(&root);
    let before = listing(&legacy);
    let mut w = named_world(&root, false);
    let own = w.chat_log.file_of("Jane Doe").unwrap();
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "[2026/10/13 11:00]  Jane Doe: in Aurora's folder\r\n").unwrap();
    assert!(w.request_history_delete());
    // the folder is shared before the sweep (Preferences › Chat): the sweep
    // takes the folder placed then, and keeps its transcripts
    assert!(w.chat_log.change_folder(Some(root.join("accounts")), true));
    assert!(w.chat_log.settle(Duration::from_secs(10)), "the placement never came");
    assert!(w.chat_log.shared());
    w.chat_service_settle();
    assert_finished_on_service_files(&mut w, &root);
    assert_eq!(listing(&legacy), before, "the Legacy Viewer's folder is left as it was");
    assert!(own.exists(), "the sweep never goes back to the folder of the click");
    assert!(!w.request_history_delete(), "no new delete while sharing");
    clean(&w, &root);
}

#[test]
fn a_delete_resumed_in_aurora_s_own_folder_still_erases_its_transcripts() {
    let root = temp();
    pending_delete(&root);
    let legacy = legacy_folder(&root);
    let before = listing(&legacy);
    let mut w = named_world(&root, false);
    assert!(!w.chat_log.shared());
    let own = w.chat_log.file_of("Jane Doe").unwrap();
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "[2026/10/13 11:00]  Jane Doe: in Aurora's folder\r\n").unwrap();
    w.chat_service_settle();
    assert_eq!(w.chat_service.take_deleted(), Some(true));
    assert!(!own.exists(), "the plaintext is swept");
    assert_eq!(w.chat_service.swept_files(), 1);
    assert!(!service_dir(&root).join(archive_name(JANE)).exists(), "the archive is swept");
    assert_eq!(listing(&legacy), before, "a folder not placed is never swept");
    clean(&w, &root);
}

/// The placement runs on the transcript thread (`place::place`): a sweep
/// asked before its answer is taken guesses no folder. It fails, nothing
/// is erased, and the delete stays pending for the next login, which
/// finishes it in the folder placed then.
#[test]
fn a_delete_resumed_before_the_folder_is_placed_erases_nothing_and_stays_pending() {
    let root = temp();
    pending_delete(&root);
    let legacy = legacy_folder(&root);
    let before = listing(&legacy);
    // Aurora's own transcript, where the login's placement puts the account
    let own = {
        let mut log = chat_log::ChatLog::in_folder(root.join("accounts"));
        log.set_default_folder(root.join("default"));
        log.set_grid("agni".into());
        log.login(ME);
        log.file_of("Jane Doe").unwrap()
    };
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "[2026/10/13 11:00]  Jane Doe: in Aurora's folder\r\n").unwrap();
    let mut w = named_world_placed(&root, false, false);
    w.chat_service_settle();
    assert_eq!(w.chat_log.dir(), None, "the placement is not taken yet");
    assert_eq!(w.chat_service.take_deleted(), Some(false));
    assert_eq!(w.chat_service.swept_files(), 0);
    assert!(own.exists(), "nothing erased before the folder is known");
    assert_eq!(listing(&legacy), before);
    let service = service_dir(&root);
    assert!(service.join(archive_name(JANE)).exists(), "the archive is kept");
    let pending = Storage::new(service.clone(), ME).load_state();
    assert!(
        matches!(pending, StateLoad::Safe { cleanup_pending: true, .. }),
        "the delete stays pending: {pending:?}"
    );
    assert!(w.chat_log.settle(Duration::from_secs(10)));
    assert!(own.exists(), "the placement alone erases nothing");
    w.chat_service_logout();
    assert!(w.chat_log.flush(Duration::from_secs(10)));
    drop(w);
    // the next login, its folder placed first: the delete finishes there
    let mut w = named_world(&root, false);
    w.chat_service_settle();
    assert_eq!(w.chat_service.take_deleted(), Some(true));
    assert!(!own.exists(), "the plaintext is swept");
    assert!(!service.join(archive_name(JANE)).exists(), "the archive is swept");
    assert_eq!(listing(&legacy), before, "a folder not placed is never swept");
    clean(&w, &root);
}

#[test]
fn the_loading_line_waits_for_the_first_read_and_the_first_fetch() {
    let mut v = DirectView {
        loading: true,
        ..Default::default()
    };
    v.settle();
    assert!(!v.settled, "the read is in flight");
    v.loading = false;
    v.read_once = true;
    v.work_active = true;
    v.settle();
    assert!(!v.settled, "the first fetch runs");
    v.work_active = false;
    v.settle();
    assert!(v.settled);
    v.work_active = true;
    v.settle();
    assert!(v.settled, "a later refresh keeps it settled");
}

#[test]
fn a_refresh_after_the_first_history_shows_no_loading_line() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let mut w = world(&root);
    w.on_im(im("hello", false, 0));
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
    assert!(!w.chat_service.loading(JANE));
    // an IM's quiet-delay refresh starts a pass
    w.chat_service.views.get_mut(&JANE).expect("the session's view").work_active = true;
    assert!(!w.chat_service.loading(JANE));
    clean(&w, &root);
}

#[test]
fn recent_participants_merge_without_opening_chats_and_obey_revoked_gates() {
    use crate::world::mutes::LoadState;
    use aurora_net::chat_service::ListEntry;
    let root = temp();
    let mut w = world(&root);
    w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
    w.chat_service_settle();
    w.social.avatar_names.on_display_names(
        &[aurora_net::AvatarNameData {
            id: JANE,
            username: "jane.doe".into(),
            display_name: "Jane Doe".into(),
            legacy_first: "Jane".into(),
            legacy_last: "Doe".into(),
            ..Default::default()
        }],
        &[],
        None,
    );
    let entry = ListEntry {
        resident_id: JANE,
        last_msg_id: row(1, "").msg_id,
    };
    w.on_recent_conversations(vec![entry.clone()]);
    assert_eq!(w.recent.list()[0].when, UNIX_EPOCH + Duration::from_secs(BASE + 1));
    assert!(w.social.ims.is_empty() && w.reopen_ims.is_empty());
    assert!(!w.groups.out.iter().any(|c| matches!(c, NetCommand::ChatServiceRequest { .. })));
    let newer = UNIX_EPOCH + Duration::from_secs(BASE + 100);
    w.recent.add(ME, JANE, false, "", newer);
    w.on_recent_conversations(vec![entry.clone()]);
    assert_eq!(w.recent.list()[0].when, newer);
    let other = Uuid::from_u128(3);
    let pending = ListEntry {
        resident_id: other,
        last_msg_id: row(2, "").msg_id,
    };
    w.on_recent_conversations(vec![pending.clone()]);
    w.chat_log.cfg.log_im = false;
    w.social.avatar_names.on_display_names(
        &[aurora_net::AvatarNameData {
            id: other,
            username: "other.example".into(),
            legacy_first: "Other".into(),
            legacy_last: "Example".into(),
            ..Default::default()
        }],
        &[],
        None,
    );
    // A response can precede the next poll that updates manager.gates.
    w.on_recent_conversations(vec![pending.clone()]);
    w.poll_recent_participants();
    assert_eq!(w.recent.len(), 1, "revoked consent discards pending names immediately");
    w.poll_chat_service();
    w.chat_log.cfg.log_im = true;
    w.mutes.state = LoadState::Requested(Instant::now() - Duration::from_secs(31));
    assert!(w.mutes.check_timeout(None).is_some());
    w.poll_chat_service();
    w.on_recent_conversations(vec![pending.clone()]);
    assert_eq!(w.recent.len(), 1, "a fallback mute cache is insufficient");
    w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
    w.chat_service.enabled = false;
    w.chat_service_start_in(service_dir(&root));
    w.chat_service_settle();
    w.on_recent_conversations(vec![pending]);
    assert_eq!(w.recent.len(), 1, "Chat Service disabled at login");
    w.met(other);
    assert_eq!(w.recent.len(), 2, "local interactions remain available");
    clean(&w, &root);
}

#[test]
fn shared_legacy_folder_stitches_username_transcripts_after_async_placement() {
    let root = temp();
    let legacy_root = root.join("SecondLife");
    let account_folder = legacy_root.join("alice_resident");
    std::fs::create_dir_all(&account_folder).unwrap();
    let legacy_file = account_folder.join("jane_doe.txt");
    std::fs::write(&legacy_file, "[2020/01/01 10:00]  Jane Doe: from username file\n").unwrap();
    archive(&root, &[row(1, "from the service")]);

    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.chat_log = chat_log::ChatLog::in_folder(legacy_root);
    w.chat_log.set_default_folder(root.join("default"));
    w.chat_log.set_grid("agni".into());
    w.chat_log.set_sharing(true);
    w.agent_id = ME;
    // Start async placement and open an IM immediately while `open.place` is still `None`.
    w.chat_log.login_named(ME, Some(("Alice", "Resident")));
    w.chat_service.enabled = true;
    w.chat_service_start_in(service_dir(&root));

    w.on_im(im("hello", false, 0));
    assert!(w.chat_log.settle(Duration::from_secs(10)));
    w.poll_transcripts();
    w.chat_service_settle();
    assert_eq!(
        texts(&w),
        [
            ("from username file".to_owned(), Origin::Log),
            ("from the service".to_owned(), Origin::Log),
            ("hello".to_owned(), Origin::Live),
        ]
    );

    assert!(w.open_direct_preview(JANE, None));
    w.chat_service_settle();
    let preview = w.chat_service.take_preview(JANE).expect("preview loaded");
    let preview_texts: Vec<&str> = preview.iter().map(|m| m.message.as_str()).collect();
    // The local IM logged after the archive's last row is also history.
    assert_eq!(preview_texts, ["from username file", "from the service", "hello"]);
    clean(&w, &root);
}

/// Conversation Log › Open transcript on a Legacy-only row, with the
/// service running: the resident is not named yet, so the stem comes from
/// the entry (R8-M1), and the shared folder is only read.
#[test]
fn the_history_window_reads_a_shared_transcript_before_the_name_cache() {
    use crate::world::chat_log::conversations::{self, Conversation, Kind};
    let root = temp();
    let legacy_root = root.join("SecondLife");
    let account_folder = legacy_root.join("alice_resident");
    std::fs::create_dir_all(&account_folder).unwrap();
    let entry = Conversation {
        time: 100,
        kind: Kind::Private,
        name: "Jane Doe".into(),
        history_file: "jane_doe".into(),
        session: conversations::private_session(ME, JANE),
        participant: JANE,
        offline: false,
    };
    std::fs::write(
        account_folder.join(conversations::FILE),
        format!("{}\n", conversations::format_line(&entry)),
    )
    .unwrap();
    std::fs::write(
        account_folder.join("jane_doe.txt"),
        "[2020/01/01 10:00]  Jane Doe: from the legacy file\n",
    )
    .unwrap();
    let listing = |dir: &Path| {
        let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect();
        files.sort();
        files
    };
    let before = listing(&account_folder);

    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.chat_log = chat_log::ChatLog::in_folder(legacy_root);
    w.chat_log.set_default_folder(root.join("default"));
    w.chat_log.set_grid("agni".into());
    w.chat_log.set_sharing(true);
    w.agent_id = ME;
    w.chat_log.login_named(ME, Some(("Alice", "Resident")));
    assert!(w.chat_log.settle(Duration::from_secs(10)));
    assert!(w.chat_log.shared());
    w.chat_service.enabled = true;
    w.chat_service_start_in(service_dir(&root));
    w.chat_service_settle();
    assert!(w.chat_service.running());
    assert_eq!(w.transcript_stem(&JANE), None, "no session, no cached name");

    let (_, source) = w.logged_transcript_source(&entry);
    let fallback = source.as_ref().and_then(|s| s.stem()).map(str::to_owned);
    assert_eq!(fallback.as_deref(), Some("jane_doe"));
    assert!(w.open_direct_preview(JANE, fallback.as_deref()));
    w.chat_service_settle();
    let preview = w.chat_service.take_preview(JANE).expect("preview loaded");
    let preview_texts: Vec<&str> = preview.iter().map(|m| m.message.as_str()).collect();
    assert_eq!(preview_texts, ["from the legacy file"]);
    assert_eq!(listing(&account_folder), before, "the shared folder is only read");
    clean(&w, &root);
}

#[test]
fn shared_folder_blocks_service_history_delete() {
    let root = temp();
    let legacy_root = root.join("SecondLife");
    let account_folder = legacy_root.join("alice_resident");
    std::fs::create_dir_all(&account_folder).unwrap();
    let legacy_file = account_folder.join("jane_doe.txt");
    std::fs::write(&legacy_file, "[2020/01/01 10:00]  Jane Doe: keep me\n").unwrap();
    archive(&root, &[row(1, "from the service")]);

    let mut w = World::new(Arc::new(AvatarLibrary::load()));
    w.chat_log = chat_log::ChatLog::in_folder(legacy_root);
    w.chat_log.set_default_folder(root.join("default"));
    w.chat_log.set_grid("agni".into());
    w.chat_log.set_sharing(true);
    w.agent_id = ME;
    w.chat_log.login_named(ME, Some(("Alice", "Resident")));
    assert!(w.chat_log.settle(Duration::from_secs(10)));
    assert!(w.chat_log.shared());
    w.chat_service.enabled = true;
    w.chat_service_start_in(service_dir(&root));

    assert!(!w.request_history_delete());
    assert!(legacy_file.exists());
    assert!(service_dir(&root).join(archive_name(JANE)).exists());
    clean(&w, &root);
}

// ---- offers (#4891) -----------------------------------------------------

use crate::world::notifications::im as d;
use crate::world::teleport_invites::agent_link;

/// Where Jane's viewer stands as it offers her teleport (send_lures).
const SLURL: &str = "http://maps.secondlife.com/secondlife/Ahern/128/64/22";
/// Where we stand as we offer ours.
const POS: glam::Vec3 = glam::Vec3::new(128.0, 64.0, 22.0);

/// Jane's offer, IM dialog `dialog`, with its raw body; an inventory offer
/// carries a notecard's type and id.
fn offer_im(dialog: u8, text: &str) -> InstantMessage {
    let mut bucket = Vec::new();
    if dialog == d::INVENTORY_OFFERED {
        bucket.push(7);
        bucket.extend_from_slice(Uuid::from_u128(0x17E3).as_bytes());
    }
    InstantMessage {
        dialog,
        session_id: Uuid::from_u128(0x7E57),
        binary_bucket: bucket,
        ..im(text, false, 0)
    }
}

/// A row of ours of IM dialog `dialog`, recorded at `secs`.
fn own_offer_row(secs: u64, text: &str, dialog: u8) -> HistoryRow {
    HistoryRow {
        dialog: dialog.into(),
        ..own_row_at(secs, text, 1)
    }
}

/// The history read, then placed.
fn settle(w: &mut World) {
    w.chat_service_settle();
    w.poll_transcripts();
    w.chat_service_settle();
}

/// Jane's conversation opened by hand (no line yet).
fn open_jane(w: &mut World) {
    w.social.names.insert(JANE, "Jane Doe".into());
    w.social.session_mut(JANE);
    w.poll_transcripts();
}

fn lines(w: &World) -> Vec<(String, Origin, ChatKind)> {
    w.social.ims[0].lines.iter().map(|l| (l.text.clone(), l.origin, l.kind)).collect()
}

/// The World started again on the same folder, Jane's conversation opened:
/// its lines, all read from disk.
fn restarted(root: &Path) -> Vec<(String, Origin, ChatKind)> {
    let mut w = world(root);
    open_jane(&mut w);
    settle(&mut w);
    let out = lines(&w);
    clean(&w, root);
    out
}

/// A first session's World put away, its files written.
fn put_away(w: World) {
    assert!(w.chat_log.flush(Duration::from_secs(10)));
}

/// The old row, then one notice of the history worded `text`.
fn assert_history_notice(lines: &[(String, Origin, ChatKind)], text: &str) {
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0].0, "from the service");
    assert_eq!(lines[1], (text.to_owned(), Origin::Log, ChatKind::System), "worded as an offer");
}

#[test]
fn a_received_teleport_offer_and_its_service_row_show_once() {
    let root = temp();
    let now = u64::from(grid_now());
    let body = format!("Live music now\r\n{SLURL}");
    archive(&root, &[row(1, "from the service"), row_at(now + 3, &body, d::LURE_USER)]);
    let mut w = world(&root);
    w.on_im(offer_im(d::LURE_USER, &body));
    // the card is written again once its region is known
    // (refresh_teleport_places): its capture still finds it
    w.social.ims[0]
        .lines
        .back_mut()
        .expect("the card")
        .text
        .push_str("\nLocation: Ahern (128, 64, 22)");
    settle(&mut w);
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    assert_eq!(live[0].1, Origin::Log);
    assert!(matches!(live[1], (_, Origin::Live, ChatKind::Invite(_))), "{live:?}");
    // its capture: the raw body on the receipt clock
    let c = w.chat_service.views[&JANE].captures.last().expect("captured");
    assert_eq!(c.context.original_text.as_deref(), Some(body.as_str()));
    assert_eq!(c.context.time_source, Some(TimeSource::Receipt));
    put_away(w);
    let offer = aurora_i18n::tr!(
        "world-teleport-invites-offer-received",
        name = agent_link(JANE),
        message = "Live music now"
    );
    let place = aurora_i18n::tr!("world-teleport-invites-place", place = SLURL);
    assert_history_notice(&restarted(&root), &format!("{offer}\n{place}"));
}

#[test]
fn a_received_teleport_request_and_its_service_row_show_once() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[row(1, "from the service"), row_at(now + 3, "let me in", d::TELEPORT_REQUEST)],
    );
    let mut w = world(&root);
    w.on_im(offer_im(d::TELEPORT_REQUEST, "let me in"));
    settle(&mut w);
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    assert!(matches!(live[1], (_, Origin::Live, ChatKind::Invite(_))), "{live:?}");
    put_away(w);
    let request = aurora_i18n::tr!(
        "world-teleport-invites-request-received",
        name = agent_link(JANE),
        message = "let me in"
    );
    assert_history_notice(&restarted(&root), request.trim_end());
}

#[test]
fn a_received_inventory_offer_and_its_service_row_show_once() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[
            row(1, "from the service"),
            // Jane types the item's name, then offers it: the IM and the
            // offer, same sender and body seconds apart, each take one row
            row_at(now + 1, "Club Notecard", 0),
            row_at(now + 3, "Club Notecard", d::INVENTORY_OFFERED),
        ],
    );
    let mut w = world(&root);
    w.on_im(im("Club Notecard", false, 0));
    w.on_im(offer_im(d::INVENTORY_OFFERED, "Club Notecard"));
    settle(&mut w);
    let live = lines(&w);
    assert_eq!(live.len(), 3, "nothing twice, nothing lost: {live:?}");
    assert_eq!(live[0].0, "from the service");
    assert_eq!(live[1], ("Club Notecard".to_owned(), Origin::Live, ChatKind::Im));
    assert!(matches!(live[2], (_, Origin::Live, ChatKind::InventoryOffer(_))), "{live:?}");
    put_away(w);
    let given = aurora_i18n::tr!(
        "world-mod-gives-you",
        from = agent_link(JANE),
        what = crate::world::inventory_offers::item_label("Club Notecard")
    );
    // the IM's row stays an ordinary line, the offer's reads as an offer
    let again = restarted(&root);
    assert_eq!(again.len(), 3, "{again:?}");
    assert_eq!(again[1], ("Club Notecard".to_owned(), Origin::Log, ChatKind::Im));
    assert_eq!(again[2], (given, Origin::Log, ChatKind::System));
}

#[test]
fn complete_archive_deduplicates_offline_offers_on_the_next_login() {
    let root = temp();
    let body = format!("Live music now\r\n{SLURL}");
    let rows = [
        row(1, "from the service"),
        row_at(BASE + 60, "Club Notecard", d::INVENTORY_OFFERED),
        row_at(BASE + 120, &body, d::LURE_USER),
    ];
    {
        let mut w = world(&root);
        for (dialog, text, sent) in [
            (d::INVENTORY_OFFERED, "Club Notecard", BASE + 60),
            (d::LURE_USER, body.as_str(), BASE + 120),
        ] {
            let mut offer = offer_im(dialog, text);
            offer.offline = true;
            offer.timestamp = sent as u32;
            w.on_im(offer);
        }
        w.chat_service_settle();
        assert!(w.chat_log.settle(Duration::from_secs(10)));
        assert!(w.chat_log.flush(Duration::from_secs(10)));
        let path = w.chat_log.file_of("Jane Doe").unwrap();
        let transcript = std::fs::read_to_string(path).unwrap();
        assert!(transcript.contains("Club Notecard"), "inventory notice was logged");
        assert!(transcript.contains("Live music now"), "teleport notice was logged");
        w.chat_service_logout();
    }
    archive(&root, &rows);
    let again = restarted(&root);
    assert_eq!(again.len(), 3, "one archived message and two offers: {again:?}");
    assert_eq!(again[0].0, "from the service");
    let given = aurora_i18n::tr!(
        "world-mod-gives-you",
        from = agent_link(JANE),
        what = crate::world::inventory_offers::item_label("Club Notecard")
    );
    let offer = aurora_i18n::tr!(
        "world-teleport-invites-offer-received",
        name = agent_link(JANE),
        message = "Live music now"
    );
    let place = aurora_i18n::tr!("world-teleport-invites-place", place = SLURL);
    assert_eq!(again[1], (given, Origin::Log, ChatKind::System));
    assert_eq!(again[2], (format!("{offer}\n{place}"), Origin::Log, ChatKind::System));
}

/// The card of a friendship offer and its row show once, and the row reads
/// as an offer after a restart.
#[test]
fn a_received_friendship_offer_and_its_service_row_show_once() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[row(1, "from the service"), row_at(now + 3, "be my friend", d::FRIENDSHIP_OFFERED)],
    );
    let mut w = world(&root);
    w.on_im(offer_im(d::FRIENDSHIP_OFFERED, "be my friend"));
    settle(&mut w);
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    assert!(matches!(live[1], (_, Origin::Live, ChatKind::Invite(_))), "{live:?}");
    let friendship = aurora_i18n::tr!("world-mod-offers-you-friendship", from = agent_link(JANE));
    let worded = format!("{friendship}\nbe my friend");
    put_away(w);
    assert_history_notice(&restarted(&root), &worded);
}

#[test]
fn our_teleport_offer_and_its_service_row_show_once() {
    let root = temp();
    let now = u64::from(grid_now());
    // send_lures: the invitation, then where we stand (no region here)
    let body = format!("come\r\n{}", crate::slurl::make("", POS));
    archive(&root, &[row(1, "from the service"), own_offer_row(now + 2, &body, d::LURE_USER)]);
    let mut w = world(&root);
    w.agent.position = POS;
    open_jane(&mut w);
    let aurora_net::NetCommand::OfferTeleport { message, .. } = w.offer_teleport(vec![JANE], "come") else {
        panic!("not a teleport offer");
    };
    assert_eq!(message, body);
    settle(&mut w);
    let sent = aurora_i18n::tr!("common-teleport-offer-sent", name = agent_link(JANE));
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    assert_eq!(live[1], (sent.clone(), Origin::Live, ChatKind::System));
    let c = w.chat_service.views[&JANE].captures.last().expect("captured");
    assert_eq!(c.context.original_text.as_deref(), Some(body.as_str()));
    assert_eq!(c.context.time_source, Some(TimeSource::Local));
    put_away(w);
    let again = restarted(&root);
    assert_eq!(again.len(), 2, "{again:?}");
    let (text, origin, kind) = &again[1];
    assert!(text.starts_with(&format!("{sent}\ncome\n")), "worded as our offer: {text:?}");
    assert_eq!((*origin, *kind), (Origin::Log, ChatKind::System));
}

#[test]
fn our_inventory_offer_and_its_service_row_show_once_when_the_history_refreshes_before_its_ack() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[
            row(1, "from the service"),
            own_offer_row(now + 2, "Club Notecard", d::INVENTORY_OFFERED),
        ],
    );
    let mut w = world(&root);
    // the boundary is taken as the offer leaves (`begin_offer`), before the
    // service has its row; the conversation opens and the history
    // refreshes, with that row, before the server confirms the offer
    let context = w.inventory_offer_context(JANE);
    assert!(context.is_some());
    open_jane(&mut w);
    settle(&mut w);
    w.inventory_offer_sent(JANE, "Club Notecard", false, true, context);
    // the next refresh (the activity's quiet delay) places it
    w.direct_load(JANE);
    settle(&mut w);
    let item = crate::world::inventory_offers::item_label("Club Notecard");
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    let noted = aurora_i18n::tr!("world-inventory-offers-item-sent", item = item.clone());
    assert_eq!(live[1], (noted, Origin::Live, ChatKind::System));
    put_away(w);
    let offered = aurora_i18n::tr!("chat-service-inventory-offer-sent", name = agent_link(JANE), item = item);
    assert_history_notice(&restarted(&root), &offered);
}

#[test]
fn an_automatic_response_reopened_keeps_its_prefix() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(&root, &[row(1, "from the service"), row_at(now + 3, "Busy", AUTO_RESPONSE)]);
    let again = restarted(&root);
    assert_eq!(again.len(), 2, "{again:?}");
    let prefixed = aurora_i18n::tr!("world-status-auto-response", value0 = "Busy");
    // the resident's line, as it showed live
    assert_eq!(again[1], (prefixed, Origin::Log, ChatKind::Im));
}

/// #6189: the History window looked at a resident first, then their
/// conversation opens: its read is its own, and its history shows.
#[test]
fn a_conversation_opened_after_the_history_window_gets_its_own_history() {
    let root = temp();
    archive(&root, &[row(1, "from the service")]);
    let mut w = world(&root);
    assert!(w.open_direct_preview(JANE, None));
    w.chat_service_settle();
    assert!(w.chat_service.take_preview(JANE).is_some());
    // twice: the conversation closed and opened again reads again
    for _ in 0..2 {
        open_jane(&mut w);
        settle(&mut w);
        assert!(!w.chat_service.views[&JANE].loading);
        assert_eq!(texts(&w).len(), 1, "the history shows");
        assert!(w.chat_service.take_preview(JANE).is_none(), "nothing for the window");
        w.social.ims.clear();
        w.poll_chat_service();
        assert!(!w.chat_service.views.contains_key(&JANE));
    }
    // a second look at the window while the conversation reads: each gets its answer
    open_jane(&mut w);
    assert!(w.open_direct_preview(JANE, None));
    settle(&mut w);
    assert!(!w.chat_service.views[&JANE].loading);
    assert_eq!(texts(&w).len(), 1);
    assert_eq!(w.chat_service.take_preview(JANE).map(|m| m.len()), Some(1));
    clean(&w, &root);
}

#[test]
fn the_history_window_reads_offers_as_offers() {
    let rows: Vec<HistoryMessage> = [
        row_at(BASE, "Club Notecard", 0),
        row_at(BASE + 1, "Club Notecard", d::INVENTORY_OFFERED),
        row_at(BASE + 2, "Busy", AUTO_RESPONSE),
    ]
    .iter()
    .map(|row| stitch::service_message(row, ME, JANE))
    .collect();
    let entries = World::service_entries(&rows, ME, JANE);
    let shown: Vec<(&str, &str)> = entries.iter().map(|e| (e.from.as_str(), e.text.as_str())).collect();
    let given = aurora_i18n::tr!(
        "world-mod-gives-you",
        from = agent_link(JANE),
        what = crate::world::inventory_offers::item_label("Club Notecard")
    );
    let prefixed = aurora_i18n::tr!("world-status-auto-response", value0 = "Busy");
    assert_eq!(
        shown,
        [
            ("Jane Doe", "Club Notecard"),
            (format::SYSTEM_FROM, given.as_str()),
            ("Jane Doe", prefixed.as_str())
        ]
    );
}

/// An offer's own row is matched with the service by its raw body only:
/// a line Jane typed with the item's name, logged in the same minute and
/// read back from the transcript, stays (#4891).
#[test]
fn an_offer_never_takes_a_typed_line_of_the_same_words() {
    let root = temp();
    let mut w = world(&root);
    w.on_im(im("Club Notecard", false, 0));
    put_away(w);
    // reopened before any service row: the transcript is the history
    let mut w = world(&root);
    w.on_im(offer_im(d::INVENTORY_OFFERED, "Club Notecard"));
    settle(&mut w);
    let live = lines(&w);
    // The card covers its own logged notice even before the service row
    // arrives, but not the ordinary IM with the same item name.
    assert_eq!(live.len(), 2, "{live:?}");
    assert_eq!(live[0], ("Club Notecard".to_owned(), Origin::Log, ChatKind::Im), "{live:?}");
    assert!(
        matches!(live.last(), Some((_, Origin::Live, ChatKind::InventoryOffer(_)))),
        "{live:?}"
    );
    clean(&w, &root);
}

/// StartLure's Message keeps 254 bytes: an invitation of multibyte
/// characters with our SLURL is cut, at a character boundary, before it
/// leaves, and the capture holds what left (#4891).
#[test]
fn a_long_teleport_offer_is_cut_as_it_leaves_and_captured_so() {
    let root = temp();
    let mut w = world(&root);
    w.agent.position = POS;
    open_jane(&mut w);
    let invitation = "あ".repeat(100);
    let aurora_net::NetCommand::OfferTeleport { message, .. } = w.offer_teleport(vec![JANE], &invitation) else {
        panic!("not a teleport offer");
    };
    assert!(message.len() <= 254, "{} bytes", message.len());
    assert!(message.len() > 250, "cut at the last whole character: {} bytes", message.len());
    assert!(invitation.starts_with(&message));
    let c = w.chat_service.views[&JANE].captures.last().expect("captured");
    assert_eq!(c.context.original_text.as_deref(), Some(message.as_str()));
    clean(&w, &root);
}

/// An Omnifilter rule replaces an offer's text for the eyes; the service
/// keeps the original, which the capture holds (#4891).
#[test]
fn a_filtered_offer_still_pairs_with_its_service_row() {
    use crate::omnifilter::{DEFAULT_SET, Engine, Rule, RuleSet, Source};
    let root = temp();
    let now = u64::from(grid_now());
    archive(
        &root,
        &[row(1, "from the service"), row_at(now + 3, "Club Notecard", d::INVENTORY_OFFERED)],
    );
    let mut w = world(&root);
    let mut rule = Rule::new("rule");
    rule.enabled = true;
    rule.content = "Club".into();
    rule.chat_replace = "gift".into();
    rule.set_source(Source::InventoryOffer, true);
    w.omnifilter = Engine::with_sets(vec![RuleSet {
        name: DEFAULT_SET.into(),
        rules: vec![rule],
    }]);
    w.omnifilter.enabled = true;
    w.on_im(offer_im(d::INVENTORY_OFFERED, "Club Notecard"));
    settle(&mut w);
    let live = lines(&w);
    assert_eq!(live.len(), 2, "{live:?}");
    assert!(matches!(live[1], (_, Origin::Live, ChatKind::InventoryOffer(_))), "{live:?}");
    let c = w.chat_service.views[&JANE].captures.last().expect("captured");
    assert_eq!(c.context.original_text.as_deref(), Some("Club Notecard"));
    clean(&w, &root);
}

/// A first conversation: the offer's row is the only history, shown grey
/// until the offer is confirmed, then taken away (#4891).
#[test]
fn our_first_inventory_offer_s_row_goes_once_its_offer_is_confirmed() {
    let root = temp();
    let now = u64::from(grid_now());
    archive(&root, &[own_offer_row(now + 2, "Club Notecard", d::INVENTORY_OFFERED)]);
    let mut w = world(&root);
    let context = w.inventory_offer_context(JANE);
    open_jane(&mut w);
    settle(&mut w);
    assert_eq!(lines(&w).len(), 1, "the row, before the confirmation");
    w.inventory_offer_sent(JANE, "Club Notecard", false, true, context);
    w.direct_load(JANE);
    settle(&mut w);
    let item = crate::world::inventory_offers::item_label("Club Notecard");
    let noted = aurora_i18n::tr!("world-inventory-offers-item-sent", item = item);
    assert_eq!(lines(&w), [(noted, Origin::Live, ChatKind::System)]);
    clean(&w, &root);
}

#[test]
fn an_abandoned_history_read_completes_the_current_preview_only() {
    let root = temp();
    let mut w = world(&root);
    settle(&mut w);
    let old = w.chat_service.next_read();
    let token = w.chat_service.next_read();
    w.chat_service.preview = Some((
        JANE,
        DirectView {
            token,
            loading: true,
            ..DirectView::default()
        },
    ));
    w.direct_read_aborted(JANE, old);
    assert!(w.chat_service.preview.as_ref().unwrap().1.loading);
    assert!(w.chat_service.take_preview(JANE).is_none());

    w.direct_read_aborted(JANE, token);
    assert!(!w.chat_service.preview.as_ref().unwrap().1.loading);
    assert!(w.chat_service.take_preview(JANE).expect("completed preview").is_empty());
    clean(&w, &root);
}

#[test]
fn refused_stitched_read_retries_without_blocking_another_view() {
    let root = temp();
    let mut w = world(&root);
    settle(&mut w);
    let now = Instant::now();
    let token = w.chat_service.next_read();
    let other = w.chat_service.next_read();
    w.chat_service.preview = Some((
        JANE,
        DirectView {
            token,
            loading: true,
            ..DirectView::default()
        },
    ));
    w.chat_service.views.insert(
        JANE,
        DirectView {
            token: other,
            loading: true,
            ..DirectView::default()
        },
    );
    let request = PendingRead {
        resident: JANE,
        token,
        family: None,
        read: ViewRead {
            epoch: w.chat_service.manager.epoch(),
            include_service: false,
            archive_serial: 0,
            deleted_before_ticks: 0,
            preview: Vec::new(),
        },
        limit: PREVIEW_LIMIT,
        retry_at: now,
        retry_until: None,
    };
    w.chat_service.pending_reads.push_back(PendingRead {
        token: other,
        limit: SESSION_LIMIT,
        ..request.clone()
    });
    w.chat_service.active_read = Some(request);
    let completion = ReadCompletion {
        tx: w.chat_service.sender(),
        resident: JANE,
        token,
        result: None,
    };
    drop(completion);
    let replies: Vec<_> = w.chat_service.channel.as_ref().unwrap().1.try_iter().collect();
    assert!(
        replies
            .iter()
            .any(|reply| matches!(reply, Reply::Read(id, t, None) if *id == JANE && *t == token))
    );
    for reply in replies {
        w.chat_service_reply(reply);
    }
    assert!(w.chat_service.active_read.is_none());
    assert!(w.chat_service.preview.as_ref().unwrap().1.loading);
    assert!(w.chat_service.take_preview(JANE).is_none());
    let retry_at = w.chat_service.pending_reads.back().unwrap().retry_at;
    assert_eq!(w.chat_service.take_pending_read(now).unwrap().token, other);
    assert!(w.chat_service.take_pending_read(now).is_none());
    let retry = w.chat_service.take_pending_read(retry_at).unwrap();
    assert_eq!(retry.token, token);
    // Persistent refusal ends the retry window without leaving the preview
    // indefinitely loading.
    let until = retry.retry_until.unwrap();
    w.retry_stitched_read(retry, until);
    assert!(!w.chat_service.preview.as_ref().unwrap().1.loading);
    assert!(w.chat_service.take_preview(JANE).unwrap().is_empty());
    clean(&w, &root);
}

#[test]
fn a_superseded_view_still_reports_archive_damage() {
    let root = temp();
    let mut w = world(&root);
    settle(&mut w);
    let epoch = w.chat_service.manager.epoch();
    let archive_serial = w.chat_service.manager.snapshot(JANE).archive_serial;
    w.chat_service.dirty = false;
    w.direct_read_done(
        JANE,
        u64::MAX,
        ReadResult {
            epoch,
            archive_serial,
            maintenance_needed: true,
            ..ReadResult::default()
        },
    );
    assert!(w.chat_service.dirty, "archive maintenance is independent of view publication");
    clean(&w, &root);
}

#[test]
fn settlement_waits_for_a_delayed_history_retry() {
    let root = temp();
    let mut w = world(&root);
    settle(&mut w);
    let token = w.chat_service.next_read();
    let snapshot = w.chat_service.manager.snapshot(JANE);
    let now = Instant::now();
    w.chat_service.preview = Some((
        JANE,
        DirectView {
            token,
            loading: true,
            ..DirectView::default()
        },
    ));
    w.chat_service.pending_reads.push_back(PendingRead {
        resident: JANE,
        token,
        family: None,
        read: ViewRead {
            epoch: w.chat_service.manager.epoch(),
            include_service: snapshot.service_presentation_allowed,
            archive_serial: snapshot.archive_serial,
            deleted_before_ticks: 0,
            preview: snapshot.head_preview,
        },
        limit: PREVIEW_LIMIT,
        retry_at: now + STITCH_RETRY_DELAY,
        retry_until: Some(now + STITCH_RETRY_WINDOW),
    });

    w.chat_service_settle();

    assert!(w.chat_service.active_read.is_none());
    assert!(w.chat_service.pending_reads.is_empty());
    assert!(!w.chat_service.preview.as_ref().unwrap().1.loading);
    assert!(w.chat_service.take_preview(JANE).is_some());
    clean(&w, &root);
}
