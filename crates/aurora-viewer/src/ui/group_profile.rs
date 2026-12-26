// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llpanelgroup.cpp, newview/llpanelgroup.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloatergroup.cpp, newview/fsfloatergroup.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llagent.cpp, newview/llagent.h,
//   newview/llfloatergroupinvite.cpp,
//   newview/llfloatergroupinvite.h, newview/llgroupactions.cpp,
//   newview/llgroupactions.h, newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   newview/llpanelgroupbulkban.cpp, newview/llpanelgroupbulkban.h,
//   newview/llpanelgroupexperiences.cpp, newview/llpanelgroupexperiences.h,
//   newview/llpanelgroupgeneral.cpp, newview/llpanelgroupgeneral.h,
//   newview/llpanelgrouplandmoney.cpp, newview/llpanelgrouplandmoney.h,
//   newview/llpanelgrouproles.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/panel_group_info_sidetray.xml,
//   newview/skins/default/xui/en/panel_group_roles.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Group profile window (LLPanelGroup, indra/newview/llpanelgroup.cpp,
//! llpanelgroupgeneral.cpp, llpanelgrouproles.cpp, llgroupactions.cpp,
//! fsfloatergroup.cpp, originally LGPL 2.1). A group's name opens it like LLGroupActions::show
//! (the "group ... inspect" links of Firestorm): "About Land", the build
//! window, the search results, the People window. One window per group,
//! like the Legacy Viewer's standalone group floaters (FSFloaterGroup, on by
//! default with FSUseStandaloneGroupFloater): a group already open is
//! raised, another opens its own window beside it, each with its own tab,
//! notice draft and edits.
//!
//! Two looks, chosen by the "Profiles" row of Preferences › Aurora:
//! - Aurora: a header with the insignia over its blurred banner, the
//!   group's identity, badges and actions, then tabs (`group_profile/`):
//!   Home (charter, latest notices, members online, "Me in this group")
//!   and Members (the list, read only for now);
//! - classic: the general information of LLPanelGroupGeneral drawn by the
//!   group pane of "Search" (`search/details.rs`), for a member its "My
//!   Group Settings" (`home::me`), then collapsing sections, as the Legacy
//!   Viewer's accordions: the members (the Aurora window's list),
//!   Administration (roles, identity, abilities, bans, invitations, with an
//!   administration ability), notices, land and experiences.
//!
//! "Create a group" (`group_profile/create.rs`) is a version of the same
//! window: the header and the identity cards, or Firestorm's creation panel.
//!
//! The data: GroupProfileReply (`world.search.groups`), our membership
//! (`world.groups`) and LLGroupMgr's members, roles, titles and notices
//! (`world.group_data`), the land and accounts of LLPanelGroupLandMoney
//! (`world.group_money`). Experiences are not ported yet.

mod abilities;
mod admin_members;
mod administration;
pub mod create;
mod experiences;
mod home;
mod invite;
mod land;
mod members;
mod notices;
mod view;

// a notice's attachment drawn the same on its notification card
pub(crate) use notices::{asset_label, attachment_icon};

use super::place_details::Ctx;
use super::search::SearchAction;
use super::widgets::{self, Floater};
use crate::world::World;
use egui::Vec2;
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

/// Ask for the profile of a group from anywhere in the interface (a link, a
/// name); the app opens it at the end of the frame.
pub fn request_open(ctx: &egui::Context, id: Uuid) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("aurora_open_group_profile"), id));
}

pub fn take_open_request(ctx: &egui::Context) -> Option<Uuid> {
    ctx.data_mut(|d| d.remove_temp::<Uuid>(egui::Id::unique("aurora_open_group_profile")))
}

/// Ask for the "Create a group" window (LLGroupActions::createGroup) from
/// anywhere in the interface; the app opens it at the end of the frame.
pub fn request_create(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("aurora_create_group"), true));
}

pub fn take_create_request(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("aurora_create_group")))
        .unwrap_or(false)
}

/// What the window asks the app to do (the rest goes through the context
/// actions: chat, leave, profiles, block the chat).
pub enum GroupAction {
    /// The pane of "Search" asked something (the classic look).
    Search(SearchAction),
    /// LLGroupMgr's data of the group, asked when the window opens on it or
    /// when our membership changed (`world.group_data.open`).
    Load { group: Uuid, member: bool },
    /// The groups the windows show now, once that changed
    /// (`world.group_data.observe`).
    Observe(HashSet<Uuid>),
    /// "Refresh": the profile and the data again (LLGroupActions::refresh).
    Refresh { group: Uuid, member: bool },
    /// JoinGroupRequest, confirmed.
    Join(Uuid),
    /// The notice list again (onClickRefreshNotices).
    RefreshNotices(Uuid),
    /// GroupNoticeRequest (onSelectNotice).
    OpenNotice { group: Uuid, notice: Uuid },
    /// The notice's attachment, accepted into the inventory.
    SaveAttachment(Uuid),
    /// "Copy to other groups" of a draft: each group's window opened on a
    /// new notice holding it (`GroupProfileUi::copy_notice`).
    CopyNotice { draft: notices::Compose, groups: Vec<Uuid> },
    /// send_group_notice: subject, message, (item, owner) attached.
    SendNotice {
        group: Uuid,
        subject: String,
        message: String,
        item: Option<(Uuid, Uuid)>,
    },
    /// GroupRoleUpdate: the role changes saved.
    UpdateRoles {
        group: Uuid,
        updates: Vec<aurora_net::groups::RoleUpdate>,
    },
    /// UpdateGroupInfo: the identity saved.
    UpdateInfo { group: Uuid, info: aurora_net::groups::GroupInfo },
    /// CreateGroupRequest, confirmed: the trimmed name and the identity.
    Create { name: String, info: aurora_net::groups::GroupInfo },
    /// The ban list asked (GroupAPIv1).
    RequestBans(Uuid),
    /// Bans lifted.
    Unban { group: Uuid, ids: Vec<Uuid> },
    /// Residents banned by name (LLPanelGroupBulkBan).
    BanResidents { group: Uuid, ids: Vec<Uuid> },
    /// EjectGroupMemberRequest, confirmed.
    Eject { group: Uuid, members: Vec<Uuid> },
    /// The ban (GroupAPIv1), then the ejection, confirmed.
    Ban { group: Uuid, members: Vec<Uuid> },
    /// GroupRoleChanges.
    ChangeRoles {
        group: Uuid,
        changes: Vec<aurora_net::groups::RoleChange>,
    },
    /// InviteGroupRequest: (invitee, role) pairs.
    Invite { group: Uuid, invites: Vec<(Uuid, Uuid)> },
    /// The invitation opened from a resident's menu
    /// (LLFloaterGroupInvite::showForGroup, request_update): our groups and
    /// this group's data asked again.
    ReloadForInvite(Uuid),
    /// "Call" (LLGroupActions::startCall), once group voice is there
    /// (`Env::group_calls`).
    Call(Uuid),
    /// ActivateGroup (nil: none).
    Activate(Uuid),
    /// GroupTitleUpdate.
    SetTitle { group: Uuid, role: Uuid },
    /// SetGroupAcceptNotices (LLAgent::setUserGroupFlags).
    SetFlags {
        group: Uuid,
        accept_notices: bool,
        list_in_profile: bool,
    },
    /// "See in People": the groups tab, filtered on this name.
    ShowInPeople(String),
    /// The "Land and L$" tab shown (LLPanelGroupLandMoney::activate): the
    /// parcels and the page shown asked.
    LoadLand {
        group: Uuid,
        ledger: aurora_net::group_money::Ledger,
    },
    /// Another page of the accounts shown (onClickTab).
    LandPage {
        group: Uuid,
        ledger: aurora_net::group_money::Ledger,
    },
    /// A week earlier or later (onClickEarlier / onClickLater).
    LandStep {
        group: Uuid,
        ledger: aurora_net::group_money::Ledger,
        earlier: bool,
    },
    /// applyContribution: our land given to the group, checked.
    SetContribution { group: Uuid, contribution: i32 },
    /// "Map" of a parcel (onMapButton): its global position.
    ShowOnMap { x: f64, y: f64 },
    /// "About Land" on a parcel of a region nearby.
    AboutLand { x: f64, y: f64 },
    /// The experiences the group owns asked (LLPanelGroupExperiences::activate).
    LoadExperiences(Uuid),
    /// "Profile" of an experience: the experience profile window.
    ExperienceProfile(Uuid),
}

/// The tabs of the Aurora look.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Home,
    Members,
    Notices,
    Land,
    Experiences,
    Admin,
}

/// The confirmation of "Join" (LLGroupActions::join's notifications).
#[derive(Clone, Debug, PartialEq)]
enum Confirm {
    /// JoinGroupNoCost / JoinGroupCanAfford.
    Join { group: Uuid, name: String, fee: i32 },
    /// JoinGroupCannotAfford.
    CannotAfford { name: String, fee: i32 },
    /// JoinedTooManyGroups.
    TooManyGroups,
}

/// One group's profile window (an FSFloaterGroup instance, keyed by the
/// group's id): what it shows and what is being written in it, kept until
/// it closes.
#[derive(Default)]
pub struct GroupWindow {
    pub(super) group: Uuid,
    /// Its floater's id, made once.
    win_id: String,
    open: bool,
    raise: bool,
    /// Frames to wait before raising (a copy's windows, one per frame in
    /// their order): egui's move_to_top keeps the remembered order of the
    /// layers raised in the same frame, even from the last session, so the
    /// last one opened could end up behind the others.
    raise_after: u8,
    /// Frames left to scroll the classic window to the section of the tab a
    /// `show_*` asked for (while the section unfolds; the Aurora window
    /// ignores it).
    reveal: u8,
    pub(super) tab: Tab,
    /// The data was asked, as member or not: asked again when the
    /// membership changes or the data was forgotten.
    loaded: Option<bool>,
    pub(super) members: members::MembersState,
    pub(super) notices: notices::NoticesState,
    pub(super) land: land::LandState,
    pub(super) experiences: experiences::ExperiencesState,
    pub(super) admin: administration::AdminState,
    /// The classic title ("Group Profile - [NAME]") and the name it was
    /// made from.
    title: (String, String),
    /// Asked while drawing, done by the owner after the window: the
    /// residents shown without a picture, the invitation.
    pics: Vec<Uuid>,
    invite: bool,
    /// The other groups whose windows hold a notice being written (a copy
    /// replaces it), told by the owner before the window draws.
    pub(super) drafting: BTreeSet<Uuid>,
}

#[derive(Default)]
pub struct GroupProfileUi {
    /// The open profile windows, one per group, in the order they opened.
    windows: Vec<GroupWindow>,
    /// The group whose window was opened or raised last (the demo's
    /// `show_*`).
    latest: Option<Uuid>,
    /// The groups the windows showed when the group data was last told
    /// (`GroupAction::Observe`).
    observed: HashSet<Uuid>,
    confirm: Option<Confirm>,
    /// "Invite to the group".
    pub invite: invite::InviteUi,
    /// "Create a group".
    pub create: create::GroupCreateUi,
    /// Profile pictures of the residents shown (drained by the app).
    pub wanted_pics: HashSet<Uuid>,
    pic_budget: super::nameplate::PictureBudget,
    pics_asked: HashSet<Uuid>,
}

/// What the window draws with, besides the world.
pub struct Env<'a> {
    pub avatar_pics: &'a HashMap<Uuid, egui::TextureHandle>,
    /// "Profiles" of Preferences › Aurora set to the classic window.
    pub classic: bool,
    /// Seconds, for the pace of the picture requests.
    pub now: f64,
    /// Group voice calls can be started ("Call" is greyed until then).
    pub group_calls: bool,
}

impl GroupProfileUi {
    /// "Invite" of a group's sheet in People (LLGroupActions::invite): the
    /// profile on that group, its invitation open.
    pub fn open_with_invite(&mut self, world: &mut World, id: Uuid) {
        self.open(world, id);
        if self.is_shown(id) {
            self.open_invite(id);
        }
    }

    /// LLGroupActions::show → FSFloaterGroup::openGroupFloater: the group's
    /// own window, raised as it is when already open, its profile asked
    /// again.
    pub fn open(&mut self, world: &mut World, id: Uuid) {
        if id.is_nil() {
            return;
        }
        world.search.request_group(id);
        match self.windows.iter_mut().find(|w| w.group == id) {
            Some(w) => {
                w.open = true;
                w.raise = true;
            }
            None => {
                self.windows.push(GroupWindow::new(id));
                // observed before its first frame asks for its data, so that
                // a batch of copies does not evict its own groups from the
                // cache (LLPanelGroup::setGroupID adds the observer before
                // the tabs ask)
                self.observed = self.windows.iter().map(|w| w.group).collect();
                world.group_data.observe(self.observed.clone());
            }
        }
        self.latest = Some(id);
    }

    /// "Copy to other groups": each group's window, opened or raised, on a
    /// new notice holding the draft (one that was being written there is
    /// replaced, as the menu said). Only our groups where we may still send
    /// notices, `MAX_COPY` at most; each is sent from its own window.
    pub fn copy_notice(&mut self, world: &mut World, draft: notices::Compose, groups: Vec<Uuid>) {
        let mut done = HashSet::new();
        for id in groups {
            if done.len() >= notices::MAX_COPY || !notices::may_send(world, id) || !done.insert(id) {
                continue;
            }
            self.open(world, id);
            let step = done.len() as u8;
            if let Some(w) = self.windows.iter_mut().find(|w| w.group == id) {
                w.show_tab(Tab::Notices);
                w.notices.selected = None;
                w.notices.compose = Some(notices::copied(&draft, world));
                // raised one per frame in this order: the last in front
                w.raise = false;
                w.raise_after = step;
            }
        }
    }

    /// The window opened or raised last.
    fn current(&mut self) -> Option<&mut GroupWindow> {
        let id = self.latest?;
        self.windows.iter_mut().find(|w| w.group == id)
    }

    /// Open the Administration tab, on Group identity when `identity` (the
    /// demo's captures).
    pub fn show_admin(&mut self, identity: bool) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Admin);
            if identity {
                w.admin.section = administration::Section::Identity;
            }
        }
    }

    /// Open the Administration tab on Banned residents (the demo's
    /// captures).
    pub fn show_bans(&mut self) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Admin);
            w.admin.section = administration::Section::Bans;
        }
    }

    /// Open the Experiences tab (the demo's captures).
    pub fn show_experiences(&mut self) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Experiences);
        }
    }

    /// Open the "Land and L$" tab on a page of the accounts (the demo's
    /// captures).
    pub fn show_land(&mut self, ledger: aurora_net::group_money::Ledger) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Land);
            w.land.ledger = ledger;
        }
    }

    /// Open the Notices tab (the demo's captures), on a new notice when
    /// `compose`.
    pub fn show_notices(&mut self, compose: bool) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Notices);
            if compose {
                w.notices.compose = Some(Default::default());
            }
        }
    }

    /// Choose a notice of the Notices tab, as a click on its row does (the
    /// demo's captures); the caller asks for it (`GroupAction::OpenNotice`).
    pub fn choose_notice(&mut self, id: Uuid) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Notices);
            w.notices.selected = Some(id);
            w.notices.compose = None;
        }
    }

    /// Open the Members tab with a member selected (the demo's captures).
    pub fn show_member(&mut self, id: Uuid) {
        if let Some(w) = self.current() {
            w.show_tab(Tab::Members);
            w.members.selected = Some(id);
        }
    }

    /// A window shows this group.
    pub fn is_shown(&self, group: Uuid) -> bool {
        self.windows.iter().any(|w| w.group == group && w.open)
    }

    /// The floater id of this group's window, while it is open.
    pub fn window_id(&self, group: Uuid) -> Option<&str> {
        self.windows.iter().find(|w| w.group == group && w.open).map(|w| w.win_id.as_str())
    }

    /// Join from search or the profile through the same confirmation,
    /// without needing to open the profile (LLGroupActions::join).
    pub fn join(&mut self, world: &World, group: Uuid) {
        let v = view::View::of(world, group);
        if v.member.is_none() && v.profile.is_some_and(|g| g.open_enrollment) {
            self.ask_join(world, &v, group);
        }
    }

    /// processCreateGroupReply: the new group's profile opened, or the
    /// refusal shown by the creation window.
    pub fn on_created(&mut self, world: &mut World, group: Uuid, success: bool, message: &str) {
        if let Some(id) = self.create.on_reply(group, success, message) {
            self.open(world, id);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, c: &mut Ctx, env: &Env) -> Vec<GroupAction> {
        let mut actions = self.create.show(ctx, c, env);
        // "Invite to group" of a resident's menu: the group picker, and the
        // chosen group's data asked again
        self.invite.group_picker(ctx, c.p, c.world);
        if let Some(group) = self.invite.take_reload() {
            actions.push(GroupAction::ReloadForInvite(group));
        }
        let drafting: BTreeSet<Uuid> = self
            .windows
            .iter()
            .filter(|w| w.notices.compose.is_some())
            .map(|w| w.group)
            .collect();
        for i in 0..self.windows.len() {
            let w = &mut self.windows[i];
            w.drafting = drafting.iter().copied().filter(|g| *g != w.group).collect();
            self.profile_window(ctx, c, env, i, &mut actions);
        }
        // FSFloaterGroup is not single_instance: a closed window goes, with
        // what was written in it
        self.windows.retain(|w| w.open);
        self.observe(&mut actions);
        // the invitations are windows of their own (LLFloaterGroupInvite, one
        // per group), with or without the group's profile
        self.invite.show(ctx, c, env.avatar_pics, &mut actions);
        self.confirm_dialog(ctx, c.p, &mut actions);
        actions
    }

    /// The group data told which groups the windows show, when that changed
    /// (LLGroupMgr's observers: their data stays in the cache).
    fn observe(&mut self, actions: &mut Vec<GroupAction>) {
        let same = self.windows.len() == self.observed.len() && self.windows.iter().all(|w| self.observed.contains(&w.group));
        if !same {
            self.observed = self.windows.iter().map(|w| w.group).collect();
            actions.push(GroupAction::Observe(self.observed.clone()));
        }
    }

    /// The profile window `i`, then what it asked of the rest: pictures (a
    /// few new residents a second, as the People window does), the
    /// invitation, Join.
    fn profile_window(&mut self, ctx: &egui::Context, c: &mut Ctx, env: &Env, i: usize, actions: &mut Vec<GroupAction>) {
        let picking = self.windows[i].admin.picking_insignia();
        let header = self.windows[i].show(ctx, c, env, actions);
        let Self {
            windows,
            pics_asked,
            pic_budget,
            wanted_pics,
            ..
        } = self;
        let w = &mut windows[i];
        for id in w.pics.drain(..) {
            if pics_asked.contains(&id) || pic_budget.take(env.now) {
                pics_asked.insert(id);
                wanted_pics.insert(id);
            }
        }
        let (group, invite) = (w.group, std::mem::take(&mut w.invite));
        // the insignia picker is one window ("texture_picker"): the one just
        // opened takes it from the other group windows
        if !picking && w.admin.picking_insignia() {
            for (j, other) in windows.iter_mut().enumerate() {
                if j != i {
                    other.admin.stop_picking_insignia();
                }
            }
        }
        match header {
            Some(view::Header::Join) => self.join(c.world, group),
            Some(view::Header::Invite) => self.open_invite(group),
            None if invite => self.open_invite(group),
            None => {}
        }
    }

    /// The resident pickers of the invitation and of each window's
    /// Administration (they search the world), after the windows.
    pub fn dialogs(
        &mut self,
        ctx: &egui::Context,
        p: &crate::theme::Palette,
        world: &mut World,
        images: &HashMap<Uuid, egui::TextureHandle>,
    ) -> HashSet<Uuid> {
        self.invite.picker(ctx, p, world);
        let mut wanted = HashSet::new();
        for w in &mut self.windows {
            wanted.extend(w.admin.dialogs(ctx, p, world, images));
        }
        wanted.extend(self.create.picker(ctx, p, world, images));
        wanted
    }

    /// "Invite" of the head and of the Members tab (LLGroupActions::invite).
    fn open_invite(&mut self, group: Uuid) {
        self.invite.open(group, Vec::new());
    }
}

impl GroupWindow {
    fn new(group: Uuid) -> Self {
        GroupWindow {
            group,
            win_id: format!("group_profile-{group}"),
            open: true,
            raise: true,
            ..Default::default()
        }
    }

    /// A tab asked from outside (the demo's captures): the classic window
    /// scrolls to its section.
    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.reveal = REVEAL_FRAMES;
    }

    /// A row on screen has no picture yet: the owner asks for it at its
    /// pace.
    pub(super) fn want_pic(&mut self, id: Uuid) {
        self.pics.push(id);
    }

    /// "Invite" of the head, the Members tab and Administration
    /// (LLGroupActions::invite), opened by the owner after the window.
    pub(super) fn open_invite(&mut self) {
        self.invite = true;
    }

    /// The window, and what its header asked (Join, Invite).
    fn show(&mut self, ctx: &egui::Context, c: &mut Ctx, env: &Env, actions: &mut Vec<GroupAction>) -> Option<view::Header> {
        if !self.open {
            return None;
        }
        let id = self.group;
        if self.raise_after > 0 {
            self.raise_after -= 1;
            self.raise = self.raise_after == 0;
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.raise) {
            widgets::expand_floater(ctx, &self.win_id);
        }
        let member = c.world.groups.is_member(&id);
        let forgotten = c.world.group_data.get(&id).is_none();
        if self.loaded != Some(member) || forgotten {
            self.loaded = Some(member);
            actions.push(GroupAction::Load { group: id, member });
        }
        let v = view::View::of(c.world, id);
        let screen = ctx.content_rect();
        let mut open = self.open;
        // the floater borrows its id while the body borrows the window
        let win_id = std::mem::take(&mut self.win_id);
        let header = if env.classic {
            // floater_fs_group.xml: "Group Profile - [NAME]", or title_loading
            // while the name is not known, made again only when it changes
            if self.title.0 != v.name || self.title.1.is_empty() {
                let title = if v.name.is_empty() {
                    aurora_i18n::tr!("ui-group-profile-title-loading").to_owned()
                } else {
                    aurora_i18n::tr!("ui-group-profile-title-named", name = v.name.clone())
                };
                self.title = (v.name.clone(), title);
            }
            let size = Vec2::new(430.0, 640.0);
            let mut floater = Floater::new(
                &win_id,
                self.title.1.clone(),
                screen.center() - size * 0.5 + Vec2::new(60.0, 20.0),
                size,
            )
            .cascade(widgets::CascadeGroup::Profile { classic: true });
            floater.min_size = Vec2::new(320.0, 300.0);
            floater.show(ctx, c.p, &mut open, |ui| {
                self.classic(ui, c, env, &v, actions);
                None
            })
        } else {
            let size = Vec2::new(960.0, 840.0);
            let mut floater = Floater::new(&win_id, v.name.clone(), screen.center() - size * 0.5, size)
                .cascade(widgets::CascadeGroup::Profile { classic: false });
            floater.min_size = Vec2::new(640.0, 460.0);
            floater.show(ctx, c.p, &mut open, |ui| self.aurora(ui, c, env, &v, actions))
        };
        self.win_id = win_id;
        self.open = open;
        header.flatten()
    }

    /// The Aurora look: the header, the tabs, the tab.
    fn aurora(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        env: &Env,
        v: &view::View,
        actions: &mut Vec<GroupAction>,
    ) -> Option<view::Header> {
        let header = view::header(ui, c, v, env, &mut self.tab, actions);
        // members only: back home after leaving the group
        if (self.tab == Tab::Land && !land::visible(v)) || (self.tab == Tab::Experiences && !experiences::visible(v)) {
            self.tab = Tab::Home;
        }
        // the tabs are activated again each time they are shown
        if self.tab != Tab::Land {
            self.land.active = None;
        }
        if self.tab != Tab::Experiences {
            self.experiences.active = None;
        }
        match self.tab {
            Tab::Home => home::show(self, ui, c, env, v, actions),
            Tab::Members => members::show(self, ui, c, env, v, actions),
            Tab::Notices => notices::show(self, ui, c, v, actions),
            Tab::Land => land::show(self, ui, c, v, actions),
            Tab::Experiences => experiences::show(self, ui, c, v, actions),
            Tab::Admin => administration::show(self, ui, c, v, actions),
        }
        header
    }

    /// The classic look: the pane of "Search", then the Legacy Viewer's
    /// accordions (panel_group_info_sidetray.xml): "Members and roles", the
    /// Aurora window's list for everyone (the Members sub-tab of
    /// panel_group_roles.xml), "Administration" with an administration
    /// ability (its Roles, Abilities and Banned Residents sub-tabs and the
    /// editable General panel), Notices, Land and L$, Experiences. A section
    /// opens on its own the first time for the tab the window was asked on.
    fn classic(&mut self, ui: &mut egui::Ui, c: &mut Ctx, env: &Env, v: &view::View, actions: &mut Vec<GroupAction>) {
        let mut pane_actions = Vec::new();
        // Wait for General's profile before anchoring the asked section:
        // its charter can move that section after a slow reply. Nothing
        // forces the scroll while it is still loading.
        let reveal = self.reveal > 0 && v.profile.is_some();
        let mut revealed = false;
        let mut scroll_here = |ui: &mut egui::Ui, open: bool| {
            if reveal && open {
                ui.scroll_to_cursor(Some(egui::Align::Min));
                revealed = true;
            }
        };
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("group_profile_classic")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                super::search::group_details(ui, c, v.id, &v.name, true, &mut pane_actions);
                ui.add_space(6.0);
                // LLPanelGroupGeneral's "My Group Settings", for a member:
                // the active group, show in my profile, notices, group chat
                // and the title worn
                if v.member.is_some() {
                    home::me(ui, c, v, actions, true);
                    ui.add_space(6.0);
                }
                // the members and Administration fit the window under
                // their header, so that their buttons show with them
                let fit = (ui.clip_rect().height() - 44.0).max(380.0);
                let title = aurora_i18n::tr!("ui-group-profile-members-and-roles");
                let open = self.tab == Tab::Members;
                scroll_here(ui, open);
                widgets::collapsing(ui, c.p, "group_profile_classic_members", title, open, |ui| {
                    // a guest reads the list too, as in the Aurora window,
                    // where the three viewers hide it (LLPanelGroup::setGroupID)
                    let height = members::classic_height(v, ui.available_width(), fit);
                    members::show(self, &mut part(ui, height), c, env, v, actions);
                });
                if administration::visible(v) {
                    let title = aurora_i18n::tr!("ui-group-admin-tab");
                    let open = self.tab == Tab::Admin;
                    scroll_here(ui, open);
                    widgets::collapsing(ui, c.p, "group_profile_classic_admin", title, open, |ui| {
                        administration::show(self, &mut part(ui, fit), c, v, actions);
                    });
                }
                // Firestorm's "Notices" accordion: the same list, reading and
                // new notice, in a part of the window's height
                if notices::visible(v) {
                    let title = aurora_i18n::tr!("ui-group-profile-notices");
                    let open = self.tab == Tab::Notices;
                    scroll_here(ui, open);
                    widgets::collapsing(ui, c.p, "group_profile_classic_notices", title, open, |ui| {
                        notices::show(self, &mut part(ui, 420.0), c, v, actions);
                    });
                }
                // Firestorm's "Land & L$" accordion
                if land::visible(v) {
                    let title = aurora_i18n::tr!("ui-group-profile-land");
                    let open = self.tab == Tab::Land;
                    scroll_here(ui, open);
                    widgets::collapsing(ui, c.p, "group_profile_classic_land", title, open, |ui| {
                        land::show(self, &mut part(ui, 460.0), c, v, actions);
                    });
                }
                // and its "Experiences" accordion
                if experiences::visible(v) {
                    let title = aurora_i18n::tr!("ui-group-profile-experiences");
                    let open = self.tab == Tab::Experiences;
                    scroll_here(ui, open);
                    widgets::collapsing(ui, c.p, "group_profile_classic_experiences", title, open, |ui| {
                        experiences::show(self, &mut part(ui, 220.0), c, v, actions);
                    });
                }
            });
        if revealed {
            self.reveal -= 1;
        }
        actions.extend(pane_actions.into_iter().map(|a| match a {
            SearchAction::RefreshGroup(group) => GroupAction::Refresh {
                group,
                member: v.member.is_some(),
            },
            other => GroupAction::Search(other),
        }));
    }
}

impl GroupProfileUi {
    /// LLGroupActions::join: the group limit, then the fee.
    fn ask_join(&mut self, world: &World, v: &view::View, group: Uuid) {
        let limit = super::contacts::group_limit(world);
        if limit > 0 && world.groups.groups.len() >= limit {
            self.confirm = Some(Confirm::TooManyGroups);
            return;
        }
        let fee = v.profile.map_or(0, |g| g.membership_fee);
        let affordable = fee <= 0 || world.balance.is_some_and(|b| b >= fee);
        self.confirm = Some(if affordable {
            Confirm::Join {
                group,
                name: v.name.clone(),
                fee,
            }
        } else {
            Confirm::CannotAfford { name: v.name.clone(), fee }
        });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context, p: &crate::theme::Palette, actions: &mut Vec<GroupAction>) {
        let Some(confirm) = self.confirm.clone() else {
            return;
        };
        let (title, text, ok) = match &confirm {
            Confirm::Join { fee, .. } if *fee > 0 => (
                aurora_i18n::tr!("ui-group-profile-join-title"),
                aurora_i18n::tr!("ui-group-profile-join-cost", cost = aurora_i18n::integer(i64::from(*fee))),
                Some(aurora_i18n::tr!("ui-group-profile-join")),
            ),
            Confirm::Join { name, .. } => (
                aurora_i18n::tr!("ui-group-profile-join-title"),
                aurora_i18n::tr!("ui-group-profile-join-free", name = name.clone()),
                Some(aurora_i18n::tr!("ui-group-profile-join")),
            ),
            Confirm::CannotAfford { fee, .. } => (
                aurora_i18n::tr!("ui-group-profile-join-title"),
                aurora_i18n::tr!("ui-group-profile-join-cannot-afford", cost = aurora_i18n::integer(i64::from(*fee))),
                None,
            ),
            Confirm::TooManyGroups => (
                aurora_i18n::tr!("ui-group-profile-join-title"),
                aurora_i18n::tr!("ui-group-profile-too-many-groups").to_owned(),
                None,
            ),
        };
        let mut done: Option<bool> = None;
        let modal = widgets::Modal::new(egui::Id::unique("group_profile_confirm")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(egui::RichText::new(title).size(15.0).strong().color(p.ink));
            ui.add_space(6.0);
            crate::ui::widgets::dialog_text(ui, egui::RichText::new(&text).size(12.5).color(p.muted));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let size = Vec2::new(0.0, 26.0);
                match ok {
                    Some(ok) => {
                        if widgets::action_button(ui, p, "door-enter", ok, widgets::ActionKind::Primary, size).clicked() {
                            done = Some(true);
                        }
                        let cancel = aurora_i18n::tr!("common-cancel");
                        if widgets::action_button(ui, p, "x", cancel, widgets::ActionKind::Flat, size).clicked() {
                            done = Some(false);
                        }
                    }
                    None => {
                        if widgets::action_button(ui, p, "check", aurora_i18n::tr!("common-ok"), widgets::ActionKind::Primary, size)
                            .clicked()
                        {
                            done = Some(false);
                        }
                    }
                }
            });
        });
        if modal.should_close() && done.is_none() {
            done = Some(false);
        }
        if let Some(yes) = done {
            self.confirm = None;
            if let (true, Confirm::Join { group, .. }) = (yes, confirm) {
                actions.push(GroupAction::Join(group));
            }
        }
    }
}

/// How long a `show_*` keeps the classic window on its section: the time
/// of the section's unfolding, after which the scroll can reach it.
const REVEAL_FRAMES: u8 = 30;

/// A part of the classic window's sections: the full width, `height` high,
/// for a tab of the Aurora window drawn in a section.
fn part(ui: &mut egui::Ui, height: f32) -> egui::Ui {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::hover());
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    )
}

#[cfg(test)]
mod classic_tests;
#[cfg(test)]
mod tests;
