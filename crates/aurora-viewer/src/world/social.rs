// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llagent.cpp, newview/llavataractions.cpp,
//   newview/llavataractions.h, llmessage/llavatarname.cpp,
//   llmessage/llavatarname.h,
//   llmessage/llavatarnamecache.cpp, llmessage/llavatarnamecache.h,
//   newview/llcallingcard.cpp, newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterimnearbychathandler.h, newview/llimview.cpp,
//   llinventory/lluserrelations.cpp, newview/llviewermenu.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, offline IM conversations) and
//     Tonya Souther (FS:TS, online notices in chat) after a patch by Peyton
//     Menges
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Friends, name cache and instant-message sessions.

use super::ChatLine;
use super::names::{AvatarNames, NameScope};
use super::transcripts::{LineClock, SessionLog};
use aurora_llsd::Llsd;
use std::collections::{HashMap, VecDeque};
use uuid::Uuid;

/// LLRelationship rights bits.
pub mod rights {
    pub const ONLINE_STATUS: i32 = 1;
    pub const MAP_LOCATION: i32 = 2;
    pub const MODIFY_OBJECTS: i32 = 4;
}

#[derive(Debug, Clone)]
pub struct Friend {
    pub id: Uuid,
    pub online: bool,
    /// Rights we granted (1 online status, 2 map, 4 modify objects).
    pub rights_given: i32,
    pub rights_has: i32,
}

/// The friends list, with an index by id that the first lookup builds and
/// any change drops (`DerefMut`): "is this one a friend?" walked the whole
/// list, asked for each avatar around several times a frame (the mini-maps'
/// dots, the name plates, People), and for each row of the contact lists.
#[derive(Default)]
pub struct Friends {
    list: Vec<Friend>,
    by_id: std::sync::OnceLock<FriendIndex>,
}

/// Where each friend is first listed, and whether one is listed more than
/// once (the login's list is kept as it comes, `Social::from_login`).
struct FriendIndex {
    first: HashMap<Uuid, usize>,
    twice: bool,
}

impl Friends {
    fn index(&self) -> &FriendIndex {
        self.by_id.get_or_init(|| {
            let mut first = HashMap::with_capacity(self.list.len());
            let mut twice = false;
            // from the end: the first one listed is the one kept
            for (at, f) in self.list.iter().enumerate().rev() {
                twice |= first.insert(f.id, at).is_some();
            }
            FriendIndex { first, twice }
        })
    }

    /// The friend `id`, the first one listed should it be listed twice.
    pub fn get(&self, id: &Uuid) -> Option<&Friend> {
        // AURORA_UI_STEADY=0|alt: the whole list walked, to compare
        if crate::ui_steady::old() {
            return self.list.iter().find(|f| f.id == *id);
        }
        self.index().first.get(id).and_then(|&at| self.list.get(at))
    }

    /// Whether an entry of the friend `id` passes `test`: any of them should
    /// the friend be listed twice (each with the rights the login gave it),
    /// as the walk of the list answered.
    pub fn any_entry(&self, id: &Uuid, test: impl Fn(&Friend) -> bool) -> bool {
        let listed = |f: &&Friend| f.id == *id;
        // AURORA_UI_STEADY=0|alt: the whole list walked, to compare
        if crate::ui_steady::old() {
            return self.list.iter().filter(listed).any(test);
        }
        let index = self.index();
        let Some(&at) = index.first.get(id) else {
            return false;
        };
        if !index.twice {
            return self.list.get(at).is_some_and(test);
        }
        self.list.get(at..).is_some_and(|rest| rest.iter().filter(listed).any(test))
    }

    pub fn has(&self, id: &Uuid) -> bool {
        self.get(id).is_some()
    }
}

impl std::ops::Deref for Friends {
    type Target = Vec<Friend>;
    fn deref(&self) -> &Vec<Friend> {
        &self.list
    }
}

impl std::ops::DerefMut for Friends {
    /// Whatever changes the list, the index is built again at the next lookup.
    fn deref_mut(&mut self) -> &mut Vec<Friend> {
        self.by_id.take();
        &mut self.list
    }
}

impl<'a> IntoIterator for &'a Friends {
    type Item = &'a Friend;
    type IntoIter = std::slice::Iter<'a, Friend>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut Friends {
    type Item = &'a mut Friend;
    type IntoIter = std::slice::IterMut<'a, Friend>;
    fn into_iter(self) -> Self::IntoIter {
        // (through DerefMut: the index goes)
        std::ops::DerefMut::deref_mut(self).iter_mut()
    }
}

impl From<Vec<Friend>> for Friends {
    fn from(list: Vec<Friend>) -> Self {
        Friends {
            list,
            by_id: std::sync::OnceLock::new(),
        }
    }
}

impl std::fmt::Debug for Friends {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

#[derive(Debug, Clone)]
pub struct ImSession {
    pub other: Uuid,
    /// The lines, oldest first, within `MAX_CHAT`: history read from the
    /// transcript, then the chat server's, then this session's.
    pub lines: VecDeque<ChatLine>,
    /// Follows `lines` for the view.
    pub clock: LineClock,
    pub unread: usize,
    #[allow(dead_code)] // draft of an IM session, not kept by the UI yet
    pub input: String,
    /// Its transcript: file, history asked, lines waiting for the file.
    pub log: SessionLog,
}

impl ImSession {
    pub fn new(other: Uuid) -> ImSession {
        ImSession {
            other,
            lines: VecDeque::new(),
            clock: LineClock::default(),
            unread: 0,
            input: String::new(),
            log: SessionLog::default(),
        }
    }
}

#[derive(Default)]
pub struct Social {
    pub friends: Friends,
    /// Legacy names ("First Last", UUIDNameReply / IM headers).
    pub names: HashMap<Uuid, String>,
    /// Display names (LLAvatarNameCache).
    pub avatar_names: AvatarNames,
    /// Online / offline notices waiting for the friend's name (id, online, since).
    online_notices: Vec<(Uuid, bool, std::time::Instant)>,
    pub ims: Vec<ImSession>,
    /// IM session to focus in the conversations window.
    pub focus_im: Option<Uuid>,
    /// A message kept while we were offline arrived, for
    /// FSOpenIMContainerOnOfflineMessage (LLIMMgr::addMessage): the app
    /// takes it and opens the Conversations window with the option.
    pub offline_ims: bool,
    /// The session of `focus_im` takes the keyboard too, not only the view:
    /// a conversation the user opened or started, as the Legacy Viewer's
    /// FSFloaterIM::show → setFocus(true) → focusFirstItem. A call leaves it
    /// false, so the keyboard stays where it was.
    pub focus_im_to_type: bool,
    /// Server-assigned IDs of conferences we started. The UI keeps the same
    /// window and draft when its temporary ID is replaced.
    pub conference_rekeys: Vec<(Uuid, Uuid)>,
    /// Residents whose last word was an automatic response
    /// (IM_DO_NOT_DISTURB_AUTO_RESPONSE), until their next ordinary IM: a
    /// hint of do not disturb for their status dot (`ui/presence.rs`).
    pub auto_responded: std::collections::HashSet<Uuid>,
    /// Residents typing in their conversation with us (IM_TYPING_START),
    /// since their last start: FSFloaterIM::processIMTyping, cleared by
    /// IM_TYPING_STOP, their message or OTHER_TYPING_TIMEOUT.
    typing: HashMap<Uuid, std::time::Instant>,
    /// Grants of rights to friends waiting for the server's answer.
    pub rights_sync: super::friend_rights::RightsSync,
}

/// How long a resident's "is typing" lasts without a new start
/// (OTHER_TYPING_TIMEOUT, fsfloaterim.cpp).
pub const OTHER_TYPING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(9);

pub fn format_name(first: &str, last: &str) -> String {
    if last.is_empty() || last.eq_ignore_ascii_case("resident") {
        first.to_owned()
    } else {
        format!("{first} {last}")
    }
}

impl Social {
    pub fn from_login(raw: &Llsd) -> Social {
        let mut s = Social::default();
        for b in raw["buddy-list"].as_array() {
            let id = b["buddy_id"].as_uuid();
            if id.is_nil() {
                continue;
            }
            s.friends.push(Friend {
                id,
                online: false,
                rights_given: b["buddy_rights_given"].as_i32(),
                rights_has: b["buddy_rights_has"].as_i32(),
            });
            s.want_name(id);
        }
        s
    }

    /// Queue a name lookup (missing or expired name).
    pub fn want_name(&mut self, id: Uuid) {
        self.avatar_names.want(&id);
    }

    /// A teleport can be requested from anyone but a friend known to be
    /// offline (LLAvatarActions::canRequestTeleport,
    /// indra/newview/llavataractions.cpp).
    pub fn can_request_teleport(&self, id: &Uuid) -> bool {
        self.friends.get(id).is_none_or(|f| f.online)
    }

    /// Complete name ("Jane Doe (janedoe)"), else the legacy name, of
    /// someone met in the world (`NameScope::World`).
    pub fn name_of(&self, id: &Uuid) -> String {
        self.name_in(NameScope::World, id)
    }

    /// `name_of` for a name shown in `scope`.
    pub fn name_in(&self, scope: NameScope, id: &Uuid) -> String {
        self.avatar_names
            .complete_in(scope, id)
            .or_else(|| self.names.get(id).cloned())
            .unwrap_or_else(|| "…".into())
    }

    /// The display name alone (LLAvatarName::getDisplayName), for the rows
    /// that show the username elsewhere or not at all.
    pub fn display_name_of(&self, id: &Uuid) -> String {
        self.display_name_in(NameScope::World, id)
    }

    /// `display_name_of` for a name shown in `scope`.
    pub fn display_name_in(&self, scope: NameScope, id: &Uuid) -> String {
        let names = &self.avatar_names;
        names
            .get_in(scope, id)
            .map(|n| n.display(&names.options))
            .or_else(|| self.names.get(id).cloned())
            .unwrap_or_else(|| "…".into())
    }

    /// Friends going on / off line; their notices wait for the names.
    pub fn set_online(&mut self, ids: &[Uuid], online: bool) {
        let now = std::time::Instant::now();
        for f in self.friends.iter_mut() {
            if ids.contains(&f.id) && f.online != online {
                f.online = online;
                self.online_notices.push((f.id, online, now));
            }
        }
    }

    /// Online / offline notices whose name is known (or after 10 s without).
    pub fn take_online_notices(&mut self) -> Vec<(Uuid, String, bool)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.online_notices.len() {
            let (id, online, since) = self.online_notices[i];
            let known = self.avatar_names.get(&id).is_some() || self.names.contains_key(&id);
            if known || since.elapsed().as_secs() >= 10 {
                self.online_notices.remove(i);
                // the notice names the friend whatever `@shownames`
                // (LLFloaterIMNearbyChatHandler leaves ONLINE_STATUS alone)
                out.push((id, online_text(&self.name_in(NameScope::Roster, &id), online), online));
            } else {
                i += 1;
            }
        }
        out
    }

    pub fn is_friend(&self, id: &Uuid) -> bool {
        self.friends.has(id)
    }

    /// is_agent_mappable / LLAvatarTracker::isBuddyOnline: received rights,
    /// never the permissions we grant the other resident.
    pub fn can_map_friend(&self, id: Uuid) -> bool {
        self.friends
            .any_entry(&id, |f| f.online && f.rights_has & rights::MAP_LOCATION != 0)
    }

    /// LLAgent::isGrantedProxy (indra/newview/llagent.cpp): `owner` is a
    /// friend who lets us modify their objects (LLCollectProxyBuddies,
    /// llcallingcard.cpp: the rights received, never those we grant), so
    /// LLAgent::allowOperation lets us act as them on their items.
    pub fn grants_modify(&self, owner: Uuid) -> bool {
        !owner.is_nil()
            && self
                .friends
                .iter()
                .any(|f| f.id == owner && f.rights_has & rights::MODIFY_OBJECTS != 0)
    }

    /// LLAvatarTracker::formFriendship: a new friend sees the other online
    /// both ways until rights change.
    pub fn form_friendship(&mut self, id: Uuid) {
        if id.is_nil() || self.is_friend(&id) {
            return;
        }
        self.friends.push(Friend {
            id,
            online: false,
            rights_given: rights::ONLINE_STATUS,
            rights_has: rights::ONLINE_STATUS,
        });
        self.want_name(id);
    }

    /// The friendship ended (terminateBuddy / processTerminateFriendship).
    pub fn end_friendship(&mut self, id: &Uuid) -> bool {
        let before = self.friends.len();
        self.friends.retain(|f| f.id != *id);
        self.rights_sync.forget(id);
        self.friends.len() != before
    }

    /// A conversation with this avatar exists.
    pub fn has_session(&self, other: &Uuid) -> bool {
        self.ims.iter().any(|s| s.other == *other)
    }

    pub fn session_mut(&mut self, other: Uuid) -> &mut ImSession {
        if let Some(i) = self.ims.iter().position(|s| s.other == other) {
            return &mut self.ims[i];
        }
        self.want_name(other);
        self.ims.push(ImSession::new(other));
        let n = self.ims.len() - 1;
        &mut self.ims[n]
    }

    pub fn total_unread(&self) -> usize {
        self.ims.iter().map(|s| s.unread).sum()
    }

    /// A resident started (true) or stopped typing to us.
    pub fn set_typing(&mut self, id: Uuid, typing: bool) {
        if typing {
            self.typing.insert(id, std::time::Instant::now());
        } else {
            self.typing.remove(&id);
        }
    }

    /// The resident is typing to us now.
    pub fn is_typing(&self, id: &Uuid) -> bool {
        self.typing.get(id).is_some_and(|t| t.elapsed() < OTHER_TYPING_TIMEOUT)
    }

    /// The conversation with unread lines whose last line is the newest.
    pub fn latest_unread(&self) -> Option<Uuid> {
        self.ims
            .iter()
            .filter(|s| s.unread > 0)
            .max_by_key(|s| s.lines.back().map(|l| l.time))
            .map(|s| s.other)
    }
}

/// A friend's online / offline notice, "`name` is online." (FriendOnlineOffline,
/// on_avatar_name_cache_notify in llcallingcard.cpp).
fn online_text(name: &str, online: bool) -> String {
    if online {
        aurora_i18n::tr!("world-social-is-online", n = name.to_string())
    } else {
        aurora_i18n::tr!("world-social-is-offline", n = name.to_string())
    }
}

/// The same notice as a line of nearby chat (OnlineOfflinetoNearbyChat): the
/// name is a link to the resident, as on the radar's lines. The Legacy Viewer
/// writes it as a CHAT_TYPE_RADAR line from the friend
/// (on_avatar_name_cache_notify), whose name the chat history makes clickable
/// (FIRE-1439, FSChatHistoryHeader in fschathistory.cpp). The link ends after
/// its verb, so the text that follows it stays text in every language.
pub fn online_chat_line(id: Uuid, online: bool) -> String {
    online_text(&format!("secondlife:///app/agent/{id}/about"), online)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearby_chat_line_of_a_friend_online_links_their_name() {
        let id = Uuid::from_u128(0x2a);
        let link = format!("secondlife:///app/agent/{id}/about");
        for online in [true, false] {
            let line = online_chat_line(id, online);
            assert!(line.starts_with(&link), "{line}");
            // the same words as the toast's, the name aside
            assert_eq!(line.replacen(&link, "Jane Doe", 1), online_text("Jane Doe", online));
        }
    }

    /// Only a friend known to be offline refuses: a resident who is no
    /// friend has no known state, as in LLAvatarActions::canRequestTeleport.
    #[test]
    fn a_teleport_can_be_requested_from_all_but_an_offline_friend() {
        let friend = |n, online| Friend {
            id: Uuid::from_u128(n),
            online,
            rights_given: 0,
            rights_has: 0,
        };
        let social = Social {
            friends: vec![friend(1, true), friend(2, false)].into(),
            ..Social::default()
        };
        assert!(social.can_request_teleport(&Uuid::from_u128(1)));
        assert!(!social.can_request_teleport(&Uuid::from_u128(2)));
        assert!(social.can_request_teleport(&Uuid::from_u128(3)));
    }

    /// The index follows every change of the list, and answers as the walk
    /// of the list did: the first one listed.
    #[test]
    fn the_friends_index_follows_the_list() {
        let friend = |n, online| Friend {
            id: Uuid::from_u128(n),
            online,
            rights_given: 0,
            rights_has: 0,
        };
        let id = Uuid::from_u128;
        let mut friends = Friends::from(vec![friend(1, true), friend(2, false), friend(1, false)]);
        assert!(friends.get(&id(1)).is_some_and(|f| f.online), "the first one listed");
        assert!(friends.has(&id(2)) && !friends.has(&id(3)));
        assert!(friends.any_entry(&id(1), |f| !f.online), "any of its entries");
        assert!(!friends.any_entry(&id(2), |f| f.online) && !friends.any_entry(&id(3), |_| true));
        friends.push(friend(3, true));
        assert!(friends.has(&id(3)), "pushed");
        friends.retain(|f| f.id != id(2));
        assert!(!friends.has(&id(2)), "removed");
        assert!(friends.get(&id(3)).is_some_and(|f| f.online), "moved in the list");
        for f in friends.iter_mut() {
            f.online = !f.online;
        }
        assert!(friends.get(&id(3)).is_some_and(|f| !f.online), "changed in place");
        *friends = vec![friend(4, true)];
        assert!(friends.has(&id(4)) && !friends.has(&id(1)), "replaced");
        assert!(friends.any_entry(&id(4), |f| f.online), "listed once");
        friends.clear();
        assert!(!friends.has(&id(4)), "cleared");
    }
}
