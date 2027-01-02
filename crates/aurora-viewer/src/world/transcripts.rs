// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llavatarname.cpp, llmessage/llavatarname.h,
//   newview/llchathistory.cpp, newview/llchathistory.h,
//   newview/llconversationlog.cpp, newview/llconversationlog.h,
//   newview/llconversationloglist.cpp, newview/llconversationloglist.h,
//   newview/llimview.cpp, newview/llnotificationhandlerutil.cpp,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010-2012, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, legacy IM log names) and
//     Kitty Barnett (RLVa:KB, chat filters in transcripts)
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//     with changes by Liny Odell (FS:LO, IMs kept out of the nearby log) and
//     Ansariel Hiller (FS:Ansariel, object IMs in the nearby log)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The conversations and their transcripts: what is written when a line
//! enters a conversation, and the history put back when it opens, after
//! Firestorm (LLIMModel::addMessage / logToFile, LLIMSession::loadHistory /
//! addMessagesFromHistoryCache / addMessagesFromServerHistory in
//! indra/newview/llimview.cpp, FSFloaterNearbyChat::addMessage / loadHistory
//! in fsfloaternearbychat.cpp; originally LGPL 2.1).
//!
//! - a conversation's file is named when its first line arrives (or when it
//!   opens), from the resident's legacy name, the group's name or the
//!   conference's; while a resident's name is unknown its lines wait;
//! - the end of the file is asked for before the first line is written, so
//!   the history never contains the line that opened the conversation;
//! - history lines carry `Origin::Log` (greyed by the view); their sender is
//!   the avatar whose cached user name is the one written (findIdByName on
//!   buildLegacyName), or the other resident of a private conversation, so
//!   that their picture shows as on new lines; a line whose name was not
//!   cached yet takes its sender when the name arrives
//!   (`World::resolve_history_senders`);
//! - the chat server's recent messages of a group (`Origin::ServerLog`) go
//!   between the file's history and the new lines, without those the file
//!   already has nor, in a chat a message opened, that message and those
//!   after it.

use super::chat_log::conversations::{self, Conversation, Kind};
use super::chat_log::{self, Entry, Loaded, format, import, names};
use super::names::NameScope;
use super::{ChatKind, ChatLine, MAX_CHAT, Origin, World};
use aurora_net::{ChatType, HistoryLine};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Lines kept for a conversation whose file name is not known yet.
const MAX_PENDING: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryState {
    #[default]
    NotAsked,
    Asked,
    /// Read and shown, or not to be shown.
    Done,
}

/// Transcript state of one conversation.
#[derive(Debug, Clone, Default)]
pub struct SessionLog {
    /// Its file, without folder and extension (`chat_log::names`).
    stem: Option<String>,
    history: HistoryState,
    /// Lines waiting for the file name: when, sender and text as written.
    pending: Vec<(SystemTime, String, String)>,
    /// The chat server's history, held until the end of the file was read.
    server_history: Option<Vec<HistoryLine>>,
    /// The message that opened the chat, until the server's history it
    /// asked for is merged.
    opener: Option<Opener>,
}

/// Where the server's history of a chat a message opened stops
/// (LLIMSession::addMessagesFromServerHistory, llimview.cpp).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Opener {
    /// The invitation's timestamp (Unix time): the lines sent before it.
    At(u32),
    /// No timestamp: the lines before the server's last copy of the opening
    /// message (its sender and trimmed text), or every line when it has
    /// none. Never the local clock: it need not match the server's.
    Message(Uuid, String),
}

impl SessionLog {
    pub fn stem(&self) -> Option<&str> {
        self.stem.as_deref()
    }

    /// The chat was opened by a message: the server's history stops
    /// before it (the target_* of chatterBoxHistoryCoro).
    pub(super) fn opened_by(&mut self, opener: Opener) {
        self.opener = Some(opener);
    }

    /// Where the server's history will stop, for the tests.
    #[cfg(test)]
    pub(super) fn opener(&self) -> Option<&Opener> {
        self.opener.as_ref()
    }
}

/// What a view needs to follow a list of lines without reading them all
/// every frame: when it changed, and a number for each line that stays the
/// same while lines are added at either end or dropped from the front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineClock {
    /// Number of the first line; line `i` has number `first + i`.
    pub first: u64,
    /// Changes whenever the lines do (unique in the whole run).
    pub revision: u64,
    /// Changes when the numbers no longer name the same lines (a new list,
    /// lines inserted in the middle).
    pub token: u64,
}

fn tick() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for LineClock {
    fn default() -> Self {
        LineClock {
            // room below for the history put before the first line
            first: 1 << 40,
            revision: tick(),
            token: tick(),
        }
    }
}

impl LineClock {
    pub fn pushed_back(&mut self) {
        self.revision = tick();
    }

    /// A line's text changed in place: the views search the lines again.
    pub fn edited(&mut self) {
        self.revision = tick();
    }

    pub fn popped_front(&mut self) {
        self.first += 1;
        self.revision = tick();
    }

    pub fn pushed_front(&mut self, count: usize) {
        self.first -= count as u64;
        self.revision = tick();
    }

    /// The lines were replaced or shuffled.
    pub fn renumbered(&mut self) {
        self.revision = tick();
        self.token = tick();
    }
}

/// A line read back from a transcript that still has no sender: a
/// resident's (a conversation's or the nearby chat's, not ours nor a
/// notice), whose written name was no cached user name when it loaded
/// (`World::history_lines`).
fn unresolved_log_sender(line: &ChatLine) -> bool {
    line.origin == Origin::Log
        && line.source.is_nil()
        && !line.from.trim().is_empty()
        && matches!(line.kind, ChatKind::Im | ChatKind::Local(_))
}

/// Give the history lines without a sender (`unresolved_log_sender`) the
/// resident whose user name is the one they were written with, the test
/// `World::history_lines` makes when they load (findIdByName on
/// buildLegacyName), now that `names` may know it: among `arrived` only
/// when given (the names a reply just cached), among every cached name
/// otherwise. The line keeps the name the file gives
/// (`ui::chat::log_names_resolve`); only its picture and its profile follow.
/// Returns how many lines found their sender.
pub(crate) fn resolve_log_senders<'a>(
    names: &super::names::AvatarNames,
    arrived: Option<&[Uuid]>,
    lines: impl IntoIterator<Item = &'a mut ChatLine>,
) -> usize {
    let trim = names.options.trim_resident;
    // each written name looked up once
    let mut found: std::collections::HashMap<String, Option<Uuid>> = std::collections::HashMap::new();
    let mut count = 0;
    for line in lines {
        if !unresolved_log_sender(line) {
            continue;
        }
        // Not `entry`: it would clone the name of every line.
        let id = match found.get(&line.from) {
            Some(&id) => id,
            None => {
                let legacy = super::names::build_legacy_name(&line.from, trim);
                let id = match arrived {
                    Some(ids) => names.find_id_by_name_among(&legacy, ids),
                    None => names.find_id_by_name(&legacy),
                };
                found.insert(line.from.clone(), id);
                id
            }
        };
        if let Some(id) = id {
            line.source = id;
            count += 1;
        }
    }
    count
}

/// Drop the oldest lines over the bound.
fn trim(lines: &mut std::collections::VecDeque<ChatLine>, clock: &mut LineClock) {
    while lines.len() > MAX_CHAT {
        lines.pop_front();
        clock.popped_front();
    }
}

/// The minute of a moment (transcript timestamps have no seconds).
fn minute(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 60).unwrap_or(0)
}

impl World {
    /// The transcript file of a conversation, from what is known now.
    pub(super) fn transcript_stem(&self, session: &Uuid) -> Option<String> {
        let group = self.groups.group(session);
        let info = self.groups.sessions.get(session);
        if group.is_some() || info.is_some_and(|i| i.group) {
            let name = group.map(|g| g.name.as_str()).or(info.map(|i| i.name.as_str())).unwrap_or("");
            return (!name.is_empty()).then(|| names::group(name));
        }
        if info.is_some() {
            // a conference someone invited us to: dated when it started
            let name = self.session_title(session);
            return Some(names::conference_invited(&name, SystemTime::now(), session));
        }
        // LLAvatarName::getUserName, without " Resident" (UseLegacyIMLogNames)
        let legacy = match self.social.avatar_names.raw(session) {
            Some(n) if !n.legacy_first.is_empty() => {
                if n.legacy_last.is_empty() || n.legacy_last == "Resident" {
                    n.legacy_first.clone()
                } else {
                    format!("{} {}", n.legacy_first, n.legacy_last)
                }
            }
            // the name an instant message came with
            _ => names::resident(self.social.names.get(session)?),
        };
        (!legacy.trim().is_empty()).then_some(legacy)
    }

    /// Title and transcript file of a conversation, for the History window:
    /// the nearby chat (None), an open conversation, or a resident or one
    /// of our groups without one. The file is the one its history is read
    /// from; None when the account keeps no transcripts or the name the
    /// file is made of is unknown.
    pub fn transcript_of(&self, conversation: Option<Uuid>) -> (String, Option<chat_log::HistorySource>) {
        let Some(id) = conversation else {
            return (
                aurora_i18n::tr!("common-nearby-chat").to_owned(),
                self.chat_log.history_source(names::NEARBY),
            );
        };
        let title = match self.groups.group(&id) {
            Some(g) => g.name.clone(),
            None => self.session_title(&id),
        };
        let open = self
            .social
            .ims
            .iter()
            .find(|s| s.other == id)
            .and_then(|s| s.log.stem().map(str::to_owned));
        let stem = open.or_else(|| {
            // a conference has no file before it starts
            (!self.groups.sessions.contains_key(&id) || self.groups.group(&id).is_some())
                .then(|| self.transcript_stem(&id))
                .flatten()
        });
        (title, stem.and_then(|s| self.chat_log.history_source_peer(Some(id), &s)))
    }

    /// Name the conversation's file if it can be, ask for its history
    /// (once, before anything is written) and write the lines that waited.
    fn ensure_transcript(&mut self, session: Uuid) {
        let Some(i) = self.social.ims.iter().position(|s| s.other == session) else {
            return;
        };
        if self.social.ims[i].log.stem.is_none() {
            self.social.ims[i].log.stem = self.transcript_stem(&session);
        }
        // a direct conversation under the Chat Service reads its stitched
        // history (direct_history.rs), not the transcript's tail
        let direct = self.is_direct(&session);
        if direct {
            self.direct_open(session);
        }
        let Some(log) = self.social.ims.iter_mut().find(|s| s.other == session).map(|s| &mut s.log) else {
            return;
        };
        let Some(stem) = log.stem.clone() else {
            return;
        };
        if log.history == HistoryState::NotAsked {
            log.history = if direct {
                HistoryState::Done
            } else if self.chat_log.request_history(session, &stem) {
                HistoryState::Asked
            } else {
                HistoryState::Done
            };
        }
        for (time, from, text) in std::mem::take(&mut log.pending) {
            self.chat_log.append_peer(Some(session), &stem, time, &from, &text);
        }
    }

    /// Sender and text of a line as its transcript has them
    /// (LLIMModel::logToFile: the complete name of an avatar). `scope`: the
    /// nearby chat's transcript hides what the chat hides under RLVa's
    /// `@shownames` (`NameScope::World`), a conversation's names its
    /// residents (`NameScope::Roster`).
    pub(super) fn transcript_text(&self, scope: NameScope, line: &ChatLine) -> (String, String) {
        let names = &self.social.avatar_names;
        let from = match line.kind {
            ChatKind::System => String::new(),
            ChatKind::Own(_) => names.complete(&self.agent_id).unwrap_or_else(|| line.from.clone()),
            // the stand-in the line keeps (`ChatLine::anonymous`)
            ChatKind::Local(_) if line.anonymous() => line.from.clone(),
            ChatKind::Local(_) | ChatKind::Im if !line.source.is_nil() => {
                names.complete_in(scope, &line.source).unwrap_or_else(|| line.from.clone())
            }
            _ => line.from.clone(),
        };
        // the verbs Firestorm puts before what is shouted or whispered
        let verb = match line.kind.volume() {
            Some(ChatType::Shout) => "shouts: ",
            Some(ChatType::Whisper) => "whispers: ",
            _ => "",
        };
        // (a mention `@shownames` hides is no link any more:
        // `World::rlva_freeze_mentions`)
        let text = format::encode_mentions(&line.text, |id| self.social.name_in(NameScope::Roster, &id));
        (
            self.rlva_filter_text_in(scope, &from).into_owned(),
            self.rlva_filter_text_in(line.kind.text_in(scope), &format!("{verb}{text}"))
                .into_owned(),
        )
    }

    /// A line enters a conversation: written to its transcript (new lines,
    /// when instant messages are logged), kept in memory within `MAX_CHAT`.
    pub(super) fn conversation_push(&mut self, session: Uuid, mut line: ChatLine, unread: bool) {
        self.rlva_freeze_line(NameScope::Roster, &mut line);
        self.session_lines(session);
        self.ensure_transcript(session);
        // LLConversationLog::onNewMessageReceived
        if line.origin == Origin::Live {
            self.log_conversation(session, false);
        }
        if line.origin == Origin::Live && self.chat_log.cfg.log_im && self.chat_log.identity().is_some() {
            let (from, text) = self.transcript_text(NameScope::Roster, &line);
            let s = self.session_lines(session);
            match s.log.stem.clone() {
                Some(stem) => self.chat_log.append_peer(Some(session), &stem, line.time, &from, &text),
                None if s.log.pending.len() < MAX_PENDING => s.log.pending.push((line.time, from, text)),
                None => {}
            }
        }
        let s = self.session_lines(session);
        s.lines.push_back(line);
        s.clock.pushed_back();
        if unread {
            s.unread += 1;
        }
        trim(&mut s.lines, &mut s.clock);
    }

    /// A line for the conversation with an avatar that has none open: only
    /// written to its transcript, as LLHandlerUtil::logToIM does without a
    /// session (llnotificationhandlerutil.cpp). Lost while the avatar's name,
    /// which names the file, is unknown.
    pub(super) fn transcript_only(&mut self, other: Uuid, line: &ChatLine) {
        if !self.chat_log.cfg.log_im || self.chat_log.identity().is_none() {
            return;
        }
        let Some(stem) = self.transcript_stem(&other) else {
            return;
        };
        let (from, text) = self.transcript_text(NameScope::Roster, line);
        self.chat_log.append_peer(Some(other), &stem, line.time, &from, &text);
    }

    /// A card in a conversation (a teleport invitation): kept in memory and
    /// counted as unread, like LLHandlerUtil::addNotifPanelToIM, but never
    /// written to the transcript (its text is logged by itself).
    pub(super) fn conversation_card(&mut self, session: Uuid, line: ChatLine) {
        self.session_lines(session);
        self.ensure_transcript(session);
        let s = self.session_lines(session);
        s.lines.push_back(line);
        s.clock.pushed_back();
        s.unread += 1;
        trim(&mut s.lines, &mut s.clock);
    }

    /// A line of the viewer on what to do in a conversation now ("Drag
    /// items here"): shown and kept in memory, no news by itself, not
    /// written to the transcript (LLIMModel::addMessage with `log2file` off),
    /// and not repeated while it is still the last line.
    pub fn conversation_hint(&mut self, session: Uuid, text: &str) {
        self.ensure_transcript(session);
        let s = self.session_lines(session);
        if s.lines.back().is_some_and(|l| l.kind == ChatKind::System && l.text == text) {
            return;
        }
        s.lines.push_back(super::groups::line(
            String::new(),
            text.to_owned(),
            ChatKind::System,
            Uuid::nil(),
            SystemTime::now(),
        ));
        s.clock.pushed_back();
        // the "New" line of a conversation opened with unread lines counts
        // them back from the last one: this one is after them
        if s.unread > 0 {
            s.unread += 1;
        }
        trim(&mut s.lines, &mut s.clock);
    }

    /// A line enters the nearby chat (same bound).
    pub(super) fn nearby_push(&mut self, mut line: ChatLine) {
        self.rlva_freeze_line(NameScope::World, &mut line);
        self.log_nearby(&line);
        self.chat.push_back(line);
        self.chat_clock.pushed_back();
        self.trim_nearby_chat();
    }

    fn trim_nearby_chat(&mut self) {
        while self.chat.len() > MAX_CHAT {
            if let Some(line) = self.chat.pop_front() {
                self.notice_topics.forget_nearby(&line);
                self.chat_clock.popped_front();
            }
        }
    }

    /// Empty the nearby chat (the "clear" command of the chat bar).
    pub fn clear_nearby_chat(&mut self) {
        self.chat.clear();
        self.notice_topics.clear_nearby();
        self.chat_objects.clear();
        self.chat_clock.renumbered();
    }

    /// A line of the nearby chat, written when the nearby chat is logged
    /// (LogNearbyChat). Instant messages shown there are not
    /// (FSLogIMInChatHistory is off by default), those of objects are; a
    /// blocked resident's never (FSFloaterNearbyChat::addMessage returns
    /// before logging a muted line).
    pub(super) fn log_nearby(&mut self, line: &ChatLine) {
        if line.origin != Origin::Live
            || line.blocked
            || !self.chat_log.cfg.log_nearby
            || line.kind == ChatKind::Im
            || self.chat_log.identity().is_none()
        {
            return;
        }
        let (from, text) = self.transcript_text(NameScope::World, line);
        self.chat_log.append(names::NEARBY, line.time, &from, &text);
    }

    /// The conversation log's entry of a conversation as it is now
    /// (LLConversation from an LLIMSession): a group chat, a conference or
    /// an instant message with a resident; never with ourselves.
    pub(super) fn conversation_entry(&self, key: Uuid) -> Option<Conversation> {
        if key.is_nil() || key == self.agent_id {
            return None;
        }
        let info = self.groups.sessions.get(&key);
        let stem = self.open_transcript_stem(&key);
        let group = self.groups.group(&key);
        let (kind, name, participant, session, history_file) = if group.is_some() || info.is_some_and(|i| i.group) {
            let name = group.map(|g| g.name.clone()).or(info.map(|i| i.name.clone())).unwrap_or_default();
            (Kind::Group, name, key, key, stem.or_else(|| self.transcript_stem(&key)))
        } else if let Some(info) = info {
            // the one who invited us, or the first we invited
            let participant = info
                .participants
                .iter()
                .copied()
                .find(|id| *id != self.agent_id)
                .unwrap_or_default();
            // a conference's file is only known once it is named
            (Kind::Conference, self.session_title(&key), participant, key, stem)
        } else {
            let name = self
                .social
                .avatar_names
                .complete_in(NameScope::Roster, &key)
                .or_else(|| self.social.names.get(&key).cloned())
                .unwrap_or_default();
            let session = conversations::private_session(self.agent_id, key);
            let file = stem
                .or_else(|| self.transcript_stem(&key))
                .map(|s| self.chat_log.conversation_history_file(session, &s));
            (Kind::Private, name, key, session, file)
        };
        Some(Conversation {
            time: conversations::now(),
            kind,
            name,
            history_file: history_file.unwrap_or_default(),
            session,
            participant,
            offline: false,
        })
    }

    /// LLConversationLog::logConversation: a conversation opened, or a
    /// message entered it; `offline` when it opened on messages kept while
    /// we were logged out.
    pub(super) fn log_conversation(&mut self, key: Uuid, offline: bool) {
        if !self.chat_log.conversations.logging {
            return;
        }
        let Some(mut c) = self.conversation_entry(key) else {
            return;
        };
        c.offline = offline;
        if c.kind == Kind::Private && self.social.avatar_names.complete_in(NameScope::Roster, &key).is_none() {
            self.chat_log.conversations.unnamed.insert(key);
        }
        self.chat_log.conversations.log(c);
    }

    /// The transcript stem of an open conversation, once named.
    fn open_transcript_stem(&self, key: &Uuid) -> Option<String> {
        self.social
            .ims
            .iter()
            .find(|s| s.other == *key)
            .and_then(|s| s.log.stem().map(str::to_owned))
    }

    /// Every frame: the conversation log follows the conversations: one
    /// that opened is logged (sessionAdded), a resident's complete name
    /// once known replaces the one it was logged with (onAvatarNameCache),
    /// and a conversation read loses its unread offline mark
    /// (onIMFloaterShown: here, no unread line left).
    fn poll_conversation_log(&mut self) {
        self.chat_log.poll_conversations();
        if !self.chat_log.conversations.logging {
            return;
        }
        let open: std::collections::HashSet<Uuid> = self.social.ims.iter().map(|s| s.other).collect();
        let opened: Vec<Uuid> = open.difference(&self.chat_log.conversations.known).copied().collect();
        self.chat_log.conversations.known = open;
        for key in opened {
            self.log_conversation(key, false);
        }
        if !self.chat_log.conversations.unnamed.is_empty() {
            let named: Vec<(Uuid, String)> = self
                .chat_log
                .conversations
                .unnamed
                .iter()
                .filter_map(|id| Some((*id, self.social.avatar_names.complete_in(NameScope::Roster, id)?)))
                .collect();
            for (id, name) in named {
                self.chat_log.conversations.unnamed.remove(&id);
                self.chat_log
                    .conversations
                    .rename(conversations::private_session(self.agent_id, id), &name);
            }
        }
        if self.chat_log.conversations.list.iter().any(|c| c.offline) {
            let read: Vec<Uuid> = self
                .social
                .ims
                .iter()
                .filter(|s| s.unread == 0)
                .filter_map(|s| self.conversation_entry(s.other).map(|c| c.session))
                .collect();
            for session in read {
                self.chat_log.conversations.read(session);
            }
        }
    }

    /// The name an entry of the conversation log shows: the logged one,
    /// under RLVa's `@shownames` too (LLConversationLogList and the
    /// transcripts have no test of it: a conversation names its resident).
    pub fn conversation_display_name(&self, c: &Conversation) -> String {
        c.name.clone()
    }

    /// Title and transcript source of a conversation log's entry, for the
    /// History window: the resident or group's current conversation source,
    /// else resolved from the logged `history_file` (or peer name for 1:1 IMs).
    pub fn logged_transcript_source(&self, c: &Conversation) -> (String, Option<chat_log::HistorySource>) {
        let source = match c.kind {
            // a group's session is the group (its participant in the
            // Legacy Viewer's file may be whoever wrote first)
            Kind::Group => self.transcript_of(Some(c.session)).1,
            Kind::Private => self.transcript_of(Some(c.participant)).1,
            _ => None,
        };
        let source = source.or_else(|| {
            if c.kind == Kind::Private {
                let stem = if !c.history_file.trim().is_empty() {
                    c.history_file.as_str()
                } else {
                    c.name.as_str()
                };
                (!stem.trim().is_empty())
                    .then(|| {
                        self.chat_log
                            .history_source_peer((!c.participant.is_nil()).then_some(c.participant), stem)
                    })
                    .flatten()
            } else {
                (!c.history_file.trim().is_empty())
                    .then(|| self.chat_log.history_source(&c.history_file))
                    .flatten()
            }
        });
        (self.conversation_display_name(c), source)
    }

    /// Look for the best existing `.txt` file of a conversation log's
    /// entry, to open the transcript in an external application: on the
    /// transcript thread, the answer through `ChatLog::take_located`. False
    /// when there is nothing to look in.
    pub fn locate_logged_transcript(&mut self, c: &Conversation) -> bool {
        let (_, source) = self.logged_transcript_source(c);
        source.is_some_and(|s| self.chat_log.locate(s))
    }

    /// Every frame: histories asked for, histories read.
    pub fn poll_transcripts(&mut self) {
        self.poll_conversation_log();
        self.poll_chat_service();
        if self.chat_log.identity().is_none() {
            return;
        }
        if self.nearby_history == HistoryState::NotAsked {
            // FSFloaterNearbyChat::loadHistory at login; only when the
            // nearby chat is logged (a deviation: Firestorm shows an old
            // file for as long as it exists)
            let ask = self.chat_log.cfg.log_nearby && self.chat_log.request_history(Uuid::nil(), names::NEARBY);
            self.nearby_history = if ask { HistoryState::Asked } else { HistoryState::Done };
        }
        let waiting: Vec<Uuid> = self
            .social
            .ims
            .iter()
            .filter(|s| s.log.stem.is_none() || s.log.history == HistoryState::NotAsked)
            .map(|s| s.other)
            .collect();
        for session in waiting {
            self.ensure_transcript(session);
        }
        for loaded in self.chat_log.take_loaded() {
            self.apply_history(loaded);
        }
        if let Some(report) = self.chat_log.take_imported() {
            self.history_imported(&report.changed);
            self.chat_log.conversations.imported(report.conversations.clone());
            self.import_report = Some(report);
        }
    }

    /// An import changed these files: a conversation that shows nothing but
    /// its history reads it again, with what was added. One with lines of
    /// this session keeps what it shows until it is opened again, or the
    /// file's end would repeat those lines; so does one still reading its
    /// history.
    fn history_imported(&mut self, changed: &std::collections::BTreeSet<String>) {
        for s in &mut self.social.ims {
            let imported = s.log.stem().is_some_and(|stem| {
                let stem = names::clean_file_name(stem.trim());
                changed.iter().any(|file| import::undated(file) == stem)
            });
            if imported && s.log.history == HistoryState::Done && s.lines.iter().all(|l| l.origin == Origin::Log) {
                s.lines.clear();
                s.clock.renumbered();
                s.log.history = HistoryState::NotAsked;
            }
        }
    }

    /// Our names as a transcript may have them.
    pub(super) fn own_log_names(&self) -> Vec<String> {
        let mut out = vec!["You".to_owned(), self.own_name()];
        if let Some(n) = self.social.avatar_names.complete(&self.agent_id) {
            out.push(n);
        }
        if let Some(l) = &self.login {
            out.push(super::social::format_name(&l.first_name, &l.last_name));
            out.push(format!("{} {}", l.first_name, l.last_name));
        }
        out.retain(|n| !n.trim().is_empty());
        out
    }

    /// A transcript's sender is us: one of `own` (`own_log_names`) as
    /// written, or a name whose legacy form is ours. The Legacy Viewer tells
    /// its own lines by the id that findIdByName gives the legacy name
    /// (LLIMSession::addMessagesFromHistoryCache, then from_id == gAgentID
    /// in LLChatHistory::appendMessage); comparing our legacy name too keeps
    /// a line written under an older display name, or another name format
    /// ("Name (first.last)", "Name (First Last)"), ours while our own name
    /// is not cached. Without it such a line was taken for the other
    /// resident's, and showed their picture.
    pub(super) fn is_own_log_name(&self, own: &[String], from: &str) -> bool {
        if own.iter().any(|n| n == from) {
            return true;
        }
        let names = &self.social.avatar_names;
        let legacy = super::names::build_legacy_name(from, names.options.trim_resident);
        if names.find_id_by_name(&legacy) == Some(self.agent_id) && !self.agent_id.is_nil() {
            return true;
        }
        // our legacy names, from the login and from the name cache, compared
        // without case and without " Resident" (user names ignore both)
        let bare = |n: &str| {
            let n = n.trim().to_lowercase();
            n.strip_suffix(" resident").map(str::to_owned).unwrap_or(n)
        };
        let from_login = self.login.as_ref().map(|l| (l.first_name.as_str(), l.last_name.as_str()));
        let cached = names.get(&self.agent_id);
        let from_cache = cached.map(|n| (n.legacy_first.as_str(), n.legacy_last.as_str()));
        let legacy = bare(&legacy);
        [from_login, from_cache]
            .into_iter()
            .flatten()
            .any(|(first, last)| !first.trim().is_empty() && legacy == bare(&format!("{first} {last}")))
    }

    /// The lines of a transcript's end as conversation lines
    /// (addMessagesFromHistoryCache). A line without a date takes the time
    /// of the one before. `keep_all`: one line per entry, the empty ones
    /// too (the History window counts them). `peer`: the other resident of
    /// a private conversation, the sender of its lines whose name is not
    /// cached, for their picture and their profile (a group's or the nearby
    /// chat's stay unknown until the name arrives:
    /// `World::resolve_history_senders`); its lines are `ChatLine::private_history`,
    /// whose names are looked up when they are drawn, a line's only when
    /// the name it was written with is its sender's
    /// (`ui::chat::cached_line_sender`): one we wrote under an earlier
    /// account name falls to `peer` here and keeps that name. Every line
    /// keeps the name the file gives in `from`.
    pub fn history_lines(&self, entries: Vec<Entry>, nearby: bool, keep_all: bool, peer: Option<Uuid>) -> Vec<ChatLine> {
        let own = self.own_log_names();
        let names = &self.social.avatar_names;
        let trim = names.options.trim_resident;
        let mut last = UNIX_EPOCH;
        entries
            .into_iter()
            .filter(|e| keep_all || !e.text.is_empty())
            .map(|e| {
                last = e.time.unwrap_or(last);
                let kind = if e.is_system() || e.from.is_empty() {
                    ChatKind::System
                } else if self.is_own_log_name(&own, &e.from) {
                    ChatKind::OWN
                } else if nearby {
                    ChatKind::Local(ChatType::Normal)
                } else {
                    ChatKind::Im
                };
                // LLIMSession::addMessagesFromHistoryCache: the id by the
                // legacy name of what was written
                let source = match kind {
                    ChatKind::Im | ChatKind::Local(_) => names
                        .find_id_by_name(&super::names::build_legacy_name(&e.from, trim))
                        .or(peer)
                        .unwrap_or_default(),
                    _ => Uuid::nil(),
                };
                ChatLine {
                    time: last,
                    from: if kind == ChatKind::System { String::new() } else { e.from },
                    text: e.text,
                    kind,
                    source,
                    origin: Origin::Log,
                    blocked: false,
                    beyond_range: false,
                    speaker: Default::default(),
                    private_history: peer.is_some(),
                }
            })
            .collect()
    }

    /// Names just cached (`arrived`, a reply to a lookup): the history lines
    /// of the conversations and of the nearby chat that loaded before them
    /// without a sender take the resident they name (`resolve_log_senders`),
    /// for their picture and their profile. A group's or a conference's
    /// lines have no other resident to fall back to (`history_lines`), so a
    /// member whose name was not cached when the history loaded stayed a
    /// bare name (#6539).
    pub(super) fn resolve_history_senders(&mut self, arrived: &[Uuid]) {
        if arrived.is_empty() {
            return;
        }
        let names = &self.social.avatar_names;
        let mut found = 0;
        if resolve_log_senders(names, Some(arrived), self.chat.iter_mut()) > 0 {
            self.chat_clock.edited();
            found += 1;
        }
        for s in self.social.ims.iter_mut() {
            if resolve_log_senders(names, Some(arrived), s.lines.iter_mut()) > 0 {
                s.clock.edited();
                found += 1;
            }
        }
        if found > 0 {
            log::debug!("history senders: {} names resolved lines in {found} conversations", arrived.len());
        }
    }

    /// The other resident of a conversation when it is a private one: a
    /// private conversation is keyed by the other resident; a group's or a
    /// conference's is not one, by its session or by our membership (as
    /// `transcript_stem` names its file), nor the nearby chat (nil). Its
    /// history lines resolve their names when drawn (`history_lines`).
    pub fn private_peer(&self, conversation: Uuid) -> Option<Uuid> {
        let id = conversation;
        (!id.is_nil() && !self.is_group_session(&id) && self.groups.group(&id).is_none()).then_some(id)
    }

    fn apply_history(&mut self, loaded: Loaded) {
        let nearby = loaded.conversation.is_nil();
        let peer = self.private_peer(loaded.conversation);
        let lines = self.history_lines(loaded.entries, nearby, false, peer);
        if nearby {
            self.nearby_history = HistoryState::Done;
            self.chat_clock.pushed_front(lines.len());
            for l in lines.into_iter().rev() {
                self.chat.push_front(l);
            }
            self.trim_nearby_chat();
            return;
        }
        let Some(s) = self.social.ims.iter_mut().find(|s| s.other == loaded.conversation) else {
            return;
        };
        if s.log.history != HistoryState::Asked {
            return;
        }
        s.log.history = HistoryState::Done;
        s.clock.pushed_front(lines.len());
        for l in lines.into_iter().rev() {
            s.lines.push_front(l);
        }
        trim(&mut s.lines, &mut s.clock);
        if let Some(history) = s.log.server_history.take() {
            self.merge_server_history(loaded.conversation, history);
        }
    }

    /// Recent messages from the chat server of a group, once the end of the
    /// transcript is known (LLIMSession::addMessagesFromServerHistory).
    pub(super) fn add_server_history(&mut self, session: Uuid, history: Vec<HistoryLine>) {
        if history.is_empty() {
            return;
        }
        self.session_lines(session);
        self.ensure_transcript(session);
        let s = self.session_lines(session);
        if s.log.history == HistoryState::Asked {
            s.log.server_history = Some(history);
            return;
        }
        self.merge_server_history(session, history);
    }

    fn merge_server_history(&mut self, session: Uuid, history: Vec<HistoryLine>) {
        let me = self.agent_id;
        let own = self.own_name();
        let Some(s) = self.social.ims.iter_mut().find(|s| s.other == session) else {
            return;
        };
        let opener = s.log.opener.take();
        let total = history.len();
        // a chat quiet for a while that one message opens: the server's
        // only line is that message, whatever its text or time say
        if total == 1 && opener.is_some() && !s.lines.is_empty() {
            log::debug!("server history of {session}: the opening message only, 0 kept, 1 dropped");
            return;
        }
        let s = &*s;
        // what the file's history ends with: older server lines are in it
        // or before it, and in its last minute the texts tell
        let last_minute = s.lines.iter().rev().find(|l| l.origin == Origin::Log).map(|l| minute(l.time));
        let last_texts: Vec<&str> = s
            .lines
            .iter()
            .filter(|l| l.origin == Origin::Log && Some(minute(l.time)) == last_minute)
            .map(|l| l.text.trim())
            .collect();
        let known: std::collections::HashSet<(Uuid, &str)> = s
            .lines
            .iter()
            .filter(|l| l.origin != Origin::Log)
            .map(|l| (l.source, l.text.trim()))
            .collect();
        // the server's last copy of the opening message, when the
        // invitation had no timestamp
        let copy = match &opener {
            Some(Opener::Message(from, text)) => history.iter().rposition(|h| h.from_id == *from && h.message.trim() == text),
            _ => None,
        };
        let older: Vec<ChatLine> = history
            .into_iter()
            .enumerate()
            // the opening message and what came after it are, or will be,
            // live lines
            .filter(|(i, h)| match &opener {
                Some(Opener::At(t)) => h.time < *t,
                Some(Opener::Message(..)) => copy.is_none_or(|c| *i < c),
                None => true,
            })
            .map(|(_, h)| h)
            .filter(|h| !self.mutes.text_muted(&h.from_id, &h.from))
            .filter(|h| match last_minute {
                Some(m) => {
                    let hm = u64::from(h.time) / 60;
                    hm > m || (hm == m && !last_texts.contains(&h.message.trim()))
                }
                None => true,
            })
            .filter(|h| !known.contains(&(if h.from_id == me { Uuid::nil() } else { h.from_id }, h.message.trim())))
            .map(|h| {
                let mine = h.from_id == me;
                ChatLine {
                    time: UNIX_EPOCH + Duration::from_secs(u64::from(h.time)),
                    from: if mine { own.clone() } else { h.from },
                    text: h.message,
                    kind: if mine { ChatKind::OWN } else { ChatKind::Im },
                    source: if mine { Uuid::nil() } else { h.from_id },
                    origin: Origin::ServerLog,
                    blocked: false,
                    beyond_range: false,
                    speaker: Default::default(),
                    private_history: false,
                }
            })
            .collect();
        log::debug!("server history of {session}: {} kept, {} dropped", older.len(), total - older.len());
        if older.is_empty() {
            return;
        }
        // a chat we opened ourselves: what the server brought is written to
        // the file (target_from and target_message empty in Firestorm)
        let to_log = self.groups.sessions.get(&session).is_some_and(|i| i.started_by_us) && self.chat_log.cfg.log_im;
        let written: Vec<(String, String)> = if to_log {
            older.iter().map(|l| self.transcript_text(NameScope::Roster, l)).collect()
        } else {
            Vec::new()
        };
        let s = self.session_lines(session);
        if let Some(stem) = s.log.stem.clone() {
            for (from, text) in written {
                self.chat_log.append_peer(Some(session), &stem, SystemTime::now(), &from, &text);
            }
        }
        let s = self.session_lines(session);
        // after the file's history, before the new lines
        let at = s.lines.iter().position(|l| l.origin == Origin::Live).unwrap_or(s.lines.len());
        for (i, l) in older.into_iter().enumerate() {
            s.lines.insert(at + i, l);
        }
        s.clock.renumbered();
        trim(&mut s.lines, &mut s.clock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::world::chat_log;
    use aurora_net::InstantMessage;
    use std::path::PathBuf;
    use std::sync::Arc;

    const WAIT: Duration = Duration::from_secs(10);

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-transcripts-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn world(root: &std::path::Path, agent: Uuid) -> World {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        w.chat_log = chat_log::ChatLog::in_folder(root.to_path_buf());
        w.chat_log.set_grid("agni".into());
        w.agent_id = agent;
        w.chat_log.login(agent);
        w
    }

    #[test]
    fn the_frames_take_the_login_s_folder_whatever_is_logged() {
        let root = temp();
        let me = Uuid::from_u128(0x5E1F);
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        w.chat_log = chat_log::ChatLog::in_folder(root.clone());
        w.chat_log.set_grid("agni".into());
        w.chat_log.cfg.log_im = false;
        w.chat_log.cfg.show_history = false;
        w.chat_log.cfg.log_conversations = false;
        w.agent_id = me;
        // the folder is worked out on the transcript thread: none yet, and
        // nothing waits for anything on this frame
        w.chat_log.login_named(me, Some(("Jane", "Doe")));
        assert!(w.chat_log.dir().is_none() && w.chat_log.busy());
        let start = std::time::Instant::now();
        while w.chat_log.dir().is_none() {
            assert!(start.elapsed() < WAIT, "the frames never took the folder");
            w.poll_transcripts();
            std::thread::yield_now();
        }
        assert!(w.chat_log.dir().unwrap().starts_with(&root));
        assert!(!w.chat_log.busy());
        clean(&w, &root);
    }

    #[test]
    fn the_conversation_log_follows_the_conversations() {
        let root = temp();
        let me = Uuid::from_u128(0x5E1F);
        let jane = Uuid::from_u128(0x1A4E);
        let john = Uuid::from_u128(0x10B);
        let mut w = world(&root, me);
        assert!(w.chat_log.flush(WAIT));
        w.poll_transcripts();
        // a message kept while we were offline opens the conversation
        let mut offline = im(jane, "Jane Doe", "while you were away");
        offline.offline = true;
        w.on_im(offline);
        w.poll_transcripts();
        let log = &w.chat_log.conversations;
        assert_eq!(log.list.len(), 1);
        let entry = &log.list[0];
        assert_eq!(entry.kind, Kind::Private);
        assert_eq!(entry.participant, jane);
        assert_eq!(entry.session, conversations::private_session(me, jane));
        assert_eq!(entry.name, "Jane Doe");
        assert!(entry.offline);
        // read: the mark goes
        w.social.session_mut(jane).unread = 0;
        w.poll_transcripts();
        assert!(!w.chat_log.conversations.list[0].offline);
        // a conversation opened without a message is logged too, once
        w.social.session_mut(john);
        w.poll_transcripts();
        w.poll_transcripts();
        assert_eq!(w.chat_log.conversations.list.len(), 2);
        // never ourselves
        w.social.session_mut(me);
        w.poll_transcripts();
        assert_eq!(w.chat_log.conversations.list.len(), 2);
        // off: nothing more is logged
        w.chat_log.cfg.log_conversations = false;
        w.poll_transcripts();
        w.social.session_mut(Uuid::from_u128(0xC0C0));
        w.poll_transcripts();
        assert_eq!(w.chat_log.conversations.list.len(), 2);
        clean(&w, &root);
    }

    fn im(from: Uuid, name: &str, text: &str) -> InstantMessage {
        InstantMessage {
            from_agent_id: from,
            from_name: name.into(),
            to_agent_id: Uuid::from_u128(1),
            dialog: 0,
            session_id: from,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        }
    }

    fn settle(w: &mut World) {
        assert!(w.chat_log.flush(WAIT));
        w.poll_transcripts();
    }

    /// The end of a test: its folder goes once the writer has nothing left
    /// to write in it (a line still on its way made the removal fail).
    /// The title of an entry and the file `locate_logged_transcript` finds
    /// for it on the transcript thread.
    fn located(w: &mut World, c: &Conversation) -> (String, Option<std::path::PathBuf>) {
        let title = w.conversation_display_name(c);
        if !w.locate_logged_transcript(c) {
            return (title, None);
        }
        let start = std::time::Instant::now();
        loop {
            if let Some(found) = w.chat_log.take_located() {
                return (title, found);
            }
            assert!(start.elapsed() < WAIT, "the transcript was never looked for");
            std::thread::yield_now();
        }
    }

    fn clean(w: &World, root: &std::path::Path) {
        assert!(w.chat_log.flush(WAIT));
        std::fs::remove_dir_all(root).unwrap();
    }

    fn file_texts(w: &World, stem: &str) -> Vec<(String, String)> {
        let path = w.chat_log.file_of(stem).unwrap();
        chat_log::store::read_tail(&path)
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.from, e.text))
            .collect()
    }

    #[test]
    fn instant_messages_are_written_and_come_back_as_history() {
        let root = temp();
        let me = Uuid::from_u128(1);
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, me);
        w.on_im(im(jane, "Jane Doe", "hello"));
        w.own_im(jane, "hi Jane");
        settle(&mut w);
        // first conversation: no history, both lines live
        let s = &w.social.ims[0];
        assert_eq!(s.log.stem(), Some("Jane Doe"));
        assert!(s.lines.iter().all(|l| l.origin == Origin::Live));
        assert_eq!(file_texts(&w, "Jane Doe").len(), 2);
        assert_eq!(file_texts(&w, "Jane Doe")[0], ("Jane Doe".to_owned(), "hello".to_owned()));
        // closed, then a new message opens it again: the two lines are
        // history, the new one is not, and it is not in the history
        w.leave_session(jane);
        assert!(w.social.ims.is_empty());
        w.on_im(im(jane, "Jane Doe", "are you there?"));
        settle(&mut w);
        let s = &w.social.ims[0];
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(
            shown,
            [("hello", Origin::Log), ("hi Jane", Origin::Log), ("are you there?", Origin::Live)]
        );
        // history lines are not counted as unread; Jane's is hers (the
        // other resident of the conversation), ours names nobody, as live
        let sources: Vec<Uuid> = s.lines.iter().take(2).map(|l| l.source).collect();
        assert_eq!(sources, [jane, Uuid::nil()]);
        // a private conversation's history, its names looked up when drawn
        let private: Vec<bool> = s.lines.iter().map(|l| l.private_history).collect();
        assert_eq!(private, [true, true, false]);
        assert_eq!(s.unread, 1);
        assert_eq!(file_texts(&w, "Jane Doe").len(), 3);
        clean(&w, &root);
    }

    #[test]
    fn logging_off_writes_nothing_and_history_off_shows_nothing() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        w.chat_log.cfg.log_im = false;
        w.on_im(im(jane, "Jane Doe", "not kept"));
        settle(&mut w);
        assert!(!w.chat_log.file_of("Jane Doe").unwrap().exists());
        w.chat_log.cfg.log_im = true;
        w.on_im(im(jane, "Jane Doe", "kept"));
        settle(&mut w);
        w.leave_session(jane);
        w.chat_log.cfg.show_history = false;
        w.on_im(im(jane, "Jane Doe", "again"));
        settle(&mut w);
        let shown: Vec<&str> = w.social.ims[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(shown, ["again"]);
        clean(&w, &root);
    }

    /// The report of the import under way.
    fn imported(w: &mut World) -> crate::world::chat_log::import::Report {
        for _ in 0..500 {
            if let Some(report) = w.chat_log.take_imported() {
                return report;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the import did not end");
    }

    #[test]
    fn with_both_saves_off_the_login_import_does_not_run_and_the_window_still_does() {
        use crate::world::chat_log::import::Account;
        let root = temp();
        let from = temp();
        std::fs::write(from.join("Bob.txt"), "[2026/10/01 12:00]  Jane Doe: hello\n").unwrap();
        std::fs::write(from.join("chat.txt"), "[2026/10/01 12:00]  Jane Doe: hi\n").unwrap();
        let mut w = world(&root, Uuid::from_u128(1));
        w.chat_log.set_legacy_apps(Vec::new());
        let account = Account {
            first: "Jane".into(),
            last: "Doe".into(),
            grid: "agni".into(),
            labels: Vec::new(),
        };
        w.chat_log.cfg.log_im = false;
        w.chat_log.cfg.log_nearby = false;
        assert!(!w.chat_log.import_found(account.clone()));
        w.chat_log.cfg.log_nearby = true;
        assert!(w.chat_log.import_found(account));
        imported(&mut w);
        w.chat_log.cfg.log_nearby = false;
        assert!(w.chat_log.import(vec![from.clone()]));
        assert_eq!(imported(&mut w).added, 2);
        std::fs::remove_dir_all(from).unwrap();
        clean(&w, &root);
    }

    #[test]
    fn the_login_import_runs_on_another_grid_once_its_label_is_known() {
        use crate::world::chat_log::import::Account;
        let root = temp();
        let app = temp();
        for (folder, peer) in [("jane_doe.osgrid", "Bob"), ("jane_doe.metropolis", "Carol"), ("jane_doe", "Dave")] {
            std::fs::create_dir_all(app.join(folder)).unwrap();
            let line = format!("[2026/10/01 12:00]  {peer}: hello\n");
            std::fs::write(app.join(folder).join(format!("{peer}.txt")), line).unwrap();
        }
        let mut w = world(&root, Uuid::from_u128(1));
        w.chat_log.set_legacy_apps(vec![app.clone()]);
        w.chat_log.cfg.log_im = true;
        let mut account = Account {
            first: "Jane".into(),
            last: "Doe".into(),
            grid: "custom_http___login_osgrid_org".into(),
            labels: Vec::new(),
        };
        // another grid's folders cannot be told apart: nothing read
        assert!(!w.chat_log.import_found(account.clone()));
        account.labels = vec!["osgrid".into()];
        assert!(w.chat_log.import_found(account));
        // that grid's folder only
        assert_eq!(imported(&mut w).added, 1);
        std::fs::remove_dir_all(app).unwrap();
        clean(&w, &root);
    }

    #[test]
    fn the_nearby_chat_is_logged_only_when_asked() {
        let root = temp();
        let mut w = world(&root, Uuid::from_u128(1));
        w.system_message("not kept");
        settle(&mut w);
        assert!(!w.chat_log.file_of(names::NEARBY).unwrap().exists());
        w.chat_log.cfg.log_nearby = true;
        w.system_message("teleport completed");
        w.push_chat(ChatLine {
            time: SystemTime::now(),
            from: "Jane Doe".into(),
            text: "HELLO".into(),
            kind: ChatKind::Local(ChatType::Shout),
            source: Uuid::from_u128(2),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        });
        // ours, as the simulator echoes it, keeps its volume and its verb
        // (#1323)
        w.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Me Resident".into(),
            source_id: w.agent_id,
            owner_id: w.agent_id,
            source_type: aurora_net::ChatSourceType::Agent,
            chat_type: ChatType::Whisper,
            region: None,
            position: glam::Vec3::ZERO,
            message: "psst".into(),
        }));
        assert_eq!(w.chat.back().map(|l| l.kind), Some(ChatKind::Own(ChatType::Whisper)));
        settle(&mut w);
        assert_eq!(
            file_texts(&w, names::NEARBY),
            [
                (format::SYSTEM_FROM.to_owned(), "teleport completed".to_owned()),
                ("Jane Doe".to_owned(), "shouts: HELLO".to_owned()),
                ("Me Resident".to_owned(), "whispers: psst".to_owned())
            ]
        );
        clean(&w, &root);
    }

    #[test]
    fn another_account_sees_nothing_of_the_first() {
        let root = temp();
        let alice = Uuid::from_u128(0xA11CE);
        let bob = Uuid::from_u128(0xB0B);
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, alice);
        w.chat_log.cfg.log_nearby = true;
        w.on_im(im(jane, "Jane Doe", "for alice only"));
        w.system_message("alice's nearby line");
        settle(&mut w);
        // alice logs out, bob logs in with the same viewer
        w.reset();
        assert!(w.social.ims.is_empty());
        assert_eq!(w.chat_log.identity(), None);
        w.agent_id = bob;
        w.chat_log.login(bob);
        w.on_im(im(jane, "Jane Doe", "for bob only"));
        settle(&mut w);
        settle(&mut w);
        let shown: Vec<&str> = w.social.ims[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(shown, ["for bob only"]);
        assert!(w.chat.iter().all(|l| l.origin == Origin::Live));
        assert_eq!(file_texts(&w, "Jane Doe"), [("Jane Doe".to_owned(), "for bob only".to_owned())]);
        // and alice finds hers, without bob's
        w.reset();
        w.agent_id = alice;
        w.chat_log.login(alice);
        w.on_im(im(jane, "Jane Doe", "back"));
        settle(&mut w);
        settle(&mut w);
        let shown: Vec<&str> = w.social.ims[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(shown, ["for alice only", "back"]);
        let nearby: Vec<&str> = w.chat.iter().filter(|l| l.origin == Origin::Log).map(|l| l.text.as_str()).collect();
        assert_eq!(nearby, ["alice's nearby line"]);
        clean(&w, &root);
    }

    #[test]
    fn the_servers_history_skips_what_the_file_has() {
        let root = temp();
        let me = Uuid::from_u128(1);
        let group = Uuid::from_u128(0x6200);
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, me);
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Les Loups".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        // a transcript from an earlier session
        let t0 = format::parse_stamp("2026/10/12 14:05").unwrap();
        let stem = names::group("Les Loups");
        w.chat_log.append(&stem, t0 - Duration::from_secs(3600), "Jane Doe", "old news");
        w.chat_log.append(&stem, t0, "Jane Doe", "same minute, in the file");
        assert!(w.chat_log.flush(WAIT));
        w.start_group_chat(group, false);
        let unix = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs() as u32;
        let line = |time: u32, text: &str| HistoryLine {
            from_id: jane,
            from: "Jane Doe".into(),
            message: text.into(),
            time,
        };
        // the server's answer arrives before the file was read: it waits
        w.add_server_history(
            group,
            vec![
                line(unix(t0) - 3600, "old news"),
                line(unix(t0) - 60, "before the end of the file"),
                line(unix(t0) + 20, "same minute, in the file"),
                line(unix(t0) + 30, "same minute, new"),
                line(unix(t0) + 600, "later"),
            ],
        );
        assert!(w.social.ims[0].lines.is_empty());
        settle(&mut w);
        let shown: Vec<(&str, Origin)> = w.social.ims[0].lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(
            shown,
            [
                ("old news", Origin::Log),
                ("same minute, in the file", Origin::Log),
                ("same minute, new", Origin::ServerLog),
                ("later", Origin::ServerLog),
            ]
        );
        // a group's history keeps the names it was written with
        assert!(w.social.ims[0].lines.iter().all(|l| !l.private_history));
        // opened by us: the server's lines are now in the file too
        assert!(w.chat_log.flush(WAIT));
        assert_eq!(file_texts(&w, &stem).len(), 4);
        clean(&w, &root);
    }

    fn join(w: &mut World, group: Uuid, name: &str) {
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: name.into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
    }

    fn invite(group: Uuid, from: Uuid, from_name: &str, text: &str, timestamp: u32) -> aurora_net::NetEvent {
        aurora_net::NetEvent::SessionInvite(aurora_net::SessionInvite {
            session: group,
            from,
            from_name: from_name.into(),
            message: text.into(),
            session_name: String::new(),
            offline: false,
            timestamp,
        })
    }

    fn server_line(from_id: Uuid, from: &str, time: u32, text: &str) -> HistoryLine {
        HistoryLine {
            from_id,
            from: from.into(),
            message: text.into(),
            time,
        }
    }

    /// #2174: the message that opened a group chat, and those after it,
    /// come live; the server's history stops before it.
    #[test]
    fn the_servers_history_stops_at_the_message_that_opened_the_chat() {
        let root = temp();
        let (group, jane, bob) = (Uuid::from_u128(0x6200), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut w = world(&root, Uuid::from_u128(1));
        join(&mut w, group, "Les Loups");
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        let t = 1_790_000_000;
        w.apply(invite(group, jane, "Jane Doe", "hi all", t));
        settle(&mut w);
        // the server's answer has the opening message, and one sent after
        // it whose live copy is still on its way
        w.add_server_history(
            group,
            vec![
                server_line(bob, "Bob Roe", t - 30, "earlier"),
                server_line(jane, "Jane Doe", t, "hi all"),
                server_line(bob, "Bob Roe", t + 5, "second"),
            ],
        );
        w.apply(aurora_net::NetEvent::InstantMessage(InstantMessage {
            dialog: crate::world::groups::dialog::SESSION_SEND,
            session_id: group,
            ..im(bob, "Bob Roe", "second")
        }));
        settle(&mut w);
        let s = w.social.ims.iter().find(|s| s.other == group).unwrap();
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(
            shown,
            [("earlier", Origin::ServerLog), ("hi all", Origin::Live), ("second", Origin::Live)]
        );
        clean(&w, &root);
    }

    /// #2174 without an invitation timestamp: the cut is the server's own
    /// copy of the opening message, never this PC's clock (a clock ahead or
    /// behind the server's must not drop or repeat lines), and with no copy
    /// there is no cut (LLIMSession::addMessagesFromServerHistory).
    #[test]
    fn without_a_timestamp_the_history_stops_at_the_servers_copy_of_the_opening_message() {
        let root = temp();
        let (group, other, jane, bob) = (
            Uuid::from_u128(0x6200),
            Uuid::from_u128(0x6400),
            Uuid::from_u128(2),
            Uuid::from_u128(3),
        );
        let mut w = world(&root, Uuid::from_u128(1));
        join(&mut w, group, "Les Loups");
        join(&mut w, other, "Les Ours");
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        // server times far from this PC's clock either way
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as u32;
        let ahead = now + 3600;
        w.apply(invite(group, jane, "Jane Doe", " hi all ", 0));
        settle(&mut w);
        w.add_server_history(
            group,
            vec![
                server_line(bob, "Bob Roe", ahead - 5, "just before"),
                server_line(jane, "Jane Doe", ahead, "hi all"),
                server_line(bob, "Bob Roe", now - 3600, "after, by a slow server clock"),
            ],
        );
        settle(&mut w);
        let s = w.social.ims.iter().find(|s| s.other == group).unwrap();
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.trim(), l.origin)).collect();
        assert_eq!(shown, [("just before", Origin::ServerLog), ("hi all", Origin::Live)]);

        // no copy of the opening message in the server's answer: no cut
        w.apply(invite(other, jane, "Jane Doe", "anyone here?", 0));
        settle(&mut w);
        w.add_server_history(
            other,
            vec![
                server_line(bob, "Bob Roe", ahead, "first"),
                server_line(bob, "Bob Roe", ahead + 1, "second"),
            ],
        );
        settle(&mut w);
        let s = w.social.ims.iter().find(|s| s.other == other).unwrap();
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.trim(), l.origin)).collect();
        assert_eq!(
            shown,
            [
                ("first", Origin::ServerLog),
                ("second", Origin::ServerLog),
                ("anyone here?", Origin::Live)
            ]
        );
        clean(&w, &root);
    }

    /// #2174: a group chat opened by one message after a silence: a server
    /// history of one line is that message, even when its text or time is
    /// not quite the same. A chat we open ourselves shows it.
    #[test]
    fn a_one_line_history_adds_nothing_to_the_message_that_opened_the_chat() {
        let root = temp();
        let (group, quiet, jane) = (Uuid::from_u128(0x6200), Uuid::from_u128(0x6300), Uuid::from_u128(2));
        let mut w = world(&root, Uuid::from_u128(1));
        join(&mut w, group, "Les Loups");
        join(&mut w, quiet, "Le Calme");
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        let t = 1_790_000_000;
        w.apply(invite(group, jane, "Jane Doe", "hi all", t));
        settle(&mut w);
        w.add_server_history(group, vec![server_line(jane, "Jane Doe", t - 1, "hi all!")]);
        let s = w.social.ims.iter().find(|s| s.other == group).unwrap();
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(shown, [("hi all", Origin::Live)]);
        w.start_group_chat(quiet, false);
        settle(&mut w);
        w.add_server_history(quiet, vec![server_line(jane, "Jane Doe", t - 600, "anyone?")]);
        settle(&mut w);
        let s = w.social.ims.iter().find(|s| s.other == quiet).unwrap();
        let shown: Vec<(&str, Origin)> = s.lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(shown, [("anyone?", Origin::ServerLog)]);
        clean(&w, &root);
    }

    #[test]
    fn a_message_kept_while_offline_says_when_it_was_sent() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        let sent = format::parse_stamp("2026/10/11 09:30").unwrap();
        let mut m = im(jane, "Jane Doe", "see you tomorrow");
        m.offline = true;
        m.timestamp = sent.duration_since(UNIX_EPOCH).unwrap().as_secs() as u32;
        w.on_im(m);
        settle(&mut w);
        let line = &w.social.ims[0].lines[0];
        // "(Saved <date>) " then the text; shown and written as received now
        // (the brackets and the date's order are the language's)
        let saved = line.text.strip_suffix(" see you tomorrow").unwrap_or_default();
        assert!(saved.contains("09:30") && saved.contains("2026"), "{}", line.text);
        assert!(line.time > sent + Duration::from_secs(3600));
        assert_eq!(line.origin, Origin::Live);
        assert_eq!(w.social.ims[0].unread, 1);
        let written = file_texts(&w, "Jane Doe");
        assert_eq!(written, [("Jane Doe".to_owned(), line.text.clone())]);
        // a message that is not from storage has no such prefix
        w.on_im(im(jane, "Jane Doe", "hello"));
        assert_eq!(w.social.ims[0].lines[1].text, "hello");
        clean(&w, &root);
    }

    #[test]
    fn offline_messages_are_asked_for_once_when_the_session_is_ready() {
        use aurora_net::NetCommand;
        let root = temp();
        // the demo's avatar object is the agent's
        let me = crate::demo::DEMO_AGENT;
        let mut w = world(&root, me);
        let asked = |w: &mut World| {
            w.tick_social();
            w.groups
                .take_commands()
                .iter()
                .filter(|c| matches!(c, NetCommand::RequestOfflineMessages))
                .count()
        };
        // not before the arrival, the capabilities, the block list and our
        // avatar
        assert_eq!(asked(&mut w), 0);
        w.movement_complete = true;
        assert_eq!(asked(&mut w), 0);
        let handle = 0x0003_E800_0003_E800;
        w.main_region = Some(handle);
        w.apply(aurora_net::NetEvent::Capabilities {
            handle,
            caps: Arc::new([("ReadOfflineMsgs".to_owned(), "x".to_owned())].into_iter().collect()),
        });
        assert_eq!(asked(&mut w), 0);
        w.on_mute_list(aurora_net::MuteListSource::UseCache);
        assert!(w.mutes.is_loaded());
        assert_eq!(asked(&mut w), 0);
        w.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![crate::demo::action_avatar(false)],
        });
        assert!(w.objects.index_of_uuid(&me).is_some());
        // once, and never again in this session
        assert_eq!(asked(&mut w), 1);
        assert_eq!(asked(&mut w), 0);
        // the capability failed: the legacy message is asked for
        w.apply(aurora_net::NetEvent::OfflineMessagesFailed);
        assert!(
            w.groups
                .take_commands()
                .iter()
                .any(|c| matches!(c, NetCommand::RequestOfflineMessagesLegacy))
        );
        clean(&w, &root);
    }

    /// An empty block list comes back as the "emptymutelist" generic
    /// message: offline messages are asked for at once, not after the
    /// request's 30 s timeout.
    #[test]
    fn offline_messages_follow_an_empty_block_list_at_once() {
        use aurora_net::NetCommand;
        let root = temp();
        let me = crate::demo::DEMO_AGENT;
        let mut w = world(&root, me);
        let asked = |w: &mut World| {
            w.tick_social();
            w.groups
                .take_commands()
                .iter()
                .filter(|c| matches!(c, NetCommand::RequestOfflineMessages))
                .count()
        };
        w.movement_complete = true;
        let handle = 0x0003_E800_0003_E800;
        w.main_region = Some(handle);
        w.apply(aurora_net::NetEvent::Capabilities {
            handle,
            caps: Arc::new([("ReadOfflineMsgs".to_owned(), "x".to_owned())].into_iter().collect()),
        });
        w.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![crate::demo::action_avatar(false)],
        });
        assert_eq!(asked(&mut w), 0);
        assert!(matches!(w.mutes.state, crate::world::mutes::LoadState::Requested(_)));
        w.apply(aurora_net::NetEvent::MuteList(aurora_net::MuteListSource::ServerEmpty));
        assert_eq!(w.mutes.state, crate::world::mutes::LoadState::Loaded);
        assert_eq!(asked(&mut w), 1);
        clean(&w, &root);
    }

    /// #1198: a payment we made comes back with the conversation's history,
    /// as one we received does.
    #[test]
    fn payments_both_ways_come_back_with_the_history() {
        let root = temp();
        let me = Uuid::from_u128(1);
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, me);
        w.social.names.insert(jane, "Jane Doe".into());
        w.social.session_mut(jane);
        settle(&mut w);
        let gift = |n: u128, source, dest, amount, item: &str| aurora_net::NetEvent::MoneyTransaction {
            id: Uuid::from_u128(n),
            success: true,
            kind: 5001,
            source,
            source_group: false,
            dest,
            dest_group: false,
            amount,
            item: item.into(),
            description: String::new(),
        };
        w.payment(&gift(10, jane, me, 75, "Thanks"));
        w.payment(&gift(11, me, jane, 300, "Rent"));
        settle(&mut w);
        w.leave_session(jane);
        w.social.session_mut(jane);
        settle(&mut w);
        settle(&mut w);
        let history: Vec<&str> = w.social.ims[0]
            .lines
            .iter()
            .filter(|l| l.origin == Origin::Log)
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(history.len(), 2, "{history:?}");
        assert!(history[0].contains("75") && history[0].ends_with("Thanks"), "{history:?}");
        assert!(history[1].contains("300") && history[1].ends_with("Rent"), "{history:?}");
        clean(&w, &root);
    }

    #[test]
    fn a_conversation_we_open_shows_its_history_before_any_line() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        w.social.names.insert(jane, "Jane Doe".into());
        w.chat_log.append(
            "Jane Doe",
            format::parse_stamp("2026/10/11 09:30").unwrap(),
            "Jane Doe",
            "yesterday",
        );
        assert!(w.chat_log.flush(WAIT));
        // opened from the contacts: no line yet
        w.social.session_mut(jane);
        settle(&mut w);
        settle(&mut w);
        let shown: Vec<(&str, Origin)> = w.social.ims[0].lines.iter().map(|l| (l.text.as_str(), l.origin)).collect();
        assert_eq!(shown, [("yesterday", Origin::Log)]);
        assert_eq!(w.social.ims[0].unread, 0);
        // the transcript source the History window opens for it, and for the
        // nearby chat / a resident never talked to (resolved asynchronously)
        let (title, source) = w.transcript_of(Some(jane));
        assert_eq!(title, "Jane Doe");
        let jane_t = chat_log::transcript::Transcript::open_source(source.unwrap()).unwrap();
        assert!(matches!(
            jane_t.replies.recv_timeout(WAIT).unwrap(),
            chat_log::transcript::Reply::Indexed(Some(idx)) if idx.messages == 1
        ));
        let nearby_t = chat_log::transcript::Transcript::open_source(w.transcript_of(None).1.unwrap()).unwrap();
        assert!(matches!(
            nearby_t.replies.recv_timeout(WAIT).unwrap(),
            chat_log::transcript::Reply::Indexed(None)
        ));
        w.social.names.insert(Uuid::from_u128(3), "Bob Roe".into());
        let bob_t = chat_log::transcript::Transcript::open_source(w.transcript_of(Some(Uuid::from_u128(3))).1.unwrap()).unwrap();
        assert!(matches!(
            bob_t.replies.recv_timeout(WAIT).unwrap(),
            chat_log::transcript::Reply::Indexed(None)
        ));
        clean(&w, &root);
    }

    /// A sale to us writes its line to the payer's transcript, as the
    /// PaymentReceived notice's `log_to_im` does; a muted payer and a group
    /// write nothing there.
    #[test]
    fn a_sale_writes_its_line_to_the_payer_s_transcript_but_not_a_muted_one_or_a_group() {
        let agent = Uuid::from_u128(1);
        let jane = Uuid::from_u128(2);
        let sale = |id: u128, source_group: bool| aurora_net::NetEvent::MoneyTransaction {
            id: Uuid::from_u128(id),
            success: true,
            kind: 5000, // TRANS_OBJECT_SALE
            source: jane,
            source_group,
            dest: agent,
            dest_group: false,
            amount: 100,
            item: "Steel helmet".into(),
            // the server's sentence: without one, nothing is displayed
            description: "jane Resident paid you L$100.".into(),
        };
        let lines = |w: &World| w.chat_log.file_of("jane").map(|_| file_texts(w, "jane")).unwrap_or_default();
        for case in ["sale", "muted", "group"] {
            let root = temp();
            let mut w = world(&root, agent);
            w.payments.notify_direct = true;
            w.payments.notify_received = true;
            w.social.names.insert(jane, "jane Resident".into());
            if case == "muted" {
                w.mutes.reset(agent);
                w.block(jane, "jane Resident", crate::world::mutes::MuteType::Agent)
                    .expect("blocked");
            }
            w.payment(&sale(70, case == "group"));
            settle(&mut w);
            settle(&mut w);
            let written = lines(&w);
            if case == "sale" {
                assert_eq!(written.len(), 1, "{case}: {written:?}");
                assert!(
                    written[0].1.contains("100") && written[0].1.contains("Steel helmet"),
                    "{case}: {written:?}"
                );
            } else {
                assert!(written.is_empty(), "{case}: {written:?}");
            }
            clean(&w, &root);
        }
    }

    #[test]
    fn lines_wait_for_the_name_of_their_file() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        // we write first, to someone whose name is not known yet
        w.own_im(jane, "hello?");
        settle(&mut w);
        assert_eq!(w.social.ims[0].log.stem(), None);
        w.social.names.insert(jane, "jane Resident".into());
        settle(&mut w);
        assert_eq!(w.social.ims[0].log.stem(), Some("jane"));
        settle(&mut w);
        assert_eq!(file_texts(&w, "jane").len(), 1);
        // read after the line was written? no: the history was asked first
        assert!(w.social.ims[0].lines.iter().all(|l| l.origin == Origin::Live));
        clean(&w, &root);
    }

    #[test]
    fn history_lines_name_their_sender_when_it_is_known() {
        let root = temp();
        let (me, jane, bob) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut w = world(&root, me);
        w.social.avatar_names.on_legacy(bob, "Bob", "Smith");
        let entry = |from: &str, text: &str| Entry {
            stamp: String::new(),
            time: None,
            from: from.into(),
            text: text.into(),
        };
        let entries = || {
            vec![
                entry("Bob (bob.smith)", "from Bob"),
                entry("Alice Liddell", "from someone not cached"),
                entry(chat_log::format::SYSTEM_FROM, "a notice"),
            ]
        };
        // a group or the nearby chat: the cached name only, and every line
        // keeps the file's names (Bob's cached one included)
        let lines = w.history_lines(entries(), false, false, None);
        let sources: Vec<Uuid> = lines.iter().map(|l| l.source).collect();
        assert_eq!(sources, [bob, Uuid::nil(), Uuid::nil()]);
        assert!(lines.iter().all(|l| !l.private_history));
        // a private conversation: its other resident when the name is
        // unknown, and its names looked up when drawn
        let lines = w.history_lines(entries(), false, false, Some(jane));
        let sources: Vec<Uuid> = lines.iter().map(|l| l.source).collect();
        assert_eq!(sources, [bob, jane, Uuid::nil()]);
        assert!(lines.iter().all(|l| l.private_history));
        clean(&w, &root);
    }

    /// A group's history line whose sender's name was not cached when it
    /// loaded finds its sender once the name arrives, for their picture and
    /// their profile, and keeps the name the file gives (#6539).
    #[test]
    fn group_history_lines_find_their_sender_when_the_name_arrives() {
        let root = temp();
        let (me, bob, group) = (Uuid::from_u128(1), Uuid::from_u128(3), Uuid::from_u128(0x6A0));
        let mut w = world(&root, me);
        let entry = |from: &str, text: &str| Entry {
            stamp: String::new(),
            time: None,
            from: from.into(),
            text: text.into(),
        };
        let entries = vec![
            entry("Bob (bob.smith)", "from Bob"),
            entry("Alice Liddell", "from someone never cached"),
            entry("Bob (bob.smith)", "Bob again"),
            entry(chat_log::format::SYSTEM_FROM, "a notice"),
        ];
        let lines = w.history_lines(entries, false, false, None);
        assert!(lines.iter().all(|l| l.source.is_nil()));
        w.social.session_mut(group).lines.extend(lines.iter().cloned());
        let nearby = w.history_lines(vec![entry("Bob Smith", "nearby")], true, false, None);
        w.chat.extend(nearby);
        let revision = |w: &World| w.social.ims.iter().find(|s| s.other == group).unwrap().clock.revision;
        let sources = |w: &World| -> Vec<Uuid> {
            w.social
                .ims
                .iter()
                .find(|s| s.other == group)
                .unwrap()
                .lines
                .iter()
                .map(|l| l.source)
                .collect()
        };
        // a name that is not Bob's arrives: nothing changes, not even the
        // lines' revision
        let alice = Uuid::from_u128(4);
        w.social.avatar_names.on_legacy(alice, "Alice", "Other");
        let before = revision(&w);
        w.resolve_history_senders(&[alice]);
        assert_eq!(sources(&w), [Uuid::nil(); 4]);
        assert_eq!(revision(&w), before);
        // Bob's arrives: both his lines, in the group and in the nearby chat
        w.social.avatar_names.on_legacy(bob, "Bob", "Smith");
        w.resolve_history_senders(&[bob]);
        assert_eq!(sources(&w), [bob, Uuid::nil(), bob, Uuid::nil()]);
        assert_ne!(revision(&w), before);
        assert_eq!(w.chat.back().unwrap().source, bob);
        // the name shown stays the file's
        let s = w.social.ims.iter().find(|s| s.other == group).unwrap();
        let shown: Vec<String> = s.lines.iter().map(|l| crate::ui::chat::sender_name(&w, "Me", l)).collect();
        assert_eq!(shown, ["Bob (bob.smith)", "Alice Liddell", "Bob (bob.smith)", ""]);
        // a live line and one of ours are never touched
        let mut live = lines[1].clone();
        live.origin = Origin::Live;
        let mut own = lines[1].clone();
        own.kind = ChatKind::OWN;
        w.social.avatar_names.on_legacy(Uuid::from_u128(5), "Alice", "Liddell");
        let mut others = [live, own];
        assert_eq!(resolve_log_senders(&w.social.avatar_names, None, others.iter_mut()), 0);
        assert!(others.iter().all(|l| l.source.is_nil()));
        // looked up in the whole cache (the History window): Alice now
        let mut page = lines;
        assert_eq!(resolve_log_senders(&w.social.avatar_names, None, page.iter_mut()), 3);
        let page: Vec<Uuid> = page.iter().map(|l| l.source).collect();
        assert_eq!(page, [bob, Uuid::from_u128(5), bob, Uuid::nil()]);
        clean(&w, &root);
    }

    /// Every reply that caches a name gives the history lines their sender:
    /// the legacy name, the People API's and a display name change (#6539).
    #[test]
    fn every_name_reply_resolves_the_history_senders() {
        let (me, bob, group) = (Uuid::from_u128(1), Uuid::from_u128(3), Uuid::from_u128(0x6A0));
        let data = || aurora_net::AvatarNameData {
            id: bob,
            username: "bob.smith".into(),
            display_name: "Bobby".into(),
            legacy_first: "Bob".into(),
            legacy_last: "Smith".into(),
            ..Default::default()
        };
        let replies = [
            aurora_net::NetEvent::Names(vec![(bob, "Bob".into(), "Smith".into())]),
            aurora_net::NetEvent::DisplayNames {
                names: vec![data()],
                bad_ids: Vec::new(),
                max_age: None,
            },
            aurora_net::NetEvent::DisplayNameUpdate {
                name: data(),
                old_display_name: "Bob".into(),
            },
        ];
        for reply in replies {
            let root = temp();
            let mut w = world(&root, me);
            let entry = Entry {
                stamp: String::new(),
                time: None,
                from: "Bob (bob.smith)".into(),
                text: "from Bob".into(),
            };
            let lines = w.history_lines(vec![entry], false, false, None);
            w.social.session_mut(group).lines.extend(lines);
            let what = format!("{reply:?}");
            w.apply(reply);
            let s = w.social.ims.iter().find(|s| s.other == group).unwrap();
            assert_eq!(s.lines[0].source, bob, "{what}");
            clean(&w, &root);
        }
    }

    /// A private conversation's line whose name is not recognised takes the
    /// other resident for its picture and its profile, never for its name:
    /// one we wrote under an earlier account name keeps it, whether the
    /// other resident's name was cached when the history loaded or later.
    #[test]
    fn a_private_history_line_under_another_name_keeps_it() {
        let root = temp();
        let (me, near) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut w = world(&root, me);
        let entry = |from: &str| Entry {
            stamp: String::new(),
            time: None,
            from: from.into(),
            text: "hello".into(),
        };
        // theirs, then one of ours from before an account rename
        let entries = || vec![entry("Near Tester"), entry("Myold Name")];
        let senders =
            |w: &World, lines: &[ChatLine]| -> Vec<String> { lines.iter().map(|l| crate::ui::chat::sender_name(w, "Me", l)).collect() };
        let nova = aurora_net::AvatarNameData {
            id: near,
            username: "near.tester".into(),
            display_name: "Nova".into(),
            legacy_first: "Near".into(),
            legacy_last: "Tester".into(),
            ..Default::default()
        };
        // their name not cached yet when the history loads: both lines fall
        // to them, and show the file's names
        let late = w.history_lines(entries(), false, false, Some(near));
        let sources: Vec<Uuid> = late.iter().map(|l| l.source).collect();
        assert_eq!(sources, [near, near]);
        assert_eq!(senders(&w, &late), ["Near Tester", "Myold Name"]);
        // their name arrives: their line resolves, ours keeps its name
        w.social.avatar_names.on_display_names(std::slice::from_ref(&nova), &[], Some(3600));
        assert_eq!(senders(&w, &late), ["Nova", "Myold Name"]);
        // cached when it loads: the same
        let lines = w.history_lines(entries(), false, false, Some(near));
        let sources: Vec<Uuid> = lines.iter().map(|l| l.source).collect();
        assert_eq!(sources, [near, near]);
        assert_eq!(senders(&w, &lines), ["Nova", "Myold Name"]);
        // their name written in another form is still theirs, and follows
        // the name options as the live lines do
        let forms = || vec![entry("Nova (near.tester)"), entry("near tester")];
        let lines = w.history_lines(forms(), false, false, Some(near));
        assert_eq!(senders(&w, &lines), ["Nova", "Nova"]);
        w.social.avatar_names.options.use_display_names = false;
        assert_eq!(senders(&w, &lines), ["Near Tester", "Near Tester"]);
        assert_eq!(senders(&w, &late), ["Near Tester", "Myold Name"]);
        clean(&w, &root);
    }

    #[test]
    fn our_history_lines_stay_ours_under_another_name_form() {
        let root = temp();
        let (me, jane, bob) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut w = world(&root, me);
        w.social.avatar_names.on_legacy(bob, "Bob", "Smith");
        let entry = |from: &str| Entry {
            stamp: String::new(),
            time: None,
            from: from.into(),
            text: "hi".into(),
        };
        let entries = || {
            vec![
                // an older display name, the Legacy Viewer's lower-case user
                // name, the "first.last" and the plain legacy forms
                entry("Older Name (nova)"),
                entry("Some Name (Nova Resident)"),
                entry("Some Name (nova.resident)"),
                entry("nova resident"),
                entry("Jane Doe (jane.doe)"),
                entry("Bob (bob.smith)"),
            ]
        };
        let kinds = |w: &World| -> Vec<(bool, Uuid)> {
            w.history_lines(entries(), false, false, Some(jane))
                .iter()
                .map(|l| (l.kind.is_own(), l.source))
                .collect()
        };
        let ours = (true, Uuid::nil());
        let expected = [ours, ours, ours, ours, (false, jane), (false, bob)];
        // our own name not cached yet: the login's legacy name tells
        w.login = Some(Arc::new(aurora_net::LoginResponse {
            agent_id: me,
            session_id: Uuid::nil(),
            secure_session_id: Uuid::nil(),
            first_name: "Nova".into(),
            last_name: "Resident".into(),
            sim_ip: std::net::Ipv4Addr::LOCALHOST,
            sim_port: 0,
            circuit_code: 0,
            region_x: 0,
            region_y: 0,
            region_size_x: 256,
            region_size_y: 256,
            seed_capability: String::new(),
            look_at: glam::Vec3::X,
            message: String::new(),
            agent_appearance_service: String::new(),
            inventory_root: Uuid::nil(),
            mfa_hash: None,
            raw: aurora_llsd::Llsd::Undef,
        }));
        assert_eq!(kinds(&w), expected);
        // no login, our name cached: its id tells (findIdByName)
        w.login = None;
        w.social.avatar_names.on_legacy(me, "Nova", "Resident");
        assert_eq!(kinds(&w), expected);
        // neither: the lines are the other resident's, as before
        w.social.avatar_names = Default::default();
        assert!(kinds(&w).iter().all(|(own, _)| !own));
        clean(&w, &root);
    }

    #[test]
    fn a_conversation_is_bounded() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        w.chat_log.cfg.log_im = false;
        w.social.names.insert(jane, "Jane Doe".into());
        for i in 0..MAX_CHAT + 50 {
            w.own_im(jane, &format!("line {i}"));
        }
        let s = &w.social.ims[0];
        assert_eq!(s.lines.len(), MAX_CHAT);
        assert_eq!(s.lines[0].text, "line 50");
        clean(&w, &root);
    }

    #[test]
    fn a_teleport_offer_is_noted_with_the_avatar_not_in_the_nearby_chat() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let bob = Uuid::from_u128(3);
        let mut w = world(&root, Uuid::from_u128(1));
        // the notice names the avatar where the language puts the name
        let offer = |id: Uuid| {
            aurora_i18n::tr!(
                "common-teleport-offer-sent",
                name = format!("secondlife:///app/agent/{id}/completename")
            )
        };
        // a conversation with Jane is open: the notice goes in it, not unread
        w.on_im(im(jane, "Jane Doe", "hello"));
        let unread = w.social.ims[0].unread;
        w.teleport_offer_sent(jane);
        let s = &w.social.ims[0];
        let notice = s.lines.back().unwrap();
        assert!(notice.kind == ChatKind::System);
        assert!(notice.text.ends_with(&offer(jane)), "{}", notice.text);
        assert_eq!(s.unread, unread);
        // none with Bob: none opens, the notice is only in his transcript
        w.social.names.insert(bob, "Bob Builder".into());
        w.teleport_offer_sent(bob);
        assert_eq!(w.social.ims.len(), 1);
        assert!(w.chat.is_empty());
        settle(&mut w);
        let bob_file = file_texts(&w, "Bob Builder");
        assert_eq!(bob_file.len(), 1);
        assert_eq!(bob_file[0].0, format::SYSTEM_FROM);
        assert!(bob_file[0].1.ends_with(&offer(bob)), "{}", bob_file[0].1);
        assert_eq!(file_texts(&w, "Jane Doe").len(), 2);
        clean(&w, &root);
    }

    /// "Share" says where to drop: on screen only, once, and what was unread
    /// above it still is.
    #[test]
    fn a_hint_stays_out_of_the_transcript_and_is_not_repeated() {
        let root = temp();
        let jane = Uuid::from_u128(2);
        let mut w = world(&root, Uuid::from_u128(1));
        w.on_im(im(jane, "Jane Doe", "hello"));
        let lines = w.social.ims[0].lines.len();
        w.conversation_hint(jane, "drag here");
        w.conversation_hint(jane, "drag here");
        let s = &w.social.ims[0];
        assert_eq!(s.lines.len(), lines + 1);
        assert!(s.lines.back().unwrap().kind == ChatKind::System);
        assert_eq!(s.lines.back().unwrap().text, "drag here");
        // counted back from the end, the first unread line is hers
        assert_eq!(s.lines[s.lines.len() - s.unread].text, "hello");
        settle(&mut w);
        assert!(file_texts(&w, "Jane Doe").iter().all(|(_, text)| !text.contains("drag here")));
        // said again once something else came in between
        w.on_im(im(jane, "Jane Doe", "what is it?"));
        w.conversation_hint(jane, "drag here");
        assert_eq!(w.social.ims[0].lines.len(), lines + 3);
        // a conversation that was read stays read
        w.on_im(im(jane, "Jane Doe", "thanks"));
        w.social.session_mut(jane).unread = 0;
        w.conversation_hint(jane, "drag here");
        assert_eq!(w.social.ims[0].unread, 0);
        clean(&w, &root);
    }

    #[test]
    fn a_teleport_offer_carries_where_we_stand_to_every_invitee() {
        let root = temp();
        let (jane, bob) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let mut w = world(&root, Uuid::from_u128(1));
        w.agent.position = glam::Vec3::new(128.4, 64.6, 22.0);
        w.on_im(im(jane, "Jane Doe", "hello"));
        let cmd = w.offer_teleport(vec![jane, bob], "Join me");
        // send_lures: the invitation, then the SLURL of our position
        let aurora_net::NetCommand::OfferTeleport { to, message } = cmd else {
            panic!("not a teleport offer: {cmd:?}");
        };
        assert_eq!(to, [jane, bob]);
        let (text, slurl) = message.split_once("\r\n").unwrap();
        assert_eq!(text, "Join me");
        assert!(slurl.starts_with("http://maps.secondlife.com/secondlife/"), "{slurl}");
        assert!(slurl.ends_with("/128/65/22"), "{slurl}");
        // the notice of each invitee: in Jane's conversation, none opened for Bob
        assert!(w.social.ims[0].lines.back().unwrap().kind == ChatKind::System);
        assert_eq!(w.social.ims.len(), 1);
        clean(&w, &root);
    }

    #[test]
    fn the_conversation_log_names_a_private_conversation_under_shownames() {
        use aurora_net::{ChatMessage, ChatSourceType, ChatType};
        let root = temp();
        let me = Uuid::from_u128(0x5E1F);
        let jane = Uuid::from_u128(0x1A4E);
        let group = Uuid::from_u128(0x6A00);
        let mut w = world(&root, me);
        let entry = |kind, participant, name: &str| Conversation {
            time: 100,
            kind,
            name: name.into(),
            history_file: name.into(),
            session: Uuid::from_u128(77),
            participant,
            offline: false,
        };
        let private = entry(Kind::Private, jane, "Jane Doe");
        let own = entry(Kind::Private, me, "Me Resident");
        let chat = entry(Kind::Group, group, "Some Group");
        // RLVa off: the real names
        assert_eq!(w.conversation_display_name(&private), "Jane Doe");
        w.rlva.configure(true);
        let restrict = ChatMessage {
            from_name: "RLVa test object".to_owned(),
            source_id: Uuid::from_u128(1),
            owner_id: Uuid::from_u128(2),
            source_type: ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            position: glam::Vec3::ZERO,
            message: "@shownames=n".to_owned(),
            region: None,
        };
        assert!(w.rlva.receive(&restrict));
        // LLConversationLogList has no `@shownames` test
        assert_eq!(w.conversation_display_name(&private), "Jane Doe");
        assert_eq!(w.conversation_display_name(&chat), "Some Group");
        assert_eq!(w.conversation_display_name(&own), "Me Resident");
        clean(&w, &root);
    }

    #[test]
    fn shared_conversation_log_opens_both_legacy_and_username_transcripts_before_name_cache() {
        let root = temp();
        let legacy_root = root.join("firestorm");
        let legacy_dir = legacy_root.join("jane_doe");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        // Write Legacy-named file first and two Username-named files after so `open.scheme` is deterministically Username.
        std::fs::write(
            legacy_dir.join("Alice Resident.txt"),
            "[2026/10/12 10:05]  Alice Resident: hi from alice\r\n",
        )
        .unwrap();
        std::fs::write(legacy_dir.join("bob_smith.txt"), "[2026/10/12 10:00]  Bob Smith: hi from bob\r\n").unwrap();
        std::fs::write(
            legacy_dir.join("dave_jones.txt"),
            "[2026/10/12 10:02]  Dave Jones: hi from dave\r\n",
        )
        .unwrap();

        let me = Uuid::from_u128(0x5E1F);
        let bob = Uuid::from_u128(0xB0B);
        let alice = Uuid::from_u128(0xA11C);
        let carol = Uuid::from_u128(0xCA40);

        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        w.chat_log = chat_log::ChatLog::in_folder(legacy_root);
        // nothing of the session may be saved, here or there
        w.chat_log.set_default_folder(root.join("aurora"));
        w.chat_log.set_grid("agni".into());
        w.chat_log.set_sharing(true);
        w.agent_id = me;
        w.chat_log.login_named(me, Some(("Jane", "Doe")));
        assert!(w.chat_log.settle(WAIT));
        assert!(w.chat_log.shared());

        // Neither peer is in `social.names` yet, and `conversation.log` may store either casing.
        let bob_entry = Conversation {
            time: 100,
            kind: Kind::Private,
            name: "Bob Smith".into(),
            history_file: "Bob Smith".into(),
            session: conversations::private_session(me, bob),
            participant: bob,
            offline: false,
        };
        let alice_entry = Conversation {
            time: 101,
            kind: Kind::Private,
            name: "Alice Resident".into(),
            history_file: "alice_resident".into(),
            session: conversations::private_session(me, alice),
            participant: alice,
            offline: false,
        };

        let (bob_title, bob_src) = w.logged_transcript_source(&bob_entry);
        assert_eq!(bob_title, "Bob Smith");
        assert!(matches!(
            bob_src,
            Some(chat_log::HistorySource::Conversation {
                peer: Some(p),
                shared: true,
                ..
            }) if p == bob
        ));
        assert_eq!(
            located(&mut w, &bob_entry),
            ("Bob Smith".into(), Some(legacy_dir.join("bob_smith.txt")))
        );
        assert_eq!(
            located(&mut w, &alice_entry),
            ("Alice Resident".into(), Some(legacy_dir.join("Alice Resident.txt")))
        );

        // New 1:1 IMs written while shared in Username scheme record the Username history_file
        // (dropping `Resident` to `carol`, and snake-casing two-word names to `dan_meyer`).
        w.on_im(im(carol, "Carol Resident", "new message"));
        let dan = Uuid::from_u128(0xDA41);
        w.on_im(im(dan, "Dan Meyer", "hello dan"));
        settle(&mut w);
        let carol_entry = w
            .chat_log
            .conversations
            .list
            .iter()
            .find(|c| c.participant == carol)
            .expect("carol logged")
            .clone();
        assert_eq!(carol_entry.history_file, "carol");
        assert_eq!(
            located(&mut w, &carol_entry),
            ("Carol Resident".into(), Some(legacy_dir.join("carol.txt")))
        );
        let dan_entry = w
            .chat_log
            .conversations
            .list
            .iter()
            .find(|c| c.participant == dan)
            .expect("dan logged")
            .clone();
        assert_eq!(dan_entry.history_file, "dan_meyer");
        assert_eq!(
            located(&mut w, &dan_entry),
            ("Dan Meyer".into(), Some(legacy_dir.join("dan_meyer.txt")))
        );
        // the Legacy Viewer's folder gets no conversation log, and the
        // session's entries are not saved elsewhere either
        w.chat_log.logout();
        assert!(w.chat_log.flush(WAIT));
        assert!(!legacy_dir.join(conversations::FILE).exists());
        assert!(!root.join("aurora").exists());
        clean(&w, &root);
    }
}
