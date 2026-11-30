// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatergroupinvite.cpp, newview/llfloatergroupinvite.h,
//   newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   llmessage/llinstantmessage.h, newview/llpanelgroup.cpp,
//   newview/llpanelgroup.h, newview/llpanelgroupbulkban.cpp,
//   newview/llpanelgroupbulkban.h, newview/llpanelgroupgeneral.cpp,
//   newview/llpanelgroupgeneral.h, newview/llpanelgroupinvite.cpp,
//   newview/llpanelgroupinvite.h, newview/llpanelgroupnotices.cpp,
//   newview/llpanelgroupnotices.h, newview/llpanelgrouproles.cpp,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What the viewer knows of the groups whose profile is open, as LLGroupMgr
//! keeps it (indra/newview/llgroupmgr.cpp, originally LGPL 2.1): the member
//! list, the roles, which member has which role, the titles we can wear and
//! the notice list. Each request carries a new request id and only the
//! replies to the latest one are kept (the "stale group or request id"
//! checks); the role / member pairs are asked once the members and the
//! roles are complete, as sendGroupRoleMembersRequest waits for them.

use aurora_net::groups::{GroupMember, GroupRole, GroupTitle, MembersPage, NoticeSummary, RoleMembersPage, RolesPage};
use aurora_net::{NetCommand, NetEvent};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Groups kept at most (MAX_CACHED_GROUPS): the least recently opened one
/// that no profile window shows goes first.
const MAX_CACHED_GROUPS: usize = 20;

/// A member request that never answered (a lost UDP reply; a failed
/// GroupMemberData POST sends `GroupMembersFailed`) stops holding back the
/// next one after this.
const MEMBER_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The notices read, per account: a group's notices are unread once they
/// arrived after its list was first seen and were never opened.
pub const NOTICES_READ_FILE: &str = "group_notices_read.xml";

/// GB_MAX_BANNED_AGENTS: the bans a group holds at most.
pub const MAX_BANNED: usize = 500;

/// What a ban by name did (LLPanelGroupBulkBan::submit's reasons).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct BulkBan {
    pub banned: Vec<Uuid>,
    pub already: Vec<Uuid>,
    pub over_limit: Vec<Uuid>,
    pub myself: bool,
}

/// IM_GROUP_NOTICE_INVENTORY_ACCEPTED / _DECLINED (llinstantmessage.h).
const NOTICE_INVENTORY_ACCEPTED: u8 = 33;
const NOTICE_INVENTORY_DECLINED: u8 = 34;

/// A notice opened (IM_GROUP_NOTICE_REQUESTED, LLPanelGroupNotices::showNotice).
#[derive(Debug, Clone, PartialEq)]
pub struct NoticeView {
    /// The notice asked for (the instant message does not name it).
    pub id: Uuid,
    pub subject: String,
    pub message: String,
    /// The sender's legacy name.
    pub from_name: String,
    pub timestamp: u32,
    /// The attachment's name and asset type.
    pub attachment: Option<(String, u8)>,
    /// Who to answer the attachment's offer, and its transaction.
    offer: Option<(Uuid, Uuid)>,
    /// The attachment was saved to the inventory.
    pub saved: bool,
}

impl NoticeView {
    /// Its attachment is offered to us: a notice the grid sent, not one
    /// sent from here (`GroupData::sent_notice`).
    pub fn offered(&self) -> bool {
        self.offer.is_some()
    }
}

/// A notice just sent (`GroupMgr::add_sent_notice`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SentNotice {
    pub subject: String,
    pub message: String,
    /// Our legacy name.
    pub from: String,
    /// The attachment's name and asset type.
    pub attachment: Option<(String, u8)>,
}

/// One group (LLGroupMgrGroupData).
#[derive(Debug, Default, Clone)]
pub struct GroupData {
    pub members: HashMap<Uuid, GroupMember>,
    /// MemberCount of the replies.
    pub member_total: i32,
    pub members_complete: bool,
    member_request: Option<Uuid>,
    /// By id; the "everyone" role has the nil id.
    pub roles: HashMap<Uuid, GroupRole>,
    role_total: i32,
    pub roles_complete: bool,
    role_request: Option<Uuid>,
    /// The roles of each member, "everyone" included once complete.
    pub member_roles: HashMap<Uuid, Vec<Uuid>>,
    pub role_members_complete: bool,
    role_members_request: Option<Uuid>,
    received_pairs: u32,
    /// Asked before the members and roles were complete (mPendingRoleMemberRequest).
    pending_role_members: bool,
    pub titles: Vec<GroupTitle>,
    titles_request: Option<Uuid>,
    /// The notice list, newest first; None until it answered.
    pub notices: Option<Vec<NoticeSummary>>,
    /// The banned residents and their ban dates (GroupAPIv1); None until
    /// asked.
    pub bans: Option<Vec<(Uuid, f64)>>,
    /// The notice shown, and the one asked for.
    pub notice: Option<NoticeView>,
    asked_notice: Option<Uuid>,
    /// The notices sent from here, under the ids of their places in the
    /// list (`add_sent_notice`): the grid knows them under ids of its own,
    /// so they are shown from what was sent, never asked for (#4325).
    sent_notices: Vec<NoticeView>,
    accessed: u64,
    /// A ban asked before the members and roles were known
    /// (mPendingBanRequest, mPendingBanMemberID): sent once they are; the
    /// resident, then us.
    pending_ban: Option<(Uuid, Uuid)>,
}

impl GroupData {
    /// The members online now (OnlineStatus "Online").
    pub fn online(&self) -> impl Iterator<Item = &GroupMember> {
        self.members
            .values()
            .filter(|m| m.last_seen == aurora_net::groups::LastSeen::Online)
    }

    /// A ban waits for the group's members and roles (mPendingBanRequest).
    pub fn ban_pending(&self) -> bool {
        self.pending_ban.is_some()
    }

    /// The members, their roles and the role / member pairs are all known
    /// (isMemberDataComplete, isRoleDataComplete, isRoleMemberDataComplete).
    fn loaded(&self) -> bool {
        self.members_complete && self.roles_complete && self.role_members_complete && !self.members.is_empty()
    }

    /// A notice of the list sent from here, kept until the list is asked
    /// again: no GroupNoticeRequest finds it.
    pub fn sent_notice(&self, id: Uuid) -> Option<&NoticeView> {
        self.sent_notices.iter().find(|n| n.id == id)
    }

    /// The title we wear (the selected one of GroupTitlesReply), including
    /// a blank one. The group profile combo is what hides that blank title.
    pub fn selected_title(&self) -> Option<&GroupTitle> {
        self.titles.iter().find(|t| t.selected)
    }

    /// The roles of `member`: the owners', the officers', the others by
    /// name, "everyone" last.
    pub fn roles_of(&self, member: &Uuid) -> Vec<&GroupRole> {
        use aurora_net::groups::BuiltinRole;
        let mut v: Vec<&GroupRole> = self
            .member_roles
            .get(member)
            .into_iter()
            .flatten()
            .filter_map(|r| self.roles.get(r))
            .collect();
        v.sort_by_cached_key(|r| {
            let rank = match BuiltinRole::of(&r.name) {
                _ if r.id.is_nil() => 3,
                Some(BuiltinRole::Owners) => 0,
                Some(BuiltinRole::Officers) => 1,
                _ => 2,
            };
            (rank, r.name.to_lowercase())
        });
        v
    }
}

#[derive(Default)]
pub struct GroupMgr {
    pub groups: HashMap<Uuid, GroupData>,
    clock: u64,
    /// Notices read, by group (NOTICES_READ_FILE).
    read: HashMap<Uuid, HashSet<Uuid>>,
    read_path: Option<PathBuf>,
    pub out: Vec<NetCommand>,
    /// (group, resident) banned by `ban_member`, to be told
    /// (the EjectAvatarFromGroup notice).
    pub banned: Vec<(Uuid, Uuid)>,
    /// The groups an open profile window shows (LLGroupMgr's observers):
    /// never dropped from the cache while shown.
    observed: HashSet<Uuid>,
    /// Groups whose member list waits to be asked, oldest first, and the
    /// request out now: one at a time, one a frame at most
    /// (LLGroupMgr::sendCapGroupMembersRequest's lastGroupMemberRequestFrame
    /// and mMemberRequestInFlight).
    members_queue: VecDeque<Uuid>,
    member_in_flight: Option<(Uuid, Instant)>,
}

impl GroupMgr {
    pub fn get(&self, group: &Uuid) -> Option<&GroupData> {
        self.groups.get(group)
    }

    /// Completed member replies supersede profile counts; directory
    /// counts can lag behind both (LLGroupMgr's member count).
    pub(super) fn member_count(&self, id: Uuid, profile: Option<&aurora_net::search::GroupProfile>) -> Option<i64> {
        self.get(&id)
            .filter(|g| g.members_complete)
            .map(|g| i64::from(g.member_total.max(0)))
            .or_else(|| profile.map(|g| i64::from(g.members.max(0))))
    }

    /// What to send this frame, with the next member request when none is
    /// out.
    pub fn take_commands(&mut self) -> Vec<NetCommand> {
        self.pump_members(Instant::now());
        std::mem::take(&mut self.out)
    }

    /// The next queued member request goes out when the last one answered
    /// or timed out. Where the Legacy Viewer drops a request asked while
    /// another is out (and its panel asks again later), Aurora keeps it
    /// waiting: a copied notice opens up to 10 windows in one frame.
    fn pump_members(&mut self, now: Instant) {
        if self
            .member_in_flight
            .is_some_and(|(_, sent)| now.duration_since(sent) < MEMBER_REQUEST_TIMEOUT)
        {
            return;
        }
        self.member_in_flight = None;
        while let Some(group) = self.members_queue.pop_front() {
            // forgotten or answered meanwhile: nothing to ask
            let Some(request) = self.groups.get(&group).and_then(|g| g.member_request) else {
                continue;
            };
            self.member_in_flight = Some((request, now));
            self.out.push(NetCommand::GroupMembersRequest { group, request });
            return;
        }
    }

    /// The groups the profile windows show now (LLGroupMgr::addObserver /
    /// removeObserver of each LLPanelGroup).
    pub fn observe(&mut self, groups: HashSet<Uuid>) {
        self.observed = groups;
    }

    #[cfg(test)]
    pub fn observed(&self) -> &HashSet<Uuid> {
        &self.observed
    }

    /// createGroupData, the least recently opened group that no window
    /// shows dropped past MAX_CACHED_GROUPS (LLGroupMgr::addGroup: "remove
    /// the oldest un-observed group"; with every group shown, none goes and
    /// the cache grows past the limit).
    fn data(&mut self, group: Uuid) -> &mut GroupData {
        if !self.groups.contains_key(&group)
            && self.groups.len() >= MAX_CACHED_GROUPS
            && let Some(oldest) = self
                .groups
                .iter()
                .filter(|(id, _)| !self.observed.contains(id))
                .min_by_key(|(_, g)| g.accessed)
                .map(|(id, _)| *id)
        {
            self.groups.remove(&oldest);
        }
        self.clock += 1;
        let clock = self.clock;
        let g = self.groups.entry(group).or_default();
        g.accessed = clock;
        g
    }

    /// The profile window opened on `group` (LLPanelGroupGeneral::activate,
    /// then the members and roles tabs' activate): the titles, then what
    /// is not complete yet; the notice list for a member
    /// (LLPanelGroupNotices::activate).
    pub fn open(&mut self, group: Uuid, member: bool) {
        if group.is_nil() {
            return;
        }
        self.request_titles(group);
        let g = self.data(group);
        let (members, roles, pairs) = (g.members_complete, g.roles_complete, g.role_members_complete);
        if !members {
            self.request_members(group);
        }
        if !roles {
            self.request_roles(group);
        }
        if !pairs {
            self.request_role_members(group);
        }
        if member {
            self.request_notices(group);
        }
    }

    /// LLGroupActions::refresh: everything forgotten and asked again.
    pub fn refresh(&mut self, group: Uuid, member: bool) {
        self.groups.remove(&group);
        self.open(group, member);
    }

    /// LLFloaterGroupInvite::showForGroup with request_update (a resident
    /// invited from their menu): the group forgotten (clearGroupData), then
    /// what LLPanelGroupInvite::updateLists asks, the roles, their members
    /// and the members (the properties are the profile request).
    pub fn reload_for_invite(&mut self, group: Uuid) {
        if group.is_nil() {
            return;
        }
        self.groups.remove(&group);
        self.request_roles(group);
        self.request_role_members(group);
        self.request_members(group);
    }

    /// Forget a group (LLGroupMgr::clearGroupData), after joining or leaving.
    pub fn clear(&mut self, group: &Uuid) {
        self.groups.remove(group);
    }

    /// Background consumers need members even if only titles or roles were
    /// cached. Preserve a completed list and never restart an in-flight read.
    pub(crate) fn ensure_members(&mut self, group: Uuid) {
        if !group.is_nil() && self.get(&group).is_none_or(|g| !g.members_complete && g.member_request.is_none()) {
            self.request_members(group);
        }
    }

    /// LLGroupMgr::sendCapGroupMembersRequest: a new request id marks the
    /// list pending, and the request waits its turn (`pump_members`).
    pub fn request_members(&mut self, group: Uuid) {
        let request = Uuid::new_v4();
        let g = self.data(group);
        g.members.clear();
        g.members_complete = false;
        g.member_request = Some(request);
        if !self.members_queue.contains(&group) {
            self.members_queue.push_back(group);
        }
    }

    /// sendGroupRoleDataRequest: not again while one is pending.
    pub fn request_roles(&mut self, group: Uuid) {
        let g = self.data(group);
        if g.role_request.is_some() {
            return;
        }
        let request = Uuid::new_v4();
        g.roles.clear();
        g.roles_complete = false;
        g.role_request = Some(request);
        self.out.push(NetCommand::GroupRoleDataRequest { group, request });
    }

    /// sendGroupRoleMembersRequest: kept pending until the members and the
    /// roles are complete.
    fn request_role_members(&mut self, group: Uuid) {
        let g = self.data(group);
        if g.role_members_request.is_some() {
            return;
        }
        if !g.members_complete || !g.roles_complete {
            g.pending_role_members = true;
            return;
        }
        let request = Uuid::new_v4();
        g.member_roles.clear();
        g.received_pairs = 0;
        g.role_members_complete = false;
        g.role_members_request = Some(request);
        self.out.push(NetCommand::GroupRoleMembersRequest { group, request });
    }

    /// sendGroupTitlesRequest: the list starts again.
    fn request_titles(&mut self, group: Uuid) {
        let request = Uuid::new_v4();
        let g = self.data(group);
        g.titles.clear();
        g.titles_request = Some(request);
        self.out.push(NetCommand::GroupTitlesRequest { group, request });
    }

    /// onClickRefreshNotices: the list starts again.
    pub fn request_notices(&mut self, group: Uuid) {
        let g = self.data(group);
        g.notices = None;
        g.sent_notices.clear();
        self.out.push(NetCommand::GroupNoticesListRequest(group));
    }

    /// LLPanelGroupNotices::onSelectNotice: GroupNoticeRequest, and the
    /// notice counts as read. One sent from here is not asked for, on
    /// purpose: onSelectNotice sends the request even for the id that
    /// onClickSendMessage made up, which the grid never answers (#4325).
    pub fn open_notice(&mut self, group: Uuid, notice: Uuid) {
        let g = self.data(group);
        if g.sent_notice(notice).is_some() {
            log::info!("group notice {notice}: sent from here, shown as sent");
            return;
        }
        g.asked_notice = Some(notice);
        self.out.push(NetCommand::GroupNoticeRequest(notice));
        if self.read.entry(group).or_default().insert(notice) {
            self.save_read();
        }
    }

    /// The notices read in a group, set as a whole (the demo's).
    pub fn set_read(&mut self, group: Uuid, ids: Vec<Uuid>) {
        self.read.insert(group, ids.into_iter().collect());
    }

    /// LLGroupMgr::sendGroupMemberEjects: sent, and the members leave our
    /// copy at once (we never eject ourselves).
    pub fn eject(&mut self, group: Uuid, members: Vec<Uuid>, me: Uuid) {
        let members: Vec<Uuid> = members.into_iter().filter(|m| *m != me).collect();
        if members.is_empty() {
            return;
        }
        if let Some(g) = self.groups.get_mut(&group) {
            for m in &members {
                g.members.remove(m);
                g.member_roles.remove(m);
            }
            g.member_total = g.member_total.saturating_sub(members.len() as i32).max(g.members.len() as i32);
        }
        self.out.push(NetCommand::EjectGroupMembers { group, members });
    }

    /// LLPanelGroupMembersSubTab::handleBanMember: the ban (BAN_CREATE), then
    /// the ejection.
    pub fn ban(&mut self, group: Uuid, members: Vec<Uuid>, me: Uuid) {
        let members: Vec<Uuid> = members.into_iter().filter(|m| *m != me).collect();
        if members.is_empty() {
            return;
        }
        if let Some(bans) = self.groups.get_mut(&group).and_then(|g| g.bans.as_mut()) {
            bans.extend(members.iter().map(|m| (*m, 0.0)));
        }
        self.out.push(NetCommand::GroupBans {
            group,
            action: Some(aurora_net::groups::ban::CREATE),
            ids: members.clone(),
            refresh: false,
        });
        self.eject(group, members, me);
    }

    /// LLGroupMgrGroupData::banMemberById, from a group chat's members: a
    /// group whose members and roles are not known yet asks for them and
    /// keeps the ban until they come; a resident not in the list asks for
    /// it once more, then gives up; an owner is never banned. The ban, the
    /// ejection, then the members asked again.
    pub fn ban_member(&mut self, group: Uuid, member: Uuid, me: Uuid) {
        if group.is_nil() || member.is_nil() || member == me {
            return;
        }
        let g = self.data(group);
        if !g.loaded() {
            g.pending_ban = Some((member, me));
            let (members, roles, pairs) = (
                g.members_complete && !g.members.is_empty(),
                g.roles_complete,
                g.role_members_complete,
            );
            if !members {
                self.request_members(group);
            }
            if !roles {
                self.request_roles(group);
            }
            // the pairs, whose reply sends the ban (processGroupRoleMembersReply)
            if !members || !roles || !pairs {
                self.request_role_members(group);
            }
            return;
        }
        let owner = match g.members.get(&member) {
            // isInRole(mOwnerRole): the members' list says it
            Some(m) => m.is_owner,
            None => {
                // not in the list: asked once more, then dropped
                if g.pending_ban.take().is_none() {
                    g.pending_ban = Some((member, me));
                    self.request_members(group);
                    self.request_role_members(group);
                }
                return;
            }
        };
        g.pending_ban = None;
        if owner {
            log::info!("group {group}: an owner is not banned");
            return;
        }
        self.ban(group, vec![member], me);
        self.request_members(group);
        self.request_role_members(group);
        self.banned.push((group, member));
    }

    /// The ban kept by `ban_member`, once the group is known.
    fn send_pending_ban(&mut self, group: Uuid) {
        if let Some((member, me)) = self.groups.get(&group).filter(|g| g.loaded()).and_then(|g| g.pending_ban) {
            self.ban_member(group, member, me);
        }
    }

    /// The ban list (getGroupBanRequestCoro).
    pub fn request_bans(&mut self, group: Uuid) {
        self.out.push(NetCommand::GroupBans {
            group,
            action: None,
            ids: Vec::new(),
            refresh: false,
        });
    }

    /// Lift bans (BAN_DELETE | BAN_UPDATE): gone from our copy at once, the
    /// list asked again.
    pub fn unban(&mut self, group: Uuid, ids: Vec<Uuid>) {
        if ids.is_empty() {
            return;
        }
        if let Some(bans) = self.groups.get_mut(&group).and_then(|g| g.bans.as_mut()) {
            bans.retain(|(id, _)| !ids.contains(id));
        }
        self.out.push(NetCommand::GroupBans {
            group,
            action: Some(aurora_net::groups::ban::DELETE),
            ids,
            refresh: true,
        });
    }

    /// A ban the server took outside this window (a ban in all our groups):
    /// our copy of the list follows, when we have one (createBanEntry /
    /// removeBanEntry).
    pub fn note_ban(&mut self, group: Uuid, agent: Uuid, ban: bool) {
        let Some(bans) = self.groups.get_mut(&group).and_then(|g| g.bans.as_mut()) else {
            return;
        };
        bans.retain(|(id, _)| *id != agent);
        if ban {
            // no date, as `ban` adds them
            bans.push((agent, 0.0));
        }
    }

    /// LLPanelGroupBulkBan::submit: residents banned by name (not ourselves,
    /// not those already banned, up to GB_MAX_BANNED_AGENTS in all), then
    /// ejected; what was left out is returned to be told.
    pub fn ban_residents(&mut self, group: Uuid, ids: Vec<Uuid>, me: Uuid) -> BulkBan {
        let banned: Vec<Uuid> = self
            .groups
            .get(&group)
            .and_then(|g| g.bans.as_ref())
            .map(|b| b.iter().map(|(id, _)| *id).collect())
            .unwrap_or_default();
        let mut out = BulkBan {
            myself: ids.contains(&me),
            ..Default::default()
        };
        let mut list: Vec<Uuid> = Vec::new();
        for id in ids.into_iter().filter(|id| *id != me) {
            if banned.contains(&id) {
                out.already.push(id);
            } else if !list.contains(&id) {
                list.push(id);
            }
        }
        let room = MAX_BANNED.saturating_sub(banned.len());
        if list.len() > room {
            out.over_limit = list.split_off(room);
        }
        if list.is_empty() {
            return out;
        }
        if let Some(bans) = self.groups.get_mut(&group).and_then(|g| g.bans.as_mut()) {
            bans.extend(list.iter().map(|id| (*id, 0.0)));
        }
        self.out.push(NetCommand::GroupBans {
            group,
            action: Some(aurora_net::groups::ban::CREATE),
            ids: list.clone(),
            refresh: true,
        });
        out.banned = list.clone();
        self.eject(group, list, me);
        out
    }

    /// LLGroupMgrGroupData::sendRoleChanges: our copy first, then
    /// GroupRoleUpdate; a new role brings the role data again, a deleted one
    /// the role / member pairs.
    pub fn update_roles(&mut self, group: Uuid, updates: Vec<aurora_net::groups::RoleUpdate>) {
        use aurora_net::groups::role_change;
        if updates.is_empty() {
            return;
        }
        let mut created = false;
        let mut deleted = false;
        if let Some(g) = self.groups.get_mut(&group) {
            for u in &updates {
                match u.kind {
                    role_change::CREATE => {
                        created = true;
                        g.roles.insert(
                            u.role,
                            GroupRole {
                                id: u.role,
                                name: u.name.clone(),
                                title: u.title.clone(),
                                description: u.description.clone(),
                                powers: u.powers,
                                members: 0,
                            },
                        );
                    }
                    role_change::DELETE => {
                        deleted = true;
                        g.roles.remove(&u.role);
                        for roles in g.member_roles.values_mut() {
                            roles.retain(|r| *r != u.role);
                        }
                    }
                    _ => {
                        if let Some(r) = g.roles.get_mut(&u.role) {
                            r.name.clone_from(&u.name);
                            r.title.clone_from(&u.title);
                            r.description.clone_from(&u.description);
                            r.powers = u.powers;
                        }
                    }
                }
            }
        }
        self.out.push(NetCommand::GroupRoleUpdate { group, updates });
        if created {
            if let Some(g) = self.groups.get_mut(&group) {
                g.role_request = None;
            }
            self.request_roles(group);
        }
        if deleted {
            if let Some(g) = self.groups.get_mut(&group) {
                g.role_members_request = None;
            }
            self.request_role_members(group);
        }
    }

    /// LLGroupMgr::sendUpdateGroupInfo.
    pub fn update_info(&mut self, group: Uuid, info: aurora_net::groups::GroupInfo) {
        self.out.push(NetCommand::UpdateGroupInfo { group, info });
    }

    /// applyMemberChanges: the role changes sent (GroupRoleChanges), and our
    /// copy follows.
    pub fn change_roles(&mut self, group: Uuid, changes: Vec<aurora_net::groups::RoleChange>) {
        if changes.is_empty() {
            return;
        }
        if let Some(g) = self.groups.get_mut(&group) {
            for c in &changes {
                let roles = g.member_roles.entry(c.member).or_default();
                if c.add {
                    if !roles.contains(&c.role) {
                        roles.push(c.role);
                    }
                } else {
                    roles.retain(|r| *r != c.role);
                }
                if let Some(r) = g.roles.get_mut(&c.role) {
                    r.members = if c.add { r.members + 1 } else { r.members.saturating_sub(1) };
                }
            }
        }
        self.out.push(NetCommand::GroupRoleChanges { group, changes });
    }

    /// The notices of a group not read yet.
    pub fn unread(&self, group: &Uuid) -> usize {
        let read = self.read.get(group);
        self.groups
            .get(group)
            .and_then(|g| g.notices.as_ref())
            .map_or(0, |list| list.iter().filter(|n| !read.is_some_and(|r| r.contains(&n.id))).count())
    }

    pub fn is_read(&self, group: &Uuid, notice: &Uuid) -> bool {
        self.read.get(group).is_some_and(|r| r.contains(notice))
    }

    /// The account's notices read: an LLSD map of group ids to arrays of
    /// notice ids.
    pub fn load_read(&mut self, path: PathBuf) {
        // what this session already set (the demo's) stays over the file
        let set = std::mem::take(&mut self.read);
        self.read = std::fs::read(&path)
            .ok()
            .and_then(|b| aurora_llsd::from_xml(&b).ok())
            .and_then(|v| {
                v.as_map().map(|m| {
                    m.iter()
                        .filter_map(|(g, ids)| {
                            let g = Uuid::parse_str(g).ok()?;
                            Some((g, ids.as_array().iter().map(|i| i.as_uuid()).filter(|i| !i.is_nil()).collect()))
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
        self.read.extend(set);
        self.read_path = Some(path);
    }

    fn save_read(&self) {
        let Some(path) = &self.read_path else {
            return;
        };
        let mut map = aurora_llsd::Map::new();
        for (g, ids) in &self.read {
            let mut ids: Vec<Uuid> = ids.iter().copied().collect();
            ids.sort();
            map.insert(
                g.to_string(),
                aurora_llsd::Llsd::from(ids.into_iter().map(aurora_llsd::Llsd::from).collect::<Vec<_>>()),
            );
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(path, aurora_llsd::to_xml(&aurora_llsd::Llsd::Map(map))) {
            log::warn!("group notices read: {e}");
        }
    }

    /// IM_GROUP_NOTICE_REQUESTED: the notice asked for, shown; the previous
    /// one's attachment, still offered, is declined (showNotice).
    pub fn on_notice_im(&mut self, im: &aurora_net::InstantMessage) -> bool {
        let Some(bucket) = aurora_net::groups::notice_bucket(&im.binary_bucket) else {
            log::warn!("group notice: malformed binary bucket");
            return true;
        };
        let Some(g) = self.groups.get_mut(&bucket.group) else {
            return true;
        };
        let (subject, message) = aurora_net::groups::notice_text(&im.message);
        log::info!("group notice shown: {subject} (attachment: {})", bucket.has_inventory);
        let id = g.asked_notice.unwrap_or_default();
        if let Some(prev) = g.notice.take()
            && let (Some((from, tx)), false) = (prev.offer, prev.saved)
        {
            self.out.push(offer_answer(from, tx, None));
        }
        let timestamp = g
            .notices
            .as_ref()
            .and_then(|l| l.iter().find(|n| n.id == id))
            .map_or(im.timestamp, |n| n.timestamp);
        g.notice = Some(NoticeView {
            id,
            subject,
            message,
            from_name: im.from_name.clone(),
            timestamp,
            attachment: bucket.has_inventory.then(|| (bucket.item_name.clone(), bucket.asset_type)),
            offer: bucket.has_inventory.then_some((im.from_agent_id, im.session_id)),
            saved: false,
        });
        true
    }

    /// "Open attachment" (LLOfferInfo::forceResponse(IOR_ACCEPT)): into
    /// `folder`, the inventory folder of its type.
    pub fn save_attachment(&mut self, group: Uuid, folder: Uuid) {
        let Some(n) = self.groups.get_mut(&group).and_then(|g| g.notice.as_mut()) else {
            return;
        };
        if let (Some((from, tx)), false) = (n.offer, n.saved) {
            n.saved = true;
            self.out.push(offer_answer(from, tx, Some(folder)));
        }
    }

    /// onClickSendMessage: the notice sent, shown at once in the list (the
    /// server's copy comes with the next refresh) under an id of ours, its
    /// text kept to be read from here (`sent_notice`). `attachment` is the
    /// item's name and asset type.
    pub fn add_sent_notice(&mut self, group: Uuid, sent: SentNotice) {
        let id = Uuid::new_v4();
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as u32);
        let g = self.data(group);
        g.notices.get_or_insert_with(Vec::new).insert(
            0,
            NoticeSummary {
                id,
                timestamp,
                from: sent.from.clone(),
                subject: sent.subject.clone(),
                has_attachment: sent.attachment.is_some(),
                asset_type: sent.attachment.as_ref().map_or(0, |a| a.1),
            },
        );
        g.sent_notices.push(NoticeView {
            id,
            subject: sent.subject,
            message: sent.message,
            from_name: sent.from,
            timestamp,
            attachment: sent.attachment,
            offer: None,
            saved: false,
        });
        self.read.entry(group).or_default().insert(id);
    }

    /// LLGroupMgr::sendGroupTitleUpdate: sent, and our copy follows at once.
    pub fn set_title(&mut self, group: Uuid, role: Uuid) {
        self.out.push(NetCommand::GroupTitleUpdate { group, role });
        self.title_sent(group, role);
    }

    /// Also used by scripted title changes after the common action guard.
    pub fn title_sent(&mut self, group: Uuid, role: Uuid) {
        if let Some(g) = self.groups.get_mut(&group) {
            for t in &mut g.titles {
                t.selected = t.role == role;
            }
        }
    }

    /// Whether the event was one of ours.
    pub fn on_event(&mut self, ev: &NetEvent) -> bool {
        match ev {
            NetEvent::GroupMembers(page) => self.on_members(page),
            NetEvent::GroupMembersFailed { request } => {
                if self.member_in_flight.is_some_and(|(r, _)| r == *request) {
                    self.member_in_flight = None;
                }
            }
            NetEvent::GroupRoles(page) => self.on_roles(page),
            NetEvent::GroupRoleMembers(page) => self.on_role_members(page),
            NetEvent::GroupTitles { group, request, titles } => match self.groups.get_mut(group) {
                Some(g) if g.titles_request == Some(*request) => g.titles.extend(titles.iter().cloned()),
                _ => log::warn!("group titles: stale group or request id"),
            },
            NetEvent::GroupBanList { group, bans } => {
                if let Some(g) = self.groups.get_mut(group) {
                    g.bans = Some(bans.clone());
                }
            }
            NetEvent::GroupNotices { group, notices } => {
                if let Some(g) = self.groups.get_mut(group) {
                    // the list can arrive in several packets, and more than
                    // once: each notice once, newest first
                    let list = g.notices.get_or_insert_with(Vec::new);
                    for n in notices {
                        if !list.iter().any(|k| k.id == n.id) {
                            list.push(n.clone());
                        }
                    }
                    list.sort_by_key(|n| std::cmp::Reverse(n.timestamp));
                    // the first list of a group: what it holds is not new
                    if !self.read.contains_key(group) {
                        self.read.insert(*group, list.iter().map(|n| n.id).collect());
                        self.save_read();
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// processGroupMembersReply / processCapGroupMembersResponse.
    fn on_members(&mut self, page: &MembersPage) {
        // an answer, stale or not, frees the way for the next request
        if self.member_in_flight.is_some_and(|(request, _)| request == page.request) {
            self.member_in_flight = None;
        }
        let Some(g) = self.groups.get_mut(&page.group).filter(|g| g.member_request == Some(page.request)) else {
            log::warn!("group members: stale group or request id");
            return;
        };
        if page.whole {
            g.members.clear();
        }
        g.member_total = page.total;
        for m in &page.members {
            g.members.insert(m.id, m.clone());
        }
        if g.members.len() == page.total.max(0) as usize {
            g.members_complete = true;
            g.member_request = None;
            // "if group members are loaded while titles are missing, load
            // the titles"
            if g.titles.is_empty() {
                self.request_titles(page.group);
            }
            self.after_complete(page.group);
        }
    }

    /// processGroupRoleDataReply.
    fn on_roles(&mut self, page: &RolesPage) {
        let Some(g) = self.groups.get_mut(&page.group).filter(|g| g.role_request == Some(page.request)) else {
            log::warn!("group roles: stale group or request id");
            return;
        };
        g.role_total = page.total;
        for r in &page.roles {
            g.roles.insert(r.id, r.clone());
        }
        if g.roles.len() == g.role_total.max(0) as usize {
            g.roles_complete = true;
            g.role_request = None;
            self.after_complete(page.group);
        }
    }

    /// The role / member pairs asked while the members or roles were
    /// missing go out once both are complete.
    fn after_complete(&mut self, group: Uuid) {
        if let Some(g) = self.groups.get_mut(&group)
            && g.pending_role_members
            && g.members_complete
            && g.roles_complete
        {
            g.pending_role_members = false;
            self.request_role_members(group);
        }
    }

    /// processGroupRoleMembersReply: pairs of an unknown role or member are
    /// dropped; once all arrived, everyone also has the "everyone" role.
    fn on_role_members(&mut self, page: &RoleMembersPage) {
        let Some(g) = self
            .groups
            .get_mut(&page.group)
            .filter(|g| g.role_members_request == Some(page.request))
        else {
            log::warn!("group role members: stale group or request id");
            return;
        };
        if page.total_pairs > 0 {
            for (role, member) in &page.pairs {
                if role.is_nil() || member.is_nil() {
                    continue;
                }
                if g.roles.contains_key(role) && g.members.contains_key(member) {
                    g.member_roles.entry(*member).or_default().push(*role);
                }
            }
            g.received_pairs += page.pairs.len() as u32;
        }
        if g.received_pairs == page.total_pairs {
            if g.roles.contains_key(&Uuid::nil()) {
                for m in g.members.keys() {
                    g.member_roles.entry(*m).or_default().push(Uuid::nil());
                }
            } else {
                log::warn!("group role members: everyone role not found");
            }
            g.role_members_complete = true;
            g.role_members_request = None;
            self.send_pending_ban(page.group);
        }
    }
}

/// The answer to a notice attachment's offer (sendReceiveResponse with
/// IM_GROUP_NOTICE: accepted with the destination folder, or declined).
pub(super) fn offer_answer(from: Uuid, tx: Uuid, folder: Option<Uuid>) -> NetCommand {
    NetCommand::SendImDialog {
        to: from,
        dialog: if folder.is_some() {
            NOTICE_INVENTORY_ACCEPTED
        } else {
            NOTICE_INVENTORY_DECLINED
        },
        id: tx,
        message: String::new(),
        bucket: folder.map_or_else(|| vec![0], |f| f.as_bytes().to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::groups::LastSeen;

    const G: Uuid = Uuid::from_u128(1);

    #[test]
    fn background_members_load_an_incomplete_cached_group_only_once() {
        let mut mgr = GroupMgr::default();
        mgr.data(G).roles_complete = true;
        mgr.ensure_members(G);
        let pending = mgr.get(&G).unwrap().member_request;
        assert!(pending.is_some());
        assert!(matches!(mgr.take_commands().as_slice(), [NetCommand::GroupMembersRequest { group, .. }] if *group == G));
        mgr.ensure_members(G);
        assert_eq!(mgr.get(&G).unwrap().member_request, pending);
        assert!(mgr.take_commands().is_empty());
        let data = mgr.data(G);
        data.member_request = None;
        data.members_complete = true;
        mgr.ensure_members(G);
        mgr.ensure_members(Uuid::nil());
        assert!(mgr.take_commands().is_empty());
    }

    fn member(id: u128, online: bool) -> GroupMember {
        GroupMember {
            id: Uuid::from_u128(id),
            contribution: 0,
            powers: 0,
            title: "Member".into(),
            last_seen: if online { LastSeen::Online } else { LastSeen::Date(2026, 9, 12) },
            is_owner: false,
        }
    }

    fn role(id: u128, name: &str) -> GroupRole {
        GroupRole {
            id: Uuid::from_u128(id),
            name: name.into(),
            title: String::new(),
            description: String::new(),
            powers: 0,
            members: 0,
        }
    }

    fn request_of(cmds: &[NetCommand], pick: fn(&NetCommand) -> Option<Uuid>) -> Uuid {
        cmds.iter().find_map(pick).expect("request sent")
    }

    #[test]
    fn an_invitation_from_a_menu_asks_the_roles_and_members_again_without_titles_or_notices() {
        let mut mgr = GroupMgr::default();
        mgr.open(G, true);
        let first = request_of(&mgr.take_commands(), |c| match c {
            NetCommand::GroupMembersRequest { request, .. } => Some(*request),
            _ => None,
        });
        mgr.reload_for_invite(G);
        // the first member list answers (stale now), freeing the way
        mgr.on_event(&NetEvent::GroupMembers(Box::new(MembersPage {
            group: G,
            request: first,
            total: 0,
            members: Vec::new(),
            whole: true,
        })));
        let cmds = mgr.take_commands();
        assert!(
            cmds.iter()
                .any(|c| matches!(c, NetCommand::GroupRoleDataRequest { group, .. } if *group == G))
        );
        assert!(
            cmds.iter()
                .any(|c| matches!(c, NetCommand::GroupMembersRequest { group, .. } if *group == G))
        );
        assert!(
            !cmds.iter().any(|c| matches!(
                c,
                NetCommand::GroupTitlesRequest { .. } | NetCommand::GroupNoticesListRequest(_) | NetCommand::GroupRoleMembersRequest { .. }
            )),
            "{cmds:?}"
        );
        assert!(!mgr.get(&G).is_some_and(|g| g.roles_complete || g.members_complete));
    }

    #[test]
    fn opening_asks_titles_members_roles_and_notices_then_pairs_once_both_are_complete() {
        let mut mgr = GroupMgr::default();
        mgr.open(G, true);
        let cmds = mgr.take_commands();
        assert!(matches!(cmds[0], NetCommand::GroupTitlesRequest { group, .. } if group == G));
        assert!(cmds.iter().any(|c| matches!(c, NetCommand::GroupNoticesListRequest(g) if *g == G)));
        assert!(
            !cmds.iter().any(|c| matches!(c, NetCommand::GroupRoleMembersRequest { .. })),
            "pairs wait"
        );
        let members = request_of(&cmds, |c| match c {
            NetCommand::GroupMembersRequest { request, .. } => Some(*request),
            _ => None,
        });
        let roles = request_of(&cmds, |c| match c {
            NetCommand::GroupRoleDataRequest { request, .. } => Some(*request),
            _ => None,
        });

        // a stale reply is dropped
        let stale = MembersPage {
            group: G,
            request: Uuid::from_u128(99),
            total: 1,
            members: vec![member(10, true)],
            whole: false,
        };
        assert!(mgr.on_event(&NetEvent::GroupMembers(Box::new(stale))));
        assert!(mgr.get(&G).unwrap().members.is_empty());

        // members in two packets
        for m in [member(10, true), member(11, false)] {
            mgr.on_event(&NetEvent::GroupMembers(Box::new(MembersPage {
                group: G,
                request: members,
                total: 2,
                members: vec![m],
                whole: false,
            })));
        }
        let g = mgr.get(&G).unwrap();
        assert!(g.members_complete);
        assert_eq!(g.online().count(), 1);
        // the titles again ("members loaded while titles are missing"), the
        // pairs still waiting for the roles
        let cmds = mgr.take_commands();
        assert!(cmds.iter().all(|c| matches!(c, NetCommand::GroupTitlesRequest { .. })), "{cmds:?}");

        mgr.on_event(&NetEvent::GroupRoles(Box::new(RolesPage {
            group: G,
            request: roles,
            total: 2,
            roles: vec![role(0, "Everyone"), role(5, "Officers")],
        })));
        let cmds = mgr.take_commands();
        let pairs = request_of(&cmds, |c| match c {
            NetCommand::GroupRoleMembersRequest { request, .. } => Some(*request),
            _ => None,
        });
        mgr.on_event(&NetEvent::GroupRoleMembers(Box::new(RoleMembersPage {
            group: G,
            request: pairs,
            total_pairs: 2,
            pairs: vec![(Uuid::from_u128(5), Uuid::from_u128(10)), (Uuid::from_u128(6), Uuid::from_u128(10))],
        })));
        let g = mgr.get(&G).unwrap();
        assert!(g.role_members_complete);
        let names: Vec<&str> = g.roles_of(&Uuid::from_u128(10)).iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Officers", "Everyone"], "unknown role dropped, everyone last");
        assert_eq!(g.roles_of(&Uuid::from_u128(11)).len(), 1);

        // a second opening asks only the titles (and the notices)
        mgr.open(G, false);
        let cmds = mgr.take_commands();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(cmds[0], NetCommand::GroupTitlesRequest { .. }));
    }

    #[test]
    fn the_capability_list_replaces_and_completes() {
        let mut mgr = GroupMgr::default();
        mgr.open(G, false);
        let cmds = mgr.take_commands();
        assert!(
            !cmds.iter().any(|c| matches!(c, NetCommand::GroupNoticesListRequest(_))),
            "no notices for a guest"
        );
        let request = request_of(&cmds, |c| match c {
            NetCommand::GroupMembersRequest { request, .. } => Some(*request),
            _ => None,
        });
        mgr.on_event(&NetEvent::GroupMembers(Box::new(MembersPage {
            group: G,
            request,
            total: 3,
            members: vec![member(10, true), member(11, true), member(12, false)],
            whole: true,
        })));
        let g = mgr.get(&G).unwrap();
        assert!(g.members_complete);
        assert_eq!(g.online().count(), 2);
    }

    /// GroupTitlesReply is stored as it arrives. A blank title is not
    /// dropped here (the net parser used to drop it; the profile combo
    /// hides it).
    #[test]
    fn an_empty_title_stays_in_the_profile_data() {
        let mut mgr = GroupMgr::default();
        mgr.open(G, true);
        let cmds = mgr.take_commands();
        let request = request_of(&cmds, |c| match c {
            NetCommand::GroupTitlesRequest { request, .. } => Some(*request),
            _ => None,
        });
        mgr.on_event(&NetEvent::GroupTitles {
            group: G,
            request,
            titles: vec![
                GroupTitle {
                    title: String::new(),
                    role: Uuid::from_u128(6),
                    selected: true,
                },
                GroupTitle {
                    title: "Member".into(),
                    role: Uuid::nil(),
                    selected: false,
                },
            ],
        });
        let blank = mgr.get(&G).unwrap().selected_title().unwrap();
        assert!(blank.title.is_empty());
        assert_eq!(blank.role, Uuid::from_u128(6));
        assert_eq!(mgr.get(&G).unwrap().titles.len(), 2);
    }

    #[test]
    fn titles_follow_our_choice_and_notices_come_once_newest_first() {
        let mut mgr = GroupMgr::default();
        mgr.open(G, true);
        let cmds = mgr.take_commands();
        let request = request_of(&cmds, |c| match c {
            NetCommand::GroupTitlesRequest { request, .. } => Some(*request),
            _ => None,
        });
        let title = |role: u128, selected| GroupTitle {
            title: format!("t{role}"),
            role: Uuid::from_u128(role),
            selected,
        };
        mgr.on_event(&NetEvent::GroupTitles {
            group: G,
            request,
            titles: vec![title(0, true), title(5, false)],
        });
        mgr.set_title(G, Uuid::from_u128(5));
        assert!(matches!(mgr.take_commands()[..], [NetCommand::GroupTitleUpdate { role, .. }] if role == Uuid::from_u128(5)));
        assert_eq!(mgr.get(&G).unwrap().selected_title().unwrap().role, Uuid::from_u128(5));

        let notice = |id: u128, t: u32| NoticeSummary {
            id: Uuid::from_u128(id),
            timestamp: t,
            from: String::new(),
            subject: String::new(),
            has_attachment: false,
            asset_type: 0,
        };
        mgr.on_event(&NetEvent::GroupNotices {
            group: G,
            notices: vec![notice(1, 10), notice(2, 30)],
        });
        mgr.on_event(&NetEvent::GroupNotices {
            group: G,
            notices: vec![notice(2, 30), notice(3, 20)],
        });
        let ids: Vec<u128> = mgr
            .get(&G)
            .unwrap()
            .notices
            .as_ref()
            .unwrap()
            .iter()
            .map(|n| n.id.as_u128())
            .collect();
        assert_eq!(ids, [2, 3, 1]);
    }

    #[test]
    fn at_most_twenty_groups_are_kept() {
        let mut mgr = GroupMgr::default();
        for i in 1..=21u128 {
            mgr.open(Uuid::from_u128(i), false);
        }
        assert_eq!(mgr.groups.len(), MAX_CACHED_GROUPS);
        assert!(mgr.get(&Uuid::from_u128(1)).is_none(), "the oldest one went");
        assert!(mgr.get(&Uuid::from_u128(21)).is_some());
    }

    #[test]
    fn a_group_a_window_shows_is_kept_past_twenty() {
        let mut mgr = GroupMgr::default();
        mgr.observe([Uuid::from_u128(1)].into());
        for i in 1..=21u128 {
            mgr.open(Uuid::from_u128(i), false);
        }
        assert!(mgr.get(&Uuid::from_u128(1)).is_some(), "shown in a window");
        assert!(mgr.get(&Uuid::from_u128(2)).is_none(), "the oldest one not shown went");
        // every group shown: none goes, the cache grows
        mgr.observe((1..=22u128).map(Uuid::from_u128).collect());
        mgr.open(Uuid::from_u128(22), false);
        assert_eq!(mgr.groups.len(), MAX_CACHED_GROUPS + 1);
    }
    /// Answer what the manager asked: the members (owners marked), the
    /// "everyone" role, and the pairs once asked.
    fn answer(mgr: &mut GroupMgr, members: &[(u128, bool)]) -> Vec<NetCommand> {
        let mut sent = Vec::new();
        for _ in 0..4 {
            let cmds = mgr.take_commands();
            if cmds.is_empty() {
                break;
            }
            for c in &cmds {
                let ev = match c {
                    NetCommand::GroupMembersRequest { group, request } => NetEvent::GroupMembers(Box::new(MembersPage {
                        group: *group,
                        request: *request,
                        total: members.len() as i32,
                        members: members
                            .iter()
                            .map(|(id, owner)| GroupMember {
                                is_owner: *owner,
                                ..member(*id, true)
                            })
                            .collect(),
                        whole: true,
                    })),
                    NetCommand::GroupRoleDataRequest { group, request } => NetEvent::GroupRoles(Box::new(RolesPage {
                        group: *group,
                        request: *request,
                        total: 1,
                        roles: vec![role(0, "Everyone")],
                    })),
                    NetCommand::GroupRoleMembersRequest { group, request } => NetEvent::GroupRoleMembers(Box::new(RoleMembersPage {
                        group: *group,
                        request: *request,
                        total_pairs: 0,
                        pairs: Vec::new(),
                    })),
                    _ => continue,
                };
                mgr.on_event(&ev);
            }
            sent.extend(cmds);
        }
        sent
    }

    fn banned_and_ejected(cmds: &[NetCommand], who: Uuid) -> bool {
        cmds.iter().any(
            |c| matches!(c, NetCommand::GroupBans { action: Some(a), ids, .. } if *a == aurora_net::groups::ban::CREATE && ids == &[who]),
        ) && cmds
            .iter()
            .any(|c| matches!(c, NetCommand::EjectGroupMembers { members, .. } if members == &[who]))
    }

    #[test]
    fn a_ban_from_a_chat_waits_for_the_group_then_goes_out() {
        let (me, bob) = (Uuid::from_u128(1), Uuid::from_u128(10));
        let mut mgr = GroupMgr::default();
        mgr.ban_member(G, bob, me);
        assert!(mgr.get(&G).is_some_and(GroupData::ban_pending));
        assert!(!banned_and_ejected(&mgr.out, bob), "nothing sent before the group is known");
        let cmds = answer(&mut mgr, &[(1, false), (10, false), (12, true)]);
        assert!(banned_and_ejected(&cmds, bob), "{cmds:?}");
        assert!(!mgr.get(&G).is_some_and(GroupData::ban_pending));
        assert_eq!(mgr.banned, [(G, bob)]);
    }

    #[test]
    fn a_ban_from_a_chat_never_reaches_an_owner_ourselves_or_a_stranger() {
        let me = Uuid::from_u128(1);
        let mut mgr = GroupMgr::default();
        mgr.ban_member(G, Uuid::from_u128(12), me);
        let cmds = answer(&mut mgr, &[(1, false), (10, false), (12, true)]);
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, NetCommand::GroupBans { .. } | NetCommand::EjectGroupMembers { .. })),
            "{cmds:?}"
        );
        mgr.ban_member(G, me, me);
        assert!(mgr.take_commands().is_empty());
        // not in the list: asked once more, then given up
        mgr.ban_member(G, Uuid::from_u128(77), me);
        let cmds = answer(&mut mgr, &[(1, false), (10, false), (12, true)]);
        assert!(cmds.iter().any(|c| matches!(c, NetCommand::GroupMembersRequest { .. })));
        assert!(!cmds.iter().any(|c| matches!(c, NetCommand::GroupBans { .. })));
        assert!(!mgr.get(&G).is_some_and(GroupData::ban_pending));
        assert!(mgr.banned.is_empty());
    }

    /// onClickSendMessage's row has an id of ours that the grid does not
    /// know: it is read from what was sent, never asked for, and goes with
    /// the next list (#4325).
    #[test]
    fn a_notice_sent_from_here_is_read_from_what_was_sent_never_asked() {
        let mut mgr = GroupMgr::default();
        mgr.add_sent_notice(
            G,
            SentNotice {
                subject: "Party".into(),
                message: "Tonight at 8".into(),
                from: "Ann Resident".into(),
                attachment: Some(("Invitation".into(), 7)),
            },
        );
        let d = mgr.get(&G).expect("group");
        let row = d.notices.as_ref().and_then(|l| l.first()).cloned().expect("listed at once");
        assert_eq!((row.subject.as_str(), row.from.as_str()), ("Party", "Ann Resident"));
        assert!(row.has_attachment && row.asset_type == 7);
        let n = d.sent_notice(row.id).expect("kept");
        assert_eq!((n.subject.as_str(), n.message.as_str()), ("Party", "Tonight at 8"));
        assert_eq!(n.attachment, Some(("Invitation".into(), 7)));
        assert!(!n.offered(), "nothing to save");
        assert!(mgr.is_read(&G, &row.id));
        mgr.open_notice(G, row.id);
        assert!(mgr.take_commands().is_empty(), "no GroupNoticeRequest for it");
        // a notice of the grid's is still asked for
        let other = Uuid::from_u128(77);
        mgr.open_notice(G, other);
        assert!(matches!(&mgr.take_commands()[..], [NetCommand::GroupNoticeRequest(id)] if *id == other));
        mgr.request_notices(G);
        assert!(
            mgr.get(&G).and_then(|d| d.sent_notice(row.id)).is_none(),
            "the list's copy replaces it"
        );
    }

    /// #4964's "Copy to other groups": each group's window sends its own
    /// notice (`GroupAction::SendNotice` with its group, app.rs), so each
    /// group's list shows its own row at once, read from what was sent.
    #[test]
    fn a_notice_copied_to_another_group_is_listed_in_each_group() {
        let mut mgr = GroupMgr::default();
        let second = Uuid::from_u128(0x4964);
        for (g, subject) in [(G, "Party"), (second, "Party (copy)")] {
            mgr.add_sent_notice(
                g,
                SentNotice {
                    subject: subject.into(),
                    message: "Tonight at 8".into(),
                    from: "Ann Resident".into(),
                    attachment: None,
                },
            );
        }
        for (g, subject) in [(G, "Party"), (second, "Party (copy)")] {
            let d = mgr.get(&g).expect("group");
            let row = d.notices.as_ref().and_then(|l| l.first()).cloned().expect("listed at once");
            assert_eq!(row.subject, subject);
            assert_eq!(d.sent_notice(row.id).map(|n| n.subject.as_str()), Some(subject));
            mgr.open_notice(g, row.id);
            assert!(mgr.take_commands().is_empty(), "read from what was sent, never asked");
        }
    }

    /// #4964 review: a copy opens up to 10 windows in one frame; their
    /// member lists are asked one at a time, as LLGroupMgr does.
    #[test]
    fn member_lists_are_asked_one_at_a_time() {
        let mut mgr = GroupMgr::default();
        let groups: Vec<Uuid> = (1..=3u128).map(Uuid::from_u128).collect();
        for g in &groups {
            mgr.open(*g, false);
        }
        let asked = |cmds: &[NetCommand]| -> Vec<(Uuid, Uuid)> {
            cmds.iter()
                .filter_map(|c| match c {
                    NetCommand::GroupMembersRequest { group, request } => Some((*group, *request)),
                    _ => None,
                })
                .collect()
        };
        let first = asked(&mgr.take_commands());
        assert_eq!(first.len(), 1, "one request out");
        assert_eq!(first[0].0, groups[0]);
        assert!(asked(&mgr.take_commands()).is_empty(), "the next waits for the answer");
        mgr.on_event(&NetEvent::GroupMembers(Box::new(MembersPage {
            group: groups[0],
            request: first[0].1,
            total: 0,
            members: Vec::new(),
            whole: true,
        })));
        let second = asked(&mgr.take_commands());
        assert_eq!(second.iter().map(|a| a.0).collect::<Vec<_>>(), [groups[1]]);
        // no answer: the next one goes after the time-out
        mgr.pump_members(Instant::now() + MEMBER_REQUEST_TIMEOUT + Duration::from_secs(1));
        let third = asked(&std::mem::take(&mut mgr.out));
        assert_eq!(third.iter().map(|a| a.0).collect::<Vec<_>>(), [groups[2]]);
        // a request that failed frees the way at once, not after the time-out
        let third = third[0].1;
        mgr.request_members(groups[0]);
        mgr.on_event(&NetEvent::GroupMembersFailed { request: third });
        assert_eq!(asked(&mgr.take_commands()).iter().map(|a| a.0).collect::<Vec<_>>(), [groups[0]]);
        // a group forgotten while waiting is not asked
        mgr.request_members(groups[0]);
        mgr.clear(&groups[0]);
        mgr.member_in_flight = None;
        assert!(asked(&mgr.take_commands()).is_empty());
    }

    /// The failure event has to get through `World::apply`, which routes the
    /// network events to the group data (#4964 review: it was dropped there,
    /// so the queue waited the whole time-out).
    #[test]
    fn a_failed_member_request_frees_the_queue_through_the_world() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (a, b) = (Uuid::from_u128(0xA), Uuid::from_u128(0xB));
        world.group_data.open(a, false);
        world.group_data.open(b, false);
        let asked = |cmds: Vec<NetCommand>| -> Vec<(Uuid, Uuid)> {
            cmds.into_iter()
                .filter_map(|c| match c {
                    NetCommand::GroupMembersRequest { group, request } => Some((group, request)),
                    _ => None,
                })
                .collect()
        };
        let first = asked(world.group_data.take_commands());
        assert_eq!(first.len(), 1, "one request out");
        assert!(
            world.apply(NetEvent::GroupMembersFailed { request: first[0].1 }).is_none(),
            "kept by the world"
        );
        let second = asked(world.group_data.take_commands());
        assert_eq!(second.iter().map(|r| r.0).collect::<Vec<_>>(), [b], "the next one goes at once");
    }
}
