// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llcachename.cpp, llmessage/llcachename.h,
//   newview/llchatservicehistorycore.cpp, newview/llchatservicehistorycore.h,
//   newview/llimview.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The stitcher of a direct conversation's history: the service archive,
//! the legacy plaintext transcript and the live rows of the open session,
//! shown together with every message once. Port of the composition half of
//! LLChatServiceHistoryCore (indra/newview/llchatservicehistorycore.cpp,
//! LL viewer 26.5, LGPL 2.1).
//!
//! The same message can reach the view three ways: a service row (exact
//! UTC seconds, original body), a plaintext line (SLT minute of logging,
//! displayed body) and a live row (one of three clocks, see
//! [`TimeSource`]). Nothing identifies them for sure, so each copy is
//! consumed one-for-one by the evidence that fits its clock, and the
//! choices among equal candidates are deterministic: the tie-breaks below
//! are the LL viewer's and decide which service id stays on screen.
//!
//! Lists are oldest-first except the session model and the live rows,
//! which are newest-first like LLIMSession::mMsgs.

use super::message::{HistoryMessage, TimeSource};
use crate::world::chat_log::format::pacific_offset_hours;
use aurora_net::chat_service::{TimeUuidKey, parse_time_uuid};
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use uuid::Uuid;

/// A list of messages; see the module comment for its order.
pub type Messages = Vec<HistoryMessage>;

/// A local-clock echo and its service row may be this far apart, either way.
const MAX_LOCAL_CLOCK_SKEW: i64 = 59;
/// An online receipt may be stamped this long after the service recorded it.
const MAX_DELIVERY_DELAY: i64 = 60;
/// ... or this long before.
const MAX_SERVICE_LEAD: i64 = 5;
/// SLT is UTC-7 (PDT) or UTC-8 (PST); a transcript stores neither, so both
/// are always tried.
const SLT_OFFSETS: [i64; 2] = [7 * 3600, 8 * 3600];

fn service_key(row: &HistoryMessage) -> Option<TimeUuidKey> {
    row.msg_id.as_deref().and_then(parse_time_uuid)
}

/// The LL viewer groups rows by `from_id.asUUID()` (null when missing) and
/// body.
fn identity(row: &HistoryMessage) -> (Uuid, String) {
    (row.from_id.unwrap_or_default(), row.message.clone())
}

/// LLCacheName::buildLegacyName (indra/llmessage/llcachename.cpp): "Disp
/// (first.last)" gives "First Last", "Disp (single)" gives "Single", any
/// other name is kept. Only the first byte of each part is uppercased, and
/// only when ASCII, as the LL viewer's byte-wise toupper does.
fn build_legacy_name(complete: &str) -> String {
    let capitalised = |part: &str| {
        let mut part = part.to_owned();
        if let Some(first) = part.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        part
    };
    if let (Some(open), Some(close)) = (complete.rfind(" ("), complete.rfind(')'))
        && close == complete.len() - 1
        && close >= open + 2
    {
        let inner = &complete[open + 2..close];
        if !inner.is_empty() {
            let legacy = capitalised(inner);
            return match legacy.split_once('.') {
                Some((first, last)) if !last.is_empty() => format!("{first} {}", capitalised(last)),
                Some((first, _)) => first.to_owned(),
                None => legacy,
            };
        }
    }
    complete.to_owned()
}

/// LLCacheName::buildUsername: "First Last" gives "first.last", "First
/// Resident" gives "first"; a name without a space is only lowercased
/// (cleanFullName finds no " Resident" in it). ASCII case only, as the
/// LL viewer's byte-wise tolower.
fn build_username(full_name: &str) -> String {
    if full_name == "(???) (???)" {
        return "(???)".to_owned();
    }
    match full_name.split_once(' ') {
        Some((first, "Resident")) => first.to_ascii_lowercase(),
        Some((first, last)) => format!("{first}.{last}").to_ascii_lowercase(),
        None => full_name.to_ascii_lowercase(),
    }
}

/// Whether two transcript names are the same resident: the username inside
/// a complete name, legacy and dotted spellings and case all agree; the
/// display name is presentation only, and an empty name matches nothing.
/// Port of LLChatServiceHistoryCore::sameDirectSenderName.
pub fn same_direct_sender_name(left: &str, right: &str) -> bool {
    let left = build_username(&build_legacy_name(left));
    !left.is_empty() && left == build_username(&build_legacy_name(right))
}

/// Whether `timed` (a live row, or a service row during a seam merge) is
/// an occurrence of the stored row `history`. A service row is compared
/// with the original body and by the clock of `timed` (receipt -5/+60 s,
/// local ±59 s and newer than its pre-send boundary, otherwise the exact
/// second); a plaintext line with the displayed body, by the SLT minute
/// `timed` was logged in under either Pacific offset. Port of
/// LLChatServiceHistoryCore::sameDirectHistoryOccurrence.
pub fn same_direct_history_occurrence(history: &HistoryMessage, timed: &HistoryMessage) -> bool {
    let Some(timestamp) = timed.timestamp.filter(|t| *t > 0) else {
        return false;
    };
    // Service bodies omit offline notices and translations; plaintext has
    // the rendered body, so each is compared with the matching value.
    let service = history.is_service();
    let text = match &timed.original_text {
        Some(original) if service => original,
        _ => &timed.message,
    };
    if history.message != *text {
        return false;
    }
    let same_sender = match (history.from_id, timed.from_id) {
        (Some(left), Some(right)) => left == right,
        _ => same_direct_sender_name(&history.from, &timed.from),
    };
    if !same_sender {
        return false;
    }

    let timestamp = i64::from(timestamp);
    if service {
        let Some(service_timestamp) = history.timestamp.filter(|t| *t > 0).map(i64::from) else {
            return false;
        };
        let skew = timestamp - service_timestamp;
        return match timed.time_source {
            // Receipt and service recording use separate clocks and can
            // finish in either order.
            Some(TimeSource::Receipt) => (-MAX_SERVICE_LEAD..=MAX_DELIVERY_DELAY).contains(&skew),
            Some(TimeSource::Local) => {
                // History known before this send cannot be its service copy.
                if let Some(after) = timed.after_msg_id.as_deref().and_then(parse_time_uuid)
                    && service_key(history).is_none_or(|key| key <= after)
                {
                    return false;
                }
                (-MAX_LOCAL_CLOCK_SKEW..=MAX_LOCAL_CLOCK_SKEW).contains(&skew)
            }
            _ => skew == 0,
        };
    }

    // Offline IMs are logged when delivered, possibly days after they were
    // sent: the line's minute is the logging minute.
    legacy_minute_matches(history, timed.log_timestamp.unwrap_or(timestamp as i32))
}

fn legacy_minute_matches(line: &HistoryMessage, timestamp: i32) -> bool {
    let Some(wall) = line.legacy_wall_time else {
        return false;
    };
    let logged = f64::from(timestamp);
    SLT_OFFSETS.iter().any(|&offset| {
        let minute = wall + offset as f64;
        logged >= minute && logged < minute + 60.0
    })
}

/// Offsets which actually apply to a dated SLT minute. Both occurrences
/// of the repeated autumn hour are possible; a skipped hour has neither.
fn archive_offsets(wall: f64) -> impl Iterator<Item = i64> {
    SLT_OFFSETS
        .into_iter()
        .filter(move |&offset| pacific_offset_hours(wall as i64 + offset) * 3600 == -offset)
}

/// The seam may match a transcript's rendered notice rather than the raw
/// service body.
fn same_legacy_occurrence(line: &HistoryMessage, row: &HistoryMessage) -> bool {
    if matches!(row.dialog, None | Some(0 | 3)) && same_direct_history_occurrence(line, row) {
        return true;
    }
    row.timestamp
        .is_some_and(|timestamp| timestamp > 0 && legacy_minute_matches(line, timestamp))
        && same_legacy_copy(line, row)
}

fn same_legacy_copy(line: &HistoryMessage, row: &HistoryMessage) -> bool {
    row.legacy_copies.iter().any(|(sender, text)| {
        line.message == *text
            && match line.from_id {
                Some(id) => id == *sender,
                None => row.from_id == Some(*sender) && same_direct_sender_name(&line.from, &row.from),
            }
    })
}

/// A live card may have logged a separate, filtered system notice. Only
/// its captured text and actual logging minute can consume that notice.
fn same_live_plaintext(line: &HistoryMessage, delivery: &HistoryMessage) -> bool {
    same_direct_history_occurrence(line, delivery)
        || (same_legacy_copy(line, delivery)
            && line.legacy_wall_time.zip(delivery.log_timestamp).is_some_and(|(wall, timestamp)| {
                archive_offsets(wall).any(|offset| {
                    let minute = wall as i64 + offset;
                    (minute..minute + 60).contains(&i64::from(timestamp))
                })
            }))
}

/// Interpret a dated SLT minute using the same Pacific time rule as the
/// displayed transcript. A repeated autumn hour uses its first occurrence.
fn legacy_order_time(wall: f64) -> i64 {
    let wall = wall as i64;
    let daylight = wall + SLT_OFFSETS[0];
    if pacific_offset_hours(daylight) == -7 {
        daylight
    } else {
        wall + SLT_OFFSETS[1]
    }
}

/// A timed live or service occurrence within one sender/body group.
#[derive(Debug, Clone, Copy)]
struct TimedOccurrence {
    timestamp: i64,
    /// The delivery's position, or the service row's.
    index: usize,
    key: TimeUuidKey,
}

/// The band of the alignment table: a maximum-count path skips at most
/// `skip_local` and `skip_service` occurrences.
struct Band {
    skip_local: usize,
    skip_service: usize,
    columns: usize,
}

/// (pairs, minus the total skew): more pairs first, then less skew.
type Score = (i32, i32);

impl Band {
    fn begin(&self, row: usize) -> usize {
        row.saturating_sub(self.skip_local)
    }

    fn end(&self, row: usize) -> usize {
        self.columns.min(row + self.skip_service)
    }

    /// Cells outside the band are unreachable for a maximum-count path.
    fn at(&self, scores: &[Vec<Score>], row: usize, column: usize) -> Score {
        let begin = self.begin(row);
        if column >= begin && column <= self.end(row) {
            scores[row][column - begin]
        } else {
            (-1, 0)
        }
    }

    fn paired(&self, scores: &[Vec<Score>], local: &[TimedOccurrence], service: &[TimedOccurrence], row: usize, column: usize) -> Score {
        let distance = (local[row].timestamp - service[column].timestamp).abs();
        let suffix = self.at(scores, row + 1, column + 1);
        if distance <= MAX_LOCAL_CLOCK_SKEW && suffix.0 >= 0 {
            (suffix.0 + 1, suffix.1 - distance as i32)
        } else {
            (-1, 0)
        }
    }
}

/// Pair the local echoes and service rows of one sender/body/time
/// component, both newest-first: the most pairs, then the least total
/// skew. The ordered greedy pass gives the maximum count (and is the answer
/// when it pairs everything); a DP within the band it implies then picks
/// the least skew, ties going to the newer pair, then to skipping a service
/// row. Port of matchLocalOccurrences (llchatservicehistorycore.cpp).
fn match_local_occurrences(local: &[TimedOccurrence], service: &[TimedOccurrence], pairs: &mut Vec<(usize, usize)>) {
    let saved = pairs.len();
    let (mut i, mut j) = (0, 0);
    while i < local.len() && j < service.len() {
        let skew = local[i].timestamp - service[j].timestamp;
        if skew.abs() <= MAX_LOCAL_CLOCK_SKEW {
            pairs.push((local[i].index, service[j].index));
            i += 1;
            j += 1;
        } else if skew > 0 {
            i += 1;
        } else {
            j += 1;
        }
    }
    let count = pairs.len() - saved;
    if count == 0 || (count == local.len() && count == service.len()) {
        return;
    }
    pairs.truncate(saved);

    // Suffix scores, stored only inside the band; they also give the
    // traceback. Rows and columns at the far edges keep (0, 0).
    let band = Band {
        skip_local: local.len() - count,
        skip_service: service.len() - count,
        columns: service.len(),
    };
    let mut scores: Vec<Vec<Score>> = vec![Vec::new(); local.len() + 1];
    for row in (0..=local.len()).rev() {
        let (begin, end) = (band.begin(row), band.end(row));
        scores[row] = vec![(0, 0); end - begin + 1];
        for column in (begin..=end).rev() {
            if row < local.len() && column < service.len() {
                let best = band
                    .at(&scores, row + 1, column)
                    .max(band.at(&scores, row, column + 1))
                    .max(band.paired(&scores, local, service, row, column));
                scores[row][column - begin] = best;
            }
        }
    }

    let (mut i, mut j) = (0, 0);
    while i < local.len() && j < service.len() {
        let here = band.at(&scores, i, j);
        if here == band.paired(&scores, local, service, i, j) {
            pairs.push((local[i].index, service[j].index));
            i += 1;
            j += 1;
        } else if here == band.at(&scores, i, j + 1) {
            j += 1;
        } else {
            i += 1;
        }
    }
}

/// Where a capture's local echoes are matched: the newest pre-send
/// boundary first, captures with no boundary last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CaptureOrder {
    unbounded: bool,
    boundary: Reverse<TimeUuidKey>,
}

/// The live and service occurrences of one sender and body.
#[derive(Default)]
struct Group {
    captures: BTreeMap<CaptureOrder, Vec<TimedOccurrence>>,
    /// Newest first.
    service: Vec<TimedOccurrence>,
    cursor: usize,
    receipts: bool,
}

/// A row of `candidates` (newest-first) within the local-clock skew of `row`.
fn has_candidate(row: &TimedOccurrence, candidates: &[TimedOccurrence]) -> bool {
    let first = candidates.partition_point(|c| c.timestamp > row.timestamp + MAX_LOCAL_CLOCK_SKEW);
    candidates
        .get(first)
        .is_some_and(|c| c.timestamp >= row.timestamp - MAX_LOCAL_CLOCK_SKEW)
}

/// The (delivery, service row) pairs: exact sends, then receipts, each
/// newest-first and taking the newest eligible row of its group, then the
/// local echoes by capture boundary, newest first, through
/// [`match_local_occurrences`] on each separate time component. A newer
/// capture's first claim can leave a duplicate when clock windows compete:
/// assignments are not optimised across captures. Deliveries or service
/// rows without a sender id fall back to a scan in service order with the
/// sender names. Port of serviceMatches (llchatservicehistorycore.cpp).
fn service_matches(deliveries: &[&HistoryMessage], service: &[&HistoryMessage]) -> Vec<(usize, usize)> {
    let mut groups: BTreeMap<(Uuid, String), Group> = BTreeMap::new();
    let complete_ids = service.iter().all(|row| row.from_id.is_some());
    for (pos, row) in service.iter().enumerate() {
        if let Some(timestamp) = row.timestamp.filter(|t| *t > 0) {
            let key = service_key(row).unwrap_or_default();
            groups.entry(identity(row)).or_default().service.push(TimedOccurrence {
                timestamp: i64::from(timestamp),
                index: pos,
                key,
            });
        }
    }

    let mut used = vec![false; service.len()];
    let mut pairs = Vec::new();
    for (pos, delivery) in deliveries.iter().enumerate() {
        let Some(timestamp) = delivery.timestamp.filter(|t| *t > 0).map(i64::from) else {
            continue;
        };
        let local = delivery.time_source == Some(TimeSource::Local);
        let Some(from_id) = delivery.from_id.filter(|_| local || complete_ids) else {
            if let Some(row) = (0..service.len()).find(|&row| !used[row] && same_direct_history_occurrence(service[row], delivery)) {
                pairs.push((pos, row));
                used[row] = true;
            }
            continue;
        };
        let body = delivery.original_text.as_ref().unwrap_or(&delivery.message);
        let Some(group) = groups.get_mut(&(from_id, body.clone())) else {
            continue;
        };
        if local {
            let after = delivery.after_msg_id.as_deref().and_then(parse_time_uuid).unwrap_or_default();
            let order = CaptureOrder {
                unbounded: after == TimeUuidKey::default(),
                boundary: Reverse(after),
            };
            group.captures.entry(order).or_default().push(TimedOccurrence {
                timestamp,
                index: pos,
                key: TimeUuidKey::default(),
            });
            continue;
        }

        // Each cursor passes a candidate at most once per policy; receipts
        // start again after the exact sends.
        let receipt = delivery.time_source == Some(TimeSource::Receipt);
        if receipt && !group.receipts {
            group.cursor = 0;
            group.receipts = true;
        }
        let latest = timestamp + if receipt { MAX_SERVICE_LEAD } else { 0 };
        let earliest = timestamp - if receipt { MAX_DELIVERY_DELAY } else { 0 };
        while group
            .service
            .get(group.cursor)
            .is_some_and(|row| row.timestamp > latest || used[row.index])
        {
            group.cursor += 1;
        }
        if let Some(row) = group.service.get(group.cursor).filter(|row| row.timestamp >= earliest) {
            pairs.push((pos, row.index));
            used[row.index] = true;
            group.cursor += 1;
        }
    }

    for group in groups.values_mut() {
        for (capture, local_rows) in group.captures.iter_mut() {
            let (Some(newest), Some(oldest)) = (local_rows.first(), local_rows.last()) else {
                continue;
            };
            // Only the service rows this capture's timestamps can reach,
            // unclaimed and newer than its pre-send boundary.
            let first = group
                .service
                .partition_point(|row| row.timestamp > newest.timestamp + MAX_LOCAL_CLOCK_SKEW);
            let reach = group.service[first..].partition_point(|row| row.timestamp >= oldest.timestamp - MAX_LOCAL_CLOCK_SKEW);
            let mut service_rows = group.service[first..first + reach].to_vec();
            service_rows.retain(|row| !used[row.index] && (capture.unbounded || row.key > capture.boundary.0));
            let saved = pairs.len();
            local_rows.retain(|row| has_candidate(row, &service_rows));
            if local_rows.is_empty() {
                continue;
            }
            service_rows.retain(|row| has_candidate(row, local_rows));
            let (local, rows) = (&local_rows[..], &service_rows[..]);

            // Time regions further apart than the skew cannot share a
            // candidate, nor sway each other's tied choices.
            let (mut i, mut j, mut local_start, mut service_start) = (0, 0, 0, 0);
            let mut previous = local[0].timestamp.max(rows[0].timestamp);
            while i < local.len() || j < rows.len() {
                let timestamp = local.get(i).map_or(0, |r| r.timestamp).max(rows.get(j).map_or(0, |r| r.timestamp));
                if previous - timestamp > MAX_LOCAL_CLOCK_SKEW {
                    match_local_occurrences(&local[local_start..i], &rows[service_start..j], &mut pairs);
                    local_start = i;
                    service_start = j;
                }
                if local.get(i).is_some_and(|r| r.timestamp == timestamp) {
                    i += 1;
                } else {
                    j += 1;
                }
                previous = timestamp;
            }
            match_local_occurrences(&local[local_start..], &rows[service_start..], &mut pairs);

            // A selected row is no longer available to the next capture.
            for &(_, row) in &pairs[saved..] {
                used[row] = true;
            }
        }
    }
    pairs
}

/// The smallest and largest of a time field, (f64::MAX, 0) when no row has
/// it: a broad window that excludes old traffic cheaply (historyTimeRange).
fn time_range(times: impl Iterator<Item = Option<f64>>) -> (f64, f64) {
    times.flatten().fold((f64::MAX, 0.0), |(low, high), t| (low.min(t), high.max(t)))
}

/// A consumed stored row and the live row that consumed it.
type Match = (HistoryMessage, HistoryMessage);

/// `history` without the rows the live rows already show, in its order.
/// Service rows go first (see [`service_matches`]); then each delivery may
/// also consume one plaintext line, unless that line could itself be the
/// logged copy of the service row the delivery took, which makes it an
/// extra occurrence. Port of filterHistoryDuplicates
/// (llchatservicehistorycore.cpp).
fn filter_history_duplicates(history: &[HistoryMessage], live: &[HistoryMessage], mut matches: Option<&mut Vec<Match>>) -> Messages {
    if history.is_empty() || live.is_empty() {
        return history.to_vec();
    }

    // Skip old session traffic outside both clock windows before sorting;
    // plaintext uses the logging time under either Pacific offset.
    let service_time = time_range(history.iter().map(|row| row.timestamp.map(f64::from)));
    let legacy_time = time_range(history.iter().map(|row| row.legacy_wall_time));
    let mut deliveries: Vec<&HistoryMessage> = live
        .iter()
        .filter(|message| {
            let timestamp = message.timestamp.unwrap_or(0);
            let logged = f64::from(message.log_timestamp.unwrap_or(timestamp));
            let timestamp = f64::from(timestamp);
            (timestamp >= service_time.0 - MAX_LOCAL_CLOCK_SKEW as f64 && timestamp <= service_time.1 + MAX_DELIVERY_DELAY as f64)
                || (logged >= legacy_time.0 + 7.0 * 3600.0 && logged < legacy_time.1 + 8.0 * 3600.0 + 60.0)
        })
        .collect();
    // Known sends, then receipts, then local echoes; newest first in each.
    let priority = |message: &HistoryMessage| match message.time_source {
        Some(TimeSource::Receipt) => 1,
        Some(TimeSource::Local) => 2,
        _ => 0,
    };
    deliveries.sort_by(|a, b| {
        priority(a)
            .cmp(&priority(b))
            .then(b.timestamp.unwrap_or(0).cmp(&a.timestamp.unwrap_or(0)))
    });

    let mut service: Vec<usize> = (0..history.len()).filter(|&row| history[row].is_service()).collect();
    service.sort_by_key(|&row| Reverse(history[row].timestamp.unwrap_or(0)));
    let service_rows: Vec<&HistoryMessage> = service.iter().map(|&row| &history[row]).collect();

    let mut removed = vec![false; history.len()];
    let mut matched: Vec<Option<usize>> = vec![None; deliveries.len()];
    for (delivery, row) in service_matches(&deliveries, &service_rows) {
        let row = service[row];
        matched[delivery] = Some(row);
        if let Some(matches) = matches.as_deref_mut() {
            matches.push((history[row].clone(), deliveries[delivery].clone()));
        }
        removed[row] = true;
    }

    // Plaintext the matched service row could not consume: a decorated
    // body, or another actual logging minute.
    if service.len() < history.len() {
        for (pos, delivery) in deliveries.iter().enumerate() {
            let found = (0..history.len()).find(|&row| {
                let line = &history[row];
                !removed[row]
                    && !line.is_service()
                    && same_live_plaintext(line, delivery)
                    && matched[pos].is_none_or(|taken| {
                        !(same_direct_history_occurrence(line, &history[taken])
                            || (same_legacy_copy(line, delivery) && same_legacy_occurrence(line, &history[taken])))
                    })
            });
            if let Some(row) = found {
                if let Some(matches) = matches.as_deref_mut() {
                    matches.push((history[row].clone(), (*delivery).clone()));
                }
                removed[row] = true;
            }
        }
    }
    history
        .iter()
        .zip(removed)
        .filter(|(_, removed)| !removed)
        .map(|(row, _)| row.clone())
        .collect()
}

/// `history` (oldest-first) without the rows `live` already shows. Port of
/// LLChatServiceHistoryCore::filterDirectHistoryDuplicates.
#[cfg(test)]
pub fn filter_direct_history_duplicates(history: &[HistoryMessage], live: &[HistoryMessage]) -> Messages {
    filter_history_duplicates(history, live, None)
}

/// Keep, ahead of the visible rows, the consumed occurrences that later
/// compositions need to consume the same rows again once the archive
/// window has moved on: plaintext matches whose live row still covers a
/// retained line (walked backwards, as the two SLT offsets chain them),
/// and every service match of a connected cluster (timestamps within twice
/// the skew) that protects a retained row or a loaded plaintext line. Port
/// of retainHistoryAnchors (llchatservicehistorycore.cpp).
fn retain_history_anchors(retained: &mut Messages, matches: &[Match], loaded: &[HistoryMessage]) {
    let mut rows: VecDeque<HistoryMessage> = std::mem::take(retained).into();
    // Per sender and body, (timestamp, match) sorted by time, equal times in
    // reverse match order (the LL viewer's multimap, filled backwards).
    let mut groups: BTreeMap<(Uuid, String), Vec<(i32, usize)>> = BTreeMap::new();
    for (pos, (row, live)) in matches.iter().enumerate().rev() {
        if !row.is_service() {
            if rows
                .iter()
                .any(|candidate| !candidate.is_service() && same_live_plaintext(candidate, live))
            {
                rows.push_front(row.clone());
            }
            continue;
        }
        groups.entry(identity(row)).or_default().push((row.timestamp.unwrap_or(0), pos));
    }

    // The context is what `rows` holds now; service anchors go in front of
    // it, so it is everything after the `anchors` first rows.
    let mut anchors = 0;
    for times in groups.values_mut() {
        times.sort_by_key(|&(timestamp, _)| timestamp);
        let mut begin = 0;
        while begin < times.len() {
            let mut end = begin + 1;
            while end < times.len() && i64::from(times[end].0) - i64::from(times[end - 1].0) <= 2 * MAX_LOCAL_CLOCK_SKEW {
                end += 1;
            }
            let needed = times[begin..end].iter().any(|&(_, pos)| {
                let (row, live) = &matches[pos];
                rows.iter()
                    .skip(anchors)
                    .any(|context| same_direct_history_occurrence(context, live))
                    || loaded
                        .iter()
                        .any(|line| !line.is_service() && same_direct_history_occurrence(line, row))
            });
            if needed {
                for &(_, pos) in &times[begin..end] {
                    rows.push_front(matches[pos].0.clone());
                    anchors += 1;
                }
            }
            begin = end;
        }
    }
    *retained = rows.into();
}

/// Insert newest-first `history` into newest-first `live` by UTC time:
/// both keep their order, an untimed live row (an inline offer) is never
/// passed, a live row stays newer on a tie, and untimed history goes after
/// every live row. Port of LLChatServiceHistoryCore::interleaveDirectHistory.
pub fn interleave_direct_history(history: Messages, live: Messages) -> Messages {
    let mut result = Vec::with_capacity(history.len() + live.len());
    let mut live = live.into_iter().peekable();
    for message in history {
        let timestamp = message
            .timestamp
            .filter(|t| *t > 0)
            .map(i64::from)
            .or_else(|| message.legacy_wall_time.map(legacy_order_time))
            .unwrap_or(0);
        while let Some(row) = live.next_if(|row| {
            let at = i64::from(row.timestamp.unwrap_or(0));
            timestamp <= 0 || at <= 0 || at >= timestamp
        }) {
            result.push(row);
        }
        result.push(message);
    }
    result.extend(live);
    result
}

/// One side of a seam merge: plaintext (and unparseable ids) in order, and
/// service rows by key, the first of a repeated key winning.
struct Seam {
    legacy: Messages,
    service: BTreeMap<TimeUuidKey, HistoryMessage>,
}

impl Seam {
    fn of(messages: &[HistoryMessage]) -> Seam {
        let mut seam = Seam {
            legacy: Vec::new(),
            service: BTreeMap::new(),
        };
        for row in messages {
            match service_key(row) {
                Some(key) => {
                    seam.service.entry(key).or_insert_with(|| row.clone());
                }
                None => seam.legacy.push(row.clone()),
            }
        }
        seam
    }
}

/// Consume from `candidates` the service rows of every part a line longer
/// than one IM was sent as (`aurora_net::message_split`, one row per part),
/// all or none; false when the line left whole or a part has no row.
/// Aurora sends a long IM in parts like the Legacy Viewer
/// (LLIMModel::sendMessage, indra/newview/llimview.cpp), while its
/// transcript keeps the line whole.
fn consume_parts(line: &HistoryMessage, candidates: &mut Vec<&HistoryMessage>) -> bool {
    let parts = aurora_net::message_split::message_parts(&line.message);
    if parts.len() < 2 {
        return false;
    }
    let mut found: Vec<usize> = Vec::with_capacity(parts.len());
    for part in parts {
        let piece = HistoryMessage {
            message: part.to_owned(),
            ..line.clone()
        };
        let Some(pos) = (0..candidates.len()).find(|i| !found.contains(i) && same_legacy_occurrence(&piece, candidates[*i])) else {
            return false;
        };
        found.push(pos);
    }
    found.sort_unstable();
    for pos in found.into_iter().rev() {
        candidates.remove(pos);
    }
    true
}

/// A normal IM or a known rendered notice, ignoring its logging minute.
fn same_legacy_body(line: &HistoryMessage, row: &HistoryMessage) -> bool {
    (matches!(row.dialog, None | Some(0 | 3))
        && line.message == row.message
        && match (line.from_id, row.from_id) {
            (Some(left), Some(right)) => left == right,
            _ => same_direct_sender_name(&line.from, &row.from),
        })
        || same_legacy_copy(line, row)
}

/// Offline IMs log their delivery minute, not their send minute. Match
/// Aurora's complete saved prefix in the current language and the raw body
/// against the sending resident. A literal imitation is indistinguishable.
/// Foreign or unknown prefix formats remain plaintext rather than guessing.
fn reconcile_saved(legacy: &mut Messages, added: &mut BTreeMap<i64, Vec<&HistoryMessage>>) {
    let mut lines: HashMap<&str, HashMap<String, VecDeque<usize>>> = HashMap::new();
    let mut bodies = HashSet::new();
    for (index, line) in legacy.iter().enumerate() {
        // Only incoming, dated resident lines can be Aurora's offline IMs.
        if line.from_id.is_some() || line.legacy_wall_time.is_none() {
            continue;
        }
        let body = if line.message.starts_with('(') {
            line.message.split_once(") ")
        } else if line.message.starts_with('（') {
            line.message.split_once("） ")
        } else {
            None
        };
        if let Some((_, body)) = body {
            let sender = build_username(&build_legacy_name(&line.from));
            if !sender.is_empty() {
                bodies.insert(body);
                lines.entry(&line.message).or_default().entry(sender).or_default().push_back(index);
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    let mut removed = vec![false; legacy.len()];
    // Exact saved minutes have priority over a neighbouring send minute,
    // just as exact logging minutes do. One archive row consumes one line.
    for margin in [false, true] {
        for candidates in added.values_mut() {
            candidates.retain(|row| {
                if row.dialog != Some(0) || row.from_id.is_none_or(|id| id.is_nil()) || !bodies.contains(row.message.as_str()) {
                    return true;
                }
                let Some(timestamp) = row.timestamp.filter(|t| *t > 0).map(i64::from) else {
                    return true;
                };
                let sender = build_username(&build_legacy_name(&row.from));
                let times = if margin {
                    [Some(timestamp - 5), Some(timestamp + 5)]
                } else {
                    [Some(timestamp), None]
                };
                for at in times.into_iter().flatten() {
                    if margin && at / 60 == timestamp / 60 {
                        continue;
                    }
                    let Ok(at) = u32::try_from(at) else { continue };
                    if at == 0 {
                        continue;
                    }
                    let saved = crate::world::saved_prefix(at) + &row.message;
                    if let Some(index) = lines
                        .get_mut(saved.as_str())
                        .and_then(|senders| senders.get_mut(&sender))
                        .and_then(VecDeque::pop_front)
                    {
                        removed[index] = true;
                        return false;
                    }
                }
                true
            });
        }
    }
    drop(lines);
    drop(bodies);
    let mut index = 0;
    legacy.retain(|_| {
        let keep = !removed[index];
        index += 1;
        keep
    });
}

/// An offline offer's system notice has no saved send-time prefix. Only
/// after the timed matches, pair a remaining received offer with the first
/// unmatched exact notice logged later. The archive lacks an offline flag,
/// so identical notices from separate offers remain inherently ambiguous.
/// An archived offer missing its own notice can consume an identical later
/// notice belonging to an offer absent from the archive. The source
/// transcript remains unchanged.
/// Index by rendered text; each row and each notice can be used only once.
fn reconcile_offline_offers(legacy: &mut Messages, added: &BTreeMap<i64, Vec<&HistoryMessage>>) {
    if !added.values().flatten().any(|row| row.received_offer) {
        return;
    }
    let mut lines: HashMap<&str, VecDeque<(usize, i64)>> = HashMap::new();
    for (index, line) in legacy.iter().enumerate() {
        if line.from_id != Some(Uuid::nil()) {
            continue;
        }
        let Some(wall) = line.legacy_wall_time else { continue };
        // In the repeated autumn hour either logging minute is possible.
        let Some(minute) = archive_offsets(wall).map(|offset| (wall as i64 + offset) / 60).max() else {
            continue;
        };
        lines.entry(line.message.as_str()).or_default().push_back((index, minute));
    }
    for queue in lines.values_mut() {
        queue.make_contiguous().sort_unstable_by_key(|&(index, minute)| (minute, index));
    }
    let mut removed = vec![false; legacy.len()];
    // The minute map and its service keys are in chronological order.
    for (minute, candidates) in added {
        for row in candidates
            .iter()
            .filter(|row| row.received_offer && row.timestamp.is_some_and(|t| t > 0))
        {
            let first = row
                .legacy_copies
                .iter()
                .filter(|(sender, _)| sender.is_nil())
                .filter_map(|(_, text)| {
                    let queue = lines.get_mut(text.as_str())?;
                    // Older notices cannot be logged copies of this or a
                    // later archive row. They remain in the transcript.
                    while queue.front().is_some_and(|&(_, logged)| logged <= *minute) {
                        queue.pop_front();
                    }
                    queue.front().map(|&(index, logged)| (logged, index, text.as_str()))
                })
                .min_by_key(|&(logged, index, _)| (logged, index));
            if let Some((_, index, text)) = first {
                lines.get_mut(text).unwrap().pop_front();
                removed[index] = true;
            }
        }
    }
    drop(lines);
    let mut index = 0;
    legacy.retain(|_| {
        let keep = !removed[index];
        index += 1;
        keep
    });
}

/// Drop the plaintext lines of one side that the other side's new service
/// rows cover, one line per row, or a long sent line per the rows of its
/// parts ([`consume_parts`]); the rows are indexed by minute so that a
/// whole transcript is not compared pair by pair.
fn reconcile(legacy: &mut Messages, own: &BTreeMap<TimeUuidKey, HistoryMessage>, other: &BTreeMap<TimeUuidKey, HistoryMessage>) {
    if legacy.is_empty() || other.is_empty() {
        return;
    }
    let mut added: BTreeMap<i64, Vec<&HistoryMessage>> = BTreeMap::new();
    for (key, row) in other {
        if !own.contains_key(key) {
            added.entry(i64::from(row.timestamp.unwrap_or(0) / 60)).or_default().push(row);
        }
    }
    if added.is_empty() {
        return;
    }
    // Complete the exact-minute pass for every line before allowing
    // adjacent-minute matches, so a missing repeat cannot steal a row
    // from an occurrence that has stronger timing evidence.
    legacy.retain(|line| {
        let Some(wall) = line.legacy_wall_time else {
            return true;
        };
        for offset in archive_offsets(wall) {
            let minute = (wall as i64 + offset) / 60;
            if let Some(candidates) = added.get_mut(&minute) {
                if let Some(found) = candidates.iter().position(|row| same_legacy_occurrence(line, row)) {
                    candidates.remove(found);
                    return false;
                }
                if consume_parts(line, candidates) {
                    return false;
                }
            }
        }
        true
    });
    // A receipt or notice can straddle a minute boundary. The narrow
    // margin does not extend split-message matching to other minutes.
    legacy.retain(|line| {
        let Some(wall) = line.legacy_wall_time else {
            return true;
        };
        for offset in archive_offsets(wall) {
            let minute = (wall as i64 + offset) / 60;
            for adjacent in [minute - 1, minute + 1] {
                if let Some(candidates) = added.get_mut(&adjacent)
                    && let Some(found) = candidates.iter().position(|row| {
                        row.timestamp
                            .is_some_and(|t| t > 0 && (minute * 60 - 5..minute * 60 + 65).contains(&i64::from(t)))
                            && same_legacy_body(line, row)
                    })
                {
                    candidates.remove(found);
                    return false;
                }
            }
        }
        true
    });
    reconcile_saved(legacy, &mut added);
    reconcile_offline_offers(legacy, &added);
}

/// Union two oldest-first seams, each already reconciled with its own
/// service ids: only the ids one side lacks consume its plaintext; equal
/// plaintext lines count once (a repeated line keeps the larger count of
/// the two windows). The dated plaintext and service rows are interleaved
/// by time before the display cap, keeping TimeUUID order for service rows
/// and stable ordering within a plaintext minute. Undated plaintext keeps
/// its order before the first service row, after any earlier dated plaintext.
/// The loaded side's value wins for an equal service id. Port of
/// LLChatServiceHistoryCore::mergeDirectHistory, with gap retention (#5728).
pub fn merge_direct_history(loaded: &[HistoryMessage], incoming: &[HistoryMessage]) -> Messages {
    let mut left = Seam::of(loaded);
    let mut right = Seam::of(incoming);
    reconcile(&mut left.legacy, &left.service, &right.service);
    reconcile(&mut right.legacy, &right.service, &left.service);

    if !right.legacy.is_empty() {
        let mut unmatched: Vec<_> = left.legacy.iter().collect();
        let mut additional = Vec::new();
        for row in right.legacy {
            match unmatched.iter().position(|&candidate| *candidate == row) {
                Some(found) => {
                    unmatched.swap_remove(found);
                }
                None => additional.push(row),
            }
        }
        left.legacy.extend(additional);
    }
    left.legacy.sort_by(|a, b| match (a.legacy_wall_time, b.legacy_wall_time) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });

    for (key, row) in right.service {
        left.service.entry(key).or_insert(row);
    }
    let mut service = left.service.into_values().peekable();
    let mut result = Vec::with_capacity(left.legacy.len() + service.len());
    let first_undated = left.legacy.partition_point(|line| line.legacy_wall_time.is_some());
    let mut undated = left.legacy.split_off(first_undated);
    for line in left.legacy {
        if let Some(wall) = line.legacy_wall_time {
            let timestamp = legacy_order_time(wall);
            while let Some(row) = service.next_if(|row| row.timestamp.is_some_and(|t| t > 0 && i64::from(t) < timestamp)) {
                result.append(&mut undated);
                result.push(row);
            }
        }
        result.push(line);
    }
    result.append(&mut undated);
    result.extend(service);
    result
}

/// The history of one view (an IM session or a conversation preview).
/// Port of LLChatServiceHistoryCore::History.
#[derive(Debug, Clone, Default)]
pub struct History {
    /// The last stitched read from disk.
    loaded: Messages,
    /// The visible rows and the consumed anchors that keep their counts,
    /// only while the view is shown; anchors never reach the display.
    visible: Messages,
    /// The last seam before filtering, rows live messages already show
    /// included.
    candidates: Messages,
}

impl History {
    /// The read must leave room for the live-duplicate pass before it cuts
    /// off older rows. Each delivery can consume one service and one plaintext row.
    pub fn read_limit(limit: usize, live_rows: usize) -> usize {
        limit.saturating_add(live_rows.saturating_mul(2))
    }

    /// A new disk read; an empty one also drops the retained context.
    pub fn set_loaded(&mut self, messages: Messages) {
        if messages.is_empty() {
            self.visible.clear();
        }
        self.loaded = messages;
    }

    /// Forget everything (the user deleted the history).
    pub fn clear(&mut self) {
        self.loaded.clear();
        self.visible.clear();
        self.candidates.clear();
    }

    /// Forget the service rows and keep the plaintext (service consent
    /// withdrawn).
    pub fn clear_service(&mut self) {
        for list in [&mut self.loaded, &mut self.visible, &mut self.candidates] {
            list.retain(|row| !row.is_service());
        }
    }

    /// The history to show (oldest-first, at most `limit` rows, 0 for no
    /// limit): the loaded read, the service preview and, while the view is
    /// shown (`retain_context`), the context it showed last, without what
    /// `live` (newest-first) shows. Merging before filtering keeps a live
    /// copy from evicting retained context.
    pub fn compose(&mut self, preview: &[HistoryMessage], live: &[HistoryMessage], limit: usize, retain_context: bool) -> Messages {
        let mut result = merge_direct_history(&self.loaded, preview);
        if retain_context {
            result = merge_direct_history(&result, &self.visible);
        }
        self.candidates.clone_from(&result);
        let mut matches = Vec::new();
        let mut result = filter_history_duplicates(&result, live, retain_context.then_some(&mut matches));
        if limit > 0 && result.len() > limit {
            result.drain(..result.len() - limit);
        }

        self.visible = if retain_context { result.clone() } else { Vec::new() };
        if retain_context {
            retain_history_anchors(&mut self.visible, &matches, &self.loaded);
        }
        result
    }

    /// The newest service key this view knows, consumed and retained rows
    /// included, so that a new send cannot claim an older match; the
    /// default key when none. Port of History::latestServiceKey.
    pub fn latest_service_key(&self) -> TimeUuidKey {
        let mut latest = TimeUuidKey::default();
        for row in self.loaded.iter().chain(&self.visible).chain(&self.candidates) {
            if let Some(key) = service_key(row)
                && (latest == TimeUuidKey::default() || latest < key)
            {
                latest = key;
            }
        }
        latest
    }
}

/// Put `history` (oldest-first) into the session model `current`
/// (newest-first): live rows keep their order and notification rows stay;
/// history rows are marked historical with an integer timestamp. Returns
/// false, leaving `current` untouched, when nothing but the presentation
/// indexes would change, so that the IM window does not replay; otherwise
/// the indexes are renumbered. Port of
/// LLChatServiceHistoryCore::replaceHistory.
pub fn replace_history(current: &mut Messages, history: &[HistoryMessage], direct: bool) -> bool {
    let mut live: Messages = current.iter().filter(|message| !message.is_history).cloned().collect();
    let historical: Messages = history
        .iter()
        .rev()
        .map(|source| HistoryMessage {
            timestamp: Some(source.timestamp.unwrap_or(0)),
            is_history: true,
            is_region_msg: false,
            ..source.clone()
        })
        .collect();
    let merged = if direct {
        interleave_direct_history(historical, live)
    } else {
        live.extend(historical);
        live
    };

    // Live order is kept, so equal positions hold the same live rows: only
    // history values are compared, without their top-level index.
    let unchanged = current.len() == merged.len()
        && current.iter().zip(&merged).all(|(left, right)| {
            left.is_history == right.is_history
                && (!left.is_history
                    || HistoryMessage {
                        index: right.index,
                        ..left.clone()
                    } == *right)
        });
    if unchanged {
        return false;
    }
    *current = merged;
    let count = current.len();
    for (pos, message) in current.iter_mut().enumerate() {
        message.index = Some((count - 1 - pos) as i32);
    }
    true
}
