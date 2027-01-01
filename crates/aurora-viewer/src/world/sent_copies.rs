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
//   [Firestorm] newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Our own messages to a group chat or a conference, until the server sends
//! them back.
//!
//! The server sends a session's message to everyone in it, its author
//! included. The Second Life viewer and Firestorm show our line only then
//! (LLIMModel::sendMessage adds a line at once for a private IM alone,
//! indra/newview/llimview.cpp; the copy comes by the IM_SESSION_SEND case of
//! LLIMProcessing::processNewMessage, llimprocessing.cpp). So when the
//! server answers a message with a "message" event error and a generic code,
//! Firestorm's sentence (`message_session_event`, strings.xml) can say "if
//! the message does not appear in the next few minutes, it may have been
//! dropped". Aurora shows our line at once: that sentence could not help,
//! and it showed for messages everyone had received.
//!
//! Here the copy is the proof. An error about messages that all came back
//! says nothing; otherwise the notice waits [`WINDOW`] for the copy, and
//! names the message when none comes. A visible difference from the
//! reference viewers, on purpose: the notice comes later, and only for a
//! message the server never confirmed.

use super::World;
use super::groups::dialog;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long after the error the server's copy may still come: 60 s, the
/// delivery delay already allowed when two copies of a message are paired
/// (`session_echo::WINDOW`, from `MAX_DELIVERY_DELAY` of the Second Life
/// viewer's LLChatServiceHistoryCore,
/// indra/newview/llchatservicehistorycore.cpp).
pub const WINDOW: Duration = Duration::from_secs(60);

/// How old a message an error can be about: the "next few minutes" of
/// Firestorm's sentence. The error names no message.
const RECENT: Duration = Duration::from_secs(300);

/// What a "message" event error with a generic code is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// No message sent lately: nothing to wait for.
    Unknown,
    /// Every recent message came back, or was reported already.
    Settled,
    /// A message has not come back yet: [`SentCopies::overdue`] tells.
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Left, neither back nor in doubt.
    Sent,
    Returned,
    /// An error came at this time, before its copy.
    Doubted(Instant),
    /// No copy in [`WINDOW`]: the chat said so.
    Told,
}

#[derive(Debug, Clone)]
struct Sent {
    text: String,
    at: Instant,
    state: State,
}

/// The messages we sent to one session lately.
#[derive(Debug, Clone, Default)]
pub struct SentCopies {
    recent: Vec<Sent>,
}

impl SentCopies {
    /// A message leaves for the server.
    pub fn sent(&mut self, text: &str, now: Instant) {
        self.forget_old(now);
        self.recent.push(Sent {
            text: text.trim().to_owned(),
            at: now,
            state: State::Sent,
        });
    }

    /// The server's copy of one of our messages: how long it took, and
    /// whether an error had put it in doubt. It confirms the oldest of
    /// several alike that no error is about, and settles those in doubt or
    /// told: the notice says to send the message again, and the copy of that
    /// second try shows that the others have the text.
    pub fn returned(&mut self, text: &str, now: Instant) -> Option<(Duration, bool)> {
        let text = text.trim();
        let mut confirmed = None;
        if let Some(s) = self.recent.iter_mut().find(|s| s.state == State::Sent && s.text == text) {
            s.state = State::Returned;
            confirmed = Some(s.at);
        }
        let mut settled = None;
        for s in &mut self.recent {
            if matches!(s.state, State::Doubted(_) | State::Told) && s.text == text {
                s.state = State::Returned;
                settled = Some(s.at);
            }
        }
        let at = confirmed.or(settled)?;
        Some((now.saturating_duration_since(at), confirmed.is_none()))
    }

    /// The server failed on one of our messages, without saying which: all
    /// those that have not come back are in doubt.
    pub fn failed(&mut self, now: Instant) -> Failure {
        self.forget_old(now);
        if self.recent.is_empty() {
            return Failure::Unknown;
        }
        for s in self.recent.iter_mut().filter(|s| s.state == State::Sent) {
            s.state = State::Doubted(now);
        }
        if self.recent.iter().any(|s| matches!(s.state, State::Doubted(_))) {
            Failure::Waiting
        } else {
            Failure::Settled
        }
    }

    /// The messages that no error is about are not waited for any more: the
    /// server refused them (muted, removed…), which the chat tells at once, or
    /// their session ended. Those already in doubt are still told.
    pub fn give_up(&mut self) {
        self.recent.retain(|s| s.state != State::Sent);
    }

    /// The messages in doubt whose copy did not come in [`WINDOW`], each
    /// told once.
    pub fn overdue(&mut self, now: Instant) -> Vec<String> {
        self.recent
            .iter_mut()
            .filter(|s| matches!(s.state, State::Doubted(since) if now.saturating_duration_since(since) >= WINDOW))
            .map(|s| {
                s.state = State::Told;
                s.text.clone()
            })
            .collect()
    }

    fn forget_old(&mut self, now: Instant) {
        self.recent
            .retain(|s| matches!(s.state, State::Doubted(_)) || now.saturating_duration_since(s.at) <= RECENT);
    }
}

/// The start of a message, on one line, as the notice quotes it.
fn excerpt(text: &str) -> String {
    const MOST: usize = 60;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

impl World {
    /// The server's copy of a message we sent to a session, as received:
    /// before the block list and the OmniFilter, which could drop or reword
    /// it. It is never shown (`on_session_im`): our line already is.
    pub(super) fn own_session_copy(&mut self, im: &aurora_net::InstantMessage) {
        if im.from_agent_id != self.agent_id || im.offline || !matches!(im.dialog, dialog::SESSION_SEND | dialog::SESSION_INVITE) {
            return;
        }
        let session = im.session_id;
        let Some(s) = self.groups.sessions.get_mut(&session) else {
            return;
        };
        match s.sent.returned(&im.message, Instant::now()) {
            Some((took, true)) => log::info!(
                "group message error in {session}: the message came back after {} ms",
                took.as_millis()
            ),
            Some((took, false)) => log::debug!("chat session {session}: our message came back after {} ms", took.as_millis()),
            None => log::debug!("chat session {session}: a copy of ours that matches no message sent"),
        }
    }

    /// A "message" event error with a generic code: whether the chat must
    /// say it now, as it cannot tell which message it is about.
    pub(super) fn sent_message_failed(&mut self, session: Uuid) -> bool {
        let failure = self
            .groups
            .sessions
            .get_mut(&session)
            .map_or(Failure::Unknown, |s| s.sent.failed(Instant::now()));
        log::info!(
            "group message error in {session}: {}",
            match failure {
                Failure::Unknown => "no recent message of ours",
                Failure::Settled => "every recent message came back or was told, nothing to say",
                Failure::Waiting => "waiting for the server's copy",
            }
        );
        failure == Failure::Unknown
    }

    /// Per frame: the messages the server failed on and never sent back.
    pub(super) fn expire_unconfirmed_messages(&mut self, now: Instant) {
        let lost: Vec<(Uuid, String)> = self
            .groups
            .sessions
            .iter_mut()
            .flat_map(|(id, s)| s.sent.overdue(now).into_iter().map(|text| (*id, text)))
            .collect();
        for (session, text) in lost {
            log::warn!("group message error in {session}: no copy in {} s", WINDOW.as_secs());
            self.session_system(session, aurora_i18n::tr!("world-groups-message-unconfirmed", text = excerpt(&text)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn an_error_about_a_message_that_came_back_is_settled() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("hello", t);
        assert_eq!(s.returned("hello", t + SECOND), Some((SECOND, false)));
        assert_eq!(s.failed(t + SECOND * 2), Failure::Settled);
        assert!(s.overdue(t + SECOND * 2 + WINDOW).is_empty());
    }

    #[test]
    fn a_copy_after_the_error_settles_it() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        // the server may trim what we sent
        s.sent("hello ", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        assert_eq!(s.returned("hello", t + SECOND * 20), Some((SECOND * 20, true)));
        assert!(s.overdue(t + SECOND + WINDOW).is_empty());
    }

    #[test]
    fn a_message_that_never_comes_back_is_told_once_after_the_window() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("lost", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        assert!(s.overdue(t + WINDOW).is_empty(), "the window runs from the error");
        assert_eq!(s.overdue(t + SECOND + WINDOW), ["lost"]);
        assert!(s.overdue(t + WINDOW * 2).is_empty());
        // a second error about it has nothing to add
        assert_eq!(s.failed(t + WINDOW * 2), Failure::Settled);
    }

    #[test]
    fn a_message_without_an_error_is_never_told() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("quiet", t);
        assert!(s.overdue(t + WINDOW * 3).is_empty());
    }

    /// One text sent twice needs two copies; the older one is matched first.
    #[test]
    fn each_copy_confirms_one_message() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("hi", t);
        s.sent("hi", t + SECOND);
        assert_eq!(s.returned("hi", t + SECOND * 2), Some((SECOND * 2, false)));
        assert_eq!(s.failed(t + SECOND * 3), Failure::Waiting);
        assert_eq!(s.overdue(t + SECOND * 3 + WINDOW), ["hi"]);
        assert_eq!(s.returned("something else", t + SECOND * 4), None);
    }

    /// The notice says to send the message again: the copy of that second
    /// try is the second try's, not the first one's.
    #[test]
    fn the_copy_of_a_message_sent_again_confirms_it() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("hello", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        assert_eq!(s.overdue(t + SECOND + WINDOW), ["hello"]);
        let again = t + SECOND * 2 + WINDOW;
        s.sent("hello", again);
        assert_eq!(s.returned("hello", again + SECOND), Some((SECOND, false)));
        assert_eq!(s.failed(again + SECOND * 2), Failure::Settled);
        assert!(s.overdue(again + WINDOW * 2).is_empty());
    }

    /// Sent again before the notice: the others have the text, which nothing
    /// says was lost any more.
    #[test]
    fn a_message_in_doubt_sent_again_is_settled_by_its_copy() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("hello", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        s.sent("hello", t + SECOND * 5);
        assert_eq!(s.returned("hello", t + SECOND * 6), Some((SECOND, false)));
        assert_eq!(s.failed(t + SECOND * 7), Failure::Settled);
        assert!(s.overdue(t + WINDOW * 3).is_empty());
    }

    /// Told, sent again, and the server fails on that one too before its
    /// copy comes: the copy settles the second try.
    #[test]
    fn a_late_copy_of_a_message_sent_again_settles_it() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("hello", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        assert_eq!(s.overdue(t + SECOND + WINDOW), ["hello"]);
        let again = t + SECOND * 2 + WINDOW;
        s.sent("hello", again);
        assert_eq!(s.failed(again + SECOND), Failure::Waiting);
        assert_eq!(s.returned("hello", again + SECOND * 3), Some((SECOND * 3, true)));
        assert!(s.overdue(again + WINDOW * 2).is_empty());
    }

    /// A message sent after the error is not the one it is about.
    #[test]
    fn a_message_sent_after_the_error_is_not_in_doubt() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("before", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        s.sent("after", t + SECOND * 2);
        assert_eq!(s.overdue(t + SECOND + WINDOW), ["before"]);
    }

    #[test]
    fn an_error_with_no_recent_message_is_unknown() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        assert_eq!(s.failed(t), Failure::Unknown);
        s.sent("old", t);
        assert_eq!(s.failed(t + RECENT + SECOND), Failure::Unknown);
    }

    /// A refusal says itself that the message was not sent; one an earlier
    /// error put in doubt is still told.
    #[test]
    fn a_refused_message_is_not_waited_for() {
        let t = Instant::now();
        let mut s = SentCopies::default();
        s.sent("in doubt", t);
        assert_eq!(s.failed(t + SECOND), Failure::Waiting);
        s.sent("refused", t + SECOND * 2);
        s.give_up();
        assert_eq!(s.failed(t + SECOND * 3), Failure::Waiting);
        assert_eq!(s.overdue(t + SECOND + WINDOW), ["in doubt"]);
        assert!(s.overdue(t + WINDOW * 3).is_empty());
    }
}
