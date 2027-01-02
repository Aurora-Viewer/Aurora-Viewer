// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llchatservicehistory.cpp,
//   newview/llfloaterconversationpreview.cpp,
//   newview/llfloaterconversationpreview.h, newview/llimview.cpp,
//   newview/lllogchat.cpp, newview/lllogchat.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The stitched read of a direct conversation: the resident's archive, its
//! plaintext transcripts and the head page not written yet, in one
//! oldest-first history. Unmatched transcript lines survive archive gaps
//! (#5728). Unlike the Second Life viewer's readStitched, Aurora does not
//! discard all dated plaintext from the first archive row onward: missing
//! service rows would lose messages. An unmatched copy may appear twice.
//! Port of readStitched,
//! serviceMessage and legacyWallEpoch (indra/newview/llchatservicehistory.cpp,
//! LL viewer 26.5, LGPL 2.1). The transcript worker captures the disk inputs
//! for one view read at a time. Reconciliation runs outside that worker
//! and the archive storage lock.

use super::ViewRead;
#[cfg(test)]
use super::storage::Storage;
use crate::world::chat_log::format::{self, Entry, SYSTEM_FROM};
use crate::world::chat_log::names::EXTENSION;
use crate::world::chat_log::service::csv::{ArchiveScan, ArchiveState};
use crate::world::chat_log::service::merge::{Messages, merge_direct_history};
use crate::world::chat_log::service::message::HistoryMessage;
use aurora_net::chat_service::{HistoryRow, created_at_seconds};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

/// Which local plaintext transcript family backs a direct conversation's
/// stitched read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptFamily {
    pub dir: PathBuf,
    pub peer: Option<Uuid>,
    pub stem: String,
    pub shared: bool,
}

/// The rows an IM session shows (LLIMModel's 200).
pub const SESSION_LIMIT: usize = 200;
/// The rows the History window reads (LLFloaterConversationPreview, 10000).
pub const PREVIEW_LIMIT: usize = 10_000;

/// A finished read (HistoryResult).
#[derive(Debug, Clone, Default)]
pub struct ReadResult {
    pub epoch: u32,
    pub archive_serial: u32,
    pub included_service: bool,
    /// The archive could not be read as valid: the manager rescans it.
    pub maintenance_needed: bool,
    /// Cap used by the archive scan and final stitch, zero for no cap.
    pub limit: usize,
    /// Oldest first.
    pub messages: Messages,
}

impl ReadResult {
    /// More live rows than the read allowed for may consume its history.
    /// An uncapped or non-full result already has every available row.
    pub fn needs_more_rows(&self, required: usize) -> bool {
        self.limit > 0 && self.messages.len() >= self.limit && required > self.limit
    }
}

/// An SLT wall clock of a transcript ("2026/10/12 14:05" or with AM/PM),
/// read as if it were UTC, in seconds; `None` for anything else. Port of
/// legacyWallEpoch: the whole text is consumed, 15 characters at least.
pub fn legacy_wall_epoch(text: &str) -> Option<f64> {
    if text.len() < 15 {
        return None;
    }
    let mut s = Scan(text.as_bytes(), 0);
    let year = s.int()?;
    s.lit(b'/')?;
    let month = s.int()?;
    s.lit(b'/')?;
    let day = s.int()?;
    s.space();
    let mut hour = s.int()?;
    s.lit(b':')?;
    let minute = s.int()?;
    let end = s.1;
    s.space();
    if s.1 < s.0.len() {
        // "%2s": two characters at most, then nothing
        let suffix = &text[s.1..];
        if s.1 == end || suffix.len() > 2 || !(1..=12).contains(&hour) {
            return None;
        }
        match suffix {
            "AM" => hour %= 12,
            "PM" if hour != 12 => hour += 12,
            "PM" => {}
            _ => return None,
        }
    } else if !(0..=23).contains(&hour) || end != text.len() {
        return None;
    }
    if !(0..=59).contains(&minute) {
        return None;
    }
    let date = chrono::NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, u32::try_from(month).ok()?, u32::try_from(day).ok()?)?;
    let time = date.and_hms_opt(u32::try_from(hour).ok()?, u32::try_from(minute).ok()?, 0)?;
    Some(time.and_utc().timestamp() as f64)
}

/// A tiny `sscanf` for `%d` and literals.
struct Scan<'a>(&'a [u8], usize);

impl Scan<'_> {
    fn space(&mut self) {
        while self.0.get(self.1).is_some_and(u8::is_ascii_whitespace) {
            self.1 += 1;
        }
    }

    fn int(&mut self) -> Option<i64> {
        self.space();
        let start = self.1;
        if matches!(self.0.get(self.1), Some(b'+' | b'-')) {
            self.1 += 1;
        }
        let digits = self.1;
        while self.0.get(self.1).is_some_and(u8::is_ascii_digit) {
            self.1 += 1;
        }
        if self.1 == digits {
            return None;
        }
        std::str::from_utf8(&self.0[start..self.1]).ok()?.parse().ok()
    }

    fn lit(&mut self, b: u8) -> Option<()> {
        (self.0.get(self.1) == Some(&b)).then(|| self.1 += 1)
    }
}

/// A service row as a history message (serviceMessage): shown at its SLT
/// time with the date, its id kept for the dedup, and its dialog for how
/// it reads (`super::offers`, an Aurora addition: #4891).
pub fn service_message(row: &HistoryRow, agent: Uuid, resident: Uuid) -> HistoryMessage {
    use crate::world::notifications::im;
    // static_cast<U32> of the seconds: whole seconds, never negative
    let secs = created_at_seconds(&row.created_at).unwrap_or(0.0).max(0.0) as u32;
    let when = UNIX_EPOCH + Duration::from_secs(u64::from(secs));
    HistoryMessage {
        from: row.from_name.clone(),
        from_id: Some(row.from_id),
        message: row.message.clone(),
        time: format::stamp(when, true),
        datetime: row.created_at.clone(),
        timestamp: Some(secs as i32),
        is_history: true,
        msg_id: Some(row.msg_id.clone()),
        dialog: Some(row.dialog),
        legacy_copies: super::offers::transcript_copies(row, agent, resident),
        received_offer: row.from_id == resident
            && row.from_id != agent
            && !resident.is_nil()
            && matches!(
                u8::try_from(row.dialog),
                Ok(im::INVENTORY_OFFERED | im::LURE_USER | im::TELEPORT_REQUEST | im::FRIENDSHIP_OFFERED)
            ),
        ..HistoryMessage::default()
    }
}

/// A transcript line as a history message (LLLogChat::loadChatHistory):
/// "You" is the agent, a system line nobody, any other sender has no id.
pub fn legacy_message(entry: &Entry, agent: Uuid) -> HistoryMessage {
    let from_id = if entry.from == "You" {
        Some(agent)
    } else if entry.from == SYSTEM_FROM || entry.from.is_empty() {
        Some(Uuid::nil())
    } else {
        None
    };
    HistoryMessage {
        from: entry.from.clone(),
        from_id,
        message: entry.text.clone(),
        time: entry.stamp.clone(),
        datetime: entry.stamp.clone(),
        legacy_wall_time: legacy_wall_epoch(&entry.stamp),
        is_history: true,
        ..HistoryMessage::default()
    }
}

/// A conversation's plaintext files in reading order
/// (LLLogChat::getTranscriptFamily): `<stem>.txt` when it exists, then
/// every monthly `<stem>-YYYY-MM.txt`, sorted. `stem` is cleaned already.
pub fn transcript_family(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let undated = dir.join(format!("{stem}.{EXTENSION}"));
    if undated.is_file() {
        out.push(undated);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut shards: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|f| {
            f.strip_suffix(&format!(".{EXTENSION}"))
                .and_then(|s| s.strip_prefix(stem))
                .is_some_and(|suffix| {
                    suffix.len() == "-0000-00".len()
                        && suffix
                            .bytes()
                            .enumerate()
                            .all(|(i, b)| if matches!(i, 0 | 5) { b == b'-' } else { b.is_ascii_digit() })
                })
        })
        .collect();
    shards.sort();
    out.extend(shards.into_iter().map(|f| dir.join(f)));
    out
}

/// Reconcile the plaintext with the archive and preview, then keep the
/// newest `limit` (0: all). An archive's oldest row is not evidence that
/// every later transcript occurrence has a service copy (#5728).
fn stitch(legacy: Messages, archive_rows: &[HistoryRow], preview: &[HistoryRow], limit: usize, agent: Uuid, resident: Uuid) -> Messages {
    let service: Messages = archive_rows
        .iter()
        .chain(preview)
        .map(|row| service_message(row, agent, resident))
        .collect();
    let mut messages = merge_direct_history(&legacy, &service);
    if limit > 0 && messages.len() > limit {
        messages.drain(..messages.len() - limit);
    }
    messages
}

pub(in crate::world) struct StitchInput {
    result: ReadResult,
    legacy: Messages,
    archive_rows: Vec<HistoryRow>,
}

/// The disk input of one resident's read (readStitched). `family`: the transcript
/// folder and stem inputs, `None` when the account keeps none or the folder
/// or name is not known yet. Shared Legacy Viewer folders resolve all Legacy,
/// username, dated, and `conversation.log`-mapped variants and deduplicate
/// overlapping lines across split files.
pub(in crate::world) fn read_stitch_input(
    storage: impl FnOnce() -> ArchiveScan,
    agent: Uuid,
    family: Option<TranscriptFamily>,
    read: &ViewRead,
) -> StitchInput {
    let mut result = ReadResult {
        epoch: read.epoch,
        archive_serial: read.archive_serial,
        included_service: read.include_service,
        ..ReadResult::default()
    };
    let mut archive_rows = Vec::new();
    if read.include_service {
        let scan = storage();
        result.maintenance_needed = !matches!(scan.state, ArchiveState::Valid | ArchiveState::Absent);
        if scan.state == ArchiveState::Valid {
            archive_rows = scan.display_rows;
            // RLVa's busy replies an archive kept before #5246 (masks.rs);
            // the preview never holds one
            archive_rows.retain(|row| !super::masks::rlva_reply(row, agent));
        }
    }
    let legacy = match family {
        None => Vec::new(),
        // every spelling, whole; undated lines go before the first service
        // row (merge_direct_history), not by the file's modification time.
        Some(family) if family.shared => {
            let paths = crate::world::chat_log::names::all_candidate_files(&family.dir, family.peer, &family.stem);
            crate::world::chat_log::store::read_combined_files(&paths)
                .iter()
                .map(|e| legacy_message(e, agent))
                .collect()
        }
        // Aurora's own folder holds Aurora's spelling only: the LL viewer's
        // family, not every candidate (human decision, 2026-11-18)
        Some(family) => {
            let mut out = Vec::new();
            for path in transcript_family(&family.dir, &family.stem) {
                if let Ok(bytes) = std::fs::read(&path) {
                    crate::disk_io::read(crate::disk_io::Origin::Logs, bytes.len());
                    out.extend(
                        crate::world::chat_log::store::parse(&bytes, false)
                            .iter()
                            .map(|e| legacy_message(e, agent)),
                    );
                }
            }
            out
        }
    };
    StitchInput {
        result,
        legacy,
        archive_rows,
    }
}

impl StitchInput {
    pub(in crate::world) fn finish(self, agent: Uuid, resident: Uuid, read: &ViewRead, limit: usize) -> ReadResult {
        let Self {
            mut result,
            legacy,
            archive_rows,
        } = self;
        // the preview is newest first, as the snapshot holds it
        let preview: Vec<HistoryRow> = if read.include_service {
            read.preview.iter().rev().cloned().collect()
        } else {
            Vec::new()
        };
        result.limit = limit;
        result.messages = stitch(legacy, &archive_rows, &preview, limit, agent, resident);
        result
    }
}

#[cfg(test)]
fn read_stitched(
    storage: &Storage,
    agent: Uuid,
    resident: Uuid,
    family: Option<TranscriptFamily>,
    read: &ViewRead,
    limit: usize,
) -> ReadResult {
    read_stitch_input(
        || storage.read_archive(resident, read.deleted_before_ticks, limit),
        agent,
        family,
        read,
    )
    .finish(agent, resident, read, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::chat_service::{TimeUuidKey, UUID_EPOCH, format_time_uuid};

    fn row(n: u64, text: &str) -> HistoryRow {
        let key = TimeUuidKey {
            ticks: UUID_EPOCH + n * 10_000_000,
            tail: [i8::MIN, 0, 0, 0, 0, 0, 0, 0],
        };
        HistoryRow {
            conversation_id: String::new(),
            msg_id: format_time_uuid(&key),
            key,
            from_id: Uuid::from_u128(7),
            from_name: "Some One".into(),
            message: text.into(),
            dialog: 0,
            created_at: "2026-08-12T12:34:56Z".into(),
        }
    }

    fn entry(stamp: &str, from: &str, text: &str) -> Entry {
        Entry {
            stamp: stamp.into(),
            time: format::parse_stamp(stamp),
            from: from.into(),
            text: text.into(),
        }
    }

    #[test]
    fn wall_clocks_read_like_the_ll_viewer() {
        assert_eq!(legacy_wall_epoch("1970/01/01 00:01"), Some(60.0));
        assert_eq!(legacy_wall_epoch("1970/01/01 12:01 AM"), Some(60.0));
        assert_eq!(legacy_wall_epoch("1970/01/01 12:00 PM"), Some(43_200.0));
        assert_eq!(legacy_wall_epoch("1970/01/01 01:00 PM"), Some(46_800.0));
        for bad in [
            "14:05",
            "1970/01/01 24:00",
            "1970/01/01 13:00 PM",
            "1970/01/01 10:60",
            "1970/02/30 10:00",
            "1970/01/01 10:00 XM",
            "1970/01/01 10:00 extra",
        ] {
            assert_eq!(legacy_wall_epoch(bad), None, "{bad}");
        }
    }

    #[test]
    fn all_plaintext_occurrences_have_their_wall_time_when_dated() {
        let agent = Uuid::from_u128(1);
        let lines = [
            entry("", "Some One", "undated"),
            entry("2026/08/12 04:59", "Some One", "before"),
            entry("2026/08/12 05:00", "Some One", "at boundary"),
            entry("2026/08/12 09:00", "You", "after"),
        ];
        let legacy: Vec<_> = lines.iter().map(|e| legacy_message(e, agent)).collect();
        assert_eq!(legacy[3].from_id, Some(agent));
        assert!(legacy[0].legacy_wall_time.is_none());
        assert!(legacy[1..].iter().all(|row| row.legacy_wall_time.is_some()));
    }

    #[test]
    fn the_seam_keeps_the_newest_rows_and_each_service_row_once() {
        let legacy = vec![legacy_message(&entry("2020/01/01 10:00", "Some One", "old"), Uuid::nil())];
        let archive = [row(1, "a"), row(2, "b")];
        // the preview repeats the archive's newest row
        let preview = [row(2, "b"), row(3, "c")];
        let all = stitch(legacy, &archive, &preview, 0, Uuid::nil(), Uuid::from_u128(7));
        let texts: Vec<&str> = all.iter().map(|m| m.message.as_str()).collect();
        assert_eq!(texts, ["old", "a", "b", "c"]);
        assert!(all[1].is_service() && all[1].timestamp.is_some());
        let newest = stitch(Vec::new(), &archive, &preview, 2, Uuid::nil(), Uuid::from_u128(7));
        assert_eq!(newest.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(), ["b", "c"]);
    }

    /// A service row of `from` recorded at `created` (RFC 3339 UTC), `tail`
    /// telling apart rows of the same second.
    fn row_from(from: Uuid, created: &str, text: &str, tail: i8) -> HistoryRow {
        let secs = created_at_seconds(created).unwrap() as u64;
        let key = TimeUuidKey {
            ticks: UUID_EPOCH + secs * 10_000_000,
            tail: [i8::MIN, tail, 0, 0, 0, 0, 0, 0],
        };
        HistoryRow {
            msg_id: format_time_uuid(&key),
            key,
            from_id: from,
            created_at: created.into(),
            ..row(0, text)
        }
    }

    #[test]
    fn a_long_sent_line_reopened_is_covered_by_the_rows_of_its_parts() {
        let agent = Uuid::from_u128(1);
        // ~1,428 bytes: two IMs on the wire, two service rows
        let text = (0..238).map(|i| format!("w{i:04}")).collect::<Vec<_>>().join(" ");
        let parts = aurora_net::message_split::message_parts(&text);
        assert_eq!(parts.len(), 2);
        // Winter (SLT = PST): the transcript line is ten minutes after
        // the archive's oldest row.
        let archive = [
            row_from(Uuid::from_u128(7), "2026-11-24T19:00:00Z", "the oldest row", 0),
            row_from(agent, "2026-11-24T19:10:05Z", parts[0], 1),
            row_from(agent, "2026-11-24T19:10:05Z", parts[1], 2),
        ];
        let legacy = vec![legacy_message(&entry("2026/11/24 11:10", "You", &text), agent)];
        assert_eq!(legacy.len(), 1, "the line is admitted");
        let all = stitch(legacy, &archive, &[], 0, agent, Uuid::from_u128(7));
        let texts: Vec<&str> = all.iter().map(|m| m.message.as_str()).collect();
        assert_eq!(texts, ["the oldest row", parts[0], parts[1]], "the message once, as its parts");
        // one part missing: the line is not covered and stays
        let legacy = vec![legacy_message(&entry("2026/11/24 11:10", "You", &text), agent)];
        assert_eq!(stitch(legacy, &archive[..2], &[], 0, agent, Uuid::from_u128(7)).len(), 3);

        // The transcript only identifies a minute, not a send or its parts.
        // Don't let an independent copy of the final part in the next
        // minute cause the whole local line to be discarded.
        let archive = [
            archive[0].clone(),
            row_from(agent, "2026-11-24T19:10:59Z", parts[0], 1),
            row_from(agent, "2026-11-24T19:11:00Z", parts[1], 2),
        ];
        let legacy = vec![legacy_message(&entry("2026/11/24 11:10", "You", &text), agent)];
        let all = stitch(legacy, &archive, &[], 0, agent, Uuid::from_u128(7));
        assert!(all.iter().any(|message| message.message == text));
    }

    #[test]
    fn incomplete_service_archive_does_not_hide_plaintext_messages() {
        let dir = std::env::temp_dir().join(format!("aurora-stitch-gap-{}", Uuid::new_v4()));
        let transcripts = dir.join("transcripts");
        std::fs::create_dir_all(&transcripts).unwrap();
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let text = concat!(
            "[2026/08/12 04:59]  Some One: before\n",
            "[2026/08/12 05:00]  Some One: first\n",
            "[2026/08/12 05:01]  Some One: missing from archive\n",
            "[2026/08/12 05:02]  Some One: last\n",
            "[2026/08/12 05:03]  You: after archive\n",
        );
        std::fs::write(transcripts.join("Some One.txt"), text).unwrap();
        std::fs::write(transcripts.join("Other One.txt"), text).unwrap();
        let mut storage = Storage::new(dir.join("service"), agent);
        let mut archive = [
            row_from(peer, "2026-08-12T12:00:00Z", "first", 0),
            row_from(peer, "2026-08-12T12:02:00Z", "last", 0),
        ];
        for row in &mut archive {
            row.conversation_id = aurora_net::chat_service::direct_conversation_id(agent, peer);
        }
        let prepared = storage.prepare_archive(peer, 0).unwrap();
        storage.publish_rows(peer, &archive, false, prepared.summary).unwrap();
        assert_eq!(storage.read_archive(peer, 0, SESSION_LIMIT).state, ArchiveState::Valid);
        let read = ViewRead {
            epoch: 1,
            archive_serial: 0,
            deleted_before_ticks: 0,
            include_service: true,
            preview: Vec::new(),
        };
        let load = |resident, stem: &str, read: &ViewRead, limit| {
            read_stitched(
                &storage,
                agent,
                resident,
                Some(TranscriptFamily {
                    dir: transcripts.clone(),
                    peer: Some(resident),
                    stem: stem.into(),
                    shared: false,
                }),
                read,
                limit,
            )
        };
        let original = load(peer, "Some One", &read, SESSION_LIMIT);
        let copied = load(other, "Other One", &read, SESSION_LIMIT);
        let history_window = load(peer, "Some One", &read, PREVIEW_LIMIT);
        let capped = load(peer, "Some One", &read, 2);
        let mut with_preview = read.clone();
        with_preview.preview = vec![row_from(peer, "2026-08-12T12:01:05Z", "missing from archive", 0)];
        let refreshed = load(peer, "Some One", &with_preview, SESSION_LIMIT);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!original.maintenance_needed);
        assert!(!copied.maintenance_needed);
        let expected = ["before", "first", "missing from archive", "last", "after archive"];
        assert_eq!(copied.messages.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(), expected);
        assert_eq!(original.messages.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(), expected);
        assert_eq!(
            history_window.messages.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(refreshed.messages.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(), expected);
        assert_eq!(
            capped.messages.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(),
            ["last", "after archive"]
        );
        let mut history = crate::world::chat_log::service::merge::History::default();
        history.set_loaded(original.messages);
        let preview = [service_message(&with_preview.preview[0], agent, peer)];
        for _ in 0..3 {
            let composed = history.compose(&preview, &[], SESSION_LIMIT, true);
            assert_eq!(composed.iter().map(|m| m.message.as_str()).collect::<Vec<_>>(), expected);
            assert!(composed[2].is_service());
        }
    }

    #[test]
    fn an_archive_row_cannot_consume_a_plaintext_repeat_an_hour_later() {
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let service = row_from(peer, "2026-11-24T18:10:05Z", "repeat", 0);
        let later = legacy_message(&entry("2026/11/24 11:10", "Some One", "repeat"), agent);
        let matching = legacy_message(&entry("2026/11/24 10:10", "Some One", "repeat"), agent);
        for legacy in [vec![later.clone()], vec![matching, later.clone()]] {
            let all = stitch(legacy, std::slice::from_ref(&service), &[], 0, agent, peer);
            assert_eq!(all.len(), 2);
            assert!(all[0].is_service());
            assert_eq!(all[1], later);
        }
    }

    #[test]
    fn a_notice_does_not_consume_an_ordinary_im_with_the_same_wire_body() {
        use crate::world::notifications::im;
        use crate::world::status::AUTO_RESPONSE;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut offer = row_from(peer, "2026-11-24T19:10:02Z", "Club Notecard", 0);
        offer.dialog = im::INVENTORY_OFFERED.into();
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-received",
            name = crate::world::teleport_invites::agent_link(peer),
            kind = crate::world::inventory_offers::kind_label(7).to_lowercase(),
            item = "Club Notecard"
        );
        let mut response = row_from(peer, "2026-11-24T19:11:05Z", "Busy", 0);
        response.dialog = AUTO_RESPONSE.into();
        let prefixed = aurora_i18n::tr!("world-status-auto-response", value0 = "Busy");
        let legacy = [
            entry("2026/11/24 11:09", SYSTEM_FROM, &notice),
            entry("2026/11/24 11:10", "Some One", "Club Notecard"),
            entry("2026/11/24 11:11", "Some One", &prefixed),
            entry("2026/11/24 11:11", "Some One", "Busy"),
        ]
        .iter()
        .map(|e| legacy_message(e, agent))
        .collect();
        let all = stitch(legacy, &[offer, response], &[], 0, agent, peer);
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().filter(|row| row.is_service()).count(), 2);
        assert_eq!(
            all.iter()
                .filter(|row| !row.is_service())
                .map(|row| row.message.as_str())
                .collect::<Vec<_>>(),
            ["Club Notecard", "Busy"]
        );
    }

    #[test]
    fn the_im_tab_keeps_older_history_after_filtering_a_live_copy() {
        use crate::world::chat_log::service::merge::History;

        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let rows = [
            entry("2026/08/12 05:00", "Some One", "older"),
            entry("2026/08/12 05:01", "Some One", "newer"),
            entry("2026/08/12 05:02", "Some One", "already visible"),
        ];
        let live_row = row_from(peer, "2026-08-12T12:02:05Z", "already visible", 0);
        let mut live = service_message(&live_row, agent, peer);
        live.msg_id = None;
        live.is_history = false;
        let live = [live];
        let mut history = History::default();
        history.set_loaded(stitch(
            rows.iter().map(|row| legacy_message(row, agent)).collect(),
            &[],
            &[],
            History::read_limit(2, live.len()),
            agent,
            peer,
        ));
        let composed = history.compose(&[], &live, 2, true);
        assert_eq!(
            composed.iter().map(|message| message.message.as_str()).collect::<Vec<_>>(),
            ["older", "newer"]
        );
    }

    #[test]
    fn a_full_read_is_repeated_if_live_traffic_exceeds_its_reservation() {
        let mut result = ReadResult {
            limit: 4,
            messages: vec![HistoryMessage::default(); 4],
            ..ReadResult::default()
        };
        assert!(!result.needs_more_rows(4));
        assert!(result.needs_more_rows(6));
        result.messages.pop();
        assert!(!result.needs_more_rows(6));
        result.limit = 0;
        assert!(!result.needs_more_rows(6));
    }

    #[test]
    fn saved_offline_wording_identifies_a_plaintext_copy() {
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let service = row_from(peer, "2026-08-12T12:00:05Z", "while away", 0);
        let stamp = created_at_seconds(&service.created_at).unwrap() as u32;
        let saved = crate::world::saved_prefix(stamp) + "while away";
        let legacy = [
            entry("2026/08/14 05:00", "Some One", &saved),
            entry("2026/08/14 05:01", "Some One", "after login"),
        ]
        .iter()
        .map(|e| legacy_message(e, agent))
        .collect();
        let all = stitch(legacy, &[service], &[], 0, agent, peer);
        assert_eq!(all.len(), 2);
        assert!(all[0].is_service());
        assert_eq!(all[0].message, "while away");
        assert_eq!(all[1].message, "after login");
    }

    #[test]
    fn saved_offline_copies_use_the_send_minute_and_keep_unmatched_lines() {
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let service = row_from(peer, "2026-11-24T19:10:01Z", "repeat", 0);
        let timestamp = created_at_seconds(&service.created_at).unwrap() as u32;
        let exact = crate::world::saved_prefix(timestamp) + "repeat";
        let adjacent = crate::world::saved_prefix(timestamp - 2) + "repeat";
        let distant = crate::world::saved_prefix(timestamp - 62) + "repeat";
        let logged = "2026/11/26 11:00";
        let local = |from, text| legacy_message(&entry(logged, from, text), agent);
        let all = stitch(
            vec![local("Some One", &adjacent)],
            std::slice::from_ref(&service),
            &[],
            0,
            agent,
            peer,
        );
        assert_eq!(all.len(), 1, "allow a five-second send-time boundary");

        // An earlier approximate match cannot consume the exact occurrence.
        let all = stitch(
            vec![
                local("Some One", &adjacent),
                local("Some One", &exact),
                local("Some One", &distant),
                local("Another Resident", &exact),
                local("You", &exact),
                local("Some One", "(Saved Tue Nov 24 05:10:00 2026) repeat"),
            ],
            std::slice::from_ref(&service),
            &[],
            0,
            agent,
            peer,
        );
        assert_eq!(all.len(), 6);
        assert_eq!(all.iter().filter(|m| m.is_service()).count(), 1);
        assert_eq!(
            all.iter()
                .filter(|m| !m.is_service() && m.from == "Some One" && m.message == exact)
                .count(),
            0
        );
        assert!(all.iter().any(|m| m.message == adjacent));
        assert!(all.iter().any(|m| m.message == distant));
        assert!(all.iter().any(|m| m.from == "Another Resident"));
        assert!(all.iter().any(|m| m.from == "You"));

        let repeat = local("Some One", &exact);
        let second = row_from(peer, "2026-11-24T19:10:01Z", "repeat", 1);
        let all = stitch(
            vec![repeat.clone(), repeat.clone(), repeat.clone()],
            &[service, second],
            &[],
            0,
            agent,
            peer,
        );
        assert_eq!(all.len(), 3, "two service rows cover exactly two offline copies");
        assert_eq!(all.iter().filter(|m| m.is_service()).count(), 2);
        assert_eq!(all.last(), Some(&repeat));
    }

    #[test]
    fn complete_archive_with_receipts_crossing_minute_boundaries_has_no_duplicates() {
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let start = created_at_seconds("2026-11-24T19:10:00Z").unwrap() as u64;
        let mut archive = Vec::new();
        for i in 0..600 {
            let created = chrono::DateTime::from_timestamp((start + i) as i64, 0).unwrap();
            archive.push(row_from(peer, &created.to_rfc3339(), &format!("message {i}"), 0));
        }
        for delay in 0..=5 {
            let legacy = archive
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let logged = UNIX_EPOCH + Duration::from_secs(start + i as u64 + delay);
                    legacy_message(&entry(&format::stamp(logged, true), "Some One", &row.message), agent)
                })
                .collect();
            let all = stitch(legacy, &archive, &[], 0, agent, peer);
            assert_eq!(all.len(), 600, "delay {delay}");
            assert!(all.iter().all(HistoryMessage::is_service));
        }
    }

    #[test]
    fn adjacent_minute_matches_cannot_steal_an_exact_ordinary_or_notice_repeat() {
        use crate::world::status::AUTO_RESPONSE;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        for dialog in [0, i32::from(AUTO_RESPONSE)] {
            let mut service = row_from(peer, "2026-11-24T19:11:01Z", "repeat", 0);
            service.dialog = dialog;
            let text = if dialog == 0 {
                "repeat".to_owned()
            } else {
                aurora_i18n::tr!("world-status-auto-response", value0 = "repeat").to_string()
            };
            let local = |stamp| legacy_message(&entry(stamp, "Some One", &text), agent);
            let missing = local("2026/11/24 11:10");
            let exact = local("2026/11/24 11:11");
            let all = stitch(vec![missing.clone(), exact], std::slice::from_ref(&service), &[], 0, agent, peer);
            assert_eq!(all.len(), 2);
            assert_eq!(all[0], missing);
            assert!(all[1].is_service());

            // Outside the margin, even the same body is an independent line.
            service = row_from(peer, "2026-11-24T19:11:06Z", "repeat", 0);
            service.dialog = dialog;
            assert_eq!(stitch(vec![missing], &[service], &[], 0, agent, peer).len(), 2);
        }
    }

    #[test]
    fn automatic_response_copies_match_transcript_line_endings() {
        use crate::world::status::AUTO_RESPONSE;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        for body in ["Busy", "Busy\n", "Busy\r\n", "Busy\r\nAway\r\n\r\n"] {
            let mut service = row_from(peer, "2026-11-24T19:11:01Z", body, 0);
            service.dialog = AUTO_RESPONSE.into();
            let normalized = body.replace("\r\n", "\n");
            let notice = aurora_i18n::tr!("world-status-auto-response", value0 = normalized.trim_end_matches('\n'));
            let local = legacy_message(&entry("2026/11/24 11:11", "Some One", &notice), agent);
            let all = stitch(vec![local], &[service], &[], 0, agent, peer);
            assert_eq!(all.len(), 1, "{body:?}");
            assert!(all[0].is_service());
        }
    }

    #[test]
    fn delayed_friendship_offer_is_reconciled_on_reload() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut service = row_from(peer, "2026-11-24T19:11:01Z", "be my friend", 0);
        service.dialog = im::FRIENDSHIP_OFFERED.into();
        let title = aurora_i18n::tr!(
            "world-mod-offers-you-friendship",
            from = crate::world::teleport_invites::agent_link(peer)
        );
        let notice = format!("{title}\nbe my friend");
        let local = legacy_message(&entry("2026/11/26 11:00", SYSTEM_FROM, &notice), agent);
        let all = stitch(vec![local], &[service], &[], 0, agent, peer);
        assert_eq!(all.len(), 1);
        assert!(all[0].is_service());
    }

    #[test]
    fn exact_minute_offer_has_priority_over_an_earlier_missing_offer() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut offer = row_from(peer, "2026-11-24T19:11:01Z", "Club Notecard", 0);
        offer.dialog = im::INVENTORY_OFFERED.into();
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-received",
            name = crate::world::teleport_invites::agent_link(peer),
            kind = crate::world::inventory_offers::kind_label(7).to_lowercase(),
            item = "Club Notecard"
        );
        let missing = legacy_message(&entry("2026/11/24 11:10", SYSTEM_FROM, &notice), agent);
        let exact = legacy_message(&entry("2026/11/24 11:11", SYSTEM_FROM, &notice), agent);
        let all = stitch(vec![missing.clone(), exact], &[offer], &[], 0, agent, peer);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], missing);
        assert!(all[1].is_service());
    }

    #[test]
    fn offline_offer_matching_preserves_exact_matches_and_unmatched_repeats() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut first = row_from(peer, "2026-11-24T19:11:01Z", "Club Notecard", 0);
        first.dialog = im::INVENTORY_OFFERED.into();
        let mut second = row_from(peer, "2026-11-24T19:12:01Z", "Club Notecard", 0);
        second.dialog = first.dialog;
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-received",
            name = crate::world::teleport_invites::agent_link(peer),
            kind = crate::world::inventory_offers::kind_label(7).to_lowercase(),
            item = "Club Notecard"
        );
        let local = |stamp, from| legacy_message(&entry(stamp, from, &notice), agent);
        let earlier = local("2026/11/24 10:00", SYSTEM_FROM);
        let exact = local("2026/11/24 11:11", SYSTEM_FROM);
        let logged = local("2026/11/26 11:00", SYSTEM_FROM);
        let later = local("2026/11/26 11:01", SYSTEM_FROM);
        let typed = local("2026/11/26 11:02", "Some One");
        let undated = local("", SYSTEM_FROM);
        let all = stitch(
            vec![earlier.clone(), exact, logged, later.clone(), typed.clone(), undated.clone()],
            &[first, second],
            &[],
            0,
            agent,
            peer,
        );
        assert_eq!(all.len(), 6);
        assert_eq!(all.iter().filter(|m| m.is_service()).count(), 2);
        for retained in [earlier, later, typed, undated] {
            assert!(all.contains(&retained), "retained: {retained:?}");
        }
    }

    #[test]
    fn offline_offer_notices_are_paired_by_logging_time_not_file_order() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut first = row_from(peer, "2026-11-24T19:10:01Z", "Club Notecard", 0);
        first.dialog = im::INVENTORY_OFFERED.into();
        let mut second = row_from(peer, "2026-11-26T19:20:01Z", "Club Notecard", 0);
        second.dialog = first.dialog;
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-received",
            name = crate::world::teleport_invites::agent_link(peer),
            kind = crate::world::inventory_offers::kind_label(7).to_lowercase(),
            item = "Club Notecard"
        );
        // The newer notice comes from the undated file, read first.
        let newer = legacy_message(&entry("2026/11/26 11:30", SYSTEM_FROM, &notice), agent);
        let older = legacy_message(&entry("2026/11/24 11:15", SYSTEM_FROM, &notice), agent);
        let all = stitch(vec![newer, older], &[first, second], &[], 0, agent, peer);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|m| m.is_service()));
    }

    #[test]
    fn offline_offer_archive_gap_retains_unpaired_notice() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut archived = row_from(peer, "2026-11-24T19:10:01Z", "Club Notecard", 0);
        archived.dialog = im::INVENTORY_OFFERED.into();
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-received",
            name = crate::world::teleport_invites::agent_link(peer),
            kind = crate::world::inventory_offers::kind_label(7).to_lowercase(),
            item = "Club Notecard"
        );
        let earlier = legacy_message(&entry("2026/11/26 11:30", SYSTEM_FROM, &notice), agent);
        let later = legacy_message(&entry("2026/11/26 11:31", SYSTEM_FROM, &notice), agent);
        // Neither notice has an identifier linking it to the archived offer.
        // The earliest matching notice is consumed; the other survives.
        let all = stitch(vec![later.clone(), earlier.clone()], &[archived], &[], 0, agent, peer);
        assert_eq!(all.len(), 2);
        assert!(all.contains(&later));
        assert!(!all.contains(&earlier));
        assert_eq!(all.iter().filter(|m| m.is_service()).count(), 1);
    }

    #[test]
    fn a_late_outgoing_offer_notice_is_not_an_offline_received_copy() {
        use crate::world::notifications::im;
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let mut row = row_from(agent, "2026-11-24T19:11:01Z", "Club Notecard", 0);
        row.dialog = im::INVENTORY_OFFERED.into();
        let notice = aurora_i18n::tr!(
            "world-inventory-offers-item-sent",
            item = crate::world::inventory_offers::item_label("Club Notecard")
        );
        let late = legacy_message(&entry("2026/11/26 11:00", SYSTEM_FROM, &notice), agent);
        let all = stitch(vec![late.clone()], &[row], &[], 0, agent, peer);
        assert_eq!(all.len(), 2);
        assert!(all.contains(&late));
    }

    #[test]
    fn undated_transcript_lines_precede_the_first_service_row_and_do_not_evict_new_history() {
        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(7);
        let service = row_from(peer, "2026-11-24T19:10:01Z", "archive", 0);
        let mut legacy = vec![legacy_message(&entry("2026/11/24 11:09", "Some One", "older dated"), agent)];
        legacy.extend((0..300).map(|i| legacy_message(&entry("", "Some One", &format!("undated {i}")), agent)));
        legacy.push(legacy_message(&entry("2026/11/24 11:11", "Some One", "recent gap"), agent));
        let all = stitch(legacy.clone(), std::slice::from_ref(&service), &[], 0, agent, peer);
        assert_eq!(all.len(), 303);
        assert_eq!(all[0].message, "older dated");
        assert_eq!(all[1].message, "undated 0");
        assert_eq!(all[300].message, "undated 299");
        assert_eq!(all[301].message, "archive");
        assert_eq!(all[302].message, "recent gap");
        let capped = stitch(legacy.clone(), &[service], &[], SESSION_LIMIT, agent, peer);
        assert_eq!(capped.len(), SESSION_LIMIT);
        assert_eq!(capped[SESSION_LIMIT - 2].message, "archive");
        assert_eq!(capped[SESSION_LIMIT - 1].message, "recent gap");
        let without_service = stitch(legacy, &[], &[], 0, agent, peer);
        assert_eq!(without_service[0].message, "older dated");
        assert_eq!(without_service[1].message, "recent gap");
        assert_eq!(without_service.last().unwrap().message, "undated 299");
    }

    #[test]
    fn the_family_is_the_undated_file_then_the_months() {
        let dir = std::env::temp_dir().join(format!("aurora-stitch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "Some One-2026-02.txt",
            "Some One.txt",
            "Some One-2025-12.txt",
            "Some One-x.txt",
            "Some Oneself.txt",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let names: Vec<String> = transcript_family(&dir, "Some One")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Some One.txt", "Some One-2025-12.txt", "Some One-2026-02.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_family_combines_username_legacy_and_conversation_log_without_duplicates() {
        let dir = std::env::temp_dir().join(format!("aurora-stitch-shared-{}", Uuid::new_v4()));
        let transcripts = dir.join("transcripts");
        let service_dir = dir.join("service");
        std::fs::create_dir_all(&transcripts).unwrap();
        std::fs::create_dir_all(&service_dir).unwrap();

        let agent = Uuid::from_u128(1);
        let peer = Uuid::from_u128(2);
        std::fs::write(
            transcripts.join("conversation.log"),
            format!("[1767261600] 0 0 0 Some One| {peer} {peer} custom_alias|\n"),
        )
        .unwrap();
        std::fs::write(
            transcripts.join("Some One.txt"),
            "[2020/01/01 10:00]  Some One: from legacy\n[2020/01/01 10:01]  You: shared copy\n",
        )
        .unwrap();
        std::fs::write(
            transcripts.join("some_one.txt"),
            "[2020/01/01 10:01]  You: shared copy\n[2020/01/01 10:02]  Some One: from username\n",
        )
        .unwrap();
        std::fs::write(
            transcripts.join("custom_alias.txt"),
            "[2020/01/01 10:03]  Some One: from conversation log alias\n",
        )
        .unwrap();

        let storage = Storage::new(service_dir, agent);
        let read = ViewRead {
            epoch: 1,
            archive_serial: 0,
            deleted_before_ticks: 0,
            include_service: true,
            preview: vec![row(1, "from the service")],
        };
        let result = read_stitched(
            &storage,
            agent,
            peer,
            Some(TranscriptFamily {
                dir: transcripts,
                peer: Some(peer),
                stem: "Some One".into(),
                shared: true,
            }),
            &read,
            0,
        );
        let texts: Vec<&str> = result.messages.iter().map(|m| m.message.as_str()).collect();
        assert_eq!(
            texts,
            [
                "from legacy",
                "shared copy",
                "from username",
                "from conversation log alias",
                "from the service",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
