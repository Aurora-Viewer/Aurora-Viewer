// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/exogroupmutelist.cpp
//     Copyright (C) 2012 Katharine Berry
//     originally LGPL 2.1 only
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//     with changes by Alexie Birman (patch, rez under land group)
//   newview/fsfavoritegroups.cpp, newview/fsfavoritegroups.h
//     Copyright (C) 2025, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, pinned favorite groups)
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h, newview/llagent.cpp,
//   newview/llagent.h, newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgrouplist.cpp, newview/llgrouplist.h,
//   newview/llimprocessing.cpp, newview/llimview.cpp,
//   llmessage/llinstantmessage.h, newview/llnotificationgrouphandler.cpp,
//   newview/llnotificationhandlerutil.cpp, newview/llspeakers.cpp,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/lltoolplacer.cpp, newview/lltoolplacer.h, llui/lltrans.cpp,
//   llui/lltrans.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, group invitations, mute
//     list wait, group chats spared; patch, mute all groups), PanteraPolnocy
//     (FS:PP, ad-hoc chats ignored, notice text, group IM sound; keyword
//     alerts after a patch by Manami Hokkigai), Beq Janus (FS:Beq, ad-hoc
//     inviter named), Cinder Roxley (FS:CR, conversations on offline IMs),
//     Kadah Coba (FS:KC, group notices to the IM log), Kitty Barnett
//     (SL:KB, group chat snooze; RLVa:KB, IM checks) and Sei Lisa (patch
//     provided, FIRE-16091 snooze timed from the button)
//   newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Groups and multi-agent chat sessions (group chat, ad-hoc conferences),
//! after Firestorm's LLIMMgr / LLIMModel (llimview.cpp, llimprocessing.cpp)
//! and exoGroupMuteList (originally LGPL 2.1):
//! - the group list comes from AgentGroupDataUpdate;
//! - someone else's first message arrives as a ChatterBoxInvitation, which
//!   we accept through ChatSessionRequest ("accept invitation"); the next
//!   ones are ImprovedInstantMessage IM_SESSION_SEND;
//! - opening a group chat ourselves sends IM_SESSION_GROUP_START (session id
//!   = group id), answered by ChatterBoxSessionStartReply, then the recent
//!   messages are fetched ("fetch history", FetchGroupChatHistory);
//! - closing sends IM_SESSION_LEAVE; a blocked group chat is left at once;
//! - snoozing a group chat closes it without leaving: its messages are
//!   dropped until the snooze ends, then the next one opens it again
//!   (LLIMMgr::leaveSession with CLOSE_SNOOZE, checkSnoozeExpiration,
//!   restoreSnoozedSession).
//!
//! The lines live in `social.ims` like 1:1 conversations (keyed by session
//! id); this module keeps what is specific to multi-agent sessions.

use super::social::ImSession;
use super::{ChatKind, ChatLine, Origin, World};
use aurora_net::{GroupMembership, NetCommand, NetEvent, SessionAgent, SessionMethod};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// Pinned groups of the account (FSFavoriteGroups, a per-account setting in
/// Firestorm).
pub const FAVORITE_GROUPS_FILE: &str = "favorite_groups.xml";

/// IM dialogs of chat sessions (llinstantmessage.h).
pub mod dialog {
    pub const SESSION_INVITE: u8 = 13;
    pub const SESSION_GROUP_START: u8 = 15;
    pub const SESSION_SEND: u8 = 17;
    pub const SESSION_LEAVE: u8 = 18;
}

#[derive(Debug, Clone, Default)]
pub struct SessionInfo {
    pub name: String,
    /// Group chat (session id = group id); else an ad-hoc conference.
    pub group: bool,
    pub participants: BTreeSet<Uuid>,
    /// A local conference request named these residents; a partial initial
    /// roster cannot establish that it is safe to send without checking them.
    pub(super) unconfirmed_invitees: BTreeSet<Uuid>,
    /// Those who were in it and left (a conference's offline members).
    pub left: BTreeSet<Uuid>,
    pub moderators: HashSet<Uuid>,
    /// Our text muted by a moderator.
    pub text_muted: bool,
    /// The server confirmed the session (start reply / accepted invitation).
    pub active: bool,
    /// The server closed it (ForceCloseChatterBoxSession).
    pub closed: bool,
    history_fetched: bool,
    /// Our conference failed before it ever received a valid network address.
    pub(super) failed_conference_start: bool,
    /// FSFloaterIM::mQueuedMsgsForInit: messages entered before a local
    /// conference received its permanent address, or before the start reply
    /// of our IM_SESSION_GROUP_START (`joining`). Kept only for this login.
    pub(super) pending_messages: Vec<String>,
    /// We opened it ourselves (IM_SESSION_GROUP_START), no message did.
    pub(super) started_by_us: bool,
    /// When our IM_SESSION_GROUP_START left, until its start reply: the
    /// Second Life viewer's LLIMSession::mSessionInitialized is false and its
    /// LLSessionTimeoutTimer runs (llimview.cpp). Text waits meanwhile.
    pub(super) joining: Option<Instant>,
    /// The server lost one of our messages (a "message" event error with a
    /// generic code): it no longer counts us in the chat, so the next one
    /// joins again first.
    pub(super) rejoin: bool,
    /// Its recent messages by the path they came by, to drop the second
    /// copy of one message (#6319, `session_echo`). They belong to one
    /// session, not to the record: emptied when it ends (`end`), never
    /// filled while it is closed.
    pub(super) echoes: super::session_echo::Echoes,
    /// Our own messages until the server sends them back: what a "message"
    /// event error is about (`sent_copies`).
    pub(super) sent: super::sent_copies::SentCopies,
}

impl SessionInfo {
    /// The session ended (the grid's close, the accepted invitation's 404, a
    /// failed start reply, the group left, a conference whose start request
    /// failed, `calls.rs`) and the record stays for its
    /// conversation. A rejoin with the same id is a new session: none of
    /// this one's messages may be taken for the other copy of its (#6319), nor
    /// wait for a copy that comes in it (`sent_copies`).
    pub(super) fn end(&mut self) {
        self.closed = true;
        self.joining = None;
        self.echoes = Default::default();
        self.sent.give_up();
    }
}

/// SESSION_INITIALIZATION_TIMEOUT (llimview.cpp): how long a group chat we
/// joined waits for its start reply before it is given up.
pub(super) const GROUP_START_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct GroupChats {
    pub groups: Vec<GroupMembership>,
    pub sessions: HashMap<Uuid, SessionInfo>,
    /// Named login conversations shown before the mute reply; not joined yet.
    pub(super) restoring: HashSet<Uuid>,
    /// Group chats that arrived before the mute list (restored once it is
    /// loaded, exoGroupMuteList::addDeferredGroupChat).
    deferred: Vec<Uuid>,
    /// Snoozed group chats and when their snooze ends
    /// (LLIMMgr::mSnoozedSessions).
    snoozed: HashMap<Uuid, Instant>,
    /// FSMuteAllGroups / FSMuteGroupWhenNoticesDisabled (from the settings).
    pub mute_all_groups: bool,
    pub mute_when_notices_off: bool,
    /// The group chat anti-spam switches (from the settings, `group_spam`).
    pub spam: crate::group_spam::SpamFilter,
    /// FSReportBlockToNearbyChat: say in nearby chat when the list changes.
    pub report_blocks: bool,
    /// FSShowJoinedGroupInvitations: show the invitations to a group we are
    /// already in (from the settings).
    pub show_joined_invitations: bool,
    /// FSGroupNoticesToIMLog / FSBetterGroupNoticesToIMLog (from the
    /// settings): the line a group notice writes in its group's chat.
    pub notices_in_chat: NoticesInChat,
    /// Group list asked (AgentDataUpdateRequest).
    requested: bool,
    /// Our active group (AgentDataUpdate; nil = none) and its title.
    pub active: Uuid,
    pub active_title: String,
    /// The active group's name as AgentDataUpdate gave it
    /// (LLAgent::mGroupName), cleared when that group is left.
    pub active_name: String,
    /// The group list (AgentGroupDataUpdate) and the active group
    /// (AgentDataUpdate) arrived this session.
    pub list_received: bool,
    pub active_received: bool,
    /// Pinned groups, listed first (FSFavoriteGroups).
    pub favorites: HashSet<Uuid>,
    favorites_path: Option<PathBuf>,
    /// The name of the group whose CreateGroupRequest waits for its reply:
    /// the new group is listed under it until the list comes back.
    pub creating: Option<String>,
    pub out: Vec<NetCommand>,
}

/// Whether a group notice also writes a line in its group's chat, and what
/// the line holds (LLHandlerUtil::logGroupNoticeToIMGroup,
/// indra/newview/llnotificationhandlerutil.cpp, originally LGPL 2.1). Both
/// on, as the Legacy Viewer's defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoticesInChat {
    /// FSGroupNoticesToIMLog.
    pub on: bool,
    /// FSBetterGroupNoticesToIMLog: "Group Notice Sent by: <sender>" and
    /// the subject before the text.
    pub subjects: bool,
}

impl Default for NoticesInChat {
    fn default() -> Self {
        Self { on: true, subjects: true }
    }
}

/// The text of a group notice's line in its group's chat: "Group Notice
/// Sent by: <sender>", the subject and the text on three lines with
/// `subjects`, else the text alone (the two formats of
/// logGroupNoticeToIMGroup). An empty part leaves no empty line; None when
/// nothing is left to write.
pub fn notice_chat_text(sender: &str, subject: &str, body: &str, subjects: bool) -> Option<String> {
    let body = body.trim_end();
    if !subjects {
        return (!body.trim().is_empty()).then(|| body.to_owned());
    }
    let mut text = aurora_i18n::tr!("world-groups-notice-in-chat", sender = sender.to_string());
    for part in [subject.trim(), body] {
        if !part.trim().is_empty() {
            text.push('\n');
            text.push_str(part);
        }
    }
    Some(text)
}

impl GroupChats {
    pub fn group(&self, id: &Uuid) -> Option<&GroupMembership> {
        self.groups.iter().find(|g| g.id == *id)
    }

    pub fn is_member(&self, id: &Uuid) -> bool {
        self.group(id).is_some()
    }

    /// Snooze a group chat until `until`; a second snooze moves the end.
    fn snooze(&mut self, group: Uuid, until: Instant) {
        self.snoozed.insert(group, until);
    }

    /// LLIMMgr::checkSnoozeExpiration: snoozed, and over at `now`.
    fn snooze_over(&self, group: &Uuid, now: Instant) -> bool {
        self.snoozed.get(group).is_some_and(|until| *until <= now)
    }

    /// The group chat is no longer snoozed (it was opened again).
    fn unsnooze(&mut self, group: &Uuid) -> bool {
        self.snoozed.remove(group).is_some()
    }

    /// Groups sorted like LLGroupComparator: pinned ones first, then by
    /// name.
    pub fn sorted(&self) -> Vec<GroupMembership> {
        let mut v = self.groups.clone();
        v.sort_by_cached_key(|g| (!self.favorites.contains(&g.id), g.name.to_uppercase()));
        v
    }

    /// FSFavoriteGroups::loadFavorites (an LLSD array of group ids).
    pub fn load_favorites(&mut self, path: PathBuf) {
        let file = crate::tolerant::read_list(path.clone());
        self.favorites = match file.bytes.as_deref().map(aurora_llsd::from_xml) {
            Some(Ok(v)) => v.as_array().iter().map(|g| g.as_uuid()).filter(|g| !g.is_nil()).collect(),
            Some(Err(e)) => {
                log::warn!("pinned groups unreadable ({e}): {}", path.display());
                crate::tolerant::backup_bytes(&path, file.bytes.unwrap_or_default());
                Default::default()
            }
            None => Default::default(),
        };
        self.favorites_path = file.save_to;
    }

    /// Pin / unpin a group (FSFavoriteGroups::toggleFavorite), saved at once.
    pub fn toggle_favorite(&mut self, group: Uuid) {
        if !self.favorites.remove(&group) {
            self.favorites.insert(group);
        }
        let Some(path) = &self.favorites_path else {
            return;
        };
        let mut ids: Vec<Uuid> = self.favorites.iter().copied().collect();
        ids.sort();
        let list = aurora_llsd::Llsd::from(ids.into_iter().map(aurora_llsd::Llsd::from).collect::<Vec<_>>());
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(path, aurora_llsd::to_xml(&list)) {
            log::warn!("pinned groups not saved ({e}): {}", path.display());
        }
    }

    pub fn take_commands(&mut self) -> Vec<NetCommand> {
        std::mem::take(&mut self.out)
    }

    /// Receive the notices of a group or not (LLAgent::setUserGroupFlags,
    /// which Firestorm reaches from the group profile): our copy follows at
    /// once, the simulator does not answer. The listing in our profile
    /// travels in the same message and is sent as it is.
    pub fn set_accept_notices(&mut self, group: Uuid, on: bool) {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return;
        };
        g.accept_notices = on;
        self.out.push(NetCommand::SetGroupFlags {
            group,
            accept_notices: on,
            list_in_profile: g.list_in_profile,
        });
    }

    /// List a group in our profile or not: LLGroupListItem::onVisibilityBtnClick
    /// (indra/newview/llgrouplist.cpp, the eye button of the groups list),
    /// which sends LLAgent::setUserGroupFlags with the notices flag as it
    /// is. Our copy follows at once, the simulator does not answer.
    pub fn set_list_in_profile(&mut self, group: Uuid, on: bool) {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return;
        };
        g.list_in_profile = on;
        self.out.push(NetCommand::SetGroupFlags {
            group,
            accept_notices: g.accept_notices,
            list_in_profile: on,
        });
    }

    /// Both flags of LLAgent::setUserGroupFlags at once (the group
    /// profile's "Receive notices" and "Show in my profile").
    pub fn set_flags(&mut self, group: Uuid, accept_notices: bool, list_in_profile: bool) {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return;
        };
        g.accept_notices = accept_notices;
        g.list_in_profile = list_in_profile;
        self.out.push(NetCommand::SetGroupFlags {
            group,
            accept_notices,
            list_in_profile,
        });
    }

    /// LLAgent::setGroupContribution: our copy follows at once, then
    /// SetGroupContribution (the simulator does not answer). False when we
    /// are not in the group.
    pub fn set_contribution(&mut self, group: Uuid, contribution: i32) -> bool {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return false;
        };
        g.contribution = contribution;
        self.out.push(NetCommand::SetGroupContribution { group, contribution });
        true
    }

    fn im(&mut self, to: Uuid, dialog: u8, session: Uuid, message: String) {
        self.out.push(NetCommand::SendImDialog {
            to,
            dialog,
            id: session,
            message,
            bucket: Vec::new(),
        });
    }
}

pub(super) fn line(from: String, text: String, kind: ChatKind, source: Uuid, time: SystemTime) -> ChatLine {
    ChatLine {
        time,
        from,
        text,
        kind,
        source,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    }
}

/// The presentation layout of a groups list given the member groups and a search filter.
///
/// Shared rule across Contacts › Groups, People › Groups (Legacy look),
/// and People › Groups (Aurora look):
/// - "None (no group tag)" stays visible while filtering whenever the resident
///   has at least one group (`count > 0`, like LLGroupList::refresh), so they
///   can always clear their active tag while searching (#2788).
/// - If a filter matches no groups, the "none" row stays visible on top and
///   the empty filter notice shows below it with the typed query.
#[derive(Debug, PartialEq, Eq)]
pub struct GroupListPlan<'a, T> {
    /// Whether to display the "None (no group tag)" entry on top.
    pub show_none: bool,
    /// When a filter is set and matches no groups, contains the query string to display in the notice.
    pub no_match: Option<String>,
    /// The groups matching the filter.
    pub items: Vec<&'a T>,
}

/// Compute the display plan for a groups list against an active filter query.
pub fn plan_group_list<'a, T>(groups: &'a [T], filter: &str, name_of: impl Fn(&T) -> &str) -> GroupListPlan<'a, T> {
    let trimmed = filter.trim();
    let filter_lc = trimmed.to_lowercase();
    let show_none = !groups.is_empty();
    let items: Vec<&'a T> = if filter_lc.is_empty() {
        groups.iter().collect()
    } else {
        groups.iter().filter(|g| name_of(g).to_lowercase().contains(&filter_lc)).collect()
    };
    let no_match = if !groups.is_empty() && !trimmed.is_empty() && items.is_empty() {
        Some(trimmed.to_string())
    } else {
        None
    };
    GroupListPlan {
        show_none,
        no_match,
        items,
    }
}

impl World {
    /// Group used by LLToolPlacer::addObject, LLToolDragAndDrop::dropObject
    /// and cmdline_rezplat: FSCommon::getGroupForRezzing
    /// (indra/newview/fscommon.cpp, originally LGPL 2.1).
    pub fn group_for_rez(&self, under_land: bool) -> Uuid {
        self.parcel
            .as_ref()
            .filter(|_| under_land)
            .map(|p| p.group_id)
            .filter(|id| !id.is_nil() && self.groups.is_member(id))
            .unwrap_or(self.groups.active)
    }

    /// The current count shared by group profiles and search results.
    pub fn group_member_count(&self, id: Uuid) -> Option<i64> {
        self.group_data.member_count(id, self.search.groups.get(&id))
    }

    /// A multi-agent session (group or conference).
    pub fn is_group_session(&self, session: &Uuid) -> bool {
        self.groups.sessions.contains_key(session)
    }

    /// Title of a conversation: group / conference name, else the avatar,
    /// named whatever RLVa's `@shownames` (FSFloaterIM has no test of it).
    pub fn session_title(&self, session: &Uuid) -> String {
        match self.groups.sessions.get(session) {
            Some(s) if !s.name.is_empty() => s.name.clone(),
            Some(_) => aurora_i18n::tr!("world-groups-conference").to_owned(),
            None => self.social.name_in(super::names::NameScope::Roster, session),
        }
    }

    /// The conversation lines of a session (created when missing, without a
    /// name lookup since its id is not an avatar).
    pub(super) fn session_lines(&mut self, session: Uuid) -> &mut ImSession {
        let i = match self.social.ims.iter().position(|s| s.other == session) {
            Some(i) => i,
            None => {
                self.social.ims.push(ImSession::new(session));
                self.social.ims.len() - 1
            }
        };
        &mut self.social.ims[i]
    }

    /// A message in a group chat or conference: its sound follows the
    /// group / conference IM mode (LLIMMgr::addMessage), or the mention's
    /// when `text` mentions us.
    fn session_sound(&mut self, session: Uuid, new_session: bool, text: &str) {
        let group = self.groups.sessions.get(&session).is_some_and(|s| s.group) || self.groups.is_member(&session);
        let mention = crate::ui::chat::mentions(text, &self.agent_id);
        self.im_messages.push(crate::ui_sound::ImMessage {
            kind: if group {
                crate::ui_sound::ImKind::Group
            } else {
                crate::ui_sound::ImKind::Conference
            },
            session,
            new_session,
            mention,
        });
    }

    fn session_push(&mut self, session: Uuid, l: ChatLine, unread: bool) {
        self.conversation_push(session, l, unread);
    }

    /// `Some` when this copy of a message of an open group chat repeats one
    /// that came by the other path moments ago (#6319, `session_echo`); an ad
    /// hoc conference is never matched, as before, nor a session that ended
    /// (`SessionInfo::end`): its late messages are not recorded. The copy is
    /// dropped before its sound, unread count, flash and transcript line,
    /// and raises its keyword alert only when the copy shown raised none
    /// (`Echo::alerted`). `text` is the message as received, before the
    /// OmniFilter replaces it and before the "(Saved …)" prefix; `sender` its
    /// sender's UUID.
    fn session_echo(
        &mut self,
        session: Uuid,
        path: super::session_echo::Path,
        sender: Uuid,
        text: &str,
    ) -> Option<super::session_echo::Echo> {
        let echo = self
            .groups
            .sessions
            .get_mut(&session)
            .filter(|s| s.group && !s.closed)?
            .echoes
            .arrive(path, sender, text, Instant::now())?;
        log::info!(
            "chat session {session}: dropped the {} copy of a message from {sender}, already shown from its {} {} ms earlier",
            path.name(),
            echo.first.name(),
            echo.gap.as_millis()
        );
        Some(echo)
    }

    /// The message `session_echo` just recorded raised a keyword alert.
    fn session_echo_alerted(&mut self, session: Uuid) {
        if let Some(s) = self.groups.sessions.get_mut(&session) {
            s.echoes.alerted();
        }
    }

    pub(super) fn session_system(&mut self, session: Uuid, text: impl Into<String>) {
        self.session_push(
            session,
            line(String::new(), text.into(), ChatKind::System, Uuid::nil(), SystemTime::now()),
            false,
        );
    }

    /// A group notice also told in its group's chat
    /// (LLHandlerUtil::logGroupNoticeToIMGroup, called by
    /// LLGroupHandler::processNotification as the notice's toast shows):
    /// only for one of our groups (gAgent.getGroupData), in the group's
    /// session (its id is the group's) when one is open, without counting
    /// as unread (logToIM restores the counters) and without opening one;
    /// else only in the group's transcript. A blocked or snoozed group chat
    /// has no open session: the line goes to the transcript, as there. A
    /// system line here, where the Legacy Viewer writes it under the
    /// sender's name: it is no message of theirs, and the subjects format
    /// names them.
    pub(super) fn group_notice_to_chat(&mut self, group: Uuid, sender: &str, subject: &str, body: &str) {
        let cfg = self.groups.notices_in_chat;
        if !cfg.on || !self.groups.is_member(&group) {
            return;
        }
        let Some(text) = notice_chat_text(sender, subject, body, cfg.subjects) else {
            return;
        };
        let l = line(String::new(), text, ChatKind::System, Uuid::nil(), SystemTime::now());
        if self.social.has_session(&group) {
            self.session_push(group, l, false);
        } else {
            self.transcript_only(group, &l);
        }
    }

    pub(super) fn info_mut(&mut self, session: Uuid, name: &str) -> &mut SessionInfo {
        let group = self.groups.is_member(&session);
        let group_name = self.groups.group(&session).map(|g| g.name.clone());
        let s = self.groups.sessions.entry(session).or_default();
        s.group |= group;
        if let Some(n) = group_name {
            s.name = n;
        } else if s.name.is_empty() && !name.is_empty() {
            s.name = name.to_owned();
        }
        s
    }

    /// Open (or focus) the chat of one of our groups (LLGroupActions::startIM).
    /// `to_type`: the user opened it, so its field takes the keyboard
    /// (FSFloaterIM::show → setFocus); a call starts the session without it.
    pub fn start_group_chat(&mut self, group: Uuid, to_type: bool) {
        let Some(g) = self.groups.group(&group).cloned() else {
            return;
        };
        if !self.rlva_start_ims(&[group]) {
            return;
        }
        self.groups.restoring.remove(&group);
        self.cancel_saved_im(group);
        if self.mutes.group_chat_muted(&group) {
            // opening it means receiving it again (exoGroupMuteList::remove)
            self.set_group_chat_blocked(group, false);
        }
        self.groups.unsnooze(&group);
        self.focus_conversation(group, to_type);
        // joined, or its start reply still awaited: no second start
        let known = self
            .groups
            .sessions
            .get(&group)
            .is_some_and(|s| (s.active && !s.closed && !s.rejoin) || s.joining.is_some());
        self.info_mut(group, &g.name);
        self.session_lines(group);
        if !known {
            self.send_group_start(group);
            if let Some(s) = self.groups.sessions.get_mut(&group) {
                s.started_by_us = true;
            }
        }
    }

    /// LLIMModel::sendStartSession(IM_SESSION_GROUP_START): the chat's
    /// messages wait for its start reply (`SessionInfo::joining`).
    fn send_group_start(&mut self, group: Uuid) {
        self.groups.im(group, dialog::SESSION_GROUP_START, group, String::new());
        if let Some(s) = self.groups.sessions.get_mut(&group) {
            s.joining = Some(Instant::now());
        }
    }

    /// A message for a group chat the server no longer counts us in: one it
    /// closed, whose start failed or timed out, or that lost our last message
    /// (`SessionInfo::rejoin`). The chat is joined again first, as closing
    /// and reopening it does (the advice of the `generic` error), and the
    /// message waits for the start reply. The Second Life viewer and
    /// Firestorm close such a chat's window instead, or leave it to the user
    /// to reopen; Aurora keeps the conversation open, so it rejoins by
    /// itself rather than sending into a session that no longer has us.
    /// Not for a group we left (nothing to join) nor when RLVa forbids
    /// starting an IM: the message leaves as before, with its warning.
    fn rejoin_group_chat_before_sending(&mut self, session: Uuid) {
        let stale = self
            .groups
            .sessions
            .get(&session)
            .is_some_and(|s| s.group && (s.closed || s.rejoin) && s.joining.is_none());
        if !stale || !self.groups.is_member(&session) || !self.rlva_allows_im("startim", session) {
            return;
        }
        log::info!("group chat {session}: joining again before sending");
        self.send_group_start(session);
    }

    /// Send text to a group / conference session (IM_SESSION_SEND).
    pub fn send_session_im(&mut self, session: Uuid, text: &str) {
        // Sending is an explicit request to open the displayed conversation,
        // just like its call button; do not send into an unjoined preview.
        if self.groups.restoring.contains(&session) {
            self.start_group_chat(session, false);
            if self.groups.restoring.contains(&session) {
                return;
            }
        }
        if self.groups.sessions.get(&session).is_some_and(|s| s.failed_conference_start) {
            self.session_system(session, aurora_i18n::tr!("world-groups-message-not-sent"));
            return;
        }
        // A conference we started and whose start reply has not come yet has
        // no speaker yet in the Legacy Viewer: LLIMModel::LLIMSession starts
        // with an empty LLIMSpeakerMgr (llimview.cpp, llspeakers.cpp) that
        // only sessionInitReplyReceived, agent list updates and arriving
        // chatters fill. FSFloaterIM::sendMsg (fsfloaterim.cpp) checks
        // @sendim against that list for an ad-hoc session, so a line queued
        // before init finds no one to refuse and leaves unchanged.
        let text = if self.calls.conferences.contains_key(&session) {
            text.to_owned()
        } else {
            self.rlva_outgoing_im_text(session, true, text).into_owned()
        };
        self.send_session_text(session, text, false);
    }

    /// A line of a session, its RLVa text already chosen; `decided`: it was
    /// queued before the conference started and leaves as it was decided
    /// then (`rlva_send_as_decided`).
    pub(super) fn send_session_text(&mut self, session: Uuid, text: String, decided: bool) {
        if self.calls.conferences.contains_key(&session) {
            if let Some(info) = self.groups.sessions.get_mut(&session) {
                info.pending_messages.push(text);
            }
            return;
        }
        // FSFloaterIM::sendMsg: a group chat whose start reply has not come
        // yet queues the text (mQueuedMsgsForInit); sessionInitReplyReceived
        // sends it. Sent before, the server answers it with a "message" event
        // error: it does not count us in the chat yet.
        self.rejoin_group_chat_before_sending(session);
        if let Some(info) = self.groups.sessions.get_mut(&session)
            && info.joining.is_some()
        {
            info.pending_messages.push(text);
            return;
        }
        let me = self.own_name();
        // longer than one IM: several in a row (aurora_net::message_split)
        for part in aurora_net::message_split::message_parts(&text) {
            if decided {
                self.rlva_send_as_decided(session, dialog::SESSION_SEND, part);
            }
            self.groups.im(session, dialog::SESSION_SEND, session, part.to_owned());
            if let Some(s) = self.groups.sessions.get_mut(&session) {
                s.sent.sent(part, Instant::now());
            }
        }
        let l = line(me, text, ChatKind::OWN, Uuid::nil(), SystemTime::now());
        self.session_push(session, l, false);
        if let Some(s) = self.groups.sessions.get(&session)
            && s.closed
        {
            self.session_system(
                session,
                aurora_i18n::tr!("world-groups-the-server-closed-this-session-the-message-may-not"),
            );
        }
    }

    /// Close a conversation: a group / conference session is left
    /// (LLIMModel::sendLeaveSession), a 1:1 conversation only leaves the list
    /// (nothing is sent; the next message from that resident opens it again).
    pub fn leave_session(&mut self, session: Uuid) {
        self.calls.conferences.remove(&session);
        self.cancel_saved_im(session);
        self.groups.restoring.remove(&session);
        self.groups.deferred.retain(|id| *id != session);
        if self.groups.sessions.remove(&session).is_some() {
            self.groups.im(session, dialog::SESSION_LEAVE, session, String::new());
        }
        self.groups.unsnooze(&session);
        self.social.ims.retain(|s| s.other != session);
    }

    /// Snooze a group chat for `seconds` (FSFloaterIM::snooze, then
    /// LLIMMgr::leaveSession with CLOSE_SNOOZE): the conversation closes but
    /// the session is not left, so the server keeps sending its messages;
    /// they are dropped until the snooze ends, and the first one after it
    /// opens the conversation again. 0 seconds only closes it until the next
    /// message. False when it is not one of our group chats.
    pub fn snooze_group_chat(&mut self, group: Uuid, seconds: u32) -> bool {
        // LLIMSession::isGroupSessionType: only group chats are snoozed
        if !self.groups.sessions.get(&group).is_some_and(|s| s.group) {
            return false;
        }
        self.cancel_saved_im(group);
        self.groups.restoring.remove(&group);
        self.groups.deferred.retain(|id| *id != group);
        self.groups.sessions.remove(&group);
        self.social.ims.retain(|s| s.other != group);
        self.groups.snooze(group, Instant::now() + Duration::from_secs(seconds.into()));
        log::info!("group chat snoozed for {seconds} s: {group}");
        true
    }

    /// Block / unblock a group's chat (exoGroupMuteList "Group:<id>").
    pub fn set_group_chat_blocked(&mut self, group: Uuid, blocked: bool) {
        use super::mutes::{Mute, MuteType, group_chat_name};
        let name = group_chat_name(&group);
        if blocked {
            // LLGroupActions::endIM first
            if self.groups.sessions.contains_key(&group) {
                self.leave_session(group);
            }
            match self.mutes.add(
                Mute {
                    id: Uuid::nil(),
                    name,
                    kind: MuteType::ByName,
                    flags: 0,
                },
                0,
            ) {
                Ok(cmd) => self.groups.out.push(cmd),
                Err(e) => log::info!("group chat block: {}", e.message()),
            }
        } else if let Some(cmd) = self.mutes.remove(&Uuid::nil(), &name, 0) {
            self.groups.out.push(cmd);
        }
    }

    /// Whether `session`'s chat hides its spam: one of our groups, its
    /// anti-spam on (`group_spam`).
    pub(crate) fn hides_spam(&self, session: Uuid) -> bool {
        self.groups.is_member(&session) && self.groups.spam.active(session)
    }

    /// Whether a message into `session` is spam to hide and keep silent.
    fn group_spam(&self, session: Uuid, text: &str) -> bool {
        self.groups.is_member(&session) && self.groups.spam.blocks(session, text)
    }

    /// Group chat we do not want (Firestorm's group chat mutes).
    fn group_chat_unwanted(&self, session: &Uuid) -> bool {
        let Some(g) = self.groups.group(session) else {
            return false;
        };
        self.mutes.group_chat_muted(session) || self.groups.mute_all_groups || (self.groups.mute_when_notices_off && !g.accept_notices)
    }

    /// Show known membership names immediately. No join, history request or
    /// incoming traffic is allowed until the mute reply validates the chat.
    pub(super) fn prepare_saved_group_chat(&mut self, group: Uuid) {
        if self.groups.sessions.contains_key(&group) && !self.groups.restoring.contains(&group) {
            return;
        }
        if self.group_chat_unwanted(&group) || !self.rlva_allows_im("startim", group) {
            self.discard_restoring_group(group);
            return;
        }
        self.info_mut(group, "");
        self.session_lines(group);
        self.groups.restoring.insert(group);
    }

    pub(super) fn discard_restoring_group(&mut self, group: Uuid) {
        if self.groups.restoring.remove(&group) {
            self.groups.sessions.remove(&group);
            self.social.ims.retain(|s| s.other != group);
        }
    }

    /// Login restoration joins quietly and never unmutes a group or steals focus.
    pub(super) fn restore_saved_group_chat(&mut self, group: Uuid) {
        let restoring = self.groups.restoring.contains(&group);
        if self.groups.sessions.contains_key(&group) && !restoring {
            return;
        }
        if self.group_chat_unwanted(&group) || !self.rlva_allows_im("startim", group) {
            self.discard_restoring_group(group);
            // Retire a resident placeholder from an old untyped save too.
            self.social.ims.retain(|s| s.other != group);
            return;
        }
        self.groups.restoring.remove(&group);
        self.reopen_group_chat(group, "");
        if let Some(info) = self.groups.sessions.get_mut(&group) {
            info.started_by_us = true;
        }
    }

    /// Ask for the group list once we are in world (STATE_INVENTORY_SEND).
    pub(super) fn request_groups_once(&mut self) {
        if !self.groups.requested {
            self.groups.requested = true;
            self.groups.out.push(NetCommand::RequestGroups);
        }
    }

    /// Group chats deferred until the mute list was loaded: open the ones
    /// still wanted (exoGroupMuteList::restoreDeferredGroupChat).
    pub(super) fn restore_deferred_group_chats(&mut self) {
        for group in std::mem::take(&mut self.groups.deferred) {
            if self.group_chat_unwanted(&group) || self.groups.sessions.contains_key(&group) {
                continue;
            }
            let Some(g) = self.groups.group(&group).cloned() else {
                continue;
            };
            log::info!("restoring group chat from {}", g.name);
            self.reopen_group_chat(group, &g.name);
            self.im_messages.push(crate::ui_sound::ImMessage {
                kind: crate::ui_sound::ImKind::Group,
                session: group,
                new_session: true,
                mention: false,
            });
        }
    }

    /// A group chat comes back without its invitation (a deferred or a
    /// snoozed one): its conversation opens and the session is joined again
    /// (LLIMMgr::addSession, LLIMModel::sendStartSession).
    fn reopen_group_chat(&mut self, group: Uuid, name: &str) {
        self.info_mut(group, name);
        self.session_lines(group);
        self.send_group_start(group);
    }

    /// LLSessionTimeoutTimer::tick (llimview.cpp): a group chat whose start
    /// reply has not come after `GROUP_START_TIMEOUT` shows
    /// showSessionStartError's "session_initialization_timed_out_error". Its
    /// queued messages are not sent (the Second Life viewer drops them with
    /// the window); the next message joins again
    /// (`rejoin_group_chat_before_sending`).
    pub(super) fn expire_group_joins(&mut self, now: Instant) {
        let late: Vec<Uuid> = self
            .groups
            .sessions
            .iter()
            .filter(|(_, s)| s.joining.is_some_and(|at| now.saturating_duration_since(at) >= GROUP_START_TIMEOUT))
            .map(|(id, _)| *id)
            .collect();
        for session in late {
            log::warn!("group chat {session}: no start reply in {} s", GROUP_START_TIMEOUT.as_secs());
            let reason = session_error("session_initialization_timed_out_error").unwrap_or_default();
            self.session_system(
                session,
                aurora_i18n::tr!("world-groups-could-not-join-the-session-reason", reason = reason),
            );
            self.drop_pending_messages(session);
            if let Some(s) = self.groups.sessions.get_mut(&session) {
                s.end();
                s.active = false;
            }
        }
    }

    /// FSFloaterIM::sessionInitReplyReceived: what a group chat queued while
    /// it joined leaves once the server counts us in, as RLVa decided it
    /// when it was written (a conference's leave in call_session_started).
    fn send_queued_group_messages(&mut self, session: Uuid) {
        let queued = self
            .groups
            .sessions
            .get_mut(&session)
            .filter(|s| s.group && s.joining.is_none())
            .map(|s| std::mem::take(&mut s.pending_messages))
            .unwrap_or_default();
        for text in queued {
            self.send_session_text(session, text, true);
        }
    }

    /// The messages a group chat queued for its start reply will not leave:
    /// say so once (the conference's own path says it in `calls.rs`).
    fn drop_pending_messages(&mut self, session: Uuid) {
        let dropped = self
            .groups
            .sessions
            .get_mut(&session)
            .filter(|s| s.group)
            .is_some_and(|s| !std::mem::take(&mut s.pending_messages).is_empty());
        if dropped {
            self.session_system(session, aurora_i18n::tr!("world-groups-message-not-sent"));
        }
    }

    /// LLIMMgr::restoreSnoozedSession, for a message of a snoozed group chat
    /// whose snooze is over: true when the conversation opened again.
    fn restore_snoozed_group_chat(&mut self, group: Uuid) -> bool {
        if !self.groups.unsnooze(&group) {
            return false;
        }
        let Some(g) = self.groups.group(&group).cloned() else {
            return false;
        };
        log::info!("group chat snooze over, reopening {}", g.name);
        self.reopen_group_chat(group, &g.name);
        true
    }

    /// Network events of groups and chat sessions; returns the event when it
    /// is not one of them.
    pub(super) fn on_group_event(&mut self, ev: NetEvent) -> Option<NetEvent> {
        match ev {
            NetEvent::Groups(list) => {
                for g in list {
                    // A legacy saved id can have been opened before a later
                    // membership packet identifies it as a group (#1683).
                    if self.social.has_session(&g.id) && !self.groups.sessions.contains_key(&g.id) {
                        self.reopen_ims.push(super::open_ims::Conversation::Group(g.id));
                    }
                    if let Some(s) = self.groups.sessions.get_mut(&g.id) {
                        s.group = true;
                        s.name = g.name.clone();
                    }
                    match self.groups.groups.iter_mut().find(|e| e.id == g.id) {
                        Some(e) => *e = g,
                        None => self.groups.groups.push(g),
                    }
                }
                self.groups.list_received = true;
                log::info!("groups: {}", self.groups.groups.len());
            }
            NetEvent::ActiveGroup { id, name, title } => {
                log::info!("active group: {}", if id.is_nil() { "none" } else { &name });
                self.groups.active = id;
                self.groups.active_title = title.clone();
                // LLAgent::processAgentDataUpdate: no name without a group
                self.groups.active_name = if id.is_nil() { String::new() } else { name.clone() };
                self.groups.active_received = true;
                // A blank worn title leaves the name tag without a title.
                // The Group titles window still lists that role (#3147).
                let active_title = (!id.is_nil() && !title.is_empty()).then_some(title.as_str());
                if let Some(i) = self.objects.index_of_uuid(&self.agent_id)
                    && let Some(o) = self.objects.get_mut(i)
                {
                    o.set_group_title(active_title);
                }
            }
            NetEvent::GroupDropped(id) => {
                // LLAgent::processAgentDropGroup: the active group's name goes
                if id == self.groups.active {
                    self.groups.active_name.clear();
                }
                self.cancel_saved_im(id);
                self.discard_restoring_group(id);
                self.groups.groups.retain(|g| g.id != id);
                if self.groups.sessions.contains_key(&id) {
                    self.session_system(id, aurora_i18n::tr!("world-groups-you-no-longer-belong-to-this-group"));
                    self.drop_pending_messages(id);
                    if let Some(s) = self.groups.sessions.get_mut(&id) {
                        s.end();
                    }
                }
            }
            NetEvent::SessionInvite(inv) => self.on_session_invite(inv),
            NetEvent::SessionStarted {
                temp_session,
                session,
                success,
                error,
                agents,
            } => {
                if self.groups.sessions.get(&temp_session).is_some_and(|s| s.failed_conference_start) {
                    return None;
                }
                // A new ad-hoc conversation must not replace an unrelated open
                // conversation or route its pending messages into that conversation.
                let starting_here = self.calls.conferences.contains_key(&temp_session);
                let collides = starting_here
                    && temp_session != session
                    && (session.is_nil()
                        || self.groups.is_member(&session)
                        || self.groups.sessions.contains_key(&session)
                        || self.social.has_session(&session));
                if !success || collides {
                    self.call_session_started(temp_session, if collides { temp_session } else { session }, false);
                    // LLIMMgr::showSessionStartError
                    let id = if self.groups.sessions.contains_key(&temp_session) {
                        temp_session
                    } else {
                        session
                    };
                    self.session_system(
                        id,
                        match session_error(&error) {
                            Some(reason) => aurora_i18n::tr!("world-groups-could-not-join-the-session-reason", reason = reason),
                            None => aurora_i18n::tr!("world-groups-could-not-join-the-session", value0 = "."),
                        },
                    );
                    self.drop_pending_messages(id);
                    if let Some(s) = self.groups.sessions.get_mut(&id) {
                        s.end();
                        s.failed_conference_start = starting_here;
                        s.pending_messages.clear();
                    }
                    self.groups.restoring.remove(&id);
                    return None;
                }
                if temp_session != session && !temp_session.is_nil() {
                    // processSessionInitializedReply: the server's id replaces ours
                    if let Some(info) = self.groups.sessions.remove(&temp_session) {
                        self.groups.sessions.insert(session, info);
                    }
                    if let Some(s) = self.social.ims.iter_mut().find(|s| s.other == temp_session) {
                        s.other = session;
                    }
                    // the conversation log's entry (and the poll's memory of the
                    // open conversation) follows, or the conference is logged twice
                    self.chat_log.conversations.rekey(temp_session, session);
                }
                self.groups.restoring.remove(&session);
                let info = self.info_mut(session, "");
                info.active = true;
                info.closed = false;
                info.joining = None;
                info.rejoin = false;
                apply_agents(info, &agents);
                let fetch = !info.history_fetched;
                info.history_fetched = true;
                if fetch {
                    self.groups.out.push(NetCommand::ChatSession {
                        method: SessionMethod::FetchHistory,
                        session,
                    });
                }
                self.call_session_started(temp_session, session, true);
                self.send_queued_group_messages(session);
            }
            NetEvent::SessionAgents { session, agents } => {
                if let Some(s) = self.groups.sessions.get_mut(&session) {
                    apply_agents(s, &agents);
                }
                // the residents we invited who joined are announced
                self.conference_joined(session, &agents);
                let me = self.agent_id;
                if let Some(a) = agents.iter().find(|a| a.agent == me)
                    && let (Some(muted), Some(s)) = (a.text_muted, self.groups.sessions.get_mut(&session))
                {
                    let changed = s.text_muted != muted;
                    s.text_muted = muted;
                    if changed {
                        let text = if muted {
                            aurora_i18n::tr!("world-groups-a-moderator-has-muted-your-chat-in-this-session")
                        } else {
                            aurora_i18n::tr!("world-groups-a-moderator-has-unmuted-you")
                        };
                        self.session_system(session, text);
                    }
                }
            }
            NetEvent::SessionError { session, event, error } => {
                let lost = event == "message" && session_error_is_generic(&error);
                if event == "message"
                    && !lost
                    && let Some(s) = self.groups.sessions.get_mut(&session)
                {
                    s.sent.give_up();
                }
                // a message the server only lost track of may have reached
                // everyone: its copy tells (`sent_copies`)
                if !lost || self.sent_message_failed(session) {
                    self.session_system(session, session_event_error(&event, &error));
                }
                // the server lost track of us in this group chat: the next
                // message joins it again first (`rejoin_group_chat_before_sending`)
                if lost && let Some(s) = self.groups.sessions.get_mut(&session).filter(|s| s.group) {
                    s.rejoin = true;
                }
            }
            // moderationActionCoro → showSessionEventError("mute", …): the
            // notice shows the event alone, its reason is left out
            NetEvent::SessionModerationFailed { session, forbidden } => {
                log::warn!("session {session}: moderation refused (not a moderator: {forbidden})");
                self.session_system(session, aurora_i18n::tr!("world-groups-error-while-moderating"));
            }
            NetEvent::SessionClosed { session, reason: r } => {
                let was_starting = self.calls.conferences.remove(&session).is_some();
                self.cancel_saved_im(session);
                self.groups.restoring.remove(&session);
                // LLIMMgr::showSessionForceClose
                if let Some(s) = self.groups.sessions.get_mut(&session) {
                    s.end();
                    s.active = false;
                    s.failed_conference_start |= was_starting;
                    self.session_system(
                        session,
                        match session_error(&r) {
                            Some(reason) => aurora_i18n::tr!("world-groups-the-session-was-closed-reason", reason = reason),
                            None => aurora_i18n::tr!("world-groups-the-session-was-closed", value0 = "."),
                        },
                    );
                    self.drop_pending_messages(session);
                    if let Some(s) = self.groups.sessions.get_mut(&session) {
                        s.pending_messages.clear();
                    }
                }
            }
            NetEvent::ChatSessionReply {
                method,
                session,
                result,
                not_found,
            } => match method {
                SessionMethod::AcceptInvitation => match result {
                    Some(r) => {
                        let agents = aurora_net::social::parse_session_agents(&r);
                        if let Some(s) = self.groups.sessions.get_mut(&session) {
                            s.active = true;
                            // accepted: the server counts us in, as a start
                            // reply would (a chat rejoined at login can get an
                            // invitation before its start reply), so the queue
                            // leaves without another start
                            s.closed = false;
                            s.joining = None;
                            s.rejoin = false;
                            apply_agents(s, &agents);
                        }
                        self.send_queued_group_messages(session);
                    }
                    // chatterBoxInvitationCoro: only a 404 is shown
                    // (session_does_not_exist_error), any other failure is
                    // logged and the chat goes on
                    None if not_found => {
                        self.session_system(
                            session,
                            aurora_i18n::tr!("world-groups-could-not-join-the-session-it-no-longer-exists"),
                        );
                        self.drop_pending_messages(session);
                        if let Some(s) = self.groups.sessions.get_mut(&session) {
                            s.end();
                        }
                    }
                    None => {}
                },
                SessionMethod::FetchHistory => {
                    if let Some(r) = result {
                        self.add_server_history(session, aurora_net::social::parse_history(&r));
                    }
                }
                SessionMethod::DeclineInvitation => {}
            },
            other => return Some(other),
        }
        None
    }

    /// ChatterBoxInvitation with a message (LLViewerChatterBoxInvitation::post
    /// and LLIMMgr::addMessage for a new session).
    fn on_session_invite(&mut self, mut inv: aurora_net::SessionInvite) {
        let session = inv.session;
        if inv.from == self.agent_id || session.is_nil() {
            return;
        }
        // the body as received matches it with its other copy (#6319): a
        // rule may give two different messages the same replacement
        let received = inv.message.clone();
        // LLIMMgr::addMessage, IM_SESSION_INVITE
        if !self.omnifilter_session_invite(&mut inv) {
            return;
        }
        // an invitation for a chat already open (one rejoined at login can
        // get one, #6319) may carry a message also coming as IM_SESSION_SEND;
        // the invitation that opens a chat, and an offline one, never count.
        // Group chats only: an ad hoc conference stays as before, both copies
        // shown (it is never rejoined at login, and was not tested on the grid).
        // A chat whose session ended is not open: its invitation opens a new
        // session, and raises no keyword alert, as on main
        let open_before =
            self.groups.sessions.get(&session).is_some_and(|s| s.group && !s.closed) && !self.groups.restoring.contains(&session);
        let echo_check = (open_before && !inv.offline).then_some(received);
        let in_group = self.groups.is_member(&session);
        if in_group && !self.rlva_allows_im("recvim", session) {
            return;
        }
        if !in_group && !self.rlva_allows_im("recvim", inv.from) {
            inv.message = aurora_i18n::tr!("rlva-im-blocked-receive").into();
        }
        // VoiceCallsFriendsOnly: a conference started by a non-friend
        // (LLIMMgr::addMessage, IM_SESSION_INVITE outside our groups)
        if !in_group && self.friends_only_drops(&inv.from, &inv.from_name) {
            return;
        }
        let spam = self.group_spam(session, &inv.message);
        if !self.groups.sessions.contains_key(&session) || self.groups.restoring.contains(&session) {
            if in_group && !self.mutes.is_loaded() {
                // FS: wait for the mute list before deciding
                if !self.groups.deferred.contains(&session) {
                    self.groups.deferred.push(session);
                }
                return;
            }
            // spam into a closed group chat: not opened, nothing said, the
            // session not joined (the next message invites again)
            if spam {
                log::info!("group spam: {} not opened", self.session_title(&session));
                return;
            }
            if self.group_chat_unwanted(&session) {
                log::info!("group chat blocked: {}", self.session_title(&session));
                self.discard_restoring_group(session);
                self.groups.im(inv.from, dialog::SESSION_LEAVE, session, String::new());
                return;
            }
            // a session started by someone we blocked: not opened, not left
            // (other members' messages come back as a new invitation)
            if in_group && self.mutes.text_muted(&inv.from, &inv.from_name) {
                return;
            }
            // Communicate > Online status > Ad hoc conferences (FS:PP)
            let c = &self.status.cfg;
            let friend = self.social.friends.has(&inv.from);
            if !in_group && c.ignore_adhoc && !(c.adhoc_from_friends && friend) && !crate::world::mutes::is_linden(&inv.from_name) {
                let report = c.report_ignored_adhoc;
                log::info!("ignoring conference (ad-hoc) chat from {}", inv.from_name);
                self.groups.im(inv.from, dialog::SESSION_LEAVE, session, String::new());
                if report {
                    self.system_message(aurora_i18n::tr!(
                        "world-groups-you-were-invited-to-an-ad-hoc-conference-by",
                        value0 = inv.from_name.to_string()
                    ));
                }
                return;
            }
        }
        let mut opener = None;
        if let Some(received) = &echo_check {
            log::debug!(
                "chat session {session}: invitation for the open chat from {} ({} chars)",
                inv.from,
                received.chars().count()
            );
        }
        let muted = self.mutes.text_muted(&inv.from, &inv.from_name);
        let echo = if muted {
            None
        } else {
            echo_check
                .as_deref()
                .and_then(|received| self.session_echo(session, super::session_echo::Path::Invitation, inv.from, received))
        };
        // the IM_SESSION_SEND copy shown raised no keyword alert: this one
        // may, by the name its own path writes (#6319)
        if echo.is_some_and(|echo| !echo.alerted) && !spam {
            let open = super::attention::Open::Conversation(session);
            self.keyword_alert(inv.from, &inv.from_name, &inv.message, false, open);
        }
        if !muted && echo.is_none() {
            let new = !self.groups.sessions.contains_key(&session);
            // an invitation opens the chat even when snoozed, as in the
            // Legacy Viewer (LLViewerChatterBoxInvitation does not look)
            self.groups.unsnooze(&session);
            self.info_mut(session, &inv.session_name).participants.insert(inv.from);
            if !spam {
                self.session_sound(session, new, &inv.message);
            }
            // in a chat already open, this copy may be the one shown of a
            // message whose IM_SESSION_SEND copy is dropped: it raises the
            // keyword alert that copy would have (#6319), unless it is spam
            if echo_check.is_some() && !spam {
                let open = super::attention::Open::Conversation(session);
                if self.keyword_alert(inv.from, &inv.from_name, &inv.message, false, open) {
                    self.session_echo_alerted(session);
                }
            }
            if !inv.from_name.is_empty() {
                self.social.names.entry(inv.from).or_insert_with(|| inv.from_name.clone());
            }
            let text = saved_prefix(inv.offline, inv.timestamp) + &inv.message;
            // FSOpenIMContainerOnOfflineMessage (`Social::offline_ims`)
            self.social.offline_ims |= inv.offline && !spam;
            let now = SystemTime::now();
            let l = line(inv.from_name.clone(), text, ChatKind::Im, inv.from, now);
            self.session_push(session, l, !spam);
            // sessionAdded with has_offline_msg
            if inv.offline && new {
                self.log_conversation(session, true);
            }
        }
        if !muted {
            // where the server's history stops: the invitation's timestamp,
            // else the server's own copy of this message
            // (LLIMSession::addMessagesFromServerHistory never uses the
            // local clock). Also when this copy is dropped (#6319): its
            // history may not be asked for yet (a snoozed chat reopening
            // before its start reply), and the copy shown is this message.
            opener = Some(if inv.timestamp != 0 {
                super::transcripts::Opener::At(inv.timestamp)
            } else {
                super::transcripts::Opener::Message(inv.from, inv.message.trim().to_owned())
            });
        }
        self.groups.restoring.remove(&session);
        self.groups.out.push(NetCommand::ChatSession {
            method: SessionMethod::AcceptInvitation,
            session,
        });
        // recent messages of a session we did not have yet (FetchGroupChatHistory),
        // merged up to the message that opened it
        if let Some(s) = self.groups.sessions.get_mut(&session)
            && !s.history_fetched
        {
            s.history_fetched = true;
            self.groups.out.push(NetCommand::ChatSession {
                method: SessionMethod::FetchHistory,
                session,
            });
            if let Some(opener) = opener {
                self.session_lines(session).log.opened_by(opener);
            }
        }
    }

    /// A session message no OmniFilter rule replaced, for the tests.
    #[cfg(test)]
    pub(super) fn on_session_im_unfiltered(&mut self, im: &aurora_net::InstantMessage) -> bool {
        self.on_session_im(im, &im.message)
    }

    /// IM_SESSION_SEND / IM_SESSION_INVITE over UDP (llimprocessing.cpp).
    /// True when the message belonged to a session. `received` is its body
    /// before the OmniFilter replaced it, which matches it with its other
    /// copy (#6319); `im` carries the body shown, alerted on and logged.
    pub(super) fn on_session_im(&mut self, im: &aurora_net::InstantMessage, received: &str) -> bool {
        if im.dialog != dialog::SESSION_SEND && im.dialog != dialog::SESSION_INVITE {
            return false;
        }
        let session = im.session_id;
        let mut reopened = false;
        if self.groups.restoring.contains(&session) {
            if !self.mutes.is_loaded() {
                return true;
            }
            self.restore_saved_group_chat(session);
        }
        let spam = self.group_spam(session, &im.message);
        if !self.groups.sessions.contains_key(&session) {
            // only shown once a session is open (after its invitation)
            if self.groups.deferred.contains(&session) && self.mutes.is_loaded() {
                self.restore_deferred_group_chats();
            }
            // a snoozed group chat: dropped until its snooze is over, then
            // the message opens it again (llimprocessing.cpp, IM_SESSION_SEND:
            // not for a blocked sender nor a group we left)
            if !self.groups.sessions.contains_key(&session)
                && self.groups.is_member(&session)
                && !self.mutes.text_muted(&im.from_agent_id, &im.from_name)
                && !spam
                && self.groups.snooze_over(&session, Instant::now())
            {
                reopened = self.restore_snoozed_group_chat(session);
            }
            if !self.groups.sessions.contains_key(&session) {
                if self.groups.snoozed.contains_key(&session) {
                    log::info!("snoozed group chat {session}: message dropped");
                }
                return true;
            }
        }
        if im.from_agent_id == self.agent_id || self.mutes.text_muted(&im.from_agent_id, &im.from_name) {
            return true;
        }
        if self.groups.sessions.get(&session).is_some_and(|s| s.group) {
            log::debug!(
                "group chat {session}: IM_SESSION_SEND from {} ({} chars{})",
                im.from_agent_id,
                im.message.chars().count(),
                if im.offline { ", offline" } else { "" }
            );
        }
        // the copy of a message its invitation already showed (#6319); it
        // raises the keyword alert the invitation's copy did not, by the name
        // its own path writes ("tess.touch Resident", not "tess.touch")
        let open = super::attention::Open::Conversation(session);
        if !im.offline
            && let Some(echo) = self.session_echo(session, super::session_echo::Path::Im, im.from_agent_id, received)
        {
            if !echo.alerted && !spam {
                self.keyword_alert(im.from_agent_id, &im.from_name, &im.message, false, open);
            }
            return true;
        }
        if !im.from_name.is_empty() {
            self.social.names.entry(im.from_agent_id).or_insert_with(|| im.from_name.clone());
        }
        if let Some(s) = self.groups.sessions.get_mut(&session) {
            s.participants.insert(im.from_agent_id);
        }
        let l = line(
            im.from_name.clone(),
            im.message.clone(),
            ChatKind::Im,
            im.from_agent_id,
            SystemTime::now(),
        );
        // spam: kept for when the filter is off, without a sound, an
        // alert or an unread mark
        if spam {
            self.session_push(session, l, false);
            return true;
        }
        // a snoozed chat that opens again sounds as a new one
        // (UISndNewIncomingGroupIMSession in restoreSnoozedSession)
        self.session_sound(session, reopened, &im.message);
        // on receipt, whether or not the chat is in front (FIRE-10178); a
        // live copy was recorded above, its invitation copy then raises none
        if self.keyword_alert(im.from_agent_id, &im.from_name, &im.message, false, open) && !im.offline {
            self.session_echo_alerted(session);
        }
        self.session_push(session, l, true);
        true
    }
}

fn apply_agents(s: &mut SessionInfo, agents: &[SessionAgent]) {
    for a in agents {
        if a.present.is_some() {
            s.unconfirmed_invitees.remove(&a.agent);
        }
        match a.present {
            Some(true) => {
                s.participants.insert(a.agent);
                s.left.remove(&a.agent);
            }
            Some(false) if s.participants.remove(&a.agent) => {
                s.left.insert(a.agent);
            }
            Some(false) | None => {}
        }
        match a.moderator {
            Some(true) => {
                s.moderators.insert(a.agent);
            }
            Some(false) => {
                s.moderators.remove(&a.agent);
            }
            None => {}
        }
    }
}

/// The sentence of an error code of the chat session server, never the bare
/// code (#3720: "Message not sent : generic"). The Legacy Viewer looks the
/// code up as a string name, with or without its `_error` ending
/// (`LLTrans::getString(error_string)` in LLIMMgr::showSessionEventError,
/// showSessionStartError and showSessionForceClose, indra/newview/llimview.cpp;
/// the sentences are those of skins/default/xui/en/strings.xml). A code it
/// does not know gets the catch-all advice, and goes to the log.
fn session_error(code: &str) -> Option<String> {
    let known = match code.strip_suffix("_error").unwrap_or(code) {
        "" => return None,
        "generic" | "generic_request" => aurora_i18n::tr!("world-groups-session-error-generic"),
        "insufficient_perms" => aurora_i18n::tr!("world-groups-session-error-insufficient-perms"),
        "session_does_not_exist" => aurora_i18n::tr!("world-groups-session-error-session-does-not-exist"),
        "no_ability" => aurora_i18n::tr!("world-groups-session-error-no-ability"),
        "not_a_mod" => aurora_i18n::tr!("world-groups-session-error-not-a-mod"),
        "muted" => aurora_i18n::tr!("world-groups-session-error-muted"),
        "removed" | "removed_from_group" => aurora_i18n::tr!("world-groups-session-error-removed"),
        "close_on_no_ability" => aurora_i18n::tr!("world-groups-session-error-close-on-no-ability"),
        // LLSessionTimeoutTimer (`expire_group_joins`)
        "session_initialization_timed_out" => aurora_i18n::tr!("world-groups-session-error-initialization-timed-out"),
        _ => {
            log::info!("chat session error code without a sentence: {code:?}");
            aurora_i18n::tr!("world-groups-session-error-generic")
        }
    };
    Some(known.to_string())
}

/// The catch-all codes: the server lost track of the session, not a refusal.
fn session_error_is_generic(code: &str) -> bool {
    !matches!(
        code.strip_suffix("_error").unwrap_or(code),
        "insufficient_perms"
            | "session_does_not_exist"
            | "no_ability"
            | "not_a_mod"
            | "muted"
            | "removed"
            | "removed_from_group"
            | "close_on_no_ability"
            | "session_initialization_timed_out"
    )
}

/// LLIMMgr::showSessionEventError. A message the server only lost track of
/// may still have arrived: this sentence is for an error that no message of
/// ours explains, `sent_copies` tells the others. Firestorm's
/// `message_session_event` sentence waits for a line that Aurora shows at
/// once. A refusal (muted, removed, no ability) says so instead: that
/// message was not sent.
fn session_event_error(event: &str, code: &str) -> String {
    let message = event == "message";
    if message && session_error_is_generic(code) {
        return aurora_i18n::tr!("world-groups-message-unconfirmed-unknown").to_string();
    }
    match (message, session_error(code)) {
        (true, Some(reason)) => aurora_i18n::tr!("world-groups-message-not-sent-reason", reason = reason),
        (false, Some(reason)) => aurora_i18n::tr!("world-groups-action-denied-reason", reason = reason),
        // no code at all (a message without one is the catch-all above)
        (_, None) => format!("{}.", aurora_i18n::tr!("world-groups-action-denied")),
    }
}

/// "(Saved <date>) " of offline messages.
fn saved_prefix(offline: bool, timestamp: u32) -> String {
    if !offline {
        return String::new();
    }
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(timestamp as u64);
    aurora_i18n::tr!("world-groups-saved-at", value0 = crate::ui::chat::hhmm_24(t).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3720: the server's code never reaches the conversation as it is.
    #[test]
    fn a_chat_session_error_code_reads_as_a_sentence() {
        assert_eq!(session_error(""), None);
        let generic = aurora_i18n::tr!("world-groups-session-error-generic").to_string();
        for code in ["generic", "generic_request_error", "a_code_of_tomorrow"] {
            assert_eq!(session_error(code).as_deref(), Some(generic.as_str()), "{code}");
        }
        let known = [
            (
                "insufficient_perms_error",
                aurora_i18n::tr!("world-groups-session-error-insufficient-perms").to_string(),
            ),
            (
                "session_does_not_exist_error",
                aurora_i18n::tr!("world-groups-session-error-session-does-not-exist").to_string(),
            ),
            ("no_ability", aurora_i18n::tr!("world-groups-session-error-no-ability").to_string()),
            (
                "no_ability_error",
                aurora_i18n::tr!("world-groups-session-error-no-ability").to_string(),
            ),
            (
                "not_a_mod_error",
                aurora_i18n::tr!("world-groups-session-error-not-a-mod").to_string(),
            ),
            ("muted", aurora_i18n::tr!("world-groups-session-error-muted").to_string()),
            ("muted_error", aurora_i18n::tr!("world-groups-session-error-muted").to_string()),
            ("removed", aurora_i18n::tr!("world-groups-session-error-removed").to_string()),
            (
                "removed_from_group",
                aurora_i18n::tr!("world-groups-session-error-removed").to_string(),
            ),
            (
                "close_on_no_ability",
                aurora_i18n::tr!("world-groups-session-error-close-on-no-ability").to_string(),
            ),
            (
                "session_initialization_timed_out_error",
                aurora_i18n::tr!("world-groups-session-error-initialization-timed-out").to_string(),
            ),
        ];
        for (code, sentence) in known {
            let said = session_error(code).expect("a sentence");
            assert_eq!(said, sentence, "{code}");
            assert_ne!(said, generic, "{code}");
            // a sentence, never the code: a code that is a word ("removed",
            // "muted") may well be part of an English sentence
            assert!(said != code && !said.contains('_'), "{code}: {said}");
        }
    }

    #[test]
    fn a_failed_group_message_says_what_to_do() {
        let pending = aurora_i18n::tr!("world-groups-message-unconfirmed-unknown").to_string();
        // lost by the server, whatever the catch-all code: it may still arrive
        for code in ["generic", "", "a_code_of_tomorrow"] {
            assert_eq!(session_event_error("message", code), pending, "{code:?}");
        }
        // refused: not sent, and why
        let muted = session_event_error("message", "muted");
        assert_eq!(
            muted,
            aurora_i18n::tr!(
                "world-groups-message-not-sent-reason",
                reason = aurora_i18n::tr!("world-groups-session-error-muted")
            )
        );
        assert!(muted.contains(aurora_i18n::tr!("world-groups-session-error-muted")));
        // another event of the session
        let denied = session_event_error("mute", "not_a_mod_error");
        assert_eq!(
            denied,
            aurora_i18n::tr!(
                "world-groups-action-denied-reason",
                reason = aurora_i18n::tr!("world-groups-session-error-not-a-mod")
            )
        );
        assert!(denied.contains(aurora_i18n::tr!("world-groups-session-error-not-a-mod")));
        // what the two sentences say first, in the English they come from
        assert_eq!(
            aurora_i18n::tr_in!("en", "world-groups-message-not-sent-reason", reason = "why"),
            "Message not sent. why"
        );
        assert_eq!(
            aurora_i18n::tr_in!("en", "world-groups-action-denied-reason", reason = "why"),
            "Action denied. why"
        );
        for (event, code) in [
            ("message", "generic"),
            ("message", "muted"),
            ("mute", "not_a_mod_error"),
            ("mute", "generic"),
        ] {
            assert!(!session_event_error(event, code).contains(code), "{event} {code}");
        }
        assert!(session_event_error("mute", "").ends_with('.'));
    }

    #[test]
    fn the_bell_changes_the_notices_and_sends_the_profile_listing_as_it_is() {
        let group = |n: u128, list_in_profile: bool| aurora_net::GroupMembership {
            id: Uuid::from_u128(n),
            name: format!("Group {n}"),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile,
            contribution: 0,
        };
        let mut chats = GroupChats {
            groups: vec![group(1, true), group(2, false)],
            ..Default::default()
        };
        chats.set_accept_notices(Uuid::from_u128(2), false);
        // not one of ours: nothing
        chats.set_accept_notices(Uuid::from_u128(9), false);
        assert!(chats.groups[0].accept_notices && !chats.groups[1].accept_notices);
        assert!(matches!(
            chats.take_commands()[..],
            [NetCommand::SetGroupFlags {
                group,
                accept_notices: false,
                list_in_profile: false,
            }] if group == Uuid::from_u128(2)
        ));
    }

    /// A group chat the user opens takes the keyboard (LLGroupActions::startIM
    /// → FSFloaterIM::show → setFocus); a call only starts its session.
    #[test]
    fn a_group_chat_the_user_opens_takes_the_keyboard_a_call_does_not() {
        let group = Uuid::from_u128(2);
        let membership = || aurora_net::GroupMembership {
            id: group,
            name: "Group".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        };
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(membership());
        w.start_group_chat(group, true);
        assert_eq!(w.social.focus_im, Some(group));
        assert!(w.social.focus_im_to_type, "the user opened it, ready to type");
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(membership());
        w.start_group_chat(group, false);
        assert_eq!(w.social.focus_im, Some(group));
        assert!(!w.social.focus_im_to_type, "a call leaves the keyboard where it was");
    }

    /// Online status › Ad hoc conferences (LLIMMgr::addMessage, FSIgnoreAdHocSessions):
    /// a stranger's conference is left unopened, a friend's opens when allowed,
    /// a Linden's and a group's always do.
    #[test]
    fn ignored_conferences_are_left_unless_a_friend_or_a_linden_started_them() {
        let (stranger, pal) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let invite = |n: u128, from: Uuid, name: &str| aurora_net::SessionInvite {
            session: Uuid::from_u128(n),
            from,
            from_name: name.into(),
            message: "hi".into(),
            session_name: "Chat".into(),
            offline: false,
            timestamp: 0,
        };
        let left = |w: &mut World| -> Vec<Uuid> {
            let out = std::mem::take(&mut w.groups.out);
            out.into_iter()
                .filter_map(|c| match c {
                    NetCommand::SendImDialog { dialog, id, .. } if dialog == dialog::SESSION_LEAVE => Some(id),
                    _ => None,
                })
                .collect()
        };
        let system_lines = |w: &World| w.chat.iter().filter(|l| l.kind == ChatKind::System).count();
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        *w.social.friends = vec![crate::world::social::Friend {
            id: pal,
            online: true,
            rights_given: 1,
            rights_has: 1,
        }];
        // off (the default): every conference opens
        w.on_session_invite(invite(1, stranger, "Tess Touch"));
        assert!(w.groups.sessions.contains_key(&Uuid::from_u128(1)));
        assert!(left(&mut w).is_empty());
        w.status.cfg.ignore_adhoc = true;
        w.on_session_invite(invite(2, stranger, "Tess Touch"));
        assert!(!w.groups.sessions.contains_key(&Uuid::from_u128(2)), "not opened");
        assert_eq!(left(&mut w), vec![Uuid::from_u128(2)]);
        assert_eq!(system_lines(&w), 0, "silent unless reported");
        // a friend is ignored too until "except my friends" is on
        w.on_session_invite(invite(3, pal, "Pal Friend"));
        assert_eq!(left(&mut w), vec![Uuid::from_u128(3)]);
        w.status.cfg.adhoc_from_friends = true;
        w.on_session_invite(invite(4, pal, "Pal Friend"));
        assert!(w.groups.sessions.contains_key(&Uuid::from_u128(4)));
        assert!(left(&mut w).is_empty());
        w.on_session_invite(invite(5, stranger, "Tess Touch"));
        assert_eq!(left(&mut w), vec![Uuid::from_u128(5)]);
        // the report names who invited us, in nearby chat
        w.status.cfg.report_ignored_adhoc = true;
        w.on_session_invite(invite(6, stranger, "Tess Touch"));
        assert_eq!(left(&mut w), vec![Uuid::from_u128(6)]);
        assert_eq!(system_lines(&w), 1);
        assert!(w.chat.back().is_some_and(|l| l.text.contains("Tess Touch")));
        // a Linden always gets through
        w.on_session_invite(invite(7, Uuid::from_u128(9), "Oz Linden"));
        assert!(w.groups.sessions.contains_key(&Uuid::from_u128(7)));
        assert!(left(&mut w).is_empty());
        // a group's chat is not a conference
        let group = Uuid::from_u128(10);
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        w.on_session_invite(invite(10, stranger, "Tess Touch"));
        assert!(w.groups.sessions.contains_key(&group));
        assert!(left(&mut w).is_empty());
    }

    /// LLIMMgr::checkSnoozeExpiration: over once its time has come; a second
    /// snooze moves the end; reopening forgets it.
    #[test]
    fn a_snooze_ends_at_its_time() {
        let (mut chats, group, t) = (GroupChats::default(), Uuid::from_u128(10), Instant::now());
        assert!(!chats.snooze_over(&group, t), "not snoozed");
        chats.snooze(group, t + Duration::from_secs(60));
        assert!(!chats.snooze_over(&group, t));
        assert!(chats.snooze_over(&group, t + Duration::from_secs(60)));
        chats.snooze(group, t + Duration::from_secs(120));
        assert!(!chats.snooze_over(&group, t + Duration::from_secs(60)));
        assert!(chats.unsnooze(&group));
        assert!(!chats.snooze_over(&group, t + Duration::from_secs(600)));
        assert!(!chats.unsnooze(&group));
    }

    /// FSFloaterIM::snooze and LLIMMgr::restoreSnoozedSession: the chat
    /// closes without leaving, its messages are dropped during the snooze,
    /// the first one after it opens the chat again and joins the session.
    #[test]
    fn a_snoozed_group_chat_drops_its_messages_until_the_snooze_is_over() {
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        w.on_session_invite(aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: "hi".into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        });
        assert!(w.groups.sessions.contains_key(&group));
        let im = |text: &str| aurora_net::InstantMessage {
            from_agent_id: tess,
            from_name: "Tess Touch".into(),
            to_agent_id: Uuid::nil(),
            dialog: dialog::SESSION_SEND,
            session_id: group,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        };
        let sent = |w: &mut World| -> Vec<u8> {
            std::mem::take(&mut w.groups.out)
                .into_iter()
                .filter_map(|c| match c {
                    NetCommand::SendImDialog { dialog, .. } => Some(dialog),
                    _ => None,
                })
                .collect()
        };
        sent(&mut w);
        // an hour: closed, not left
        assert!(w.snooze_group_chat(group, 3600));
        assert!(!w.groups.sessions.contains_key(&group));
        assert!(w.social.ims.iter().all(|s| s.other != group));
        assert!(sent(&mut w).is_empty(), "the session is not left");
        // during it, nothing opens
        assert!(w.on_session_im_unfiltered(&im("during")));
        assert!(!w.groups.sessions.contains_key(&group), "dropped");
        assert!(sent(&mut w).is_empty());
        // once it is over, the next message opens it and joins again
        w.groups.snooze(group, Instant::now());
        assert!(w.on_session_im_unfiltered(&im("after")));
        assert!(w.groups.sessions.contains_key(&group));
        assert_eq!(sent(&mut w), vec![dialog::SESSION_GROUP_START]);
        let lines = w.social.ims.iter().find(|s| s.other == group).map(|s| s.lines.len());
        assert_eq!(lines, Some(1), "only the message after the snooze");
        assert!(!w.groups.snooze_over(&group, Instant::now()), "forgotten once open");
        // a conference is not snoozed; closing a chat still leaves it
        assert!(!w.snooze_group_chat(Uuid::from_u128(99), 60));
        w.leave_session(group);
        assert_eq!(sent(&mut w), vec![dialog::SESSION_LEAVE]);
    }

    /// A snoozed group chat never flashes the Conversations button: its
    /// messages are dropped before they reach the app; the first one after
    /// the snooze flashes it like any group chat.
    #[test]
    fn a_snoozed_group_chat_does_not_flash_the_conversations_button() {
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        w.on_session_invite(aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: "hi".into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        });
        let im = |text: &str| aurora_net::InstantMessage {
            from_agent_id: tess,
            from_name: "Tess Touch".into(),
            to_agent_id: Uuid::nil(),
            dialog: dialog::SESSION_SEND,
            session_id: group,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        };
        w.im_messages.clear();
        assert!(w.snooze_group_chat(group, 3600));
        assert!(w.on_session_im_unfiltered(&im("during")));
        assert!(w.im_messages.is_empty(), "nothing reaches the app during the snooze");
        w.groups.snooze(group, Instant::now());
        assert!(w.on_session_im_unfiltered(&im("after")));
        let flashes: Vec<bool> = std::mem::take(&mut w.im_messages)
            .iter()
            .map(|m| w.message_flashes_conversations(m))
            .collect();
        assert_eq!(flashes, vec![true], "the message after the snooze flashes");
    }

    /// A group with its anti-spam on, Tess's chat open (`group_spam`).
    fn spam_world(group: Uuid, tess: Uuid, first: &str) -> World {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        w.groups.spam.set_all(true);
        w.on_session_invite(aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: first.into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        });
        w
    }

    /// Spam into an open group chat is kept (shown again once the filter
    /// is off) but sounds, alerts and counts nothing; a plain message still
    /// does.
    #[test]
    fn group_spam_is_kept_without_a_sound_or_an_unread_mark() {
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let mut w = spam_world(group, tess, "hi");
        let im = |text: &str| aurora_net::InstantMessage {
            from_agent_id: tess,
            from_name: "Tess Touch".into(),
            to_agent_id: Uuid::nil(),
            dialog: dialog::SESSION_SEND,
            session_id: group,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        };
        let chat = |w: &World| w.social.ims.iter().find(|s| s.other == group).map(|s| (s.lines.len(), s.unread));
        w.im_messages.clear();
        let before = chat(&w).expect("open");

        assert!(w.on_session_im_unfiltered(&im("Party! http://maps.secondlife.com/secondlife/Club/128/64/22")));
        assert!(w.im_messages.is_empty(), "no sound, toast or flash");
        assert_eq!(chat(&w), Some((before.0 + 1, before.1)), "kept, not unread");

        assert!(w.on_session_im_unfiltered(&im("see you there")));
        assert_eq!(w.im_messages.len(), 1);
        assert_eq!(chat(&w), Some((before.0 + 2, before.1 + 1)));
    }

    /// Spam that says one of the user's keywords raises no alert, from
    /// neither of its copies (the message, the invitation); a plain
    /// message with the keyword still does.
    #[test]
    fn group_spam_raises_no_keyword_alert() {
        crate::keywords::set_for_this_thread(Some(&crate::keywords::KeywordSettings {
            on: true,
            in_im: true,
            words: "party".into(),
            ..Default::default()
        }));
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let sent = |text: &str| aurora_net::InstantMessage {
            from_agent_id: tess,
            from_name: "Tess Touch".into(),
            to_agent_id: Uuid::nil(),
            dialog: dialog::SESSION_SEND,
            session_id: group,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        };
        let invited = |text: &str| aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: text.into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        };
        let spam = "Party! http://maps.secondlife.com/secondlife/Club/128/64/22";

        for (text, alerts) in [(spam, 0), ("party tonight", 1)] {
            for invitation_first in [true, false] {
                let mut w = spam_world(group, tess, "hi");
                w.attention.clear();

                if invitation_first {
                    w.on_session_invite(invited(text));
                    w.on_session_im_unfiltered(&sent(text));
                } else {
                    w.on_session_im_unfiltered(&sent(text));
                    w.on_session_invite(invited(text));
                }

                let raised = w
                    .attention
                    .iter()
                    .filter(|a| a.cause == super::super::attention::Cause::Keyword)
                    .count();
                assert_eq!(raised, alerts, "{text}, invitation first: {invitation_first}");
            }
        }
        crate::keywords::set_for_this_thread(None);
    }

    /// Spam into a closed group chat opens nothing, joins nothing and says
    /// nothing; with the group's filter off it opens as any message.
    #[test]
    fn group_spam_leaves_a_closed_group_chat_closed() {
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let spam = "free gifts secondlife:///app/teleport/Mall/128/128/25";
        let mut w = spam_world(group, tess, spam);

        assert!(!w.groups.sessions.contains_key(&group));
        assert!(w.social.ims.iter().all(|s| s.other != group), "no tab");
        assert!(w.im_messages.is_empty());
        assert!(w.groups.out.is_empty(), "the invitation is not accepted");

        w.groups.spam.toggle(group);
        w.on_session_invite(aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: spam.into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        });
        assert!(w.groups.sessions.contains_key(&group), "the group's own switch is off");
        assert_eq!(w.im_messages.len(), 1);
    }

    /// A failed "accept invitation" says nothing and keeps the chat, unless
    /// the server answered 404 (chatterBoxInvitationCoro).
    #[test]
    fn a_refused_invitation_is_silent_unless_the_session_is_gone() {
        let (group, tess) = (Uuid::from_u128(10), Uuid::from_u128(7));
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        w.on_session_invite(aurora_net::SessionInvite {
            session: group,
            from: tess,
            from_name: "Tess Touch".into(),
            message: "hi".into(),
            session_name: "Builders".into(),
            offline: false,
            timestamp: 0,
        });
        let reply = |not_found| NetEvent::ChatSessionReply {
            method: SessionMethod::AcceptInvitation,
            session: group,
            result: None,
            not_found,
        };
        let lines = |w: &World| w.social.ims.iter().find(|s| s.other == group).map(|s| s.lines.len());
        assert_eq!(lines(&w), Some(1));
        assert!(w.on_group_event(reply(false)).is_none());
        assert_eq!(lines(&w), Some(1), "no error line");
        assert!(!w.groups.sessions[&group].closed);
        assert!(w.on_group_event(reply(true)).is_none());
        assert_eq!(lines(&w), Some(2), "the session no longer exists");
        assert!(w.groups.sessions[&group].closed);
    }

    /// A world in the group "Builders", its block list loaded.
    fn in_builders(group: Uuid) -> World {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.groups.groups.push(aurora_net::GroupMembership {
            id: group,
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

    /// The IM dialogs sent since the last call, with their text.
    fn dialogs(w: &mut World) -> Vec<(u8, String)> {
        std::mem::take(&mut w.groups.out)
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::SendImDialog { dialog, message, .. } => Some((dialog, message)),
                _ => None,
            })
            .collect()
    }

    fn start_reply(group: Uuid, success: bool) -> NetEvent {
        NetEvent::SessionStarted {
            temp_session: group,
            session: group,
            success,
            error: String::new(),
            agents: Vec::new(),
        }
    }

    /// The lines of the chat: (own line, text).
    fn chat_lines(w: &World, group: Uuid) -> Vec<(bool, String)> {
        w.social
            .ims
            .iter()
            .find(|s| s.other == group)
            .map(|s| s.lines.iter().map(|l| (l.kind == ChatKind::OWN, l.text.clone())).collect())
            .unwrap_or_default()
    }

    fn start() -> (u8, String) {
        (dialog::SESSION_GROUP_START, String::new())
    }

    fn send(text: &str) -> (u8, String) {
        (dialog::SESSION_SEND, text.to_owned())
    }

    /// FSFloaterIM::sendMsg / sessionInitReplyReceived: a group chat we
    /// open queues what is typed until its start reply, then sends it in
    /// order. Sent before, the server answered it with "The message is
    /// still being processed".
    #[test]
    fn a_group_message_waits_for_the_start_reply() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        assert_eq!(dialogs(&mut w), [start()]);
        w.send_session_im(group, "one");
        w.send_session_im(group, "two");
        assert!(dialogs(&mut w).is_empty(), "nothing leaves before the start reply");
        assert!(chat_lines(&w, group).is_empty());
        // opening it again while it joins sends no second start
        w.start_group_chat(group, true);
        assert!(dialogs(&mut w).is_empty());
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert_eq!(dialogs(&mut w), [send("one"), send("two")]);
        assert_eq!(chat_lines(&w, group), [(true, "one".into()), (true, "two".into())]);
        // joined: the next one leaves at once
        w.send_session_im(group, "three");
        assert_eq!(dialogs(&mut w), [send("three")]);
    }

    /// A start reply that fails drops the queued text and says so; the next
    /// message joins again.
    #[test]
    fn a_failed_group_start_drops_its_queued_messages_and_the_next_one_joins_again() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        w.send_session_im(group, "lost");
        dialogs(&mut w);
        assert!(w.on_group_event(start_reply(group, false)).is_none());
        assert!(dialogs(&mut w).is_empty());
        let lines = chat_lines(&w, group);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1], (false, aurora_i18n::tr!("world-groups-message-not-sent").to_string()));
        w.send_session_im(group, "again");
        assert_eq!(dialogs(&mut w), [start()]);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert_eq!(dialogs(&mut w), [send("again")]);
    }

    /// LLSessionTimeoutTimer: no start reply in 30 s gives the join up with
    /// "session_initialization_timed_out_error"; a late reply still opens it.
    #[test]
    fn a_group_chat_that_never_starts_times_out() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        w.send_session_im(group, "waiting");
        dialogs(&mut w);
        let sent_at = w.groups.sessions[&group].joining.expect("joining");
        w.expire_group_joins(sent_at + GROUP_START_TIMEOUT - Duration::from_secs(1));
        assert!(chat_lines(&w, group).is_empty(), "not yet");
        w.expire_group_joins(sent_at + GROUP_START_TIMEOUT);
        let timed_out = aurora_i18n::tr!(
            "world-groups-could-not-join-the-session-reason",
            reason = aurora_i18n::tr!("world-groups-session-error-initialization-timed-out").to_string()
        )
        .to_string();
        assert_eq!(
            chat_lines(&w, group),
            [
                (false, timed_out),
                (false, aurora_i18n::tr!("world-groups-message-not-sent").to_string())
            ]
        );
        let s = &w.groups.sessions[&group];
        assert!(s.closed && s.joining.is_none() && s.pending_messages.is_empty());
        w.expire_group_joins(sent_at + GROUP_START_TIMEOUT * 3);
        assert_eq!(chat_lines(&w, group).len(), 2, "said once");
        w.send_session_im(group, "retry");
        assert_eq!(dialogs(&mut w), [start()]);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert_eq!(dialogs(&mut w), [send("retry")]);
    }

    /// A chat joined at login can be accepted through someone's invitation
    /// before its start reply: the server counts us in, so the queue leaves
    /// and the join is not given up later.
    #[test]
    fn an_accepted_invitation_sends_what_a_joining_group_chat_queued() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        w.send_session_im(group, "queued");
        dialogs(&mut w);
        let sent_at = w.groups.sessions[&group].joining.expect("joining");
        let accepted = NetEvent::ChatSessionReply {
            method: SessionMethod::AcceptInvitation,
            session: group,
            result: Some(aurora_llsd::Llsd::default()),
            not_found: false,
        };
        assert!(w.on_group_event(accepted).is_none());
        assert_eq!(dialogs(&mut w), [send("queued")]);
        w.expire_group_joins(sent_at + GROUP_START_TIMEOUT);
        assert!(!w.groups.sessions[&group].closed, "no timeout once accepted");
    }

    /// Leaving the group, or an accepted invitation's 404, ends a chat that
    /// was joining: what it queued is not sent later with the next join.
    #[test]
    fn a_group_chat_ended_while_joining_drops_what_it_queued() {
        let group = Uuid::from_u128(10);
        let not_sent = aurora_i18n::tr!("world-groups-message-not-sent").to_string();
        for gone in [false, true] {
            let mut w = in_builders(group);
            w.start_group_chat(group, true);
            w.send_session_im(group, "queued");
            dialogs(&mut w);
            let ending = if gone {
                NetEvent::ChatSessionReply {
                    method: SessionMethod::AcceptInvitation,
                    session: group,
                    result: None,
                    not_found: true,
                }
            } else {
                NetEvent::GroupDropped(group)
            };
            assert!(w.on_group_event(ending).is_none());
            let s = &w.groups.sessions[&group];
            assert!(s.pending_messages.is_empty() && s.joining.is_none(), "gone={gone}");
            assert_eq!(chat_lines(&w, group).last().map(|(_, t)| t.clone()), Some(not_sent.clone()));
            if gone {
                // the next message joins again and leaves alone
                w.send_session_im(group, "new");
                assert_eq!(dialogs(&mut w), [start()]);
                assert!(w.on_group_event(start_reply(group, true)).is_none());
                assert_eq!(dialogs(&mut w), [send("new")]);
            }
        }
    }

    /// An invitation accepted while a closed chat joins again counts us in:
    /// the queue leaves once, with no second start.
    #[test]
    fn an_accepted_invitation_reopens_a_closed_group_chat() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert!(
            w.on_group_event(NetEvent::SessionClosed {
                session: group,
                reason: String::new(),
            })
            .is_none()
        );
        dialogs(&mut w);
        w.send_session_im(group, "queued");
        assert_eq!(dialogs(&mut w), [start()]);
        let accepted = NetEvent::ChatSessionReply {
            method: SessionMethod::AcceptInvitation,
            session: group,
            result: Some(aurora_llsd::Llsd::default()),
            not_found: false,
        };
        assert!(w.on_group_event(accepted).is_none());
        assert_eq!(dialogs(&mut w), [send("queued")]);
        assert!(!w.groups.sessions[&group].closed);
    }

    /// ForceCloseChatterBoxSession: the conversation stays open, and the
    /// next message joins the chat again instead of going to a session that
    /// no longer has us.
    #[test]
    fn a_closed_group_chat_is_joined_again_before_sending() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        dialogs(&mut w);
        assert!(
            w.on_group_event(NetEvent::SessionClosed {
                session: group,
                reason: String::new(),
            })
            .is_none()
        );
        w.send_session_im(group, "still here?");
        assert_eq!(dialogs(&mut w), [start()]);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert_eq!(dialogs(&mut w), [send("still here?")]);
        assert!(!w.groups.sessions[&group].closed);
    }

    /// The server lost one of our messages (event "message", a generic
    /// code): the next one joins again first. A refusal (muted) does not.
    #[test]
    fn a_lost_group_message_makes_the_next_one_join_again() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        dialogs(&mut w);
        let error = |code: &str| NetEvent::SessionError {
            session: group,
            event: "message".into(),
            error: code.into(),
        };
        assert!(w.on_group_event(error("muted")).is_none());
        w.send_session_im(group, "after a refusal");
        assert_eq!(dialogs(&mut w), [send("after a refusal")]);
        assert!(w.on_group_event(error("generic")).is_none());
        w.send_session_im(group, "after a loss");
        assert_eq!(dialogs(&mut w), [start()]);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        assert_eq!(dialogs(&mut w), [send("after a loss")]);
        assert!(!w.groups.sessions[&group].rejoin);
        w.send_session_im(group, "joined");
        assert_eq!(dialogs(&mut w), [send("joined")]);
    }

    /// A "message" event error of the group chat, with its code.
    fn message_error(group: Uuid, code: &str) -> NetEvent {
        NetEvent::SessionError {
            session: group,
            event: "message".into(),
            error: code.into(),
        }
    }

    /// The server's copy of a message we sent to the group chat.
    fn own_copy(w: &World, group: Uuid, text: &str) -> NetEvent {
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: w.agent_id,
            from_name: "Me Resident".into(),
            to_agent_id: w.agent_id,
            dialog: dialog::SESSION_SEND,
            session_id: group,
            message: text.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        })
    }

    /// A joined group chat we said `text` in.
    fn said(text: &str) -> (World, Uuid) {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.agent_id = Uuid::from_u128(1);
        w.start_group_chat(group, true);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        w.send_session_im(group, text);
        (w, group)
    }

    fn unconfirmed(text: &str) -> (bool, String) {
        (false, aurora_i18n::tr!("world-groups-message-unconfirmed", text = text).to_string())
    }

    /// The server fails on a message but sends it back, before or after the
    /// error: everyone has it, the chat says nothing.
    #[test]
    fn a_group_message_the_server_sent_back_raises_no_notice() {
        for copy_first in [true, false] {
            let (mut w, group) = said("hello");
            let copy = own_copy(&w, group, "hello");
            let error = message_error(group, "generic");
            for event in if copy_first { [copy, error] } else { [error, copy] } {
                w.apply(event);
            }
            w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW * 2);
            assert_eq!(chat_lines(&w, group), [(true, "hello".into())], "copy first: {copy_first}");
        }
    }

    /// No copy a minute after the error: the chat names the message, once.
    #[test]
    fn a_group_message_the_server_never_sent_back_is_told_after_a_minute() {
        let (mut w, group) = said("hello");
        w.apply(message_error(group, "generic"));
        w.expire_unconfirmed_messages(Instant::now());
        assert_eq!(chat_lines(&w, group), [(true, "hello".into())], "not yet");
        for _ in 0..2 {
            w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW);
            assert_eq!(chat_lines(&w, group), [(true, "hello".into()), unconfirmed("hello")]);
        }
    }

    /// The notice quotes the start of a long message, on one line.
    #[test]
    fn the_notice_of_an_unconfirmed_message_quotes_its_start() {
        let text = format!("first\nsecond {}", "é".repeat(200));
        let (mut w, group) = said(&text);
        w.apply(message_error(group, "generic"));
        w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW);
        let quoted = format!("first second {}…", "é".repeat(47));
        assert_eq!(chat_lines(&w, group).pop(), Some(unconfirmed(&quoted)));
    }

    /// A refusal is told at once, and its message is not waited for.
    #[test]
    fn a_refused_group_message_is_told_at_once() {
        let (mut w, group) = said("hello");
        w.apply(message_error(group, "muted"));
        let refused = (false, session_event_error("message", "muted"));
        assert_eq!(chat_lines(&w, group), [(true, "hello".into()), refused.clone()]);
        w.apply(message_error(group, "generic"));
        w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW * 2);
        let unknown = (false, aurora_i18n::tr!("world-groups-message-unconfirmed-unknown").to_string());
        assert_eq!(chat_lines(&w, group), [(true, "hello".into()), refused, unknown]);
    }

    /// The session ended: a rejoin is a new one, and a message of the last
    /// one never answered does not take the copy of the same text sent in it.
    #[test]
    fn a_new_session_does_not_wait_for_the_messages_of_the_last_one() {
        let (mut w, group) = said("hello");
        let closed = NetEvent::SessionClosed {
            session: group,
            reason: String::new(),
        };
        assert!(w.on_group_event(closed).is_none());
        w.send_session_im(group, "hello");
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        let before = chat_lines(&w, group);
        let copy = own_copy(&w, group, "hello");
        w.apply(copy);
        w.apply(message_error(group, "generic"));
        w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW * 2);
        assert_eq!(chat_lines(&w, group), before);
    }

    /// A message already in doubt when the session ended is still told.
    #[test]
    fn a_message_in_doubt_is_told_after_the_session_ended() {
        let (mut w, group) = said("hello");
        w.apply(message_error(group, "generic"));
        let closed = NetEvent::SessionClosed {
            session: group,
            reason: String::new(),
        };
        assert!(w.on_group_event(closed).is_none());
        w.expire_unconfirmed_messages(Instant::now() + super::super::sent_copies::WINDOW);
        assert_eq!(chat_lines(&w, group).pop(), Some(unconfirmed("hello")));
    }

    /// A group we no longer belong to has nothing to join: the message
    /// leaves as before, with its warning.
    #[test]
    fn a_group_we_left_is_not_joined_again() {
        let group = Uuid::from_u128(10);
        let mut w = in_builders(group);
        w.start_group_chat(group, true);
        assert!(w.on_group_event(start_reply(group, true)).is_none());
        dialogs(&mut w);
        assert!(w.on_group_event(NetEvent::GroupDropped(group)).is_none());
        w.send_session_im(group, "bye");
        assert_eq!(dialogs(&mut w), [send("bye")]);
        let last = chat_lines(&w, group).pop().map(|(_, text)| text);
        let warning = aurora_i18n::tr!("world-groups-the-server-closed-this-session-the-message-may-not").to_string();
        assert_eq!(last, Some(warning));
    }

    #[test]
    fn group_list_plan_keeps_none_row_and_detects_empty_filters() {
        let empty: [GroupMembership; 0] = [];
        let plan = plan_group_list(&empty, "", |g| &g.name);
        assert!(!plan.show_none);
        assert_eq!(plan.no_match, None);
        assert!(plan.items.is_empty());

        let plan = plan_group_list(&empty, "foo", |g| &g.name);
        assert!(!plan.show_none);
        assert_eq!(plan.no_match, None);
        assert!(plan.items.is_empty());

        let g1 = GroupMembership {
            id: Uuid::from_u128(1),
            name: "Builders Club".to_string(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        };
        let g2 = GroupMembership {
            id: Uuid::from_u128(2),
            name: "Marketplace Sellers".to_string(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        };
        let list = [g1.clone(), g2.clone()];

        // No filter: shows "None" and both groups
        let plan = plan_group_list(&list, "", |g| &g.name);
        assert!(plan.show_none);
        assert_eq!(plan.no_match, None);
        assert_eq!(plan.items.len(), 2);

        // Matching filter: shows "None" and matching group
        let plan = plan_group_list(&list, "market", |g| &g.name);
        assert!(plan.show_none);
        assert_eq!(plan.no_match, None);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].name, "Marketplace Sellers");

        // Non-matching filter: keeps "None" row and preserves raw case in no_match
        let plan = plan_group_list(&list, "  ZzzzZ  ", |g| &g.name);
        assert!(plan.show_none);
        assert_eq!(plan.no_match.as_deref(), Some("ZzzzZ"));
        assert!(plan.items.is_empty());
    }
}
