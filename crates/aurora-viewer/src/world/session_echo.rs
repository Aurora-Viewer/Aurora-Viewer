// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llimview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llimprocessing.cpp
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llchatservicehistorycore.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/fsfloaterimcontainer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The second copy of one chat session message, arriving by the other path
//! (#6319). A group chat that Aurora rejoined at login
//! (IM_SESSION_GROUP_START, "Reopen conversations at login") can later
//! receive a ChatterBoxInvitation from the grid that carries a message
//! which also arrives as a regular IM_SESSION_SEND. The Second Life viewer
//! shows whatever comes by both paths (LLViewerChatterBoxInvitation::post
//! in indra/newview/llimview.cpp and the IM_SESSION_SEND case of
//! LLIMProcessing::processNewMessage in llimprocessing.cpp both call
//! LLIMMgr::addMessage, llimview.cpp), and neither Firestorm nor Alchemy
//! filters live copies: they only drop server history lines already shown
//! (LLIMSession::addMessagesFromServerHistory, llimview.cpp). The grid
//! seldom sends both to them because only Aurora rejoins group chats at
//! login (Firestorm's FSRestoreOpenIMs reopens private IMs only:
//! FSFloaterIMContainer::saveOpenIMs, indra/newview/fsfloaterimcontainer.cpp,
//! keeps P2P sessions alone).
//!
//! Aurora drops the later copy only in a group chat (an ad hoc conference
//! shows both, as before), only when the two copies came by different
//! paths, carry the same sender (UUID, never the name, which the paths can
//! write differently) and the same trimmed text as received (before the
//! OmniFilter, which can replace two different messages alike), and arrive
//! within [`WINDOW`] of each other. Each earlier copy matches at most one
//! later copy. A message sent twice comes by the same path twice, so it is
//! always kept. Offline copies and the invitation that opens a session are
//! never recorded (`World::on_session_invite`), so a chat opened by its
//! invitation behaves as before. The dropped copy raises the keyword alert
//! the copy shown did not ([`Echo::alerted`]).
//!
//! The messages belong to one session, not to the conversation's record,
//! which outlives it: every ending of the session (the grid's close, the
//! accepted invitation's 404, a failed start reply, the group left) empties
//! them, and nothing is recorded until the chat is joined again
//! (`SessionInfo::end` in `world::groups`). A rejoin with the same id is a
//! new session. The start reply empties nothing: a snoozed chat records the
//! message that reopens it before that reply, and its invitation copy can
//! come after it.

use std::time::{Duration, Instant};
use uuid::Uuid;

/// How far apart the two copies of one message may arrive: 60 s.
///
/// On the grid (one session, 5 copies) the invitation came 0.2 s to 7.6 s
/// after its IM_SESSION_SEND, through a slow event queue poll. The minute
/// is the delivery delay Aurora already allows when it pairs a live message
/// with its other copy in the Chat Service history (`MAX_DELIVERY_DELAY` in
/// `chat_log/service/merge.rs`, from `MAX_DELIVERY_DELAY` of the Second Life
/// viewer 26.5's LLChatServiceHistoryCore,
/// indra/newview/llchatservicehistorycore.cpp). That is a precedent for how late the grid
/// delivers one message, not the same rule: here two live copies are
/// matched.
///
/// The one thing it costs: a resident's genuine repeat can be hidden when the
/// two messages arrive by opposite paths within the minute, in either order
/// (the first by invitation and the repeat as IM_SESSION_SEND, or the
/// reverse): the repeat is taken for the first one's other copy. That needs
/// a message the grid sent by one path only, which never occurred in the
/// grid test (every invitation came with its IM_SESSION_SEND copy). A
/// repeat by the same path is always kept.
pub const WINDOW: Duration = Duration::from_secs(60);

/// The path a session message came by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// A ChatterBoxInvitation on the event queue.
    Invitation,
    /// An ImprovedInstantMessage (IM_SESSION_SEND, or IM_SESSION_INVITE
    /// over UDP).
    Im,
}

impl Path {
    pub fn name(self) -> &'static str {
        match self {
            Path::Invitation => "invitation",
            Path::Im => "IM_SESSION_SEND",
        }
    }
}

#[derive(Debug, Clone)]
struct Arrival {
    path: Path,
    sender: Uuid,
    text: String,
    at: Instant,
    /// Already matched by a copy from the other path.
    matched: bool,
    /// Its copy raised a keyword alert.
    alerted: bool,
}

/// The recent messages of one session, by the path they came by.
#[derive(Debug, Clone, Default)]
pub struct Echoes {
    recent: Vec<Arrival>,
}

/// A copy dropped: the path of the copy it repeats, how much later it came,
/// and whether the copy shown raised a keyword alert. When it did not, the
/// dropped copy raises its own: the paths can write the sender's name
/// differently ("tess.touch", "tess.touch Resident") and a keyword that
/// counts the speaker's name may match only one. One alert at most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo {
    pub first: Path,
    pub gap: Duration,
    pub alerted: bool,
}

impl Echoes {
    /// A message arrives by `path` at `now`. `Some` when it repeats one that
    /// came by the other path within [`WINDOW`]: that copy is shown, this one
    /// is dropped. Otherwise it is recorded and `None` is returned.
    pub fn arrive(&mut self, path: Path, sender: Uuid, text: &str, now: Instant) -> Option<Echo> {
        self.recent.retain(|a| now.saturating_duration_since(a.at) <= WINDOW);
        let text = text.trim();
        let found = self
            .recent
            .iter_mut()
            .find(|a| !a.matched && a.path != path && a.sender == sender && a.text == text);
        if let Some(a) = found {
            a.matched = true;
            return Some(Echo {
                first: a.path,
                gap: now.saturating_duration_since(a.at),
                alerted: a.alerted,
            });
        }
        self.recent.push(Arrival {
            path,
            sender,
            text: text.to_owned(),
            at: now,
            matched: false,
            alerted: false,
        });
        None
    }

    /// The message [`Echoes::arrive`] just recorded raised a keyword alert:
    /// its copy from the other path, when it comes, raises none.
    pub fn alerted(&mut self) {
        if let Some(a) = self.recent.last_mut() {
            a.alerted = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TESS: Uuid = Uuid::from_u128(7);
    const ROB: Uuid = Uuid::from_u128(8);

    #[test]
    fn the_copy_from_the_other_path_is_dropped_in_either_order() {
        let t = Instant::now();
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "hello", t), None);
        let echo = e.arrive(Path::Im, TESS, " hello ", t + Duration::from_millis(300));
        assert_eq!(
            echo,
            Some(Echo {
                first: Path::Invitation,
                gap: Duration::from_millis(300),
                alerted: false
            })
        );
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Im, TESS, "hello", t), None);
        assert_eq!(
            e.arrive(Path::Invitation, TESS, "hello", t + Duration::from_secs(2))
                .map(|e| e.first),
            Some(Path::Im)
        );
    }

    #[test]
    fn a_message_sent_twice_is_kept_back_to_back_seconds_apart_and_later() {
        let t = Instant::now();
        for gap in [Duration::ZERO, Duration::from_secs(3), Duration::from_secs(60)] {
            let mut e = Echoes::default();
            assert_eq!(e.arrive(Path::Im, TESS, "again", t), None);
            assert_eq!(e.arrive(Path::Im, TESS, "again", t + gap), None, "{gap:?}");
            assert_eq!(e.arrive(Path::Im, TESS, "again", t + gap * 2), None, "{gap:?}");
        }
    }

    #[test]
    fn each_copy_matches_once_so_a_repeat_after_the_echo_is_kept() {
        let t = Instant::now();
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "again", t), None);
        assert!(e.arrive(Path::Im, TESS, "again", t).is_some(), "the echo");
        assert_eq!(e.arrive(Path::Im, TESS, "again", t + Duration::from_secs(1)), None, "sent again");
        // two sent, the invitation's copy last: one dropped, both shown
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Im, TESS, "again", t), None);
        assert_eq!(e.arrive(Path::Im, TESS, "again", t), None);
        assert!(e.arrive(Path::Invitation, TESS, "again", t).is_some());
        assert!(e.arrive(Path::Invitation, TESS, "again", t).is_some(), "the second one's echo");
        assert_eq!(
            e.arrive(Path::Invitation, TESS, "again", t),
            None,
            "a fifth copy is a third message"
        );
    }

    /// A busy chat over a long session: only the last few seconds are kept.
    #[test]
    fn only_the_messages_of_the_window_are_kept() {
        let t = Instant::now();
        let mut e = Echoes::default();
        for i in 0..1000u64 {
            e.arrive(Path::Im, TESS, &format!("line {i}"), t + Duration::from_secs(i));
        }
        assert_eq!(e.recent.len(), WINDOW.as_secs() as usize + 1, "the last minute, both ends included");
        e.arrive(Path::Im, ROB, "later", t + Duration::from_secs(5000));
        assert_eq!(e.recent.len(), 1);
    }

    #[test]
    fn other_senders_other_texts_or_a_late_copy_are_not_echoes() {
        let t = Instant::now();
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "hi all", t), None);
        assert_eq!(e.arrive(Path::Im, ROB, "hi all", t), None, "another sender");
        assert_eq!(e.arrive(Path::Im, TESS, "hi all!", t), None, "another text");
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "hi", t), None);
        assert_eq!(
            e.arrive(Path::Im, TESS, "hi", t + WINDOW + Duration::from_millis(1)),
            None,
            "too late"
        );
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "hi", t), None);
        assert!(e.arrive(Path::Im, TESS, "hi", t + WINDOW).is_some(), "at the window's edge");
    }

    /// The window is the Chat Service merge's delivery delay, a minute; the
    /// gaps measured on the grid (0.2 s to 7.6 s) are well inside it.
    #[test]
    fn the_window_is_a_minute_and_holds_the_gaps_seen_on_the_grid() {
        assert_eq!(WINDOW, Duration::from_secs(60));
        let t = Instant::now();
        for gap_ms in [222, 422, 3_800, 6_734, 7_600, 59_999] {
            let mut e = Echoes::default();
            assert_eq!(e.arrive(Path::Im, TESS, "hello", t), None);
            let echo = e.arrive(Path::Invitation, TESS, "hello", t + Duration::from_millis(gap_ms));
            assert_eq!(
                echo,
                Some(Echo {
                    first: Path::Im,
                    gap: Duration::from_millis(gap_ms),
                    alerted: false
                }),
                "{gap_ms} ms"
            );
        }
    }

    /// The trade-off of the minute, pinned so that it stays a known one: a
    /// repeat that comes by the other path within the window is taken for
    /// the first message's echo; by the same path it is kept.
    #[test]
    fn a_repeat_by_the_other_path_within_the_minute_is_taken_for_an_echo() {
        let t = Instant::now();
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "brb", t), None);
        assert!(e.arrive(Path::Im, TESS, "brb", t + Duration::from_secs(30)).is_some());
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Im, TESS, "brb", t), None);
        assert_eq!(e.arrive(Path::Im, TESS, "brb", t + Duration::from_secs(30)), None);
    }

    /// The echo says whether the copy shown raised a keyword alert, so the
    /// dropped copy raises one only when it did not.
    #[test]
    fn the_echo_says_whether_the_copy_shown_alerted() {
        let t = Instant::now();
        let mut e = Echoes::default();
        assert_eq!(e.arrive(Path::Invitation, TESS, "one", t), None);
        assert_eq!(e.arrive(Path::Invitation, TESS, "two", t), None);
        e.alerted();
        assert_eq!(e.arrive(Path::Im, TESS, "one", t).map(|e| e.alerted), Some(false));
        assert_eq!(e.arrive(Path::Im, TESS, "two", t).map(|e| e.alerted), Some(true));
    }
}
