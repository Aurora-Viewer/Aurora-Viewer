// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llchatservicehistorycore.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llimprocessing.cpp
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RLVa in the Chat Service's direct history (#5246). Under `@recvim`,
//! Firestorm shows "*** IM blocked by your viewer" in place of an IM and
//! answers its sender with a busy reply (LLIMProcessing::processNewMessage,
//! indra/newview/llimprocessing.cpp; RlvUtil::sendBusyMessage,
//! indra/newview/rlvcommon.cpp): the masked line is the only trace of the
//! IM, in the window and in the logs, and the busy reply is never shown.
//! The grid's history knows nothing of RLVa and keeps both as they were
//! sent, so every row the service answers passes here before it is shown,
//! kept as a preview or written to the archive:
//!
//! - a row of RLVa's own busy replies (ours, IM_BUSY_AUTO_RESPONSE, one of
//!   its fixed texts) is left out ([`rlva_reply`]);
//! - the row of an IM the viewer masked takes the masked text
//!   ([`Masks::apply`]). The masks are kept in the account's service folder
//!   ([`MASKS_NAME`]) until their rows come back, at a later login too, and
//!   then by row id, since every head page brings the row back as sent.
//!
//! Aurora's own rule: the LL viewer has no RLVa, and Firestorm's port of
//! the service filters nothing (it gives the service the masked text as the
//! original, which no row matches). The file holds no message text: the
//! resident, the receipt second, the row id once known and the masked line.

use aurora_net::chat_service::{HistoryRow, created_at_seconds};
use uuid::Uuid;

/// The masks' file in the account's service folder. The `chat_service_`
/// prefix puts it with the files Delete Transcripts erases.
pub const MASKS_NAME: &str = "chat_service_rlva_masks.txt";
/// Its first line.
const HEADER: &str = "aurora-rlva-masks 1";
/// IM_BUSY_AUTO_RESPONSE, RlvUtil::sendBusyMessage's dialog.
const BUSY_DIALOG: i32 = 20;
/// The masks kept, the oldest dropped first.
const MAX_MASKS: usize = 4096;
/// The service may record an IM up to this long before it was received
/// (MAX_DELIVERY_DELAY of llchatservicehistorycore.cpp)...
const MAX_DELIVERY_DELAY: i64 = 60;
/// ... or this long after (MAX_SERVICE_LEAD).
const MAX_SERVICE_LEAD: i64 = 5;

/// A row of RLVa's own busy replies: ours, an IM_BUSY_AUTO_RESPONSE, with
/// one of RLVa's fixed texts in any interface language. The do not disturb
/// response is ours and dialog 20 too, with the resident's own text: it
/// stays.
pub fn rlva_reply(row: &HistoryRow, agent: Uuid) -> bool {
    row.from_id == agent && row.dialog == BUSY_DIALOG && crate::world::rlva::legacy_strings::is_busy_reply(&row.message)
}

/// One masked IM.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mask {
    resident: Uuid,
    /// When it was received, on the grid's clock, in seconds.
    received: i64,
    /// Its row, once the service answered it.
    msg_id: Option<String>,
    /// The line shown in its place.
    text: String,
}

/// The IMs masked under `@recvim`, for one account and grid.
#[derive(Debug, Default)]
pub struct Masks {
    /// Oldest received first.
    entries: Vec<Mask>,
    /// The file was read (or found missing): writing it loses nothing.
    loaded: bool,
}

impl Masks {
    /// An IM from `resident` received at `received` (grid seconds) was
    /// shown as `text`. True when the file must be written.
    pub fn note(&mut self, resident: Uuid, received: u32, text: &str) -> bool {
        self.insert(Mask {
            resident,
            received: i64::from(received),
            msg_id: None,
            text: text.to_owned(),
        });
        self.bound();
        self.loaded
    }

    /// The file's contents (`None`: unreadable, never written over this
    /// login), merged with the masks noted before it was read. True when
    /// the file must be written.
    pub fn load(&mut self, contents: Option<&str>) -> bool {
        let Some(contents) = contents else {
            return false;
        };
        let noted = std::mem::take(&mut self.entries);
        self.entries = parse(contents);
        let changed = !noted.is_empty();
        for mask in noted {
            self.insert(mask);
        }
        self.bound();
        self.loaded = true;
        changed
    }

    /// Delete Transcripts: the file goes with the archives.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Give `resident`'s rows of masked IMs the masked text: a row known by
    /// its id, then each row not known yet to the oldest unclaimed mask its
    /// time fits, one for one, oldest first. True when a mask took its row
    /// and the file must be written.
    pub fn apply(&mut self, resident: Uuid, rows: &mut [HistoryRow]) -> bool {
        let mut claimed = false;
        let mut open: Vec<usize> = Vec::new();
        for (pos, row) in rows.iter_mut().enumerate() {
            if row.from_id != resident || row.dialog != 0 {
                continue;
            }
            match self
                .entries
                .iter()
                .find(|m| m.resident == resident && m.msg_id.as_deref() == Some(row.msg_id.as_str()))
            {
                Some(mask) => row.message.clone_from(&mask.text),
                None => open.push(pos),
            }
        }
        if !self.entries.iter().any(|m| m.resident == resident && m.msg_id.is_none()) {
            return false;
        }
        let secs = |row: &HistoryRow| created_at_seconds(&row.created_at).map(|s| s as i64);
        open.sort_by_key(|&pos| (secs(&rows[pos]), rows[pos].key));
        for pos in open {
            let Some(at) = secs(&rows[pos]) else {
                continue;
            };
            let Some(mask) = self.entries.iter_mut().find(|m| {
                m.resident == resident && m.msg_id.is_none() && (-MAX_SERVICE_LEAD..=MAX_DELIVERY_DELAY).contains(&(m.received - at))
            }) else {
                continue;
            };
            mask.msg_id = Some(rows[pos].msg_id.clone());
            rows[pos].message.clone_from(&mask.text);
            claimed = true;
        }
        claimed && self.loaded
    }

    /// What the file holds.
    pub fn contents(&self) -> String {
        let mut out = String::with_capacity(HEADER.len() + 1 + self.entries.len() * 96);
        out.push_str(HEADER);
        out.push('\n');
        for m in &self.entries {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                m.resident,
                m.received,
                m.msg_id.as_deref().unwrap_or(""),
                escape(&m.text)
            ));
        }
        out
    }

    /// In receipt order. Every IM masked is a mask of its own, two IMs of
    /// the same second included (a burst): only a row known already is not
    /// added twice.
    fn insert(&mut self, mask: Mask) {
        if mask.msg_id.is_some() && self.entries.iter().any(|m| m.resident == mask.resident && m.msg_id == mask.msg_id) {
            return;
        }
        let at = self.entries.partition_point(|m| m.received <= mask.received);
        self.entries.insert(at, mask);
    }

    fn bound(&mut self) {
        let excess = self.entries.len().saturating_sub(MAX_MASKS);
        self.entries.drain(..excess);
    }
}

/// The masks of a file, oldest first; a line that does not read is left
/// out, a file of another version reads as empty.
fn parse(contents: &str) -> Vec<Mask> {
    let mut lines = contents.lines();
    if lines.next().map(str::trim_end) != Some(HEADER) {
        return Vec::new();
    }
    let mut masks: Vec<Mask> = lines
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let resident = Uuid::parse_str(fields.next()?).ok()?;
            let received = fields.next()?.parse().ok()?;
            let msg_id = fields.next()?;
            let text = unescape(fields.next()?)?;
            if text.is_empty() {
                return None;
            }
            Some(Mask {
                resident,
                received,
                msg_id: (!msg_id.is_empty()).then(|| msg_id.to_owned()),
                text,
            })
        })
        .collect();
    masks.sort_by_key(|m| m.received);
    masks
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            '\\' => '\\',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::rlva::legacy_strings::{Remote, remote_in};
    use aurora_net::chat_service::{TimeUuidKey, UUID_EPOCH, direct_conversation_id, format_time_uuid};

    const ME: Uuid = Uuid::from_u128(1);
    const JANE: Uuid = Uuid::from_u128(2);
    const BOB: Uuid = Uuid::from_u128(3);
    const BLOCKED: &str = "*** IM blocked by your viewer";
    /// 2026-08-12 12:00 UTC.
    const BASE: u32 = 1_786_536_000;

    /// A row of `from` in the conversation with Jane, recorded at `secs`.
    fn row(from: Uuid, secs: u32, text: &str, dialog: i32) -> HistoryRow {
        let key = TimeUuidKey {
            ticks: UUID_EPOCH + u64::from(secs) * 10_000_000,
            tail: [i8::MIN, 0, 0, 0, 0, 0, 0, (from.as_u128() % 100) as i8],
        };
        HistoryRow {
            conversation_id: direct_conversation_id(ME, JANE),
            msg_id: format_time_uuid(&key),
            key,
            from_id: from,
            from_name: "Someone".into(),
            message: text.into(),
            dialog,
            created_at: chrono::DateTime::from_timestamp(i64::from(secs), 0)
                .unwrap()
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string(),
        }
    }

    fn loaded() -> Masks {
        let mut m = Masks::default();
        assert!(!m.load(Some("")), "an empty folder has nothing to write");
        m
    }

    fn texts(rows: &[HistoryRow]) -> Vec<&str> {
        rows.iter().map(|r| r.message.as_str()).collect()
    }

    #[test]
    fn rlva_s_busy_replies_are_ours_dialog_20_and_its_texts_only() {
        for language in ["en", "fr", "ja", "ru", "zh"] {
            let text = remote_in(language, Remote::BlockedReceiveIm);
            assert!(rlva_reply(&row(ME, BASE, text, 20), ME), "{language}");
            // the same words from the other resident, or as an ordinary IM
            assert!(!rlva_reply(&row(JANE, BASE, text, 20), ME));
            assert!(!rlva_reply(&row(ME, BASE, text, 0), ME));
        }
        assert!(rlva_reply(&row(ME, BASE, remote_in("en", Remote::BlockedTeleport), 20), ME));
        // our do not disturb response: dialog 20, our own words
        assert!(!rlva_reply(&row(ME, BASE, "Busy, back later", 20), ME));
    }

    #[test]
    fn a_masked_im_s_row_takes_the_masked_text_and_keeps_it_by_its_id() {
        let mut m = loaded();
        assert!(m.note(JANE, BASE + 2, BLOCKED), "noted: the file is written");
        let mut page = vec![
            row(JANE, BASE + 30, "later", 0),
            row(JANE, BASE, "hey", 0),
            row(JANE, BASE - 600, "before", 0),
        ];
        assert!(m.apply(JANE, &mut page));
        assert_eq!(texts(&page), ["later", BLOCKED, "before"]);
        // every head page brings the row back as sent
        let mut again = vec![row(JANE, BASE, "hey", 0)];
        assert!(!m.apply(JANE, &mut again), "known by its id: nothing to write");
        assert_eq!(texts(&again), [BLOCKED]);
    }

    #[test]
    fn masks_take_their_rows_one_for_one_within_the_receipt_window() {
        let mut m = loaded();
        // two IMs a second apart, both masked; the service recorded each
        // a moment before it arrived
        m.note(JANE, BASE + 1, BLOCKED);
        m.note(JANE, BASE + 2, BLOCKED);
        let mut page = vec![
            row(JANE, BASE + 70, "too late for a mask", 0),
            row(JANE, BASE + 1, "second", 0),
            row(JANE, BASE, "first", 0),
            // the service never records an IM 60 s before it arrives
            row(JANE, BASE - 61, "too early", 0),
        ];
        m.apply(JANE, &mut page);
        assert_eq!(texts(&page), ["too late for a mask", BLOCKED, BLOCKED, "too early"]);
        // each mask holds one row: a third IM in the window stays
        let mut later = vec![row(JANE, BASE + 3, "third", 0)];
        m.apply(JANE, &mut later);
        assert_eq!(texts(&later), ["third"]);
    }

    #[test]
    fn a_mask_takes_only_the_resident_s_ordinary_im() {
        let mut m = loaded();
        m.note(JANE, BASE, BLOCKED);
        let mut page = vec![
            row(ME, BASE, "ours", 0),
            row(JANE, BASE, "her do not disturb response", 20),
            row(JANE, BASE, "hey", 0),
        ];
        m.apply(JANE, &mut page);
        assert_eq!(texts(&page), ["ours", "her do not disturb response", BLOCKED]);
        // another resident's conversation is not hers
        let mut bob = vec![row(BOB, BASE, "hello", 0)];
        assert!(!m.apply(BOB, &mut bob));
        assert_eq!(texts(&bob), ["hello"]);
    }

    #[test]
    fn the_file_keeps_the_masks_across_logins_without_the_messages() {
        let mut m = loaded();
        m.note(JANE, BASE, BLOCKED);
        m.note(BOB, BASE + 5, "*** IM bloqué\tpar\\votre client");
        let mut page = vec![row(JANE, BASE, "a secret", 0)];
        m.apply(JANE, &mut page);
        let file = m.contents();
        assert!(!file.contains("a secret"), "{file}");
        // the next login: Jane's row by its id, Bob's still to come
        let mut next = loaded();
        assert!(!next.load(Some(&file)));
        let mut again = vec![row(JANE, BASE, "a secret", 0)];
        next.apply(JANE, &mut again);
        assert_eq!(texts(&again), [BLOCKED]);
        let mut bob = vec![row(BOB, BASE + 4, "hi", 0)];
        assert!(next.apply(BOB, &mut bob));
        assert_eq!(texts(&bob), ["*** IM bloqué\tpar\\votre client"]);
        assert_eq!(next.contents().lines().count(), 3);
    }

    #[test]
    fn masks_noted_before_the_file_is_read_are_kept_with_it_and_never_written_over_it() {
        let mut m = Masks::default();
        assert!(!m.note(JANE, BASE + 100, BLOCKED), "not read yet: writing would lose the file");
        let mut earlier = loaded();
        earlier.note(BOB, BASE, BLOCKED);
        assert!(m.load(Some(&earlier.contents())), "the merged list is written");
        assert_eq!(m.entries.iter().map(|e| e.resident).collect::<Vec<_>>(), [BOB, JANE]);
        // an unreadable file is never written over during this login
        let mut unreadable = Masks::default();
        assert!(!unreadable.load(None));
        assert!(!unreadable.note(JANE, BASE, BLOCKED));
    }

    #[test]
    fn a_damaged_line_or_another_version_reads_as_nothing() {
        let good = format!("{HEADER}\n{JANE}\t{BASE}\t\t{BLOCKED}\n");
        assert_eq!(parse(&good).len(), 1);
        assert!(parse(&format!("aurora-rlva-masks 2\n{JANE}\t{BASE}\t\t{BLOCKED}\n")).is_empty());
        let damaged = format!("{HEADER}\nnot a uuid\t1\t\tx\n{JANE}\tsoon\t\tx\n{JANE}\t1\t\tbad \\q escape\n{JANE}\t1\t\t\n");
        assert!(parse(&damaged).is_empty());
    }

    #[test]
    fn the_list_is_bounded_oldest_first() {
        let mut m = loaded();
        for n in 0..(MAX_MASKS as u32 + 10) {
            m.note(JANE, BASE + n * 120, BLOCKED);
        }
        assert_eq!(m.entries.len(), MAX_MASKS);
        assert_eq!(m.entries[0].received, i64::from(BASE + 10 * 120));
    }

    /// Two IMs masked in the same second, as a burst arrives: one mask each,
    /// and both rows masked (the demo's `service:recvim` showed the second
    /// one's text while the two masks were taken for one).
    #[test]
    fn a_burst_in_one_second_masks_every_row() {
        let mut m = loaded();
        m.note(JANE, BASE, BLOCKED);
        m.note(JANE, BASE, BLOCKED);
        let mut first = row(JANE, BASE, "first", 0);
        let mut second = row(JANE, BASE, "second", 0);
        first.key.tail[1] = 1;
        second.key.tail[1] = 2;
        first.msg_id = format_time_uuid(&first.key);
        second.msg_id = format_time_uuid(&second.key);
        let mut page = vec![second, first];
        assert!(m.apply(JANE, &mut page));
        assert_eq!(texts(&page), [BLOCKED, BLOCKED]);
        // a file read back keeps both rows apart
        let mut next = loaded();
        next.load(Some(&m.contents()));
        let mut again = page.clone();
        again[0].message = "second".into();
        again[1].message = "first".into();
        next.apply(JANE, &mut again);
        assert_eq!(texts(&again), [BLOCKED, BLOCKED]);
    }
}
