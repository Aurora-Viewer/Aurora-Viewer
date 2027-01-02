// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/exogroupmutelist.cpp, newview/exogroupmutelist.h
//     Copyright (C) 2012 Katharine Berry
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FIRE-7455, muted group chats kept in the
//     block list)
//   [Firestorm] newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fscontactsfriendsmenu.cpp, newview/fscontactsfriendsmenu.h
//     Copyright (c) 2014 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloateraddtocontactset.cpp,
//   newview/fsfloatercontactsetconfiguration.cpp,
//   newview/fsfloatercontactsetconfiguration.h,
//   newview/fspanelcontactsets.cpp, newview/fspanelcontactsets.h
//     (C) 2013 Cinder Roxley @ Second Life
//     Boost Software License 1.0
//     with changes by PanteraPolnocy (contact set icons option)
//   [Firestorm] newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (friend list name options), Zi Ree
//     (torn-off window, FIRE-1091) and Kadah Coba (closable, FIRE-935)
//   [Firestorm] newview/fsfloaterimcontainer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, Catznip, Chat-NearbyChatBar)
//     and Ansariel Hiller (tabs torn off, FIRE-16587)
//   [Firestorm] newview/skins/default/xui/en/floater_fs_contacts.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//     with changes by PanteraPolnocy (friend colours by contact set)
//   [Firestorm] newview/llavataractions.cpp, newview/llavataractions.h, llui/llbutton.cpp,
//   llui/llbutton.h, newview/llfloateravatarpicker.cpp,
//   newview/llfloateravatarpicker.h, newview/llfloatergroupinvite.cpp,
//   newview/llfloatergroupinvite.h, llrender/llfontgl.cpp,
//   llrender/llfontgl.h, newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgrouplist.cpp, newview/llgrouplist.h, llui/llmultifloater.cpp,
//   llui/llmultifloater.h, llui/llscrolllistctrl.cpp, llui/llscrolllistctrl.h,
//   newview/llpanelgroupgeneral.cpp, newview/llpanelgroupgeneral.h,
//   newview/roles_constants.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, group pinning and teleport offer
//     rejection)
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Contacts window, port of Firestorm's FSFloaterContacts
//! (indra/newview/fsfloatercontacts.cpp, floater_fs_contacts.xml,
//! panel_fs_contacts_{friends,groups,sets}.xml, originally LGPL 2.1) and
//! FSPanelContactSets (fspanelcontactsets.cpp, originally under the Boost
//! Software License, Copyright (C) 2013 Cinder Roxley: its notice is at the
//! top of `ui/people/sets.rs` and in NOTICE.md): the
//! first tab of the Conversations window (or its own window once torn off,
//! ContactsTornOff) with three tabs:
//! - "Friends": the friend list (multi-selection, online first, configurable
//!   name columns, the rights given and received as check boxes) and its
//!   buttons;
//! - "Groups": our groups (pinned first, active one in bold, "none"
//!   on top) and their buttons;
//! - "Contact sets": contact sets (LGGContactSets) and aliases.

use super::avatar_picker::AvatarPicker;
use super::context::{self, CtxAction};
use super::menu;
use super::widgets::{self, ChoiceList as _};
use crate::theme::Palette;
use crate::world::World;
use crate::world::contact_sets::{self, ContactSets};
use crate::world::names::{AvatarName, NameOptions, NameScope};
use crate::world::social::rights;
use aurora_net::NetCommand;
use egui::{Color32, RichText, Sense, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(crate) mod drag;
mod importing;
mod quick_sort;
mod set_editor;
mod set_options;
mod visuals;

pub use set_editor::DemoScroll;
pub(crate) use set_editor::EditorTab;
pub(crate) use visuals::{TileNumber, set_tile, set_tile_number};
#[cfg(test)]
mod window_tests;

/// Most friends one action applies to (MAX_FRIEND_SELECT, MAX_SELECTIONS).
const MAX_SELECT: usize = 20;
/// Width of the button column (80 px in Firestorm; French labels are longer).
const BUTTONS_W: f32 = 96.0;
const ROW_H: f32 = 18.0;
/// Group powers (llgroupmgr / roles_constants.h).
const GP_SESSION_JOIN: u64 = 1 << 16;
/// IM dialogs.
const IM_FRIENDSHIP_OFFERED: u8 = 38;
const IM_TELEPORT_REQUEST: u8 = 26;
/// Invitees of one teleport offer (OFFER_RECIPIENT_LIMIT, handle_lure_callback).
const MAX_LURES: usize = 250;
/// Length of the invitation (teleport_offer_invitation_max_length: 254 less
/// the 76 of the location SLURL send_lures adds).
pub const LURE_MESSAGE_MAX: usize = 178;

/// Firestorm settings of the contacts window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactsSettings {
    /// ContactsTornOff: in its own window instead of the first tab of
    /// Conversations.
    pub torn_off: bool,
    /// That window was closed, still torn off: it stays closed at the next
    /// start (save_visibility of floater_fs_contacts.xml). A state kept by
    /// `remember_window`, not an option.
    pub window_closed: bool,
    /// Former FSContactListShowSearch; retained for saved settings. Search
    /// is always available in both looks (#964).
    pub show_search: bool,
    /// Legacy table only: FSFriendListColumnShowUserName / DisplayName /
    /// FullName / Permissions.
    pub column_username: bool,
    pub column_display_name: bool,
    pub column_full_name: bool,
    pub column_permissions: bool,
    /// FSFriendListSortOrder: by display name (else by username).
    pub sort_by_display_name: bool,
    /// FSFriendListFullNameFormat: "Display Name (Username)"
    /// (else the other way round).
    pub full_name_display_first: bool,
    /// Legacy table only: FSContactSetsColorizeFriends. Aurora uses each
    /// contact set's explicit UI-name appearance and priority instead.
    pub colorize_friends: bool,
    /// Legacy list only: FSContactSetsListShowIcons. Aurora always shows pictures.
    pub set_list_icons: bool,
    /// Tab shown: 0 friends, 1 groups, 2 contact sets.
    pub tab: u8,
}

impl Default for ContactsSettings {
    fn default() -> Self {
        ContactsSettings {
            torn_off: false,
            window_closed: false,
            show_search: true,
            column_username: false,
            column_display_name: false,
            column_full_name: true,
            column_permissions: true,
            sort_by_display_name: false,
            full_name_display_first: true,
            colorize_friends: false,
            set_list_icons: true,
            tab: 0,
        }
    }
}

impl ContactsSettings {
    /// Its own window opens with the session.
    pub fn window_at_start(&self) -> bool {
        self.torn_off && !self.window_closed
    }

    /// Keeps whether its own window is `open`, for the next start.
    pub fn remember_window(&mut self, open: bool) {
        self.window_closed = self.torn_off && !open;
    }
}

/// Where Contacts shows, as FSFloaterContacts::onOpen decides it
/// (indra/newview/fsfloatercontacts.cpp): its own window while
/// ContactsTornOff, the first tab of the Conversations window otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The first tab of the Conversations window (LLMultiFloater::addFloater).
    Docked,
    /// Its own window (ContactsTornOff).
    TornOff,
}

pub fn placement(torn_off: bool) -> Placement {
    if torn_off { Placement::TornOff } else { Placement::Docked }
}

pub enum ContactsAction {
    Im(Uuid),
    /// Call the friends chosen: one directly, several in a conference
    /// (LLAvatarActions::startCall / startAdhocCall).
    Call(Vec<Uuid>),
    Profile(Uuid),
    /// "Profile" of the friends tab: it opens under RLVa's `@shownames`
    /// too, as the list names its friends (`NameScope::Roster`;
    /// FSFloaterContacts::onViewProfileButtonClicked has no test).
    RosterProfile(Uuid),
    OfferTeleport(Uuid),
    /// The OfferTeleport prompt was confirmed: send the invitation.
    SendTeleportOffer {
        to: Vec<Uuid>,
        message: String,
    },
    GroupChat(Uuid),
    /// Sent as is (rights, friendship end, group activation...).
    Net(NetCommand),
    /// IM_FRIENDSHIP_OFFERED with the calling card folder.
    OfferFriendship {
        to: Uuid,
        message: String,
    },
    /// Detach from / back into the Conversations window.
    ToggleTornOff,
    /// The Group titles window (onGroupTitlesButtonClicked).
    GroupTitles,
    /// A text conference with these residents (LLAvatarActions::startConference).
    Conference(Vec<Uuid>),
    /// Search on its Groups tab (LLGroupActions::search).
    SearchGroups,
    /// The invitation window of this group (LLFloaterGroupInvite::showForGroup).
    GroupInvite(Uuid),
}

/// Confirmations and text prompts (Firestorm notifications).
enum Dialog {
    RemoveFriends(Vec<Uuid>),
    /// Grant (true) / revoke the right to modify our objects: the rights
    /// each friend then gets, one friend or the selection
    /// (GrantModifyRights / GrantModifyRightsMultiple).
    ModifyRights {
        changes: Vec<(Uuid, i32)>,
        grant: bool,
    },
    LeaveGroup(Uuid),
    /// AddFriendWithMessage.
    Friendship {
        to: Uuid,
        message: String,
    },
    /// TeleportRequest prompt.
    TeleportRequest {
        to: Uuid,
        message: String,
    },
    /// RejectTeleportOffersModeWarning: no request while we reject them.
    RejectingTeleports,
    /// OfferTeleport: the invitation, "Join me in <region>" to edit.
    OfferTeleport {
        to: Vec<Uuid>,
        message: String,
    },
    AddSet(String),
    RemoveSet(String),
    RemoveFromSet {
        set: String,
        ids: Vec<Uuid>,
    },
    SetAlias {
        ids: Vec<Uuid>,
        alias: String,
    },
}

/// `AURORA_DEMO_CONTACTS=conference|map|invite`: the friends, or the group,
/// selected to show the buttons they enable.
pub fn demo_selection(world: &World, mode: &str) -> (Vec<Uuid>, Option<Uuid>) {
    let friends = &world.social.friends;
    match mode {
        "conference" | "online-menu" => (friends.iter().filter(|f| f.online).map(|f| f.id).collect(), None),
        "map" => (
            friends
                .iter()
                .find(|f| world.social.can_map_friend(f.id))
                .map(|f| f.id)
                .into_iter()
                .collect(),
            None,
        ),
        "invite" => (
            Vec::new(),
            world
                .groups
                .groups
                .iter()
                .find(|g| g.powers & aurora_net::groups::powers::MEMBER_INVITE != 0)
                .map(|g| g.id),
        ),
        _ => (Vec::new(), None),
    }
}

/// `AURORA_DEMO_CONTACTS=online-menu`: the menu of the selected friends
/// opens on the first of them, for a capture of its online status entries.
fn demo_online_menu() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AURORA_DEMO_CONTACTS").as_deref() == Ok("online-menu"))
}

fn demo_online_menu_id() -> egui::Id {
    egui::Id::unique("contacts_online_menu_demo")
}

/// The right click of `AURORA_DEMO_CONTACTS=online-menu` on the first
/// selected friend's row, at frames 700 to 702 (the selection is made at
/// 600; capture at 780).
pub fn demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    if !demo_online_menu() || !(700..=702).contains(&frame) {
        return Vec::new();
    }
    let Some(r) = ctx.data(|d| d.get_temp::<egui::Rect>(demo_online_menu_id())) else {
        return Vec::new();
    };
    // on the name, left of the rights' boxes
    let pos = egui::pos2(r.left() + 60.0, r.center().y);
    match frame {
        700 => vec![egui::Event::PointerMoved(pos)],
        _ => vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: frame == 701,
            modifiers: Default::default(),
        }],
    }
}

#[derive(Default)]
pub struct ContactsUi {
    import_job: Option<importing::Job>,
    /// An import whose file a save thread is writing, with its account.
    import_saving: Option<(Uuid, Box<crate::world::contact_sets::importing::Saving>)>,
    friend_filter: String,
    friends_sel: Vec<Uuid>,
    friends_anchor: Option<Uuid>,
    group_filter: String,
    /// Selected group (nil = "none").
    group_sel: Option<Uuid>,
    /// Contact set shown (None = the first one, else "All"); People's
    /// contact sets tab shows the same one.
    pub(crate) set_choice: Option<String>,
    set_filter: String,
    set_sel: Vec<Uuid>,
    set_anchor: Option<Uuid>,
    dialog: Option<Dialog>,
    /// The group whose fee the pending "Leave group" asked for (once).
    fee_asked: Option<Uuid>,
    /// "Add to contact set" of the friend menu: (set, avatars).
    add_to_set: Option<(String, Vec<Uuid>)>,
    /// The residents a new set asked from a menu gets once created.
    new_set_members: Vec<Uuid>,
    picker: AvatarPicker,
    /// What the picker is open for.
    pick_for: Option<PickFor>,
    /// Contact set being configured (FSFloaterContactSetConfiguration).
    config: Option<String>,
    rename: String,
    /// The custom responses of the set being configured, by
    /// `ResponseMode::ALL`, as typed: saved when the field loses the focus
    /// or the window closes (the Legacy Viewer's commit on focus lost).
    response_edit: Option<(String, [String; 3])>,
    /// A name typed in the editor for a set left before it was applied:
    /// (that set, the name).
    pending_rename: Option<(String, String)>,
    /// AURORA_DEMO_SET_NOTICES=config-responses|config-bottom: the window
    /// scrolled down to the set's responses, or to its end.
    pub demo_scroll: Option<DemoScroll>,
    /// The set editor's tab, badge grid and preview distance.
    pub(crate) editor: set_editor::EditorUi,
    /// The options shared by every set (the gear of People's sets), and
    /// whether they were just asked for (shown whole and in front).
    options_open: bool,
    options_raise: bool,
    /// Quick sort of the friends in no set, while its window is open.
    quick_sort: Option<quick_sort::QuickSort>,
    /// Height under the group and contact set lists (the count line),
    /// measured each frame.
    groups_footer: f32,
    sets_footer: f32,
    /// Avatars whose profile picture the lists want, and group insignias.
    pub wanted_pics: HashSet<Uuid>,
    pub wanted_images: HashSet<Uuid>,
}

impl ContactsUi {
    /// The selection of a demo scenario ([`demo_selection`]).
    pub fn demo_select(&mut self, friends: Vec<Uuid>, group: Option<Uuid>) {
        self.friends_sel = friends;
        if group.is_some() {
            self.group_sel = group;
        }
    }

    /// Initial group filter text (demo scenarios).
    pub fn filter_groups(&mut self, text: &str) {
        self.group_filter = text.to_owned();
    }

    /// "Add…" of the friend list: the resident picker.
    pub fn pick_new_friend(&mut self) {
        self.pick_for = Some(PickFor::Friend);
        self.picker.open(PICKER_ID, false);
    }

    /// "Add friend" of any menu (AddFriendWithMessage).
    pub fn ask_friendship(&mut self, to: Uuid) {
        self.dialog = Some(Dialog::Friendship {
            to,
            message: String::new(),
        });
    }

    /// "Remove friend" of any menu (RemoveFromFriends).
    pub fn ask_remove_friend(&mut self, id: Uuid) {
        self.dialog = Some(Dialog::RemoveFriends(vec![id]));
    }

    /// Several friends, one confirmation (removeFriendsDialog).
    pub fn ask_remove_friends(&mut self, ids: Vec<Uuid>) {
        if !ids.is_empty() {
            self.dialog = Some(Dialog::RemoveFriends(ids));
        }
    }

    /// "Request teleport" of any menu (LLAvatarActions::teleportRequest):
    /// refused with a warning while we reject teleport offers and requests
    /// ourselves (FSRejectTeleportOffersMode).
    pub fn ask_teleport_request(&mut self, to: Uuid, rejecting: bool) {
        self.dialog = Some(if rejecting {
            Dialog::RejectingTeleports
        } else {
            Dialog::TeleportRequest {
                to,
                message: String::new(),
            }
        });
    }

    /// "Offer teleport" of any menu (handle_lure): the invitation to edit,
    /// "Join me in <region>", for at most `MAX_LURES` residents.
    pub fn ask_teleport_offer(&mut self, mut to: Vec<Uuid>, region: &str) {
        let mut seen = HashSet::new();
        to.retain(|id| seen.insert(*id));
        to.truncate(MAX_LURES);
        if to.is_empty() {
            return;
        }
        let message = aurora_i18n::tr!("common-join-me-in", region = region.to_string())
            .chars()
            .take(LURE_MESSAGE_MAX)
            .collect();
        self.dialog = Some(Dialog::OfferTeleport { to, message });
    }

    /// "Quit" of any group menu (GroupLeaveConfirmMember).
    pub fn ask_leave_group(&mut self, id: Uuid) {
        self.dialog = Some(Dialog::LeaveGroup(id));
    }

    /// The right to modify our objects changed from a profile: asked first,
    /// as from the list (GrantModifyRights / RevokeModifyRights).
    pub fn ask_modify_rights(&mut self, friend: Uuid, rights: i32, grant: bool) {
        self.ask_modify_rights_of(vec![(friend, rights)], grant);
    }

    /// The same for several friends at once, each with the rights it gets
    /// (`rights_for_selection`): one confirmation for all of them, as
    /// FSFloaterContacts::confirmModifyRights asks
    /// (GrantModifyRightsMultiple / RevokeModifyRightsMultiple).
    pub fn ask_modify_rights_of(&mut self, changes: Vec<(Uuid, i32)>, grant: bool) {
        if !changes.is_empty() {
            self.dialog = Some(Dialog::ModifyRights { changes, grant });
        }
    }

    /// "Add…" of a contact set: the resident picker, several at once.
    pub fn pick_for_set(&mut self, set: &str) {
        self.pick_for = Some(PickFor::Set(set.to_owned()));
        self.picker.open(PICKER_ID, true);
    }

    /// Residents taken out of a set, confirmed first (RemoveContactSetMember).
    pub fn ask_remove_from_set(&mut self, set: &str, ids: Vec<Uuid>) {
        if !ids.is_empty() {
            self.dialog = Some(Dialog::RemoveFromSet { set: set.to_owned(), ids });
        }
    }

    /// A new contact set, its name asked first.
    pub fn ask_new_set(&mut self) {
        self.ask_new_set_for(Vec::new());
    }

    /// "New contact set…" of a resident's menu: the new set's name asked
    /// (AddNewContactSet), then these residents added to it.
    pub fn ask_new_set_for(&mut self, ids: Vec<Uuid>) {
        self.new_set_members = ids;
        self.dialog = Some(Dialog::AddSet(aurora_i18n::tr!("ui-contacts-new-contact-set-2").into()));
    }

    /// The new set's prompt answered with `name` (the demo's captures).
    pub fn demo_answer_new_set(&mut self, world: &mut World, name: &str) {
        if matches!(self.dialog, Some(Dialog::AddSet(_))) {
            self.dialog = None;
            create_set(world, self, name);
        }
    }

    /// Delete a contact set, confirmed first.
    pub fn ask_remove_set(&mut self, set: &str) {
        self.dialog = Some(Dialog::RemoveSet(set.to_owned()));
    }

    /// FSFloaterContactSetConfiguration on `set`: name, color, sorting.
    pub fn configure_set(&mut self, set: &str) {
        if let Some(old) = self.config.clone()
            && old != set
        {
            self.editor = set_editor::EditorUi::default();
            // a name still being typed for the set left: applied on the
            // editor's next frame (it has the world)
            if self.rename.trim() != old {
                self.pending_rename = Some((old, std::mem::take(&mut self.rename)));
            }
        } else if self.config.is_none() {
            self.editor = set_editor::EditorUi::default();
        }
        self.rename = set.to_owned();
        self.config = Some(set.to_owned());
        self.editor.raise = true;
    }

    /// The set editor on `set`, at one of its tabs (the demo's captures).
    pub fn configure_set_at(&mut self, set: &str, tab: EditorTab) {
        self.configure_set(set);
        self.editor.tab = tab;
    }

    /// The set editor's badge grid unfolded, or its marker shown (the
    /// demo's captures).
    pub fn demo_editor(&mut self, badges: bool, marker: bool) {
        self.editor.badges_open = badges;
        self.editor.reveal_badges = badges;
        self.editor.reveal_marker = marker;
    }

    /// The nickname of `ids`, asked (SetAlias); the first one's nickname
    /// is offered to edit.
    pub fn ask_nickname(&mut self, world: &World, ids: Vec<Uuid>) {
        if ids.is_empty() {
            return;
        }
        let alias = ids
            .first()
            .and_then(|id| world.contact_sets.pseudonym(id))
            .filter(|a| *a != contact_sets::DN_REMOVED)
            .unwrap_or_default()
            .to_owned();
        self.dialog = Some(Dialog::SetAlias { ids, alias });
    }

    /// The window of the options shared by every set.
    pub fn open_set_options(&mut self) {
        self.options_open = true;
        self.options_raise = true;
    }

    /// Quick sort of the friends in no set, as they are now.
    pub fn open_quick_sort(&mut self, world: &World) {
        self.quick_sort = Some(quick_sort::QuickSort::new(world));
    }
}

/// A change of the contact sets or nicknames chosen in a menu or a sheet
/// (FSPanelContactSets' buttons), applied to the world by the app.
#[derive(Debug, Clone, PartialEq)]
pub enum SetEdit {
    Add {
        set: String,
        ids: Vec<Uuid>,
    },
    Move {
        from: String,
        to: String,
        ids: Vec<Uuid>,
    },
    Nickname {
        ids: Vec<Uuid>,
        alias: String,
    },
    ClearNickname(Vec<Uuid>),
    RemoveDisplayName(Vec<Uuid>),
    /// A set dragged to `index` of the priority order (0 is the highest).
    Reorder {
        set: String,
        index: usize,
    },
}

/// Apply `edit` to the contact sets (non-friends become extra avatars, as
/// LGGContactSets does).
pub fn apply_set_edit(world: &mut World, edit: SetEdit) {
    let social = &world.social;
    let is_friend = |id: &Uuid| social.is_friend(id);
    let sets = &mut world.contact_sets;
    match edit {
        SetEdit::Add { set, ids } => sets.add_to_set(&ids, &set, is_friend),
        SetEdit::Move { from, to, ids } => sets.move_to_set(&ids, &from, &to, is_friend),
        SetEdit::Nickname { ids, alias } => {
            if alias.trim().is_empty() {
                sets.clear_pseudonym(&ids, is_friend);
            } else {
                sets.set_pseudonym(&ids, alias.trim(), is_friend);
            }
        }
        SetEdit::ClearNickname(ids) => sets.clear_pseudonym(&ids, is_friend),
        SetEdit::RemoveDisplayName(ids) => sets.remove_display_name(&ids, is_friend),
        SetEdit::Reorder { set, index } => sets.move_priority_to(&set, index),
    }
}

/// The confirmations and prompts, shown whether the contact list is open
/// or not (they are also asked from the other right-click menus and from
/// People), the editor of a contact set, the options of all sets and
/// Quick sort (`pics`: the residents' profile pictures).
pub fn dialog_windows(
    ctx: &egui::Context,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    pics: &HashMap<Uuid, egui::TextureHandle>,
) -> Vec<ContactsAction> {
    importing::poll(world, st);
    let mut actions = Vec::new();
    // the resident picker shared with About Land (LLFloaterAvatarPicker),
    // also opened by the friends tab of the People window
    if let Some(ids) = st.picker.show(ctx, p, world)
        && let Some(what) = st.pick_for.take()
    {
        picked(world, st, what, ids);
    }
    if let Some((set, ids)) = st.add_to_set.take() {
        picked(world, st, PickFor::Set(set), ids);
    }
    dialogs(ctx, p, world, st, &mut actions);
    set_editor::window(ctx, p, world, st, pics);
    set_options::window(ctx, p, world, st);
    quick_sort::window(ctx, p, world, st, pics);
    actions
}

/// Textures the lists draw.
pub struct Pics<'a> {
    pub avatars: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
}

/// Selection after a click (LLScrollListCtrl: Ctrl toggles, Shift extends
/// from the last clicked row), at most MAX_SELECT rows.
pub(crate) fn click_select(sel: &mut Vec<Uuid>, anchor: &mut Option<Uuid>, order: &[Uuid], id: Uuid, mods: egui::Modifiers) {
    if mods.command {
        if let Some(i) = sel.iter().position(|s| *s == id) {
            sel.remove(i);
        } else if sel.len() < MAX_SELECT {
            sel.push(id);
        }
        *anchor = Some(id);
    } else if mods.shift
        && let Some(a) = anchor.and_then(|a| order.iter().position(|x| *x == a))
        && let Some(b) = order.iter().position(|x| *x == id)
    {
        let (lo, hi) = (a.min(b), a.max(b));
        *sel = order[lo..=hi].iter().take(MAX_SELECT).copied().collect();
    } else {
        *sel = vec![id];
        *anchor = Some(id);
    }
}

/// The rights each friend gets when the box of right `bit` is set `on` on
/// the row of `clicked`, for the friends whose rights change. A box of a
/// row that is part of the selection sets every selected friend, as
/// LLScrollListCtrl::handleClick gives the clicked cell's value to the
/// cells of the other selected rows and FSFloaterContacts::
/// applyRightsToFriends sends them all; a box of a row outside it sets
/// that friend alone. Each friend then gets its own GrantUserRights, as a
/// single friend's change already did.
pub(crate) fn rights_for_selection(
    friends: &[crate::world::social::Friend],
    selection: &[Uuid],
    clicked: Uuid,
    bit: i32,
    on: bool,
) -> Vec<(Uuid, i32)> {
    let targets: &[Uuid] = if selection.contains(&clicked) {
        selection
    } else {
        std::slice::from_ref(&clicked)
    };
    targets
        .iter()
        .filter_map(|id| friends.iter().find(|f| f.id == *id))
        .filter_map(|f| {
            let rights = rights_after(f.rights_given, bit, on);
            (rights != f.rights_given).then_some((f.id, rights))
        })
        .collect()
}

/// What Yes sends for the right to modify our objects: that right alone, on
/// the rights each friend has by then. The others may have changed while the
/// question was open, and who is no longer a friend gets nothing.
fn confirmed_rights(friends: &[crate::world::social::Friend], asked: &[(Uuid, i32)], grant: bool) -> Vec<(Uuid, i32)> {
    asked
        .iter()
        .flat_map(|(id, _)| rights_for_selection(friends, &[], *id, rights::MODIFY_OBJECTS, grant))
        .collect()
}

/// The rights we give after ticking a box (applyRightsToFriends): the map
/// needs the online status, so they go on / off together.
pub(crate) fn rights_after(current: i32, bit: i32, on: bool) -> i32 {
    match (bit, on) {
        (rights::ONLINE_STATUS, false) => current & !(rights::ONLINE_STATUS | rights::MAP_LOCATION),
        (rights::MAP_LOCATION, true) => current | rights::MAP_LOCATION | rights::ONLINE_STATUS,
        (b, true) => current | b,
        (b, false) => current & !b,
    }
}

/// FSFloaterContacts::getFullName.
pub(crate) fn full_name(n: &AvatarName, o: &NameOptions, display_first: bool) -> String {
    let user = n.user_name_for_display(o);
    if n.is_default || !o.use_display_names {
        user
    } else if display_first {
        format!("{} ({user})", n.display_name)
    } else {
        format!("{user} ({})", n.display_name)
    }
}

/// A contact set's color (0..1 RGBA) on screen.
pub(crate) fn color32(c: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c[0] * 255.0) as u8,
        (c[1] * 255.0) as u8,
        (c[2] * 255.0) as u8,
        (c[3] * 255.0) as u8,
    )
}

/// Group limit of the account (LLAgentBenefitsMgr group_membership_limit).
pub(crate) fn group_limit(world: &World) -> usize {
    world
        .login
        .as_ref()
        .map(|l| {
            let b = l.raw["account_level_benefits"]["group_membership_limit"].as_i32();
            if b > 0 { b } else { l.raw["max-agent-groups"].as_i32() }
        })
        .filter(|n| *n > 0)
        .unwrap_or(0) as usize
}

/// FSCommon::populateGroupCount (strings.xml groupcountstring).
pub(crate) fn group_count_text(count: usize, limit: usize) -> String {
    if limit > 0 {
        aurora_i18n::tr!(
            "ui-contacts-you-belong-to-groups-remaining",
            count = format!("{}", count),
            value0 = format!("{}", limit.saturating_sub(count))
        )
    } else {
        aurora_i18n::tr!("ui-contacts-you-belong-to-groups", count = format!("{}", count))
    }
}

/// Button of the right-hand column; `tip` explains it (or why it is off).
fn side_button(ui: &mut egui::Ui, p: &Palette, label: &str, tip: &str, enabled: bool) -> bool {
    let r = side_button_resp(ui, p, label, enabled);
    let r = if tip.is_empty() {
        r
    } else if enabled {
        r.on_hover_text(tip)
    } else {
        r.on_disabled_hover_text(tip)
    };
    r.clicked()
}

/// The button itself, label centered like LLButton.
fn side_button_resp(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(12.0).color(if enabled { p.ink } else { p.muted_dim }))
        .fill(p.raised)
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .truncate();
    ui.add_enabled_ui(enabled, |ui| ui.add_sized([BUTTONS_W, 22.0], b)).inner
}

/// Small icon button (contact set combo row).
fn icon_button(ui: &mut egui::Ui, p: &Palette, icon: &str, tip: &str, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 20.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = if enabled && resp.hovered() {
        p.raised.gamma_multiply(1.4)
    } else {
        p.raised
    };
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    if let Some(t) = super::icons::global(icon) {
        let tint = if enabled { p.ink } else { p.muted_dim };
        let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    resp.on_hover_text(tip)
}

/// Check box cell of a right; returns the click on an editable one.
fn right_cell(ui: &egui::Ui, p: &Palette, rect: egui::Rect, on: bool, editable: bool, id: egui::Id) -> bool {
    let b = egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0));
    let resp = ui.interact(b.expand(2.0), id, if editable { Sense::click() } else { Sense::hover() });
    let painter = ui.painter();
    let border = if editable && resp.hovered() { p.violet_light } else { p.muted_dim };
    if on {
        painter.rect_filled(
            b,
            ui.visuals().window_corner_radius,
            if editable { p.violet } else { p.violet.gamma_multiply(0.45) },
        );
        if let Some(t) = super::icons::global("check") {
            painter.image(
                t.id(),
                b.shrink(1.0),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                p.on_accent,
            );
        }
    } else {
        painter.rect_stroke(
            b,
            ui.visuals().window_corner_radius,
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
    editable && resp.clicked()
}

/// Height of a tab when a new window is first sized.
const DEFAULT_TAB_H: f32 = 300.0;

/// Height left in the window, or `default` during the sizing pass of a new
/// window: egui sizes it from its content, and a list filling the available
/// height then asks for the whole screen. Lists take this height minus their
/// footer measured the frame before, exactly (a guessed footer too small
/// made the resizable window grow every frame).
pub(crate) fn fill_height(ui: &egui::Ui, default: f32) -> f32 {
    if ui.is_sizing_pass() { default } else { ui.available_height() }
}

/// A footer height not measured yet: about one line of text.
pub(crate) fn footer_or_default(measured: f32) -> f32 {
    if measured > 0.0 { measured } else { 24.0 }
}

/// List text cut to `width`, centered vertically on `left_center`. Bold is
/// drawn like LLFontGL without a bold face: twice, one pixel apart
/// (BOLD_OFFSET); egui's "strong" text only changes the color.
fn row_text(ui: &egui::Ui, text: &str, left_center: egui::Pos2, width: f32, col: Color32, bold: bool) {
    let galley = egui::WidgetText::from(RichText::new(text).size(12.5).color(col)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        width - if bold { 1.0 } else { 0.0 },
        egui::TextStyle::Body,
    );
    let pos = crate::ui::widgets::row_text_origin(ui.painter(), &galley, left_center.x, left_center.y);
    if bold {
        let ppp = ui.ctx().pixels_per_point();
        let dx = ppp.round().max(1.0) / ppp;
        ui.painter().galley(pos + Vec2::new(dx, 0.0), galley.clone(), col);
    }
    ui.painter().galley(pos, galley, col);
}

/// Picture (or initials) of an avatar or a group in a list row.
fn row_icon(ui: &egui::Ui, p: &Palette, rect: egui::Rect, tex: Option<&egui::TextureHandle>, fallback: &str) {
    match tex {
        Some(t) => {
            ui.painter().image(
                t.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                widgets::PICTURE_TINT,
            );
        }
        None => {
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
            if let Some(t) = super::icons::global(fallback) {
                ui.painter().image(
                    t.id(),
                    rect.shrink(2.0),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    p.muted,
                );
            }
        }
    }
}

/// The contacts: tab strip and the tab shown.
#[allow(clippy::too_many_arguments)]
pub fn panel(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    settings: &mut ContactsSettings,
    pics: &Pics,
) -> Vec<ContactsAction> {
    let mut actions = Vec::new();
    let mut tab = settings.tab.min(2) as usize;
    widgets::tabs(
        ui,
        p,
        &mut tab,
        &[
            (aurora_i18n::tr!("common-friends"), true),
            (aurora_i18n::tr!("common-groups"), true),
            (aurora_i18n::tr!("ui-contacts-contact-sets"), true),
        ],
    );
    settings.tab = tab as u8;
    ui.add_space(4.0);
    match tab {
        0 => friends_tab(ui, p, world, st, settings, &mut actions),
        1 => groups_tab(ui, p, world, st, pics, &mut actions),
        _ => sets_tab(ui, p, world, st, settings, pics, &mut actions),
    }
    actions
}

/// The user puts the torn-off Contacts window back into Conversations:
/// torn off again, it opens inside the viewer's window
/// (`widgets::closed_by_user`).
pub fn dock_back(ctx: &egui::Context, settings: &mut ContactsSettings) {
    settings.torn_off = false;
    widgets::closed_by_user(ctx, "contacts");
}

/// The torn-off Contacts window (floater_fs_contacts.xml, 396 × 390); its
/// title bar button docks it back into Conversations, its cross only closes
/// it. It shows what the
/// docked tab shows (#961): People's friends tab in Aurora's look
/// (`friends`, the same pane state as the docked tab, so the filter,
/// selection and sheet carry over), the contact list otherwise.
#[allow(clippy::too_many_arguments)]
pub fn window(
    ctx: &egui::Context,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    settings: &mut ContactsSettings,
    pics: &Pics,
    friends: Option<super::people::FriendsPane<'_, '_>>,
    open: &mut bool,
) -> (Vec<ContactsAction>, Vec<super::people::PeopleAction>) {
    let mut dock = *open && super::chat::docking::title_drop(ctx, p, "contacts");
    let mut people = Vec::new();
    let screen = ctx.content_rect();
    let mut actions = widgets::Floater::new(
        "contacts",
        aurora_i18n::tr!("common-contacts"),
        egui::pos2(screen.left() + 40.0, screen.bottom() - 460.0),
        Vec2::new(430.0, 390.0),
    )
    .action("login-2", aurora_i18n::tr!("ui-contacts-attach-to-conversations"), &mut dock)
    .show(ctx, p, open, |ui| match friends {
        Some(friends) => {
            // the docked pane's spacing (`chat::workspace`)
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            people = super::people::friends_pane(ui, p, world, friends, st);
            Vec::new()
        }
        None => panel(ui, p, world, st, settings, pics),
    })
    .unwrap_or_default();
    if dock {
        actions.push(ContactsAction::ToggleTornOff);
    }
    // Closed, it stays detached (#6938): ContactsTornOff changes only when
    // Contacts leaves its container or joins it (FSFloaterIMContainer::
    // removeFloater, addFloater), and FSFloaterContacts::onOpen then opens
    // it in its own window. This reverses, for closing only, #1026, which
    // docked it here.
    (actions, people)
}

/// The resident picker of the contacts window: what it was opened for.
enum PickFor {
    /// "Add…" of the friend list (LLFloaterAvatarPicker with
    /// isItemsFreeOfFriends).
    Friend,
    /// "Add…" of a contact set.
    Set(String),
}

/// The picker id: one window, whichever list opened it.
const PICKER_ID: &str = "contacts_avatar_picker";

/// Avatars chosen in the picker.
fn picked(world: &mut World, st: &mut ContactsUi, what: PickFor, ids: Vec<Uuid>) {
    match what {
        PickFor::Friend => {
            // onAvatarPicked → requestFriendshipDialog; the Legacy Viewer's
            // picker refuses friends (isItemsFreeOfFriends), the shared one does not
            match ids.iter().find(|id| **id != world.agent_id && !world.social.is_friend(id)) {
                Some(to) => {
                    st.dialog = Some(Dialog::Friendship {
                        to: *to,
                        message: aurora_i18n::tr!("ui-contacts-would-you-like-to-be-my-friend").into(),
                    })
                }
                None => {
                    if let Some(id) = ids.first() {
                        let name = world.social.name_in(NameScope::Roster, id);
                        world.system_notice(
                            aurora_i18n::tr!("ui-contacts-is-already-your-friend", name = name.to_string()),
                            crate::world::notice_topics::Topic::People,
                        );
                    }
                }
            }
        }
        PickFor::Set(set) => {
            let social = &world.social;
            world.contact_sets.add_to_set(&ids, &set, |id| social.is_friend(id));
        }
    }
}

// ------------------------------------------------------------------ friends

struct FriendRow {
    id: Uuid,
    online: bool,
    given: i32,
    has: i32,
    user: String,
    display: String,
    full: String,
    color: Option<Color32>,
}

fn friend_rows(world: &World, settings: &ContactsSettings, filter: &str) -> Vec<FriendRow> {
    let names = &world.social.avatar_names;
    let o = names.options;
    let social = &world.social;
    let mut rows: Vec<FriendRow> = world
        .social
        .friends
        .iter()
        .map(|f| {
            let (user, display, full) = match names.get_in(NameScope::Roster, &f.id) {
                Some(n) => (
                    n.user_name_for_display(&o),
                    n.display(&o),
                    full_name(n, &o, settings.full_name_display_first),
                ),
                None => {
                    let legacy = world.social.names.get(&f.id).cloned().unwrap_or_else(|| "…".into());
                    (legacy.clone(), legacy.clone(), legacy)
                }
            };
            let color = settings
                .colorize_friends
                .then(|| world.contact_sets.color_to_show(&f.id, |id| social.is_friend(id)))
                .flatten()
                .map(color32);
            let color = world
                .contact_sets
                .appearance(&f.id)
                .ui_name
                .map(crate::ui::colors::set_color)
                .or(color);
            FriendRow {
                id: f.id,
                online: f.online,
                given: f.rights_given,
                has: f.rights_has,
                user,
                display,
                full,
                color,
            }
        })
        .filter(|r| super::people::matches_name(world, NameScope::Roster, &r.id, &r.full, filter))
        .collect();
    // sortFriendList: by username or display name, then online first
    rows.sort_by_cached_key(|r| {
        let key = if settings.sort_by_display_name { &r.display } else { &r.user };
        (!r.online, crate::natural_order::key(key))
    });
    rows
}

fn friends_tab(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    settings: &mut ContactsSettings,
    actions: &mut Vec<ContactsAction>,
) {
    let filter = st.friend_filter.trim().to_lowercase();
    let rows = friend_rows(world, settings, &filter);
    // forget friends that are gone or filtered out
    st.friends_sel.retain(|id| rows.iter().any(|r| r.id == *id));
    let order: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    for r in &rows {
        world.social.want_name(r.id);
    }
    let h = fill_height(ui, DEFAULT_TAB_H).max(120.0);
    ui.horizontal_top(|ui| {
        let list_w = (ui.available_width() - BUTTONS_W - 8.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(list_w);
            widgets::search_field(ui, p, &mut st.friend_filter, aurora_i18n::tr!("ui-contacts-filter-friends"), list_w);
            ui.add_space(3.0);
            friend_table(ui, p, world, st, settings, &rows, &order, list_w, actions);
        });
        ui.vertical(|ui| {
            ui.set_min_height(h);
            ui.spacing_mut().item_spacing.y = 3.0;
            friend_buttons(ui, p, world, st, actions);
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn friend_table(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut ContactsUi,
    settings: &mut ContactsSettings,
    rows: &[FriendRow],
    order: &[Uuid],
    width: f32,
    actions: &mut Vec<ContactsAction>,
) {
    // columns: status, the name columns shown (sharing the width), rights
    let names: Vec<(&str, &str, u8)> = [
        (
            settings.column_username,
            aurora_i18n::tr!("common-username"),
            aurora_i18n::tr!("ui-contacts-the-contact-s-username"),
            0u8,
        ),
        (
            settings.column_display_name,
            aurora_i18n::tr!("common-display-name"),
            aurora_i18n::tr!("ui-contacts-the-contact-s-display-name"),
            1,
        ),
        (
            settings.column_full_name,
            aurora_i18n::tr!("common-name"),
            aurora_i18n::tr!("ui-contacts-your-chosen-name-for-this-person"),
            2,
        ),
    ]
    .into_iter()
    .filter(|c| c.0)
    .map(|c| (c.1, c.2, c.3))
    .collect();
    let rights_cols: [(&str, &str); 5] = [
        (
            "eye-filled",
            aurora_i18n::tr!("ui-contacts-this-person-can-see-when-you-are-online"),
        ),
        ("map-pin-filled", aurora_i18n::tr!("ui-contacts-this-person-can-locate-you")),
        (
            "pencil-filled",
            aurora_i18n::tr!("ui-contacts-this-person-can-modify-delete-or-take-your-objects"),
        ),
        ("map-pin-filled", aurora_i18n::tr!("ui-contacts-you-can-locate-this-person")),
        (
            "pencil-filled",
            aurora_i18n::tr!("ui-contacts-you-can-edit-delete-or-take-this-person-s"),
        ),
    ];
    let status_w = 20.0;
    let right_w = 18.0;
    let rights_w = if settings.column_permissions { right_w * 5.0 } else { 0.0 };
    // the rows leave the list's scroll bar its strip; the header's columns
    // follow them
    let rows_w = width - widgets::scroll_strip(ui);
    let name_w = ((rows_w - status_w - rights_w - 4.0) / names.len().max(1) as f32).max(40.0);
    // A click anywhere in the list takes the keyboard, then the first letters
    // of a name jump to that friend (LLScrollListCtrl::handleUnicodeCharHere).
    let focus = ui.make_persistent_id("contacts-friends-type-ahead");
    let current = st.friends_sel.first().copied();
    let navigation = crate::ui::people::type_ahead::Navigation::new(ui, focus, current, || {
        rows.iter()
            .map(|r| crate::ui::people::type_ahead::Entry {
                id: r.id,
                names: [r.user.as_str(), r.display.as_str(), r.full.as_str()],
            })
            .collect()
    });
    if let Some(id) = navigation.chosen {
        st.friends_sel = vec![id];
        st.friends_anchor = Some(id);
    }
    // header
    let (hrect, _) = ui.allocate_exact_size(Vec2::new(width, 20.0), Sense::hover());
    ui.painter().rect_filled(hrect, 0.0, p.field);
    let mut x = hrect.left();
    let hcell = egui::Rect::from_min_size(egui::pos2(x, hrect.top()), Vec2::new(status_w, 20.0));
    ui.painter().circle_filled(hcell.center(), 3.5, p.success.gamma_multiply(0.7));
    ui.interact(hcell, ui.scope_id().with("h_status"), Sense::hover())
        .on_hover_text(aurora_i18n::tr!("ui-contacts-status"));
    x += status_w;
    for (i, (label, tip, _)) in names.iter().enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, hrect.top()), Vec2::new(name_w, 20.0));
        ui.painter().text(
            egui::pos2(cell.left() + 4.0, cell.center().y),
            egui::Align2::LEFT_CENTER,
            *label,
            egui::FontId::proportional(12.0),
            p.muted,
        );
        ui.interact(cell, ui.scope_id().with(("h_name", i)), Sense::hover())
            .on_hover_text(*tip);
        x += name_w;
    }
    if settings.column_permissions {
        let rx = hrect.left() + rows_w - rights_w;
        for (i, (icon, tip)) in rights_cols.iter().enumerate() {
            let cell = egui::Rect::from_min_size(egui::pos2(rx + i as f32 * right_w, hrect.top()), Vec2::new(right_w, 20.0));
            if let Some(t) = super::icons::global(icon) {
                // theirs: dimmer, like the "_theirs" images
                let tint = if i < 3 { p.muted } else { p.muted_dim };
                ui.painter().image(
                    t.id(),
                    egui::Rect::from_center_size(cell.center(), Vec2::splat(12.0)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    tint,
                );
            }
            ui.interact(cell, ui.scope_id().with(("h_right", i)), Sense::hover())
                .on_hover_text(*tip);
        }
    }
    // nothing under the list
    let list_h = fill_height(ui, DEFAULT_TAB_H - 50.0).max(60.0);
    egui::Frame::new().fill(p.field.gamma_multiply(0.6)).show(ui, |ui| {
        ui.set_width(width);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("friend_list")
            .auto_shrink([false, false])
            .max_height(list_h)
            .min_scrolled_height(list_h)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if rows.is_empty() {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-contacts-no-friends")).size(12.0).color(p.muted));
                }
                for r in rows {
                    // dragged onto a conversation, a friend joins it
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(rows_w, ROW_H), Sense::click_and_drag());
                    widgets::reveal_search_selection(
                        ui,
                        &resp,
                        st.friends_anchor
                            .filter(|id| st.friends_sel.contains(id))
                            .or_else(|| st.friends_sel.last().copied())
                            == Some(r.id),
                    );
                    resp.dnd_set_drag_payload(super::call_invite::PersonDrag(r.id));
                    navigation.row(ui, &resp, rect, r.id);
                    if demo_online_menu() && st.friends_sel.first() == Some(&r.id) {
                        ui.ctx().data_mut(|d| d.insert_temp(demo_online_menu_id(), rect));
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let selected = st.friends_sel.contains(&r.id);
                    if selected {
                        ui.painter().rect_filled(rect, 0.0, p.violet.gamma_multiply(0.35));
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, p.raised.gamma_multiply(0.6));
                    }
                    // status: green square when online (icon_avatar_online)
                    let s = egui::Rect::from_center_size(egui::pos2(rect.left() + status_w * 0.5, rect.center().y), Vec2::splat(9.0));
                    if r.online {
                        ui.painter().rect_filled(s, super::widgets::inner_radius(ui.visuals()), p.success);
                    }
                    // names: bold when online (updateFriendItem), contact set color
                    let col = r.color.unwrap_or(if r.online { p.ink } else { p.muted });
                    let mut x = rect.left() + status_w;
                    for (_, _, which) in &names {
                        let text = match which {
                            0 => &r.user,
                            1 => &r.display,
                            _ => &r.full,
                        };
                        row_text(ui, text, egui::pos2(x + 4.0, rect.center().y), name_w - 6.0, col, r.online);
                        x += name_w;
                    }
                    let mut clicked_right = false;
                    if settings.column_permissions {
                        let rx = rect.right() - rights_w;
                        let cells = [
                            (r.given & rights::ONLINE_STATUS != 0, true, rights::ONLINE_STATUS),
                            (r.given & rights::MAP_LOCATION != 0, true, rights::MAP_LOCATION),
                            (r.given & rights::MODIFY_OBJECTS != 0, true, rights::MODIFY_OBJECTS),
                            (r.has & rights::MAP_LOCATION != 0, false, 0),
                            (r.has & rights::MODIFY_OBJECTS != 0, false, 0),
                        ];
                        for (i, (on, editable, bit)) in cells.into_iter().enumerate() {
                            let cell =
                                egui::Rect::from_min_size(egui::pos2(rx + i as f32 * right_w, rect.top()), Vec2::new(right_w, ROW_H));
                            if right_cell(ui, p, cell, on, editable, ui.scope_id().with(("right", r.id, i))) {
                                clicked_right = true;
                                // the box of a selected row sets the whole selection
                                let changes = rights_for_selection(&world.social.friends, &st.friends_sel, r.id, bit, !on);
                                if bit == rights::MODIFY_OBJECTS {
                                    st.ask_modify_rights_of(changes, !on);
                                } else {
                                    actions.extend(
                                        changes
                                            .into_iter()
                                            .map(|(friend, rights)| ContactsAction::Net(NetCommand::GrantUserRights { friend, rights })),
                                    );
                                }
                            }
                        }
                    }
                    if resp.clicked() && !clicked_right {
                        let mods = ui.input(|i| i.modifiers);
                        click_select(&mut st.friends_sel, &mut st.friends_anchor, order, r.id, mods);
                    }
                    if resp.double_clicked() {
                        actions.push(ContactsAction::Im(r.id));
                    }
                    if resp.secondary_clicked() && !selected {
                        st.friends_sel = vec![r.id];
                        st.friends_anchor = Some(r.id);
                    }
                    menu::context_menu(&resp, p, |ui| friend_menu(ui, p, world, st, settings, r.id, actions));
                }
            });
    });
}

/// Right-click menu of the friend list (menu_fs_contacts_friends.xml).
fn friend_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut ContactsUi,
    settings: &mut ContactsSettings,
    id: Uuid,
    actions: &mut Vec<ContactsAction>,
) {
    let friend = world.social.friends.get(&id);
    let online = friend.is_some_and(|f| f.online);
    // The list names the friend: while RLVa hides them around us, nothing
    // of the menu points at them in the world, or it would tell which
    // stranger they are (stricter than menu_fs_contacts_friends.xml, whose
    // "Zoom in" has no `@shownames` test). Map rights still locate them.
    let named_around = world.rlva_shows_name(NameScope::World, id);
    let here = named_around && context::avatar_position(world, &id).is_some();
    let locatable = if named_around {
        world.can_locate_avatar(id)
    } else {
        world.social.can_map_friend(id)
    };
    // the selection when the clicked row is part of it
    let ids = if st.friends_sel.contains(&id) {
        st.friends_sel.clone()
    } else {
        vec![id]
    };
    if menu::item(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile")) {
        actions.push(ContactsAction::RosterProfile(id));
    }
    if menu::item(ui, p, "message-circle-filled", aurora_i18n::tr!("ui-contacts-send-im")) {
        actions.push(ContactsAction::Im(id));
    }
    if menu::item_if(
        ui,
        p,
        "history",
        aurora_i18n::tr!("common-view-conversation-history"),
        world.chat_log.dir().is_some(),
    ) {
        context::request(ui.ctx(), CtxAction::ShowHistory(Some(id)));
    }
    let sets = world.contact_sets.set_names();
    menu::submenu(ui, p, "users-group", aurora_i18n::tr!("common-add-to-contact-set"), true, |ui| {
        if sets.is_empty() {
            menu::item_if(ui, p, "users-group", aurora_i18n::tr!("ui-contacts-no-contact-sets"), false);
        }
        for set in sets {
            if menu::item(ui, p, "users-group", &set) {
                st.add_to_set = Some((set, ids.clone()));
            }
        }
    });
    if menu::item_if(ui, p, "zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), here) {
        context::request(ui.ctx(), CtxAction::ZoomAvatar(id));
    }
    if menu::item_if(ui, p, "location-filled", aurora_i18n::tr!("common-teleport-to"), locatable) {
        context::request(ui.ctx(), CtxAction::TeleportToAvatar(id));
    }
    if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map-2"), locatable) {
        context::request(ui.ctx(), CtxAction::ShowOnMap(id));
    }
    if menu::item_if(ui, p, "send-filled", aurora_i18n::tr!("common-offer-teleport"), online) {
        actions.push(ContactsAction::OfferTeleport(id));
    }
    if menu::item_if(ui, p, "car-filled", aurora_i18n::tr!("common-request-teleport"), online) {
        st.ask_teleport_request(id, world.status.cfg.reject_teleports);
    }
    if menu::item_if(
        ui,
        p,
        "coin-filled",
        aurora_i18n::tr!("common-pay"),
        context::can_pay_resident(world),
    ) {
        context::request(ui.ctx(), CtxAction::PayResident(id));
    }
    // where menu_fs_contacts_friends.xml has "Track Friend" (enabled for a
    // friend the radar has): the Follow of Aurora's other friend menus
    context::follow_row(
        ui,
        p,
        id,
        named_around && context::can_walk_to(world, id),
        named_around && world.following_avatar == Some(id),
    );
    if menu::item(ui, p, "user-minus", aurora_i18n::tr!("common-remove-this-friend")) {
        st.dialog = Some(Dialog::RemoveFriends(ids.clone()));
    }
    menu::separator(ui, p);
    if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("common-copy-name")) {
        ui.ctx().copy_text(world.social.name_in(NameScope::Roster, &id));
    }
    if menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-url")) {
        ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/about"));
    }
    if menu::item(ui, p, "at", aurora_i18n::tr!("common-copy-mention-uri")) {
        ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/mention"));
    }
    menu::separator(ui, p);
    menu::submenu(ui, p, "adjustments-filled", aurora_i18n::tr!("ui-contacts-options"), true, |ui| {
        options_menu(ui, p, settings)
    });
    if friend.is_some() {
        menu::separator(ui, p);
        // the clicked friend, or the selection it is part of (#2846)
        actions.extend(
            context::online_status_items(ui, p, world, &ids)
                .into_iter()
                .map(|(friend, rights)| ContactsAction::Net(NetCommand::GrantUserRights { friend, rights })),
        );
    }
}

/// "Options…" of the friend list menu: columns, sort, name format,
/// and Legacy list presentation (onColumnDisplayModeChanged keeps one name
/// column). These options never affect Aurora's rich rows.
fn options_menu(ui: &mut egui::Ui, p: &Palette, s: &mut ContactsSettings) {
    let before = (s.column_username, s.column_display_name, s.column_full_name);
    menu::toggle(
        ui,
        p,
        "user-filled",
        aurora_i18n::tr!("ui-contacts-show-username-column"),
        &mut s.column_username,
    );
    menu::toggle(
        ui,
        p,
        "id-filled",
        aurora_i18n::tr!("ui-contacts-show-display-name-column"),
        &mut s.column_display_name,
    );
    menu::toggle(
        ui,
        p,
        "text-size",
        aurora_i18n::tr!("ui-contacts-show-full-name-column"),
        &mut s.column_full_name,
    );
    if !s.column_username && !s.column_display_name && !s.column_full_name {
        (s.column_username, s.column_display_name, s.column_full_name) = before;
    }
    menu::toggle(
        ui,
        p,
        "key-filled",
        aurora_i18n::tr!("ui-contacts-show-permission-columns"),
        &mut s.column_permissions,
    );
    menu::separator(ui, p);
    if menu::check(
        ui,
        p,
        "sort-ascending-letters",
        aurora_i18n::tr!("ui-contacts-sort-by-username"),
        !s.sort_by_display_name,
        true,
    ) {
        s.sort_by_display_name = false;
    }
    if menu::check(
        ui,
        p,
        "sort-ascending-letters",
        aurora_i18n::tr!("ui-contacts-sort-by-display-name"),
        s.sort_by_display_name,
        true,
    ) {
        s.sort_by_display_name = true;
    }
    menu::separator(ui, p);
    if menu::check(
        ui,
        p,
        "typography",
        aurora_i18n::tr!("ui-contacts-full-name-format-username-display-name"),
        !s.full_name_display_first,
        true,
    ) {
        s.full_name_display_first = false;
    }
    if menu::check(
        ui,
        p,
        "typography",
        aurora_i18n::tr!("ui-contacts-full-name-format-display-name-username"),
        s.full_name_display_first,
        true,
    ) {
        s.full_name_display_first = true;
    }
    menu::separator(ui, p);
    menu::toggle(
        ui,
        p,
        "photo-filled",
        aurora_i18n::tr!("ui-contacts-show-profile-pictures-in-contact-set-lists"),
        &mut s.set_list_icons,
    );
    menu::toggle(
        ui,
        p,
        "palette-filled",
        aurora_i18n::tr!("ui-contacts-friend-list-color-based-on-contact-set"),
        &mut s.colorize_friends,
    );
}

/// Buttons of the friend list (refreshUI / refreshRightsChangeList).
fn friend_buttons(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut ContactsUi, actions: &mut Vec<ContactsAction>) {
    let sel = &st.friends_sel;
    let n = sel.len();
    let all_online = sel.iter().all(|id| world.social.friends.any_entry(id, |f| f.online));
    // FSFloaterContacts::onImButtonClicked: one friend, an IM; several, a
    // conference, only when all are online (refreshRightsChangeList: an
    // offline friend would be dropped from the session without a word).
    let im_tip = if n > 1 {
        aurora_i18n::tr!("ui-contacts-conference-friends")
    } else {
        aurora_i18n::tr!("ui-contacts-open-private-conversation-window")
    };
    if side_button(ui, p, aurora_i18n::tr!("status-im-call"), im_tip, n == 1 || (n > 1 && all_online)) {
        actions.push(im_or_conference(sel));
    }
    // a voice call with one friend, a voice conference with several
    let call_tip = if !world.calls.voice_enabled {
        aurora_i18n::tr!("ui-call-voice-off")
    } else if n > 1 {
        aurora_i18n::tr!("ui-contacts-call-conference")
    } else {
        aurora_i18n::tr!("ui-contacts-call-friend")
    };
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-voice-call"),
        call_tip,
        n >= 1 && world.calls.voice_enabled,
    ) {
        actions.push(ContactsAction::Call(sel.clone()));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-profile"),
        aurora_i18n::tr!("ui-contacts-show-their-picture-groups-and-other-useful-information"),
        n == 1,
    ) {
        actions.push(ContactsAction::RosterProfile(sel[0]));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-teleport"),
        aurora_i18n::tr!("ui-contacts-offer-this-friend-a-teleport-to-your-current-location"),
        n >= 1 && all_online,
    ) {
        for id in sel {
            actions.push(ContactsAction::OfferTeleport(*id));
        }
    }
    // onMapButtonClicked / refreshUI: one friend who lets us see them on
    // the map (is_agent_mappable), and no RLVa @showworldmap.
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-map"),
        aurora_i18n::tr!("ui-contacts-map-help"),
        n == 1 && world.social.can_map_friend(sel[0]) && !world.rlva.has("showworldmap"),
    ) {
        context::request(ui.ctx(), CtxAction::ShowOnMap(sel[0]));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-pay"),
        aurora_i18n::tr!("ui-contacts-pay-help"),
        // refreshUI: one friend, whom RLVa @pay lets us pay
        n == 1 && context::can_pay_resident(world),
    ) {
        crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::PayResident(sel[0]));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-delete-2"),
        aurora_i18n::tr!("ui-contacts-remove-this-person-from-your-friends"),
        n >= 1,
    ) {
        st.dialog = Some(Dialog::RemoveFriends(sel.clone()));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-add-2"),
        aurora_i18n::tr!("ui-contacts-offer-friendship"),
        true,
    ) {
        st.pick_new_friend();
    }
    ui.add_space(8.0);
    ui.label(
        RichText::new(aurora_i18n::tr!(
            "ui-contacts-friends",
            value0 = format!("{}", world.social.friends.len())
        ))
        .size(12.0)
        .color(p.muted),
    );
}

// ------------------------------------------------------------------- groups

fn groups_tab(ui: &mut egui::Ui, p: &Palette, world: &mut World, st: &mut ContactsUi, pics: &Pics, actions: &mut Vec<ContactsAction>) {
    let filter = st.group_filter.trim().to_lowercase();
    let groups = world.groups.sorted();
    if st.group_sel.is_some_and(|g| !g.is_nil() && !world.groups.is_member(&g)) {
        st.group_sel = None;
    }
    // LLGroupList::refresh selects the active group
    if st.group_sel.is_none() {
        st.group_sel = Some(world.groups.active);
    }
    let h = fill_height(ui, DEFAULT_TAB_H).max(120.0);
    ui.horizontal_top(|ui| {
        let list_w = (ui.available_width() - BUTTONS_W - 8.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(list_w);
            widgets::search_field(ui, p, &mut st.group_filter, aurora_i18n::tr!("ui-contacts-filter-groups"), list_w);
            ui.add_space(3.0);
            let list_h = (fill_height(ui, DEFAULT_TAB_H - 30.0) - footer_or_default(st.groups_footer)).max(60.0);
            let list = group_list(ui, p, world, st, pics, &groups, &filter, list_w, list_h, actions);
            ui.add_space(3.0);
            let count = ui.label(
                RichText::new(group_count_text(world.groups.groups.len(), group_limit(world)))
                    .size(12.0)
                    .color(p.muted),
            );
            st.groups_footer = count.rect.bottom() - list.bottom();
        });
        ui.vertical(|ui| {
            ui.set_min_height(h);
            ui.spacing_mut().item_spacing.y = 3.0;
            group_buttons(ui, p, world, st, actions);
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn group_list(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    pics: &Pics,
    groups: &[aurora_net::GroupMembership],
    filter: &str,
    list_w: f32,
    list_h: f32,
    actions: &mut Vec<ContactsAction>,
) -> egui::Rect {
    egui::Frame::new()
        .fill(p.field.gamma_multiply(0.6))
        .show(ui, |ui| {
            ui.set_width(list_w);
            // the rows leave the scroll bar its strip
            let rows_w = list_w - widgets::scroll_strip(ui);
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("group_list")
                .auto_shrink([false, false])
                .max_height(list_h)
                .min_scrolled_height(list_h)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let plan = crate::world::groups::plan_group_list(groups, &st.group_filter, |g| &g.name);
                    // "None (no group tag)" row on top.
                    // Differs from LLGroupList::refresh (indra/newview/llgrouplist.cpp):
                    // 1) LLGroupList only adds "none" when !have_filter; Aurora deliberately keeps
                    //    it visible while filtering so residents can always clear their active group tag (#2788).
                    // 2) The label uses "None (no group tag)" rather than Legacy Viewer's "none" (GroupsNone)
                    //    for clarity.
                    if plan.show_none {
                        group_row(ui, p, world, st, pics, None, rows_w, actions);
                    }
                    if groups.is_empty() {
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-contacts-looking-for-a-group-to-join-try-search"))
                                .size(12.0)
                                .color(p.muted),
                        );
                    } else if let Some(query) = &plan.no_match {
                        ui.label(
                            RichText::new(aurora_i18n::tr!(
                                "ui-contacts-no-group-containing-was-found",
                                value0 = query.clone()
                            ))
                            .size(12.0)
                            .color(p.muted),
                        );
                    }
                    let pinned = plan.items.iter().filter(|g| world.groups.favorites.contains(&g.id)).count();
                    for (i, &g) in plan.items.iter().enumerate() {
                        if filter.is_empty() && pinned > 0 && i == pinned && pinned < plan.items.len() {
                            // LLGroupListSeparator after the pinned groups
                            let (r, _) = ui.allocate_exact_size(Vec2::new(rows_w, 7.0), Sense::hover());
                            ui.painter()
                                .hline(r.x_range().shrink(6.0), r.center().y, widgets::divider_stroke(p));
                        }
                        group_row(ui, p, world, st, pics, Some(g), rows_w, actions);
                    }
                });
        })
        .response
        .rect
}

#[allow(clippy::too_many_arguments)]
fn group_row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ContactsUi,
    pics: &Pics,
    g: Option<&aurora_net::GroupMembership>,
    width: f32,
    actions: &mut Vec<ContactsAction>,
) {
    let id = g.map(|g| g.id).unwrap_or_default();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    widgets::reveal_search_selection(ui, &resp, st.group_sel == Some(id));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let selected = st.group_sel == Some(id);
    if selected {
        ui.painter().rect_filled(rect, 0.0, p.violet.gamma_multiply(0.35));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, p.raised.gamma_multiply(0.6));
    }
    let icon = egui::Rect::from_min_size(egui::pos2(rect.left() + 3.0, rect.top() + 2.0), Vec2::splat(18.0));
    let insignia = g.map(|g| g.insignia).filter(|i| !i.is_nil());
    if let Some(i) = insignia {
        st.wanted_images.insert(i);
    }
    row_icon(ui, p, icon, insignia.and_then(|i| pics.images.get(&i)), "users-group");
    // active group in bold and active pill; hidden from the profile: GroupHiddenInProfile
    let active = world.groups.active == id;
    let name = g
        .map(|g| g.name.clone())
        .unwrap_or_else(|| aurora_i18n::tr!("ui-contacts-none-no-group-tag").into());
    let col = match g {
        Some(g) if g.list_in_profile => p.indigo_light,
        _ => p.ink,
    };
    let pinned = world.groups.favorites.contains(&id);
    let pinned_w = if pinned { 18.0 } else { 0.0 };
    let (tag_ink, tag_fill) = widgets::active_tag_colors(p);
    let active_tag = active.then(|| {
        let text = aurora_i18n::tr!("people-groups-active-tag");
        widgets::tag_pill_layout(ui, text, tag_ink)
    });
    let active_w = active_tag.as_ref().map_or(0.0, |(_, w)| *w + 6.0);
    let text_w = (width - 30.0 - pinned_w - active_w).max(0.0);
    row_text(ui, &name, egui::pos2(icon.right() + 6.0, rect.center().y), text_w, col, active);
    if let Some((g, tag_w)) = active_tag {
        let pill_right = rect.right() - pinned_w - 4.0;
        let pill_rect = egui::Rect::from_min_size(egui::pos2(pill_right - tag_w, rect.center().y - 8.0), Vec2::new(tag_w, 16.0));
        widgets::paint_tag_pill(ui, g, pill_rect, tag_ink, tag_fill);
    }
    if pinned && let Some(t) = super::icons::global("pinned-filled") {
        let r = egui::Rect::from_center_size(egui::pos2(rect.right() - 10.0, rect.center().y), Vec2::splat(12.0));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            p.muted,
        );
    }
    if resp.clicked() || resp.secondary_clicked() {
        st.group_sel = Some(id);
    }
    if resp.double_clicked() {
        if id.is_nil() {
            if world.groups.active != id && world.rlva_can_change_group() {
                actions.push(ContactsAction::Net(NetCommand::ActivateGroup(id)));
            }
        } else {
            actions.push(ContactsAction::GroupChat(id));
        }
    }
    menu::context_menu(&resp, p, |ui| group_menu(ui, p, world, st, id, actions));
}

/// Right-click menu of a group (menu_people_groups.xml). Under @setgroup
/// "Activate" is greyed, and "Leave" for the active group
/// (LLGroupList::onContextMenuItemEnable, indra/newview/llgrouplist.cpp).
fn group_menu(ui: &mut egui::Ui, p: &Palette, world: &mut World, st: &mut ContactsUi, id: Uuid, actions: &mut Vec<ContactsAction>) {
    let real = !id.is_nil();
    if menu::item_if(
        ui,
        p,
        "circle-check-filled",
        aurora_i18n::tr!("common-activate"),
        world.groups.active != id && world.rlva_can_change_group(),
    ) {
        actions.push(ContactsAction::Net(NetCommand::ActivateGroup(id)));
    }
    if menu::item_if(ui, p, "info-circle-filled", aurora_i18n::tr!("common-view-info"), real) {
        super::group_profile::request_open(ui.ctx(), id);
    }
    if menu::item_if(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl-2"), real) {
        ui.ctx().copy_text(format!("secondlife:///app/group/{id}/about"));
    }
    if menu::item_if(ui, p, "message-circle-filled", aurora_i18n::tr!("common-chat"), real) {
        actions.push(ContactsAction::GroupChat(id));
    }
    if menu::item_if(
        ui,
        p,
        "phone-filled",
        aurora_i18n::tr!("common-voice-call"),
        real && world.calls.voice_enabled,
    ) {
        super::context::request(ui.ctx(), super::context::CtxAction::Call(id));
    }
    if real {
        let label = if world.groups.favorites.contains(&id) {
            aurora_i18n::tr!("common-unpin-group")
        } else {
            aurora_i18n::tr!("common-pin-group")
        };
        if menu::item(ui, p, "pin-filled", label) {
            world.groups.toggle_favorite(id);
        }
    }
    // Our settings in the group (context::group_settings_rows, shared with
    // the Legacy People menu), so that the Bubbles and Lines conversations
    // reach them too
    if world.groups.group(&id).is_some() {
        menu::separator(ui, p);
        context::group_settings_rows(ui, p, world, id, true);
    }
    menu::separator(ui, p);
    if menu::item_if(
        ui,
        p,
        "logout",
        aurora_i18n::tr!("common-quit"),
        real && world.rlva_can_leave_group(id),
    ) {
        st.ask_leave_group(id);
    }
}

/// Buttons of the group list (updateGroupButtons).
fn group_buttons(ui: &mut egui::Ui, p: &Palette, world: &mut World, st: &mut ContactsUi, actions: &mut Vec<ContactsAction>) {
    let sel = st.group_sel.unwrap_or_default();
    let real = !sel.is_nil();
    let powers = world.groups.group(&sel).map(|g| g.powers).unwrap_or(0);
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("status-im-call"),
        aurora_i18n::tr!("ui-contacts-open-conversation-window"),
        real && powers & GP_SESSION_JOIN != 0,
    ) {
        actions.push(ContactsAction::GroupChat(sel));
    }
    if side_button(ui, p, aurora_i18n::tr!("ui-contacts-information"), "", real) {
        super::group_profile::request_open(ui.ctx(), sel);
    }
    if side_button(ui, p, aurora_i18n::tr!("ui-contacts-titles"), "", true) {
        actions.push(ContactsAction::GroupTitles);
    }
    // FSFloaterContacts::updateGroupButtons has no RLVa test: under
    // @setgroup the two buttons stay, and LLGroupActions::activate and
    // leave do nothing
    if side_button(ui, p, aurora_i18n::tr!("common-activate"), "", sel != world.groups.active) && world.rlva_can_change_group() {
        actions.push(ContactsAction::Net(NetCommand::ActivateGroup(sel)));
    }
    let pinned = world.groups.favorites.contains(&sel);
    if side_button(
        ui,
        p,
        if pinned {
            aurora_i18n::tr!("ui-contacts-unpin")
        } else {
            aurora_i18n::tr!("ui-contacts-pin")
        },
        aurora_i18n::tr!("ui-contacts-add-or-remove-a-group-from-favorites"),
        real,
    ) {
        world.groups.toggle_favorite(sel);
    }
    if side_button(ui, p, aurora_i18n::tr!("common-quit"), "", real) && world.rlva_can_leave_group(sel) {
        st.dialog = Some(Dialog::LeaveGroup(sel));
    }
    ui.add_space(6.0);
    // FSFloaterContacts: under the group limit only
    let can_create = super::group_profile::create::can_join_groups(world);
    if side_button_resp(ui, p, aurora_i18n::tr!("ui-contacts-create-2"), can_create)
        .on_disabled_hover_text(aurora_i18n::tr!("ui-group-profile-too-many-groups"))
        .clicked()
    {
        super::group_profile::request_create(ui.ctx());
    }
    // onGroupSearchButtonClicked: LLGroupActions::search, Search on Groups.
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-search"),
        aurora_i18n::tr!("ui-contacts-search-groups-help"),
        true,
    ) {
        actions.push(ContactsAction::SearchGroups);
    }
    // onGroupInviteButtonClicked / updateGroupButtons: a group where we hold
    // GP_MEMBER_INVITE (LLFloaterGroupInvite::showForGroup).
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-invite"),
        aurora_i18n::tr!("ui-contacts-invite-help"),
        real && powers & aurora_net::groups::powers::MEMBER_INVITE != 0,
    ) {
        actions.push(ContactsAction::GroupInvite(sel));
    }
}

/// One resident, an IM; several, a text conference (startConference).
fn im_or_conference(ids: &[Uuid]) -> ContactsAction {
    match ids {
        [one] => ContactsAction::Im(*one),
        _ => ContactsAction::Conference(ids.to_vec()),
    }
}

// ------------------------------------------------------------- contact sets

/// Label of a combo choice (internal names are translated).
pub(crate) fn set_label(choice: &str) -> String {
    match choice {
        contact_sets::ALL_SETS => aurora_i18n::tr!("common-all").into(),
        contact_sets::NO_SETS => aurora_i18n::tr!("ui-contacts-no-contact-set").into(),
        contact_sets::PSEUDONYM => aurora_i18n::tr!("ui-contacts-with-a-nickname").into(),
        contact_sets::EXTRA_AVS => aurora_i18n::tr!("ui-contacts-non-friends").into(),
        name => name.into(),
    }
}

/// The contact sets panel (FSPanelContactSets): the third tab of the contacts,
/// and the last one of People in its Legacy look (`people.rs`).
pub(super) fn sets_tab(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut ContactsUi,
    settings: &ContactsSettings,
    pics: &Pics,
    actions: &mut Vec<ContactsAction>,
) {
    let set_names = world.contact_sets.set_names();
    let choice = match &st.set_choice {
        Some(c) if ContactSets::is_internal(c) || world.contact_sets.is_valid(c) => c.clone(),
        _ => set_names.first().cloned().unwrap_or_else(|| contact_sets::ALL_SETS.to_owned()),
    };
    st.set_choice = Some(choice.clone());
    let mutable = !ContactSets::is_internal(&choice);
    let friend_ids: Vec<Uuid> = world.social.friends.iter().map(|f| f.id).collect();
    let social = &world.social;
    let mut members = world.contact_sets.members(&choice, &friend_ids, |id| social.is_friend(id));
    let o = social.avatar_names.options;
    let name_of = |id: &Uuid| {
        social
            .avatar_names
            .get_in(NameScope::Roster, id)
            .map(|n| n.complete(&o))
            .or_else(|| social.names.get(id).cloned())
            .unwrap_or_else(|| "…".into())
    };
    let online = |id: &Uuid| social.friends.any_entry(id, |f| f.online);
    let count = members.len();
    let filter = st.set_filter.trim().to_lowercase();
    members.retain(|id| super::people::matches_name(world, NameScope::Roster, id, &name_of(id), &filter));
    // FSPanelContactSets::updateAvatarListSorting
    if world.contact_sets.sorts_by_online(&choice) {
        members.sort_by_cached_key(|id| (!online(id), crate::natural_order::key(&name_of(id))));
    } else {
        members.sort_by_cached_key(|id| crate::natural_order::key(&name_of(id)));
    }
    let rows: Vec<(Uuid, String, bool, Option<Color32>)> = members
        .iter()
        .map(|id| {
            // none for a resident whose name RLVa hides
            // (LGGContactSets::hasFriendColorThatShouldShow)
            let color = world
                .rlva_can_name(*id)
                .then(|| world.contact_sets.friend_color(id, |x| social.is_friend(x)))
                .flatten()
                .map(color32);
            (*id, name_of(id), online(id), color)
        })
        .collect();
    for (id, ..) in &rows {
        social.avatar_names.want(id);
    }
    st.set_sel.retain(|id| members.contains(id));
    let order = members.clone();
    let h = fill_height(ui, DEFAULT_TAB_H).max(120.0);
    ui.horizontal_top(|ui| {
        let list_w = (ui.available_width() - BUTTONS_W - 8.0).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(list_w);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let combo_w = list_w - 4.0 * 24.0;
                egui::ComboBox::from_id_salt("contact_set_combo")
                    .width(combo_w - 8.0)
                    .selected_text(set_label(&choice))
                    .show_choices(ui, |ui| {
                        for s in &set_names {
                            if widgets::choice_label(ui, choice == *s, s).clicked() {
                                st.set_choice = Some(s.clone());
                                st.set_sel.clear();
                            }
                        }
                        if !set_names.is_empty() {
                            widgets::divider(ui, p);
                        }
                        for s in [
                            contact_sets::ALL_SETS,
                            contact_sets::NO_SETS,
                            contact_sets::PSEUDONYM,
                            contact_sets::EXTRA_AVS,
                        ] {
                            if widgets::choice_label(ui, choice == s, set_label(s)).clicked() {
                                st.set_choice = Some(s.to_owned());
                                st.set_sel.clear();
                            }
                        }
                    });
                if icon_button(ui, p, "file-import", aurora_i18n::tr!("contacts-import"), st.import_job.is_none())
                    .on_hover_text(aurora_i18n::tr!("contacts-import-hint"))
                    .clicked()
                {
                    st.import_contact_sets(ui.ctx(), world.agent_id);
                }
                if icon_button(
                    ui,
                    p,
                    "settings-filled",
                    aurora_i18n::tr!("ui-contacts-configure-selected-contact-set"),
                    mutable,
                )
                .clicked()
                    && mutable
                {
                    st.configure_set(&choice);
                }
                if icon_button(ui, p, "plus", aurora_i18n::tr!("ui-contacts-add-a-new-contact-set"), true).clicked() {
                    st.ask_new_set();
                }
                if icon_button(
                    ui,
                    p,
                    "trash-filled",
                    aurora_i18n::tr!("ui-contacts-delete-selected-contact-set"),
                    mutable,
                )
                .clicked()
                    && mutable
                {
                    st.dialog = Some(Dialog::RemoveSet(choice.clone()));
                }
            });
            ui.add_space(3.0);
            widgets::search_field(ui, p, &mut st.set_filter, aurora_i18n::tr!("ui-contacts-filter-people"), list_w);
            ui.add_space(3.0);
            let list_h = (fill_height(ui, DEFAULT_TAB_H - 60.0) - footer_or_default(st.sets_footer)).max(60.0);
            let list = egui::Frame::new().fill(p.field.gamma_multiply(0.6)).show(ui, |ui| {
                ui.set_width(list_w);
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("contact_set_list")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .min_scrolled_height(list_h)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if rows.is_empty() {
                            ui.label(
                                RichText::new(aurora_i18n::tr!("ui-contacts-this-contact-set-is-empty"))
                                    .size(12.0)
                                    .color(p.muted),
                            );
                        }
                        let row_h = if settings.set_list_icons { 22.0 } else { ROW_H };
                        for (id, name, on, color) in &rows {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(list_w - widgets::scroll_strip(ui), row_h), Sense::click());
                            widgets::reveal_search_selection(
                                ui,
                                &resp,
                                st.set_anchor
                                    .filter(|id| st.set_sel.contains(id))
                                    .or_else(|| st.set_sel.last().copied())
                                    == Some(*id),
                            );
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let selected = st.set_sel.contains(id);
                            if selected {
                                ui.painter().rect_filled(rect, 0.0, p.violet.gamma_multiply(0.35));
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, 0.0, p.raised.gamma_multiply(0.6));
                            }
                            let mut x = rect.left() + 4.0;
                            if settings.set_list_icons {
                                st.wanted_pics.insert(*id);
                                let icon = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), Vec2::splat(18.0));
                                row_icon(ui, p, icon, pics.avatars.get(id), "user-filled");
                                x = icon.right() + 6.0;
                            }
                            let col = crate::ui::colors::resident_name(world, id, color.unwrap_or(if *on { p.ink } else { p.muted }));
                            let galley = egui::WidgetText::from(RichText::new(name.as_str()).size(12.5).color(col)).into_galley(
                                ui,
                                Some(egui::TextWrapMode::Truncate),
                                rect.right() - x - 4.0,
                                egui::TextStyle::Body,
                            );
                            crate::ui::widgets::paint_row_text(ui.painter(), galley, x, rect.center().y, col);
                            if resp.clicked() {
                                let mods = ui.input(|i| i.modifiers);
                                click_select(&mut st.set_sel, &mut st.set_anchor, &order, *id, mods);
                            }
                            if resp.double_clicked() {
                                actions.push(ContactsAction::Im(*id));
                            }
                            if resp.secondary_clicked() && !selected {
                                st.set_sel = vec![*id];
                                st.set_anchor = Some(*id);
                            }
                            // the member part of menu_fs_contacts_friends.xml
                            menu::context_menu(&resp, p, |ui| {
                                if menu::item(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile")) {
                                    actions.push(ContactsAction::Profile(*id));
                                }
                                if menu::item(ui, p, "message-circle-filled", aurora_i18n::tr!("ui-contacts-send-im")) {
                                    actions.push(ContactsAction::Im(*id));
                                }
                                if menu::item_if(ui, p, "send-filled", aurora_i18n::tr!("common-offer-teleport"), *on) {
                                    actions.push(ContactsAction::OfferTeleport(*id));
                                }
                                if menu::item_if(
                                    ui,
                                    p,
                                    "car-filled",
                                    aurora_i18n::tr!("common-request-teleport"),
                                    world.social.can_request_teleport(id),
                                ) {
                                    context::request(ui.ctx(), CtxAction::RequestTeleport(*id));
                                }
                            });
                        }
                    });
            });
            ui.add_space(3.0);
            let c = ui.label(
                RichText::new(aurora_i18n::tr!("ui-contacts-members", count = format!("{}", count)))
                    .size(12.0)
                    .color(p.muted),
            );
            st.sets_footer = c.rect.bottom() - list.response.rect.bottom();
        });
        ui.vertical(|ui| {
            ui.set_min_height(h);
            ui.spacing_mut().item_spacing.y = 3.0;
            set_buttons(ui, p, world, st, &choice, &set_names, actions);
        });
    });
}

/// Buttons of the contact set panel (FSPanelContactSets::resetControls).
fn set_buttons(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut ContactsUi,
    choice: &str,
    set_names: &[String],
    actions: &mut Vec<ContactsAction>,
) {
    let mutable = !ContactSets::is_internal(choice);
    let sel = st.set_sel.clone();
    let has_sel = !sel.is_empty() && sel.len() <= MAX_SELECT;
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-add-2"),
        aurora_i18n::tr!("ui-contacts-add-a-resident-to-the-selected-contact-set"),
        mutable,
    ) {
        st.pick_for = Some(PickFor::Set(choice.to_owned()));
        st.picker.open(PICKER_ID, true);
    }
    let move_btn = side_button_resp(ui, p, aurora_i18n::tr!("ui-contacts-move"), mutable && has_sel)
        .on_hover_text(aurora_i18n::tr!("ui-contacts-move-this-resident-to-another-contact-set"));
    menu::dropdown(&move_btn, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        let others: Vec<&String> = set_names.iter().filter(|s| s.as_str() != choice).collect();
        if others.is_empty() {
            menu::item_if(ui, p, "users-group", aurora_i18n::tr!("ui-contacts-no-other-contact-sets"), false);
        }
        for to in others {
            if menu::item(ui, p, "users-group", to) {
                let edit = SetEdit::Move {
                    from: choice.to_owned(),
                    to: to.clone(),
                    ids: sel.clone(),
                };
                context::request(ui.ctx(), CtxAction::ContactSet(edit));
            }
        }
    });
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-delete-2"),
        aurora_i18n::tr!("ui-contacts-remove-this-resident-from-the-selected-contact-set"),
        mutable && has_sel,
    ) {
        st.dialog = Some(Dialog::RemoveFromSet {
            set: choice.to_owned(),
            ids: sel.clone(),
        });
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("common-profile-2"),
        aurora_i18n::tr!("ui-contacts-show-resident-profile"),
        has_sel,
    ) {
        for id in &sel {
            actions.push(ContactsAction::Profile(*id));
        }
    }
    // FSPanelContactSets::onClickStartIM: one resident, an IM; several, a
    // conference (start_im_btn: any selection).
    let im_tip = if sel.len() > 1 {
        aurora_i18n::tr!("ui-contacts-conference-friends")
    } else {
        aurora_i18n::tr!("ui-contacts-open-private-conversation-window")
    };
    if side_button(ui, p, "IM...", im_tip, has_sel) {
        actions.push(im_or_conference(&sel));
    }
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-teleport"),
        aurora_i18n::tr!("ui-contacts-offer-teleport-to-your-current-location"),
        has_sel,
    ) {
        for id in &sel {
            actions.push(ContactsAction::OfferTeleport(*id));
        }
    }
    ui.add_space(6.0);
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-set-nickname"),
        aurora_i18n::tr!("ui-contacts-give-this-resident-a-nickname"),
        has_sel,
    ) {
        let alias = sel
            .first()
            .and_then(|id| world.contact_sets.pseudonym(id))
            .filter(|a| *a != contact_sets::DN_REMOVED)
            .unwrap_or_default()
            .to_owned();
        st.dialog = Some(Dialog::SetAlias { ids: sel.clone(), alias });
    }
    let any_alias = sel.iter().any(|id| world.contact_sets.pseudonym(id).is_some());
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-remove-nickname"),
        aurora_i18n::tr!("ui-contacts-remove-this-resident-s-nickname"),
        has_sel && any_alias,
    ) {
        context::request(ui.ctx(), CtxAction::ContactSet(SetEdit::ClearNickname(sel.clone())));
    }
    let any_dn_removed = sel.iter().any(|id| world.contact_sets.has_display_name_removed(id));
    if side_button(
        ui,
        p,
        aurora_i18n::tr!("ui-contacts-remove-display-name"),
        aurora_i18n::tr!("ui-contacts-remove-this-resident-s-display-name"),
        has_sel && !any_dn_removed,
    ) {
        context::request(ui.ctx(), CtxAction::ContactSet(SetEdit::RemoveDisplayName(sel.clone())));
    }
}

// ------------------------------------------------------------------ dialogs

/// Swatch of a contact set's color (linear, straight alpha, as egui's
/// color button edited it): the new color when it changed.
pub(super) fn set_color_button(ui: &mut egui::Ui, p: &Palette, id: &str, color: [f32; 4]) -> Option<[f32; 4]> {
    let [r, g, b, a] = color;
    let mut srgba = Color32::from(egui::Rgba::from_rgba_unmultiplied(r, g, b, a)).to_srgba_unmultiplied();
    let changed = widgets::color_button(ui, p, id, &mut srgba, true).changed();
    let [r, g, b, a] = srgba;
    changed.then(|| egui::Rgba::from(Color32::from_rgba_unmultiplied(r, g, b, a)).to_rgba_unmultiplied())
}

/// The question of "Leave group", with what joining again costs once the
/// group's data is known: `Some(0)` free, `None` not received yet
/// (LLGroupActions::processLeaveGroupDataResponse, Firestorm,
/// indra/newview/llgroupactions.cpp: GroupLeaveConfirmMember and
/// GroupLeaveConfirmMemberNoFee of notifications.xml).
fn leave_group_text(name: &str, fee: Option<i32>) -> String {
    let question = aurora_i18n::tr!("ui-contacts-leave-group-2", n = name.to_string());
    let cost = match fee {
        None => return question.to_string(),
        Some(fee) if fee > 0 => aurora_i18n::tr!("ui-contacts-leave-group-fee", fee = fee),
        Some(_) => aurora_i18n::tr!("ui-contacts-leave-group-free").into(),
    };

    format!("{question}\n{cost}")
}

/// The answered question leaves, and with it the note that its fee was
/// asked: a reply that never came is asked again the next time.
fn close_dialog(st: &mut ContactsUi) -> Option<Dialog> {
    st.fee_asked = None;

    st.dialog.take()
}

/// The pending confirmation or prompt, as a modal window.
fn dialogs(ctx: &egui::Context, p: &Palette, world: &mut World, st: &mut ContactsUi, actions: &mut Vec<ContactsAction>) {
    let Some(d) = st.dialog.as_mut() else {
        return;
    };
    // the fee comes with the group's data, asked once per question (Firestorm
    // fetches it before GroupLeaveConfirmMember, LLFetchLeaveGroupData)
    if let Dialog::LeaveGroup(g) = d
        && st.fee_asked != Some(*g)
        && !world.search.groups.contains_key(g)
    {
        st.fee_asked = Some(*g);
        world.search.request_group(*g);
    }
    let name = |id: &Uuid| world.social.name_in(NameScope::Roster, id);
    // removing a friend, a set or its members is the destructive answer
    let (icon, kind) = match d {
        Dialog::RemoveFriends(_) | Dialog::RemoveSet(_) | Dialog::RemoveFromSet { .. } => ("trash-filled", widgets::ActionKind::Danger),
        _ => ("check", widgets::ActionKind::Primary),
    };
    let (title, text, ok, has_input) = match d {
        Dialog::RemoveFriends(ids) if ids.len() == 1 => (
            aurora_i18n::tr!("ui-contacts-remove-a-friend"),
            aurora_i18n::tr!(
                "ui-contacts-do-you-want-to-remove-from-your-friends-list",
                value0 = name(&ids[0]).to_string()
            ),
            aurora_i18n::tr!("common-ok"),
            false,
        ),
        Dialog::RemoveFriends(_) => (
            aurora_i18n::tr!("ui-contacts-remove-from-friends"),
            aurora_i18n::tr!("ui-contacts-do-you-want-to-remove-multiple-residents-from-your").into(),
            aurora_i18n::tr!("common-ok"),
            false,
        ),
        // GrantModifyRightsMultiple / RevokeModifyRightsMultiple for
        // several friends (FSFloaterContacts::confirmModifyRights)
        Dialog::ModifyRights { changes, grant: true } if changes.len() > 1 => (
            aurora_i18n::tr!("ui-contacts-modify-rights"),
            aurora_i18n::tr!("ui-contacts-grant-modify-rights-selected").into(),
            aurora_i18n::tr!("common-yes"),
            false,
        ),
        Dialog::ModifyRights { changes, grant: false } if changes.len() > 1 => (
            aurora_i18n::tr!("ui-contacts-modify-rights"),
            aurora_i18n::tr!("ui-contacts-revoke-modify-rights-selected").into(),
            aurora_i18n::tr!("common-yes"),
            false,
        ),
        Dialog::ModifyRights { changes, grant: true } => (
            aurora_i18n::tr!("ui-contacts-modify-rights"),
            aurora_i18n::tr!(
                "ui-contacts-granting-modify-rights-lets-another-resident-change-delete-or",
                value0 = changes.first().map(|(friend, _)| name(friend).to_string()).unwrap_or_default()
            ),
            aurora_i18n::tr!("common-yes"),
            false,
        ),
        Dialog::ModifyRights { changes, .. } => (
            aurora_i18n::tr!("ui-contacts-modify-rights"),
            aurora_i18n::tr!(
                "ui-contacts-do-you-want-to-revoke-s-edit-permissions",
                value0 = changes.first().map(|(friend, _)| name(friend).to_string()).unwrap_or_default()
            ),
            aurora_i18n::tr!("common-yes"),
            false,
        ),
        Dialog::LeaveGroup(g) => {
            let n = world.groups.group(g).map(|g| g.name.clone()).unwrap_or_default();
            let fee = world.search.groups.get(g).map(|g| g.membership_fee);
            (
                aurora_i18n::tr!("ui-contacts-leave-group"),
                leave_group_text(&n, fee),
                aurora_i18n::tr!("common-quit"),
                false,
            )
        }
        Dialog::Friendship { to, .. } => (
            aurora_i18n::tr!("common-become-friends"),
            aurora_i18n::tr!(
                "ui-contacts-you-can-track-your-friends-on-the-map-and",
                value0 = name(to).to_string()
            ),
            aurora_i18n::tr!("common-ok"),
            true,
        ),
        Dialog::TeleportRequest { to, .. } => (
            aurora_i18n::tr!("common-request-teleport"),
            aurora_i18n::tr!("ui-contacts-ask-to-teleport-you", value0 = name(to).to_string()),
            aurora_i18n::tr!("common-send"),
            true,
        ),
        Dialog::RejectingTeleports => (
            aurora_i18n::tr!("common-request-teleport"),
            aurora_i18n::tr!("ui-contacts-no-teleport-request-while-rejecting").into(),
            aurora_i18n::tr!("common-ok"),
            false,
        ),
        Dialog::OfferTeleport { to, .. } => {
            let text = if to.len() > 1 {
                aurora_i18n::tr!("ui-contacts-offer-teleport-to-residents", count = to.len())
            } else {
                aurora_i18n::tr!("ui-contacts-offer-teleport-to", value0 = name(&to[0]).to_string())
            };
            (
                aurora_i18n::tr!("common-offer-teleport"),
                text,
                aurora_i18n::tr!("common-send"),
                true,
            )
        }
        Dialog::AddSet(_) => (
            aurora_i18n::tr!("ui-contacts-new-contact-set"),
            aurora_i18n::tr!("ui-contacts-create-a-new-contact-set-named").into(),
            aurora_i18n::tr!("ui-contacts-create"),
            true,
        ),
        Dialog::RemoveSet(s) => (
            aurora_i18n::tr!("ui-contacts-delete-a-contact-set"),
            aurora_i18n::tr!("ui-contacts-are-you-sure-you-want-to-delete-you-cannot", s = s.to_string()),
            aurora_i18n::tr!("common-ok"),
            false,
        ),
        Dialog::RemoveFromSet { set, ids } => {
            let target = if ids.len() > 1 { ids.len().to_string() } else { name(&ids[0]) };
            let text = if ids.len() > 1 {
                aurora_i18n::tr!(
                    "ui-contacts-are-you-sure-you-want-to-remove-these-avatars",
                    target = target.to_string(),
                    set = set.to_string()
                )
            } else {
                aurora_i18n::tr!(
                    "ui-contacts-are-you-sure-you-want-to-remove-from",
                    target = target.to_string(),
                    set = set.to_string()
                )
            };
            (
                aurora_i18n::tr!("ui-contacts-remove-from-contact-set"),
                text,
                aurora_i18n::tr!("common-ok"),
                false,
            )
        }
        Dialog::SetAlias { ids, .. } => {
            let text = if ids.len() > 1 {
                aurora_i18n::tr!("ui-contacts-enter-an-alias-for-avatars", value0 = format!("{}", ids.len()))
            } else {
                aurora_i18n::tr!("ui-contacts-enter-an-alias-for", value0 = name(&ids[0]).to_string())
            };
            (
                aurora_i18n::tr!("ui-contacts-nickname"),
                text,
                aurora_i18n::tr!("ui-contacts-create"),
                true,
            )
        }
    };
    let notice = matches!(d, Dialog::RejectingTeleports);
    // where an offer leads: our region, with its rating badge
    let here = matches!(d, Dialog::OfferTeleport { .. })
        .then(|| {
            world
                .main()
                .and_then(|r| r.info.as_ref())
                .map(|i| (world.rlva_region_label(), i.sim_access))
        })
        .flatten();
    let mut done: Option<bool> = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("contacts_dialog")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(title).size(15.0).strong().color(p.ink));
        ui.add_space(6.0);
        ui.label(RichText::new(&text).size(12.5).color(p.muted));
        if let Some((region, access)) = &here {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                widgets::maturity_badge_of(ui, p, *access, 14.0);
                ui.label(RichText::new(region).size(12.5).color(p.ink));
            });
        }
        if has_input {
            ui.add_space(6.0);
            let limit = if matches!(d, Dialog::OfferTeleport { .. }) {
                LURE_MESSAGE_MAX
            } else {
                usize::MAX
            };
            // (a message may stay empty; a set's or an alias's name may not)
            let (buf, optional) = match d {
                Dialog::Friendship { message, .. } | Dialog::TeleportRequest { message, .. } | Dialog::OfferTeleport { message, .. } => {
                    (message, true)
                }
                Dialog::AddSet(s) => (s, false),
                Dialog::SetAlias { alias, .. } => (alias, false),
                _ => unreachable!("dialog without input"),
            };
            let mut field = egui::TextEdit::singleline(buf).char_limit(limit).desired_width(f32::INFINITY);
            if optional {
                field = field.hint_text(aurora_i18n::tr!("ui-contacts-message-optional-hint"));
            }
            let r = ui.add(field).on_hover_text(aurora_i18n::tr!("ui-contacts-enter-confirms-tip"));
            // Enter in the field answers as the main button does, whether
            // the field still holds the focus or has just given it up
            if (r.has_focus() || r.lost_focus()) && widgets::enter_pressed(ui) {
                done = Some(true);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 26.0);
            if widgets::action_button(ui, p, icon, ok, kind, size).clicked() {
                done = Some(true);
            }
            // a warning has nothing to cancel
            let cancel = aurora_i18n::tr!("common-cancel");
            if !notice && widgets::action_button(ui, p, "x", cancel, widgets::ActionKind::Flat, size).clicked() {
                done = Some(false);
            }
        });
    });
    if modal.should_close() && done.is_none() {
        done = Some(false);
    }
    let Some(confirmed) = done else {
        return;
    };
    let Some(d) = close_dialog(st) else {
        return;
    };
    if !confirmed {
        return;
    }
    let friends: Vec<Uuid> = world.social.friends.iter().map(|f| f.id).collect();
    let is_friend = |id: &Uuid| friends.contains(id);
    match d {
        Dialog::RemoveFriends(ids) => {
            for id in ids {
                actions.push(ContactsAction::Net(NetCommand::TerminateFriendship(id)));
            }
        }
        Dialog::ModifyRights { changes, grant } => {
            actions.extend(
                confirmed_rights(&world.social.friends, &changes, grant)
                    .into_iter()
                    .map(|(friend, rights)| ContactsAction::Net(NetCommand::GrantUserRights { friend, rights })),
            );
        }
        Dialog::LeaveGroup(g) => actions.push(ContactsAction::Net(NetCommand::LeaveGroup(g))),
        Dialog::Friendship { to, message } => actions.push(ContactsAction::OfferFriendship { to, message }),
        Dialog::TeleportRequest { to, message } => actions.push(ContactsAction::Net(NetCommand::SendImDialog {
            to,
            dialog: IM_TELEPORT_REQUEST,
            id: Uuid::nil(),
            message,
            bucket: Vec::new(),
        })),
        Dialog::RejectingTeleports => {}
        Dialog::OfferTeleport { to, message } => actions.push(ContactsAction::SendTeleportOffer { to, message }),
        Dialog::AddSet(name) => create_set(world, st, &name),
        Dialog::RemoveSet(set) => {
            world.contact_sets.remove_set(&set, is_friend);
            st.set_choice = None;
        }
        Dialog::RemoveFromSet { set, ids } => {
            world.contact_sets.remove_from_set(&ids, &set, is_friend);
            st.set_sel.clear();
        }
        Dialog::SetAlias { ids, alias } => world.contact_sets.set_pseudonym(&ids, &alias, is_friend),
    }
}

/// AddNewContactSet answered: the set created and shown, with the
/// residents of the menu that asked for it (none from the lists' "+").
fn create_set(world: &mut World, st: &mut ContactsUi, name: &str) {
    let members = std::mem::take(&mut st.new_set_members);
    if !world.contact_sets.add_set(name) {
        return;
    }
    let name = name.trim().to_owned();
    if !members.is_empty() {
        let social = &world.social;
        world.contact_sets.add_to_set(&members, &name, |id| social.is_friend(id));
    }
    st.set_choice = Some(name);
}

/// IM_FRIENDSHIP_OFFERED as sent by LLAvatarActions::requestFriendship.
pub fn friendship_offer(to: Uuid, message: String, calling_cards: Uuid) -> NetCommand {
    NetCommand::SendImDialog {
        to,
        dialog: IM_FRIENDSHIP_OFFERED,
        id: calling_cards,
        message,
        bucket: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Follow, then "Stop following", for a friend drawn around us; nothing
    /// points at them while RLVa hides who is around.
    #[test]
    fn the_friend_menu_follows_a_friend_around_us() {
        let friend = id(7);
        let mut world = context::world_with_avatar(friend);
        let p = crate::theme::Theme::default().palette();
        let click = |world: &World, who: Uuid, key: &'static str| {
            let (mut st, mut settings) = (ContactsUi::default(), ContactsSettings::default());
            context::click_row(aurora_i18n::text(key), &mut |ui| {
                friend_menu(ui, &p, world, &mut st, &mut settings, who, &mut Vec::new());
            })
        };
        let asked = click(&world, friend, "common-follow");
        assert!(matches!(&asked[..], [CtxAction::FollowAvatar(i)] if *i == friend), "{asked:?}");
        assert!(click(&world, id(8), "common-follow").is_empty(), "a friend who is elsewhere");
        world.following_avatar = Some(friend);
        let asked = click(&world, friend, "ui-context-stop-following");
        assert!(matches!(&asked[..], [CtxAction::StopFollowing]), "{asked:?}");
        world.rlva_configure(true);
        world.rlva_console_input("@shownames=n");
        assert!(click(&world, friend, "common-follow").is_empty(), "greyed under @shownames");
    }

    /// A fee whose reply never came is asked again the next time the
    /// question opens for the same group.
    #[test]
    fn a_closed_leave_question_asks_its_fee_again() {
        let mut st = ContactsUi {
            dialog: Some(Dialog::LeaveGroup(id(7))),
            fee_asked: Some(id(7)),
            ..Default::default()
        };

        assert!(matches!(close_dialog(&mut st), Some(Dialog::LeaveGroup(_))));
        assert_eq!(st.fee_asked, None);
    }

    #[test]
    fn leaving_a_group_tells_what_joining_again_costs() {
        let plain = leave_group_text("Builders", None);
        let free = leave_group_text("Builders", Some(0));
        let paid = leave_group_text("Builders", Some(250));

        for text in [&plain, &free, &paid] {
            assert!(text.contains("Builders"), "{text}");
        }

        assert!(paid.contains("250"), "{paid}");
        assert!(!free.contains("250") && free != plain, "{free}");
        assert!(free.len() > plain.len() && paid.len() > plain.len());
    }

    #[test]
    fn a_torn_off_contacts_stays_in_its_window() {
        assert_eq!(placement(false), Placement::Docked);
        assert_eq!(placement(true), Placement::TornOff);
    }

    #[test]
    fn selection_rules() {
        let order: Vec<Uuid> = (1..=5).map(id).collect();
        let (mut sel, mut anchor) = (Vec::new(), None);
        let none = egui::Modifiers::NONE;
        click_select(&mut sel, &mut anchor, &order, id(2), none);
        assert_eq!(sel, vec![id(2)]);
        click_select(&mut sel, &mut anchor, &order, id(4), egui::Modifiers::SHIFT);
        assert_eq!(sel, vec![id(2), id(3), id(4)]);
        click_select(&mut sel, &mut anchor, &order, id(3), egui::Modifiers::COMMAND);
        assert_eq!(sel, vec![id(2), id(4)]);
        click_select(&mut sel, &mut anchor, &order, id(5), none);
        assert_eq!(sel, vec![id(5)]);
    }

    #[test]
    fn one_resident_gets_an_im_and_several_a_conference() {
        assert!(matches!(im_or_conference(&[id(1)]), ContactsAction::Im(one) if one == id(1)));
        assert!(matches!(im_or_conference(&[id(1), id(2)]), ContactsAction::Conference(ids) if ids == vec![id(1), id(2)]));
    }

    #[test]
    fn map_right_needs_online_status() {
        let all = rights::ONLINE_STATUS | rights::MAP_LOCATION | rights::MODIFY_OBJECTS;
        assert_eq!(rights_after(all, rights::ONLINE_STATUS, false), rights::MODIFY_OBJECTS);
        assert_eq!(
            rights_after(0, rights::MAP_LOCATION, true),
            rights::ONLINE_STATUS | rights::MAP_LOCATION
        );
        assert_eq!(
            rights_after(rights::ONLINE_STATUS, rights::MODIFY_OBJECTS, true),
            rights::ONLINE_STATUS | rights::MODIFY_OBJECTS
        );
        assert_eq!(
            rights_after(all, rights::MAP_LOCATION, false),
            rights::ONLINE_STATUS | rights::MODIFY_OBJECTS
        );
    }

    #[test]
    fn a_rights_box_of_the_selection_sets_every_selected_friend() {
        use crate::world::social::Friend;
        let friend = |n, rights_given| Friend {
            id: id(n),
            online: true,
            rights_given,
            rights_has: 0,
        };
        let (online, map, modify) = (rights::ONLINE_STATUS, rights::MAP_LOCATION, rights::MODIFY_OBJECTS);
        let friends = vec![friend(1, online), friend(2, online | map | modify), friend(3, 0), friend(4, online)];
        // a box of a selected row: every selected friend whose rights
        // change, the map going with the online status
        assert_eq!(
            rights_for_selection(&friends, &[id(1), id(2), id(3)], id(2), online, false),
            vec![(id(1), 0), (id(2), modify)]
        );
        assert_eq!(
            rights_for_selection(&friends, &[id(1), id(3)], id(3), online, true),
            vec![(id(3), online)]
        );
        assert_eq!(
            rights_for_selection(&friends, &[id(3), id(4)], id(4), map, true),
            vec![(id(3), online | map), (id(4), online | map)]
        );
        // a box of a row outside the selection: that friend alone
        assert_eq!(
            rights_for_selection(&friends, &[id(1), id(2)], id(4), online, false),
            vec![(id(4), 0)]
        );
        // a selected resident who is no longer a friend is left out
        assert_eq!(
            rights_for_selection(&friends, &[id(1), id(9)], id(1), modify, true),
            vec![(id(1), online | modify)]
        );
    }

    /// Yes comes later than the question: the online status and map rights
    /// given or taken back meanwhile stay as they are.
    #[test]
    fn yes_changes_only_the_right_that_was_asked() {
        use crate::world::social::Friend;
        let friend = |n, rights_given| Friend {
            id: id(n),
            online: true,
            rights_given,
            rights_has: 0,
        };
        let (online, map, modify) = (rights::ONLINE_STATUS, rights::MAP_LOCATION, rights::MODIFY_OBJECTS);
        // asked when each had the online status alone
        let asked: Vec<_> = (1..=5).map(|n| (id(n), online | modify)).collect();
        // the first lost it since, the second got the map, the fourth has
        // the right already, and the fifth is no longer a friend
        let friends = [friend(1, 0), friend(2, online | map), friend(3, online), friend(4, online | modify)];
        assert_eq!(
            confirmed_rights(&friends, &asked, true),
            [(id(1), modify), (id(2), online | map | modify), (id(3), online | modify)]
        );
        assert_eq!(confirmed_rights(&friends, &asked, false), [(id(4), online)]);
    }

    #[test]
    fn modify_rights_are_asked_once_for_the_whole_selection() {
        let mut st = ContactsUi::default();
        st.ask_modify_rights_of(Vec::new(), true);
        assert!(st.dialog.is_none(), "nothing to change, nothing to ask");
        st.ask_modify_rights_of(vec![(id(1), 5), (id(2), 4)], true);
        assert!(matches!(&st.dialog, Some(Dialog::ModifyRights { changes, grant: true }) if changes.len() == 2));
        st.ask_modify_rights(id(3), 0, false);
        assert!(matches!(&st.dialog, Some(Dialog::ModifyRights { changes, grant: false }) if *changes == vec![(id(3), 0)]));
    }

    /// #2846: the menu of the friend list sets the online status of the
    /// friends chosen (one, or the selection) and of every friend
    /// (Firestorm's GlobalOnlineStatusToggle: the Invisible status).
    #[test]
    fn the_friend_menu_sets_the_online_status_of_the_selection_and_of_everyone() {
        use crate::ui::widgets::elide_tests::{Frames, Text};
        use crate::world::social::Friend;
        fn menu(frames: &mut Frames, world: &World, ids: &[Uuid], at: Option<egui::Pos2>) -> (Vec<Text>, Vec<(Uuid, i32)>) {
            let p = crate::theme::Theme::default().palette();
            let mut changes = Vec::new();
            let mut texts = Vec::new();
            let events = |pressed| {
                at.map(|pos| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                })
                .unwrap_or_default()
            };
            for pressed in [true, false] {
                texts = frames.run(events(pressed), |ui| {
                    changes.extend(context::online_status_items(ui, &p, world, ids))
                });
            }
            (texts, changes)
        }
        let rect = |texts: &[Text], key: &'static str| {
            texts
                .iter()
                .find(|t| t.source == aurora_i18n::text(key))
                .unwrap_or_else(|| panic!("{key} in the menu"))
                .rect
        };
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        *world.social.friends = vec![
            Friend {
                id: id(1),
                online: true,
                rights_given: rights::ONLINE_STATUS | rights::MAP_LOCATION,
                rights_has: 0,
            },
            Friend {
                id: id(2),
                online: false,
                rights_given: rights::ONLINE_STATUS,
                rights_has: 0,
            },
        ];
        let mut frames = Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        // several: both see us, so the box is ticked and hides us from both
        let (texts, _) = menu(&mut frames, &world, &[id(1), id(2)], None);
        let selected = rect(&texts, "ui-context-online-status-visible-to-selected-friends");
        let everyone = rect(&texts, "ui-context-invisible-to-all-friends");
        assert!(
            texts
                .iter()
                .all(|t| t.source != aurora_i18n::text("common-online-status-visible-to-this-friend"))
        );
        let (_, changes) = menu(&mut frames, &world, &[id(1), id(2)], Some(selected.center()));
        assert_eq!(changes, vec![(id(1), 0), (id(2), 0)]);
        // one: that friend alone
        let (texts, _) = menu(&mut frames, &world, &[id(2)], Some(egui::pos2(-10.0, -10.0)));
        let this = rect(&texts, "common-online-status-visible-to-this-friend");
        let (_, changes) = menu(&mut frames, &world, &[id(2)], Some(this.center()));
        assert_eq!(changes, vec![(id(2), 0)]);
        context::take_requests(&frames.ctx);
        // every friend: the Invisible status, on, then off again
        let (_, changes) = menu(&mut frames, &world, &[id(1), id(2)], Some(everyone.center()));
        assert!(changes.is_empty());
        assert!(matches!(&context::take_requests(&frames.ctx)[..], [CtxAction::SetInvisible(true)]));
        world.status.invisible.on = true;
        let (_, _) = menu(&mut frames, &world, &[id(1), id(2)], Some(everyone.center()));
        assert!(matches!(&context::take_requests(&frames.ctx)[..], [CtxAction::SetInvisible(false)]));
    }

    /// Clicks the friend Map button (`friend_buttons`, main's rule from
    /// #3429) with `sel` selected, and returns the context requests it made:
    /// a disabled button makes none.
    fn click_friend_map(world: &World, sel: &[Uuid]) -> Vec<CtxAction> {
        use crate::ui::widgets::elide_tests::Frames;
        use egui::{Event, PointerButton};

        let mut st = ContactsUi {
            friends_sel: sel.to_vec(),
            ..Default::default()
        };
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let draw = |ui: &mut egui::Ui, st: &mut ContactsUi| {
            friend_buttons(ui, &p, world, st, &mut Vec::new());
        };
        let labels = frames.run(Vec::new(), |ui| draw(ui, &mut st));
        let point = labels
            .iter()
            .find(|text| text.source == aurora_i18n::tr!("ui-contacts-map"))
            .expect("map button label is drawn")
            .rect
            .center();
        for pressed in [true, false] {
            frames.run(
                vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                |ui| draw(ui, &mut st),
            );
        }
        context::take_requests(&frames.ctx)
    }

    fn mappable_friend(world: &mut World, friend: Uuid) {
        world.social.friends.push(crate::world::social::Friend {
            id: friend,
            online: true,
            rights_given: 0,
            rights_has: rights::MAP_LOCATION,
        });
    }

    #[test]
    fn friend_map_button_follows_received_map_right() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (friend, other) = (id(2), id(3));
        mappable_friend(&mut world, friend);
        let enabled = |world: &World, sel: &[Uuid]| !click_friend_map(world, sel).is_empty();
        assert!(enabled(&world, &[friend]));
        assert!(!enabled(&world, &[friend, other]), "one friend at a time");

        world.social.friends[0].online = false;
        assert!(!enabled(&world, &[friend]), "an offline friend has no position");
        world.social.friends[0].online = true;
        world.social.friends[0].rights_has = 0;
        world.social.friends[0].rights_given = rights::MAP_LOCATION;
        assert!(!enabled(&world, &[friend]), "only rights received from the friend count");

        world.social.friends[0].rights_has = rights::MAP_LOCATION;
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Controller".into(),
            source_id: id(4),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            position: glam::Vec3::ZERO,
            message: "@showworldmap=n".into(),
            region: None,
        }));
        assert!(world.rlva.has("showworldmap"));
        assert!(!enabled(&world, &[friend]), "@showworldmap hides the map");
    }

    #[test]
    fn clicking_the_friend_map_button_requests_map_tracking() {
        let (friend, mut world) = (id(2), World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load())));
        mappable_friend(&mut world, friend);
        assert!(matches!(
            click_friend_map(&world, &[friend]).as_slice(),
            [CtxAction::ShowOnMap(id)] if *id == friend
        ));
    }

    #[test]
    fn full_name_formats() {
        let o = NameOptions::default();
        let n = AvatarName {
            username: "janedoe".into(),
            display_name: "Jane".into(),
            legacy_first: "janedoe".into(),
            legacy_last: "Resident".into(),
            ..Default::default()
        };
        assert_eq!(full_name(&n, &o, true), "Jane (janedoe)");
        assert_eq!(full_name(&n, &o, false), "janedoe (Jane)");
        let default = AvatarName { is_default: true, ..n };
        assert_eq!(full_name(&default, &o, true), "janedoe");
    }

    #[test]
    fn group_count() {
        assert_eq!(
            group_count_text(11, 50),
            aurora_i18n::tr!("ui-contacts-you-belong-to-groups-remaining", count = "11", value0 = "39").as_str()
        );
        assert_eq!(
            group_count_text(3, 0),
            aurora_i18n::tr!("ui-contacts-you-belong-to-groups", count = "3").as_str()
        );
    }

    #[test]
    fn teleport_prompts() {
        let mut st = ContactsUi::default();
        // a request while we reject teleports only warns
        st.ask_teleport_request(id(2), true);
        assert!(matches!(st.dialog, Some(Dialog::RejectingTeleports)));
        st.ask_teleport_request(id(2), false);
        assert!(matches!(&st.dialog, Some(Dialog::TeleportRequest { to, message }) if *to == id(2) && message.is_empty()));
        // an offer: the invitation names the region, within its length,
        // for each invitee once and at most MAX_LURES of them
        st.ask_teleport_offer(vec![id(3), id(3), id(4)], "Ahern");
        let Some(Dialog::OfferTeleport { to, message }) = &st.dialog else {
            panic!("no teleport offer prompt");
        };
        assert_eq!(to, &[id(3), id(4)]);
        assert!(message.contains("Ahern"), "{message}");
        st.ask_teleport_offer((0..300).map(id).collect(), &"x".repeat(300));
        let Some(Dialog::OfferTeleport { to, message }) = &st.dialog else {
            panic!("no teleport offer prompt");
        };
        assert_eq!(to.len(), MAX_LURES);
        assert_eq!(message.chars().count(), LURE_MESSAGE_MAX);
    }

    /// The Legacy list's group menu (Legacy People, the Bubbles and Lines
    /// conversations) switches "Show in my profile" and the notices of a
    /// group we are in, each keeping the other flag, and blocks the chat of a
    /// group we receive; "none" has no switch.
    #[test]
    fn the_group_menu_switches_profile_listing_notices_and_chat() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let group = id(40);
        world.apply(aurora_net::NetEvent::Groups(vec![aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }]));
        let p = crate::theme::Theme::default().palette();
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut st = ContactsUi::default();
        world.groups.take_commands();
        // draws the menu of `of` with the input `events`: the texts drawn,
        // with their centres
        let mut frame = |world: &mut World, of: Uuid, events: Vec<egui::Event>| {
            let mut actions = Vec::new();
            let out = crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Area::new(egui::Id::unique("test_group_menu")).show(ui.ctx(), |ui| {
                        ui.set_width(260.0);
                        group_menu(ui, &p, world, &mut st, of, &mut actions);
                    });
                },
            ));
            let mut texts = Vec::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    texts.push((t.galley.text().to_owned(), t.pos + t.galley.rect.center().to_vec2()));
                }
            }
            texts
        };
        let label = |key: &'static str| aurora_i18n::text(key);
        let click = |at: egui::Pos2| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ]
        };
        let none = frame(&mut world, Uuid::nil(), Vec::new());
        assert!(!none.iter().any(|(t, _)| *t == label("people-groups-in-profile")), "{none:?}");

        for (key, notices, profile) in [
            ("people-groups-in-profile", true, false),
            ("people-groups-receive-notices", false, false),
        ] {
            let texts = frame(&mut world, group, Vec::new());
            let want = label(key);
            let at = texts.iter().find(|(t, _)| *t == want).map(|(_, at)| *at);
            let at = at.unwrap_or_else(|| panic!("{key} in {texts:?}"));
            context::take_requests(&ctx);
            frame(&mut world, group, click(at));
            // the row asks; the app applies it as context_menu.rs does
            for asked in context::take_requests(&ctx) {
                match asked {
                    CtxAction::GroupInProfile(g, on) if g == group => world.groups.set_list_in_profile(g, on),
                    CtxAction::GroupNotices(g, on) if g == group => world.groups.set_accept_notices(g, on),
                    other => panic!("{key}: {other:?}"),
                }
            }
            let g = world.groups.group(&group).expect("still a member");
            assert_eq!((g.accept_notices, g.list_in_profile), (notices, profile), "{key}");
            let sent = world.groups.take_commands();
            assert!(
                matches!(sent[..], [NetCommand::SetGroupFlags { group: g, accept_notices, list_in_profile }]
                    if g == group && accept_notices == notices && list_in_profile == profile),
                "{key}: {sent:?}"
            );
        }

        // the chat is received: its row asks to block it (exoGroupMuteList)
        context::take_requests(&ctx);
        let texts = frame(&mut world, group, Vec::new());
        let want = label("people-groups-receive-chat");
        let at = texts.iter().find(|(t, _)| *t == want).map(|(_, at)| *at);
        let at = at.unwrap_or_else(|| panic!("people-groups-receive-chat in {texts:?}"));
        frame(&mut world, group, click(at));
        let asked = context::take_requests(&ctx);
        assert!(
            matches!(asked[..], [CtxAction::GroupChatBlocked(g, true)] if g == group),
            "{asked:?}"
        );
        assert!(world.groups.take_commands().is_empty(), "the chat row sends no group flags");
    }

    #[test]
    fn a_new_set_asked_from_a_menu_gets_its_resident() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut st = ContactsUi::default();
        st.ask_new_set_for(vec![id(7)]);
        assert!(matches!(st.dialog, Some(Dialog::AddSet(_))));
        create_set(&mut world, &mut st, " Circle ");
        assert_eq!(world.contact_sets.friend_sets(&id(7)), vec!["Circle".to_string()]);
        assert_eq!(st.set_choice.as_deref(), Some("Circle"));
        // the lists' "+" creates an empty set, even after a menu's one
        st.ask_new_set_for(vec![id(8)]);
        st.ask_new_set();
        create_set(&mut world, &mut st, "Other");
        assert!(world.contact_sets.is_valid("Other"));
        assert!(world.contact_sets.friend_sets(&id(8)).is_empty());
        // a name already taken creates nothing and adds nobody
        st.ask_new_set_for(vec![id(9)]);
        create_set(&mut world, &mut st, "Circle");
        assert!(world.contact_sets.friend_sets(&id(9)).is_empty());
    }
}
