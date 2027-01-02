// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llcommon/llassettype.cpp, llcommon/llassettype.h,
//     newview/llnotificationalerthandler.cpp,
//     newview/llnotificationofferhandler.cpp,
//     newview/llavataractions.cpp, newview/llavataractions.h,
//     newview/llfloaterimnearbychathandler.cpp,
//     newview/llfloaterimnearbychathandler.h, newview/llimprocessing.cpp,
//     newview/llimview.cpp, llmessage/llinstantmessage.h,
//     llui/llnotificationsutil.cpp, llui/llnotificationsutil.h,
//     newview/llnotificationtiphandler.cpp,
//     newview/llscreenchannel.cpp, newview/llscreenchannel.h,
//     newview/llscriptfloater.cpp, newview/llscriptfloater.h,
//     newview/llscriptruntimeperms.h, newview/llsyswellwindow.cpp,
//     llui/lltextbase.cpp, llui/lltextbase.h, llui/lltexteditor.cpp,
//     llui/lltexteditor.h, newview/lltoastgroupnotifypanel.cpp,
//     newview/lltoastgroupnotifypanel.h, newview/lltoastscripttextbox.cpp,
//     newview/lltoastscripttextbox.h, llui/llurlentry.cpp,
//     newview/llviewermessage.cpp, llwindow/llwindowwin32.cpp,
//     llwindow/llwindowwin32.h
//     Copyright (C) 2009-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @startim and @shownames checks)
//     with changes by Ansariel Hiller (FS:Ansariel, optional legacy
//     notification well and its Close All)
//   [Second Life viewer] llui/llnotifications.cpp,
//     newview/llfloaternotificationstabbed.cpp
//     Copyright (C) 2010-2015, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/notifications.xml,
//     newview/skins/default/xui/en/panel_notify_textbox.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Notification center: simulator alerts, offers (teleport, friendship,
//! inventory, group) and script requests (llDialog / llTextBox,
//! permissions, llLoadURL), with the answers SL expects
//! (LLOfferInfo, LLScriptFloater, LLPanelNotification in Firestorm).

use super::notification_history::{self as history, Entry, Follow, Look, Outcome};
pub use super::notification_history::{NameLink, NameTarget};
use aurora_net::NetCommand;
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;
use uuid::Uuid;

/// IM dialogs (llinstantmessage.h).
pub mod im {
    pub const MESSAGEBOX: u8 = 1;
    pub const GROUP_INVITATION: u8 = 3;
    pub const INVENTORY_OFFERED: u8 = 4;
    pub const INVENTORY_ACCEPTED: u8 = 5;
    pub const INVENTORY_DECLINED: u8 = 6;
    pub const TASK_INVENTORY_OFFERED: u8 = 9;
    pub const TASK_INVENTORY_ACCEPTED: u8 = 10;
    pub const TASK_INVENTORY_DECLINED: u8 = 11;
    pub const LURE_USER: u8 = 22;
    pub const LURE_ACCEPTED: u8 = 23;
    pub const LURE_DECLINED: u8 = 24;
    pub const GODLIKE_LURE_USER: u8 = 25;
    pub const TELEPORT_REQUEST: u8 = 26;
    pub const GOTO_URL: u8 = 28;
    pub const FROM_TASK_AS_ALERT: u8 = 31;
    pub const GROUP_NOTICE: u8 = 32;
    pub const GROUP_NOTICE_REQUESTED: u8 = 37;
    pub const GROUP_INVITATION_ACCEPT: u8 = 35;
    pub const GROUP_INVITATION_DECLINE: u8 = 36;
    pub const FRIENDSHIP_OFFERED: u8 = 38;
    pub const FRIENDSHIP_ACCEPTED: u8 = 39;
}

/// LSL permission bits (llRequestPermissions) with their wording
/// (SCRIPT_PERMISSIONS of llscriptruntimeperms.h). Built at each question,
/// not cached: the debit line names the grid's money symbol of the moment.
fn permissions() -> Vec<(i32, &'static str)> {
    vec![
        (0x2, aurora_i18n::tr!("world-notifications-take-l-from-your-account")),
        (0x4, aurora_i18n::tr!("world-notifications-take-control-of-your-keys")),
        (0x8, aurora_i18n::tr!("world-notifications-remap-your-control-inputs")),
        (0x10, aurora_i18n::tr!("world-notifications-animate-your-avatar")),
        (0x20, aurora_i18n::tr!("world-notifications-attach-to-your-avatar")),
        (0x40, aurora_i18n::tr!("world-notifications-release-ownership")),
        (0x80, aurora_i18n::tr!("world-notifications-link-and-unlink-objects")),
        (0x100, aurora_i18n::tr!("world-notifications-add-and-remove-joints")),
        (0x200, aurora_i18n::tr!("world-notifications-change-its-permissions")),
        (0x400, aurora_i18n::tr!("world-notifications-follow-your-camera")),
        (0x800, aurora_i18n::tr!("world-notifications-control-your-camera")),
        (0x1000, aurora_i18n::tr!("world-notifications-teleport")),
        // 0x2000 (JoinAnExperience) has no line, like the Legacy Viewer's empty string
        (0x4000, aurora_i18n::tr!("world-notifications-manage-estate-silently")),
        (0x8000, aurora_i18n::tr!("world-notifications-override-your-animations")),
        (0x10000, aurora_i18n::tr!("world-notifications-return-objects")),
        (0x20000, aurora_i18n::tr!("world-notifications-force-your-avatar-to-sit")),
        (0x40000, aurora_i18n::tr!("world-notifications-change-your-environment-settings")),
        (0x80000, aurora_i18n::tr!("world-notifications-sell-land-on-your-behalf")),
    ]
}

pub fn permission_lines(questions: i32) -> Vec<&'static str> {
    permissions()
        .into_iter()
        .filter(|(b, _)| questions & b != 0)
        .map(|(_, t)| t)
        .collect()
}

/// The caution permissions (`caution` of SCRIPT_PERMISSIONS,
/// llscriptruntimeperms.h): take L$ (ScriptTakeMoney) and privileged land
/// access.
pub const CAUTION_PERMISSIONS: i32 = 0x2 | 0x80000;

/// The text of a caution question (ScriptQuestionCaution, process_script_question):
/// the warning of each caution permission, the advice, then the other
/// permissions asked with it (AdditionalPermissionsRequestHeader).
pub fn caution_body(questions: i32, object_name: &str, owner_name: &str) -> String {
    let mut text = Vec::new();
    if questions & 0x2 != 0 {
        text.push(aurora_i18n::tr!(
            "world-notifications-caution-debit",
            object_name = object_name,
            owner_name = owner_name
        ));
    }
    if questions & 0x80000 != 0 {
        text.push(aurora_i18n::tr!(
            "world-notifications-caution-land",
            object_name = object_name,
            owner_name = owner_name
        ));
    }
    text.push(aurora_i18n::tr!("world-notifications-caution-advice").to_owned());
    let others = permission_lines(questions & !CAUTION_PERMISSIONS);
    if !others.is_empty() {
        text.push(format!(
            "{}\n• {}",
            aurora_i18n::tr!("world-notifications-caution-also"),
            others.join("\n• ")
        ));
    }
    text.join("\n\n")
}

/// The nearby chat line of an answered caution question
/// (notify_cautioned_script_question: ScriptQuestionCautionChatGranted /
/// Denied), naming the caution permissions only; `place` is the region and
/// the object's position there, when known and not hidden.
pub fn caution_chat_line(questions: i32, prompt: &CautionPrompt, place: Option<(String, String)>, granted: bool) -> String {
    let permissions = permission_lines(questions & CAUTION_PERMISSIONS).join(", ");
    let (region, position) = place.unwrap_or_else(|| {
        (
            aurora_i18n::tr!("world-notifications-caution-unknown-region").to_owned(),
            aurora_i18n::tr!("world-notifications-caution-unknown-position").to_owned(),
        )
    });
    let (object_name, owner_name) = (prompt.object_name.as_str(), prompt.owner_name.as_str());
    let (region, position, permissions) = (region.as_str(), position.as_str(), permissions.as_str());
    if granted {
        aurora_i18n::tr!(
            "world-notifications-caution-granted",
            object_name = object_name,
            owner_name = owner_name,
            region = region,
            position = position,
            permissions = permissions
        )
    } else {
        aurora_i18n::tr!(
            "world-notifications-caution-denied",
            object_name = object_name,
            owner_name = owner_name,
            region = region,
            position = position,
            permissions = permissions
        )
    }
}

/// The membership fee line of a group invitation (invite_bucket_t).
pub fn group_fee_line(fee: i32) -> String {
    aurora_i18n::tr!("world-notifications-group-fee", fee = aurora_i18n::integer(i64::from(fee)))
}

/// The binary bucket of a group invitation (invite_bucket_t,
/// process_improved_im in indra/newview/llimprocessing.cpp, originally
/// LGPL 2.1): the membership fee, a big-endian S32, then the role id.
/// None when it is not that size: the invitation is dropped then.
pub fn group_invite_fee(bucket: &[u8]) -> Option<i32> {
    if bucket.len() != 20 {
        return None;
    }
    Some(i32::from_be_bytes([bucket[0], bucket[1], bucket[2], bucket[3]]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Info,
    Alert,
    Teleport,
    Friendship,
    Inventory,
    Group,
    Script,
    Permissions,
    Url,
    /// A friend came online or went offline (FriendOnlineOffline).
    Presence,
    /// A message in a conversation that is not in sight (IMToast).
    Message,
    /// Someone calls (LLIncomingCallDialog).
    Call,
}

/// What an answer needs (a friendship offer's `from` becomes a friend when
/// accepted, formFriendship).
#[derive(Debug, Clone)]
pub enum Data {
    None,
    /// A timer of Quick Find ended: the name typed for it is saved nowhere.
    Timer,
    /// A resident requests the active RLVa restrictions or exceptions.
    RlvaQuery {
        from: Uuid,
        exceptions: bool,
    },
    /// A teleport offer (IM_LURE_USER), answered by `World::answer_teleport_invite`.
    Lure {
        from: Uuid,
        invite: u64,
        /// The region is above the content rating: accepting changes it
        /// first ("Change and Continue").
        change_rating: bool,
    },
    /// A teleport refused for the destination's content rating
    /// (handle_teleport_access_blocked, `teleport_access.rs`): Accept
    /// changes the preference to `rating`, and restarts the teleport for
    /// the prompts that say so.
    MaturityChange {
        rating: u8,
        prompt: super::teleport_access::Prompt,
    },
    /// A teleport request (IM_TELEPORT_REQUEST): Yes offers a teleport.
    TeleportRequest {
        from: Uuid,
        invite: u64,
    },
    Friend {
        from: Uuid,
        tx: Uuid,
        /// Offered while we were offline: answered by capability.
        offline: bool,
    },
    /// A resident offers their calling card (OfferCallingCard): the answer
    /// goes to the simulator of `region`.
    CallingCard {
        from: Uuid,
        tx: Uuid,
        region: aurora_net::RegionHandle,
    },
    Inventory {
        from: Uuid,
        tx: Uuid,
        asset_type: i8,
        /// Item or folder a resident's offer already put in our inventory
        /// (nil for objects' offers, delivered once accepted).
        object: Uuid,
        task: bool,
        /// Object/owner details for ObjectGiveItem (the sender id is the owner).
        task_offer: Option<super::inventory_offers::TaskOffer>,
    },
    Group {
        group: Uuid,
        tx: Uuid,
        /// Received while we were offline (answered by capability when it
        /// came without a session id).
        offline: bool,
        /// The membership fee (invite_bucket_t, 0: free).
        fee: i32,
        /// Accept was pressed on an invitation with a fee: the card now asks
        /// to confirm the cost (JoinGroupCanAfford, its fee asked once).
        confirming: bool,
    },
    /// A group notice (IM_GROUP_NOTICE): its group, for the insignia and the
    /// name, and its attachment, offered until saved or declined
    /// (LLToastGroupNotifyPanel).
    GroupNotice {
        group: Uuid,
        attachment: Option<NoticeAttachment>,
    },
    Dialog {
        sender: std::net::SocketAddr,
        object: Uuid,
        object_name: String,
        own_object: bool,
        channel: i32,
        buttons: Vec<String>,
    },
    TextBox {
        sender: std::net::SocketAddr,
        object: Uuid,
        channel: i32,
    },
    Permissions {
        task: Uuid,
        item: Uuid,
        questions: i32,
        /// The simulator that asked, which gets the answer.
        region: aurora_net::RegionHandle,
        /// The question of an experience (ScriptQuestionExperience).
        experience: Option<ExperiencePrompt>,
        /// A caution permission is asked (ScriptQuestionCaution): the
        /// warning wording, Deny first, and a nearby chat line once answered.
        caution: Option<CautionPrompt>,
    },
    Url(String),
    /// A friend's online / offline notice: a toast only, never kept in the
    /// list (a notifytip with can_be_stored = false, llnotificationtiphandler.cpp).
    Presence {
        who: Uuid,
        online: bool,
    },
    /// The messages of a conversation that arrived while it was not in
    /// sight: one entry per conversation, updated by each new message.
    Message {
        session: Uuid,
        /// The sender of the last message (the picture of the card).
        from: Uuid,
        count: usize,
    },
    /// A voice call invitation (VoiceInviteP2P / VoiceInviteGroup /
    /// VoiceInviteAdHoc), answered by `World::respond_notification`.
    Call {
        invite: Box<aurora_net::VoiceInvite>,
    },
    /// What Direct Delivery put in the Marketplace inbox (Received items):
    /// the item or folder, or the inbox itself for several at once. Aurora
    /// only: the Legacy Viewer just marks the inbox new, and a gift bought
    /// for us on the Marketplace arrived unnoticed (#752).
    Delivery {
        object: Uuid,
    },
    /// A message to the whole region from `from` (GodMessage,
    /// `region_messages.rs`), received in `region`.
    RegionMessage {
        from: Uuid,
        region: String,
    },
    /// The restart of the agent's region (RegionRestartMinutes /
    /// RegionRestartSeconds, show_toast="false"): pinned at the top of "To
    /// do" with the live count while the alert counts (`region_restart.rs`).
    RegionRestart,
    /// A new version of Aurora, found by a periodic check (`updater.rs`):
    /// its button opens the update window, `ready` once downloaded. Aurora
    /// only (the Legacy Viewer checks at launch); its card wears the
    /// aurora's colours in Aurora's notification center. `blocked`: this
    /// installation cannot install it (`Updater::blocked`), the button only
    /// opens the window, which says how to update.
    Update {
        /// The version the card names.
        version: String,
        ready: bool,
        blocked: bool,
    },
    /// Ray tracing is paused for want of video memory (app/busy_pause.rs):
    /// its button opens Preferences on the first setting its text names; no
    /// button with none.
    GraphicsRoom(Option<crate::room_setting::RoomSetting>),
    /// Our avatar complexity, and how many people around may not see us
    /// fully (AgentComplexity / AgentComplexityWithVisibility, notifytips
    /// with no log): a toast only, for ShowMyComplexityChanges seconds
    /// (`world/complexity_notice.rs`).
    Complexity {
        seconds: u32,
    },
    /// The song the parcel's radio plays now (Preferences › Sound › Music
    /// title on "Notification", `Notifications::play_song`).
    Song,
}

/// What the question of an experience shows besides the permissions.
#[derive(Debug, Clone, PartialEq)]
pub struct ExperiencePrompt {
    pub id: Uuid,
    /// The experience's name (its id when its details are unknown).
    pub name: String,
    /// The source object, blocked by "Block object".
    pub object_name: String,
}

/// What a caution question (take L$, privileged land access) needs for
/// the nearby chat line of its answer (notify_cautioned_script_question).
#[derive(Debug, Clone, PartialEq)]
pub struct CautionPrompt {
    pub object_name: String,
    pub owner_name: String,
}

/// The attachment of a group notice (LLOfferInfo of an IM_GROUP_NOTICE):
/// the sender and transaction its answer goes to, its name and asset type.
#[derive(Debug, Clone, PartialEq)]
pub struct NoticeAttachment {
    pub from: Uuid,
    pub tx: Uuid,
    pub name: String,
    pub asset_type: u8,
    /// Saved to the inventory: the notice stays, its offer answered.
    pub saved: bool,
}

#[derive(Debug, Clone)]
pub struct Notification {
    pub id: u64,
    pub time: SystemTime,
    pub kind: Kind,
    pub title: String,
    pub body: String,
    pub name_links: Vec<NameLink>,
    pub read: bool,
    pub data: Data,
    /// llTextBox reply being typed.
    pub text: String,
    /// Shown as a toast only: never listed under the bell nor counted, and
    /// dropped when its toast ends.
    pub transient: bool,
    /// Listed without a toast (a notification of Firestorm with
    /// show_toast="false"): it waits under the bell.
    pub quiet: bool,
    /// A region's rating (SIM_ACCESS_*) the entry is about, shown as the
    /// navigation bar's badge (0: none).
    pub maturity: u8,
}

impl Kind {
    /// The names a notice of this kind shows under RLVa's `@shownames`.
    /// `NameScope::Roster`, which hides none: an instant message, a call, a
    /// teleport offer or request, a friendship or calling card offer, a
    /// group's notice or invitation, a friend going on or off line. The
    /// Legacy Viewer tests `@shownames` for none of them
    /// (process_improved_im, indra/newview/llimprocessing.cpp;
    /// LLFloaterIMNearbyChatHandler leaves the ONLINE_STATUS notices alone).
    /// An inventory offer is not one: its giver is hidden while around
    /// (inventory_offer_handler).
    pub fn names(self) -> super::names::NameScope {
        match self {
            Kind::Teleport | Kind::Friendship | Kind::Group | Kind::Presence | Kind::Message | Kind::Call => {
                super::names::NameScope::Roster
            }
            _ => super::names::NameScope::World,
        }
    }

    /// A script's prompt: its dialog or text box, its permission question,
    /// its link prompt. The Legacy Viewer has no RLVa test on what they
    /// show (process_script_dialog, process_script_question and
    /// process_load_url, indra/newview/llviewermessage.cpp): the message,
    /// the object's name and its owner's name stay as the simulator sent
    /// them under `@shownames` and `@showloc`. A click on the owner's name
    /// still follows `names`: the Legacy Viewer writes it as plain text.
    pub fn as_received(self) -> bool {
        matches!(self, Kind::Script | Kind::Permissions | Kind::Url)
    }

    /// The body of a notice of this kind under `@shownames` and `@showloc`
    /// (`names::TextScope`): shown as written when a resident typed it (the
    /// card of a message) or a script sent it (`as_received`, where a
    /// `/mention` names its resident too), rewritten for the other kinds.
    pub fn text(self) -> super::names::TextScope {
        if self.as_received() {
            super::names::TextScope::as_received(self.names())
        } else if self == Kind::Message {
            super::names::TextScope::verbatim(self.names())
        } else {
            self.names().into()
        }
    }

    pub fn look(self) -> Look {
        match self {
            Kind::Info | Kind::Presence => Look::Info,
            Kind::Alert => Look::Alert,
            Kind::Teleport => Look::Teleport,
            Kind::Friendship => Look::Friendship,
            Kind::Inventory => Look::Inventory,
            Kind::Group => Look::Group,
            Kind::Script => Look::Script,
            Kind::Permissions => Look::Permissions,
            Kind::Url => Look::Url,
            Kind::Message => Look::Message,
            Kind::Call => Look::Call,
        }
    }

    pub fn of_look(look: Look) -> Kind {
        match look {
            Look::Info => Kind::Info,
            Look::Alert => Kind::Alert,
            Look::Teleport => Kind::Teleport,
            Look::Friendship => Kind::Friendship,
            Look::Inventory => Kind::Inventory,
            Look::Group => Kind::Group,
            Look::Script => Kind::Script,
            Look::Permissions => Kind::Permissions,
            Look::Url => Kind::Url,
            Look::Message => Kind::Message,
            Look::Call => Kind::Call,
        }
    }
}

/// A place link in a text (a teleport offer's SLURL), for "Show the place".
fn place_link(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| w.starts_with("secondlife://") || w.contains("maps.secondlife.com/secondlife/"))
        .map(|w| w.trim_end_matches([')', ',', '.', ']']).to_owned())
}

impl Notification {
    /// Its history entry, once it left the list with `outcome`: what it was,
    /// and the action still useful (an offer gone cannot be accepted, what
    /// it was about can be opened).
    pub fn history_entry(&self, outcome: Outcome) -> Entry {
        let follow = match &self.data {
            Data::None | Data::GroupNotice { .. } | Data::RegionMessage { .. } | Data::GraphicsRoom(_) => Follow::Restore,
            Data::Message { session, .. } => Follow::Conversation(*session),
            Data::Lure { from, .. } => place_link(&self.body).map_or(Follow::Conversation(*from), Follow::Place),
            Data::TeleportRequest { from, .. } | Data::Friend { from, .. } | Data::CallingCard { from, .. } => Follow::Conversation(*from),
            Data::Call { invite } if invite.p2p => Follow::Conversation(invite.from),
            Data::Call { invite } => Follow::Conversation(invite.session),
            Data::Inventory { object, .. } if !object.is_nil() && outcome == Outcome::Kept => Follow::Inventory(*object),
            Data::Delivery { object } => Follow::Inventory(*object),
            _ => Follow::None,
        };
        Entry {
            time: history::secs(self.time),
            look: self.kind.look(),
            title: self.title.clone(),
            body: self.body.clone(),
            name_links: self.name_links.clone(),
            outcome,
            follow,
            // (`Notifications::take_departures` knows)
            named: false,
            room: match self.data {
                Data::GraphicsRoom(setting) => setting,
                _ => None,
            },
            song: matches!(self.data, Data::Song),
        }
    }

    /// Needs an answer (stays until answered).
    pub fn interactive(&self) -> bool {
        match &self.data {
            Data::None
            | Data::Timer
            | Data::Presence { .. }
            | Data::Message { .. }
            | Data::Delivery { .. }
            | Data::GraphicsRoom(_)
            | Data::RegionMessage { .. }
            | Data::Song => false,
            Data::GroupNotice { .. } => self.offered_attachment().is_some(),
            _ => true,
        }
    }

    /// Raises the number on the bell, in both styles: unread, and not a song
    /// of the radio, which would raise it every few minutes for nothing to
    /// do (#7765).
    pub fn counts(&self) -> bool {
        !self.read && !matches!(self.data, Data::Song)
    }

    /// A group notice's attachment still offered (neither saved nor declined).
    pub fn offered_attachment(&self) -> Option<&NoticeAttachment> {
        match &self.data {
            Data::GroupNotice { attachment: Some(a), .. } if !a.saved => Some(a),
            _ => None,
        }
    }

    /// A scripted object's window waiting for its answer (llDialog,
    /// llTextBox, llRequestPermissions, llLoadURL, an object's
    /// llGiveInventory): its toast or card stays out until answered or
    /// closed, never folded away by time, by the open list, by mouselook or
    /// by do not disturb (it comes back once they end), like the Legacy
    /// Viewer's script floaters (LLScriptFloaterManager: ScriptDialog,
    /// LoadWebPage, ObjectGiveItem). Its permission question fades there
    /// (ScriptQuestion, a notify toast): kept out too here, on the human's
    /// request (2026-10-28), as it is a scripted object's window as well.
    pub fn stays_until_answered(&self) -> bool {
        matches!(
            self.data,
            Data::Dialog { .. } | Data::TextBox { .. } | Data::Permissions { .. } | Data::Url(_) | Data::Inventory { task: true, .. }
        )
    }

    /// What "Clear all" leaves in "To do" (#6326): what the reference
    /// viewers never put in their notification well, so that its "Close all"
    /// never reaches it.
    /// - An offer answered from the conversation with its sender:
    ///   friendship, teleport offer and request, a resident's inventory
    ///   offer, an RLVa @list query (OfferFriendship, TeleportOffered,
    ///   TeleportRequest, UserGiveItem, RLVaListRequested carry log_to_im
    ///   and a form in notifications.xml; LLOfferHandler::processNotification,
    ///   Firestorm indra/newview/llnotificationofferhandler.cpp, gives their
    ///   toast `can_be_stored = !add_notif_to_im`). It stays answerable.
    /// - A scripted object's window, an incoming call and the live count of
    ///   a region restart (the script floaters of LLScriptFloaterManager,
    ///   LLIncomingCallDialog, the RegionRestart alert).
    /// - What is an alert window there: a teleport stopped by the content
    ///   rating (TeleportEntryAccessBlocked_ChangeAndReTeleport and the
    ///   like, alertmodal) and a new version (PromptOptionalUpdate, alert).
    ///   LLAlertHandler::processNotification (Firestorm,
    ///   indra/newview/llnotificationalerthandler.cpp) gives them a dialog
    ///   that never fades into the well. Neither is offered again by
    ///   itself: the teleport would have to be started over, and the
    ///   periodic check tells of a version once.
    /// - The cost question of a group invitation whose Accept was pressed
    ///   (JoinGroupCanAfford, alertmodal): the resident is in the middle of
    ///   answering it, and the invitation it replaced would be lost. The
    ///   invitation itself (JoinGroup, a stored notification) is cleared.
    ///
    /// One deliberate difference: a script's permission question
    /// (ScriptQuestion) is a stored toast there, which "Close all" cancels;
    /// Aurora keeps it, as it treats it as a scripted object's window
    /// (`stays_until_answered`), so that a mass clear never leaves an
    /// object waiting on a question the resident did not see.
    pub fn kept_by_clear_all(&self) -> bool {
        self.stays_until_answered()
            || matches!(
                self.data,
                Data::Friend { .. }
                    | Data::Lure { .. }
                    | Data::TeleportRequest { .. }
                    | Data::Inventory { .. }
                    | Data::RlvaQuery { .. }
                    | Data::Call { .. }
                    | Data::RegionRestart
                    | Data::MaturityChange { .. }
                    | Data::Update { .. }
                    | Data::Group { confirming: true, .. }
            )
    }

    /// Clicking the card itself acts (opens the conversation): a friend
    /// online opens an IM (LLAvatarActions::startIM, respond_on_mousedown),
    /// a message its conversation.
    pub fn opens(&self) -> bool {
        matches!(self.data, Data::Presence { online: true, .. } | Data::Message { .. })
    }

    /// Closing it answers "no"; a link has no answer, a resident's
    /// inventory offer is kept and a calling card offer gets no answer
    /// (callingcard_offer_callback: "close button probably").
    pub fn close_declines(&self) -> bool {
        match &self.data {
            Data::None
            | Data::Timer
            | Data::Url(_)
            | Data::Presence { .. }
            | Data::Message { .. }
            | Data::RegionRestart
            | Data::RegionMessage { .. }
            | Data::CallingCard { .. }
            | Data::Permissions { .. }
            | Data::GraphicsRoom(_)
            | Data::Delivery { .. }
            | Data::Song => false,
            Data::Inventory { object, .. } => object.is_nil(),
            // closing the notice's toast declines its attachment
            // (LLToastGroupNotifyPanel::close, IOR_DECLINE)
            Data::GroupNotice { .. } => self.offered_attachment().is_some(),
            _ => true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Response {
    Dismiss,
    /// Block the source object and discard its script menus, without replying
    /// (a permission question is refused first, script_question_mute).
    Block,
    /// Refuse an experience's question and block the experience
    /// (script_question_cb, "BlockExperience").
    BlockExperience,
    /// Open the profile of the experience; the question stays.
    OpenExperience(Uuid),
    Accept,
    Decline,
    /// Script dialog button (index).
    Button(usize),
    /// llTextBox: send the typed text.
    SendText,
    /// llTextBox: drop the window and the typed text, without replying
    /// (LLToastScriptTextbox::onClickIgnore, Second Life viewer,
    /// indra/newview/lltoastscripttextbox.cpp). Not `Dismiss`: in the Legacy
    /// style, a toast closed by its cross only hides and waits in the list.
    Ignore,
    OpenUrl,
    /// The card itself was clicked: open what it is about (`Notification::opens`).
    Open,
}

/// Which toasts the preferences allow (Preferences › Chat › Toasts), and
/// whether the friends' online / offline notices also go to nearby chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastPrefs {
    /// Friends online / offline (ChatOnlineNotification).
    pub presence: bool,
    /// The same notices as a line of nearby chat (OnlineOfflinetoNearbyChat).
    /// Off by default, where the Legacy Viewer's own settings turn it on:
    /// the toast already says it, and the lines crowd nearby chat at login.
    pub presence_in_chat: bool,
    /// Messages of IMs and conferences (EnableIMChatPopups).
    pub im: bool,
    /// Messages of group chats (EnableGroupChatPopups).
    pub group_im: bool,
    /// A message's toast also stays under the bell until its conversation
    /// is read. Off by default: the Legacy Viewer's notification well never
    /// lists IMs, the Conversations window has them (#752).
    pub im_in_bell: bool,
}

impl Default for ToastPrefs {
    fn default() -> Self {
        ToastPrefs {
            presence: true,
            presence_in_chat: false,
            im: true,
            group_im: false,
            im_in_bell: false,
        }
    }
}

#[derive(Default)]
pub struct Notifications {
    pub list: Vec<Notification>,
    next: u64,
    /// Our legacy full name ("First Last"), for the answers that carry it.
    pub own_name: String,
    pub toasts: ToastPrefs,
    /// The world is shown (the loading screen gone). Before that, the
    /// friends already online that the server announces at login get no
    /// toast: Firestorm's tip channel drops them until handleLoginComplete
    /// (LLScreenChannel::addToast, mWasStartUpToastShown).
    pub started: bool,
    /// Aurora's notification center (Preferences › Aurora): in do not
    /// disturb its bell is paused but everything still arrives in "To do";
    /// Firestorm's style drops the messages' entries then.
    pub aurora: bool,
    /// What became of the notifications that left the list (answered,
    /// declined…), for their history entry.
    outcomes: HashMap<u64, Outcome>,
    /// The listed notifications last time `take_departures` looked.
    seen: Vec<(u64, Entry)>,
    /// The notices that name their resident whatever RLVa's `@shownames`
    /// hides afterwards (`name_resident`).
    named: HashSet<u64>,
    /// The notices whose text RLVa's `@shownames` and `@showloc` have
    /// settled (`settle`): rewritten, or left as it was, when the notice
    /// came, and shown as it is since. The Legacy Viewer writes the text of
    /// a notification once, and nothing rewrites a notification already
    /// shown when a restriction comes or goes.
    settled: HashSet<u64>,
    /// The song `pause_song` put away, until it is heard again.
    paused_song: Option<String>,
}

const MAX: usize = 100;

impl Notifications {
    /// Refresh an active notification's presentation, including the entry
    /// snapshot used if it departs before the next history tick.
    pub fn update_body(&mut self, id: u64, body: String) {
        // a new text, to settle again
        self.settled.remove(&id);
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.body.clone_from(&body);
        }
        if let Some((_, entry)) = self.seen.iter_mut().find(|(seen, _)| *seen == id) {
            entry.body = body;
        }
    }

    /// A notice's giver relabelled by a name that arrived (an offer's
    /// `title` or `body`, and its `name_links`): the listed notice and the
    /// snapshot `take_departures` keeps of it change together, so that a
    /// notice answered before the next look leaves for the history with the
    /// name its toast showed, its title and its link in agreement. `None`
    /// keeps that text. The text stays settled (`settle`): the refreshes
    /// that call this write it as RLVa allowed when the notice came.
    pub fn relabel(&mut self, id: u64, title: Option<String>, body: Option<String>, name_links: Vec<NameLink>) {
        if let Some((_, entry)) = self.seen.iter_mut().find(|(seen, _)| *seen == id) {
            if let Some(title) = &title {
                entry.title.clone_from(title);
            }
            if let Some(body) = &body {
                entry.body.clone_from(body);
            }
            entry.name_links.clone_from(&name_links);
        }
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            if let Some(title) = title {
                n.title = title;
            }
            if let Some(body) = body {
                n.body = body;
            }
            n.name_links = name_links;
        }
    }

    /// The id of the last notification pushed (0 before the first).
    pub fn last_id(&self) -> u64 {
        self.next
    }

    /// The notice `id` names its resident from now on, whoever stands
    /// around and whatever RLVa's `@shownames` hides later. The Legacy
    /// Viewer decides once, when the notice is made, and writes the link of
    /// the name in its text: the resident's own (`about`, `inspect`,
    /// `completename`), which LLUrlEntryAgent (indra/llui/llurlentry.cpp)
    /// labels with no RLVa test, or `rlvanonym`, their stand-in for good
    /// (inventory_offer_handler, indra/newview/llimprocessing.cpp). A notice
    /// left out follows its kind (`Kind::names`).
    pub fn name_resident(&mut self, id: u64) {
        let list = &self.list;
        self.named.retain(|named| list.iter().any(|n| n.id == *named));
        if list.iter().any(|n| n.id == id) {
            self.named.insert(id);
        }
    }

    /// `name_resident` was told of the notice `id`.
    pub fn names_resident(&self, id: u64) -> bool {
        self.named.contains(&id)
    }

    /// The names the notice `n` shows under `@shownames`: those of its kind
    /// (`Kind::names`), or everyone's once `name_resident` named its
    /// resident.
    pub fn names_of(&self, n: &Notification) -> super::names::NameScope {
        if self.names_resident(n.id) {
            super::names::NameScope::Roster
        } else {
            n.kind.names()
        }
    }

    /// How the text of the notice `n` is shown under `@shownames` and
    /// `@showloc`: as its kind is (`Kind::text`), or naming everyone once
    /// `name_resident` named its resident.
    ///
    /// Once settled (`settle`), the text is shown as it is: what was to be
    /// hidden when the notice came is rewritten in it already.
    pub fn text_of(&self, n: &Notification) -> super::names::TextScope {
        let text = if self.names_resident(n.id) {
            super::names::NameScope::Roster.into()
        } else {
            n.kind.text()
        };
        if self.settled.contains(&n.id) {
            super::names::TextScope::as_received(text.names)
        } else {
            text
        }
    }

    /// The text of the notice `id` is shown as it was written, whatever
    /// RLVa's `@shownames` and `@showloc` hide: who it is about was named
    /// or not when it was made (`name_resident`), and the Legacy Viewer
    /// runs no filter over the rest of it (an inventory offer:
    /// inventory_offer_handler, indra/newview/llimprocessing.cpp).
    pub fn keep_as_written(&mut self, id: u64) {
        self.settled.insert(id);
    }

    /// The listed notices that came since the last call: their text is
    /// settled now (`World::refresh_rlva_privacy` rewrites what RLVa hides
    /// at this moment) and never again.
    pub fn settle(&mut self) -> Vec<u64> {
        let list = &self.list;
        if self.settled.len() > list.len() {
            self.settled.retain(|id| list.iter().any(|n| n.id == *id));
        }
        let fresh: Vec<u64> = list.iter().map(|n| n.id).filter(|id| !self.settled.contains(id)).collect();
        self.settled.extend(&fresh);
        fresh
    }

    /// Every listed notice with the scope of its text (`text_of`), to
    /// rewrite it in place (`World::refresh_rlva_privacy`).
    pub fn with_text_scopes(&mut self) -> impl Iterator<Item = (super::names::TextScope, &mut Notification)> {
        let named = &self.named;
        self.list.iter_mut().map(move |n| {
            let text = if named.contains(&n.id) {
                super::names::NameScope::Roster.into()
            } else {
                n.kind.text()
            };
            (text, n)
        })
    }

    pub fn push(&mut self, kind: Kind, title: impl Into<String>, body: impl Into<String>, data: Data) -> u64 {
        self.next += 1;
        self.list.push(Notification {
            id: self.next,
            time: SystemTime::now(),
            kind,
            title: title.into(),
            body: body.into(),
            name_links: Vec::new(),
            read: false,
            data,
            text: String::new(),
            transient: false,
            quiet: false,
            maturity: 0,
        });
        // the song of the radio has a place of its own beside them: it takes
        // no other notice's, and none takes it (#7765)
        let song = |n: &Notification| matches!(n.data, Data::Song);
        let max = MAX + usize::from(self.list.iter().any(song));
        if self.list.len() > max {
            // the oldest that needs no answer goes, then the oldest question
            // of a script: an offer, an alert are not lost to objects that
            // ask without end. Nothing but offers left, news that need no
            // answer (a friend online, a message, the complexity notice) and
            // a script's question go themselves, and only another offer takes
            // the oldest one's place. The first three go before a script's
            // question too, which an alert does replace
            let (older, new) = self.list.split_at(max);
            let news = |n: &Notification| !song(n) && (!n.interactive() || matches!(n.data, Data::Complexity { .. }));
            let script = |n: &Notification| matches!(n.data, Data::Dialog { .. } | Data::TextBox { .. } | Data::Url { .. });
            let passing = |n: &Notification| matches!(n.data, Data::Presence { .. } | Data::Message { .. } | Data::Complexity { .. });
            let i = older
                .iter()
                .position(news)
                .or_else(|| new.iter().all(passing).then_some(max))
                .or_else(|| older.iter().position(script))
                .or_else(|| new.iter().all(|n| news(n) || script(n)).then_some(max))
                .unwrap_or_else(|| older.iter().position(|n| !song(n)).unwrap_or(0));
            self.list.remove(i);
        }
        self.next
    }

    /// send_join_group_response: Accept on an invitation with a fee asks
    /// again, naming the cost (JoinGroupCanAfford), before anything is sent.
    /// The question replaces the invitation (a fresh card, the invitation's
    /// text and links kept, no history entry of its own) and is not asked
    /// twice. Returns the question's id.
    pub fn ask_group_fee(&mut self, id: u64) -> Option<u64> {
        let pos = self.list.iter().position(|n| n.id == id)?;
        let Data::Group {
            group,
            tx,
            offline,
            fee,
            confirming: false,
        } = self.list[pos].data
        else {
            return None;
        };
        if fee <= 0 {
            return None;
        }
        let invitation = self.list.remove(pos);
        self.seen.retain(|(seen, _)| *seen != id);
        let message = invitation
            .body
            .strip_suffix(&group_fee_line(fee))
            .unwrap_or(&invitation.body)
            .trim_end();
        let cost = aurora_i18n::tr!("ui-group-profile-join-cost", cost = aurora_i18n::integer(i64::from(fee)));
        let body = if message.is_empty() { cost } else { format!("{cost}\n\n{message}") };
        let question = self.push(
            Kind::Group,
            aurora_i18n::tr!("ui-group-profile-join-title"),
            body,
            Data::Group {
                group,
                tx,
                offline,
                fee,
                confirming: true,
            },
        );
        if let Some(n) = self.list.iter_mut().find(|n| n.id == question) {
            n.name_links = invitation.name_links;
        }
        Some(question)
    }

    /// Names are paired with protocol ids at their source, never guessed
    /// from arbitrary message text or sent to an external browser.
    pub fn link_name(&mut self, id: u64, name: impl Into<String>, target: NameTarget) {
        let name = name.into();
        let (NameTarget::Avatar(key) | NameTarget::Group(key) | NameTarget::Experience(key) | NameTarget::Object(key)) = target;
        if name.is_empty() || key.is_nil() {
            return;
        }
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            let link = NameLink { name, target };
            if !n.name_links.contains(&link) {
                n.name_links.push(link);
            }
        }
    }

    /// A friend's online / offline toast: never kept in the list, so that a
    /// login among many friends does not fill the bell.
    pub fn push_presence(&mut self, who: Uuid, text: impl Into<String>, online: bool) -> u64 {
        let id = self.push(Kind::Presence, text, "", Data::Presence { who, online });
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.transient = true;
        }
        id
    }

    /// The avatar complexity notice: it replaces the one still out (unique
    /// "AgentComplexityNotice", combine "cancel_old"), a toast only. With
    /// no text it only takes the old one away.
    pub fn replace_complexity(&mut self, text: Option<(String, String)>, seconds: u32) -> Option<u64> {
        self.list.retain(|n| !matches!(n.data, Data::Complexity { .. }));
        let (title, body) = text?;
        let id = self.push(Kind::Info, title, body, Data::Complexity { seconds });
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.transient = true;
        }
        Some(id)
    }

    /// Announce the song the radio plays now: it takes the place in "To do"
    /// of the one before, which leaves for the history (#7765).
    ///
    /// Firestorm shows a title as a passing tip, neither counted nor kept
    /// (StreamMetadata, a notifytip of
    /// indra/newview/skins/default/xui/en/notifications.xml). Keeping the song
    /// that plays in "To do" and the earlier ones in the history is Aurora's
    /// own addition.
    pub fn play_song(&mut self, label: impl Into<String>, song: impl Into<String>) -> u64 {
        self.end_song();
        self.push(Kind::Info, label, song, Data::Song)
    }

    /// The song of "To do" is over (the next one, the music stopped, its
    /// title no longer shown as a notification): it leaves for the history.
    pub fn end_song(&mut self) {
        self.paused_song = None;
        let song = |n: &Notification| matches!(n.data, Data::Song);
        if self.list.iter().any(song) {
            self.snapshot_fresh(song);
            self.list.retain(|n| !song(n));
        }
    }

    /// The station of the song fell silent, or gives no title for now: the
    /// song leaves "To do" like one that is over, and is remembered in case
    /// the same one is heard again (`World::resume_song`). One the user
    /// closed meanwhile is not.
    pub fn pause_song(&mut self) {
        let playing = self.list.iter().find(|n| matches!(n.data, Data::Song)).map(|n| n.body.clone());
        if playing.is_some() {
            self.end_song();
            self.paused_song = playing;
        }
    }

    /// The song `pause_song` put away, once.
    pub fn take_paused_song(&mut self) -> Option<String> {
        self.paused_song.take()
    }

    /// A song heard again after a silence: back in "To do", without a toast
    /// since it was already announced.
    pub fn resume_song(&mut self, label: impl Into<String>, song: impl Into<String>) {
        let id = self.play_song(label, song);
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.quiet = true;
        }
    }

    /// A message of a conversation out of sight: it replaces the entry of
    /// that conversation still waiting (a new toast, the count of messages
    /// since it was last read), so that a chatty friend fills one card.
    /// Without `bell` (`ToastPrefs::im_in_bell`) it is a toast only.
    pub fn push_message(&mut self, session: Uuid, from: Uuid, title: impl Into<String>, text: impl Into<String>, bell: bool) -> u64 {
        let mut count = 1;
        let mut before = None;
        if let Some(i) = self
            .list
            .iter()
            .position(|n| matches!(n.data, Data::Message { session: s, .. } if s == session))
        {
            let old = self.list.remove(i);
            before = Some(old.id);
            if let Data::Message { count: c, .. } = old.data {
                count += c;
            }
        }
        let id = self.push(Kind::Message, title, text, Data::Message { session, from, count });
        if !bell && let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.transient = true;
        }
        // the same entry, not one gone to the history
        if let Some(seen) = self.seen.iter_mut().find(|(i, _)| Some(*i) == before) {
            seen.0 = id;
        }
        id
    }

    /// Forget the message entries of the conversations now read (opened in
    /// the Conversations window): the bell does not keep what was seen.
    pub fn acknowledge_messages(&mut self, read: impl Fn(&Uuid) -> bool) {
        self.list
            .retain(|n| !matches!(n.data, Data::Message { session, .. } if read(&session)));
    }

    /// Close the script dialogs and text boxes that `closes` picks by their
    /// object and channel, with no answer sent (LLNotificationsUtil::cancel,
    /// for `script_dialog_limit.rs`). They leave no history entry, as any
    /// script prompt.
    pub fn close_script_prompts(&mut self, closes: impl Fn(Uuid, i32) -> bool) {
        self.list.retain(|n| match n.data {
            Data::Dialog { object, channel, .. } | Data::TextBox { object, channel, .. } => !closes(object, channel),
            _ => true,
        });
    }

    /// The listed entries (the toast-only ones left out).
    pub fn listed(&self) -> impl Iterator<Item = &Notification> {
        self.list.iter().filter(|n| !n.transient)
    }

    pub fn unread(&self) -> usize {
        self.listed().filter(|n| n.counts()).count()
    }

    pub fn mark_all_read(&mut self) {
        for n in self.list.iter_mut() {
            n.read = true;
        }
    }

    /// "Mark all read" of Aurora's center: the information leaves for the
    /// history, what waits for an answer stays in "To do" but read, so that
    /// the bell's count goes back to zero.
    pub fn read_all(&mut self) {
        self.clear_info();
        self.mark_all_read();
    }

    /// Remove everything that does not wait for an answer.
    pub fn clear_info(&mut self) {
        self.list.retain(|n| n.interactive());
    }

    /// "Clear all" of the Notifications window's To do tab (#6326): every
    /// notice the notification well would hold leaves for the history, the
    /// ones that wait for an answer included (a group invitation, a group
    /// notice's attachment, a calling card), with no answer sent. Port of
    /// LLNotificationWellWindow::closeAll (Firestorm,
    /// indra/newview/llsyswellwindow.cpp) and of the Second Life viewer's
    /// LLFloaterNotificationsTabbed::closeAllOnCurrentTab
    /// (indra/newview/llfloaternotificationstabbed.cpp): each item goes
    /// through onItemClose, whose LLScreenChannel::killToastByNotificationID
    /// cancels the notification (LLNotifications::cancel) without calling
    /// its responder, so it is neither accepted nor declined, only left
    /// unanswered (the history says "Ignored"). What `kept_by_clear_all`
    /// names stays, and a toast-only question too.
    pub fn clear_all(&mut self) {
        self.snapshot_fresh(|n| !n.kept_by_clear_all() && !leaves_no_history(&n.data));
        self.list.retain(|n| n.kept_by_clear_all() || (n.transient && n.interactive()));
    }

    /// Before the notices that `leaves` picks leave the list: one that
    /// arrived in this frame is not in `seen` yet, and `take_departures`
    /// only collects what it has seen. Snapshot it now, so that it still
    /// reaches the history.
    fn snapshot_fresh(&mut self, leaves: impl Fn(&Notification) -> bool) {
        let fresh: Vec<_> = self
            .listed()
            .filter(|n| leaves(n))
            .filter(|n| !self.seen.iter().any(|(seen, _)| *seen == n.id))
            .map(|n| (n.id, self.departure_entry(n)))
            .collect();
        self.seen.extend(fresh);
    }

    /// Something in "To do" that "Clear all" would remove (its button is
    /// greyed out otherwise).
    pub fn clearable(&self) -> bool {
        self.listed().any(|n| !n.kept_by_clear_all())
    }

    /// Record what became of `id` before it leaves the list some other way
    /// than `respond` (a card answered in a conversation, a block).
    pub fn note(&mut self, id: u64, outcome: Outcome) {
        self.outcomes.insert(id, outcome);
    }

    /// Announce the Marketplace deliveries found in one pass (#752): one
    /// card with the delivery's name, or for several (an offline backlog at
    /// login) one card counting them, their names, and the inbox to show.
    pub fn push_deliveries(&mut self, named: &[(Uuid, String)], inbox: Uuid) -> Option<u64> {
        const NAMES: usize = 5;
        let (title, object) = match named {
            [] => return None,
            [(id, _)] => (aurora_i18n::tr!("received-delivery-title").to_owned(), *id),
            _ => (aurora_i18n::tr!("received-delivery-several", count = named.len()), inbox),
        };
        let mut body = named
            .iter()
            .take(NAMES)
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if named.len() > NAMES {
            body.push_str(", …");
        }
        Some(self.push(Kind::Inventory, title, body, Data::Delivery { object }))
    }

    /// Put an entry of the history back in the list ("Put back in To do").
    pub fn restore(&mut self, e: &Entry) -> u64 {
        let data = e.room.map_or(Data::None, |setting| Data::GraphicsRoom(Some(setting)));
        let id = self.push(Kind::of_look(e.look), e.title.clone(), e.body.clone(), data);
        if let Some(n) = self.list.iter_mut().find(|n| n.id == id) {
            n.time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(e.time);
            n.name_links = e.name_links.clone();
        }
        if e.named {
            self.name_resident(id);
        }
        id
    }

    /// The listed notifications that left the list since the last call,
    /// as history entries (the toast-only ones are never kept).
    pub fn take_departures(&mut self) -> Vec<Entry> {
        let now: Vec<u64> = self.listed().map(|n| n.id).collect();
        if now.len() == self.seen.len() && now.iter().zip(&self.seen).all(|(a, (b, _))| a == b) {
            return Vec::new();
        }
        let mut gone = Vec::new();
        for (id, mut entry) in std::mem::take(&mut self.seen) {
            if now.contains(&id) {
                continue;
            }
            if let Some(o) = self.outcomes.remove(&id) {
                entry.outcome = o;
            }
            // an offer gone unkept left nothing to show; a delivery read is
            // still there
            if !matches!(entry.outcome, Outcome::Kept | Outcome::Read) && matches!(entry.follow, Follow::Inventory(_)) {
                entry.follow = Follow::None;
            }
            // a message read is in its conversation and its transcript: the
            // history keeps what has nowhere else to be found (#752)
            if entry.look == Look::Message {
                continue;
            }
            gone.push(entry);
        }
        // what each entry becomes when it leaves without a recorded answer:
        // information read, an offer left unanswered ignored
        self.seen = self
            .listed()
            // llDialog and llTextBox are temporary in-world prompts, not
            // notifications the resident needs to search after answering them;
            // nor does a timer's name stay
            .filter(|n| !leaves_no_history(&n.data))
            .map(|n| (n.id, self.departure_entry(n)))
            .collect();
        gone
    }

    /// The history entry of a listed notification, should it leave without
    /// a recorded answer: information read, an offer left unanswered
    /// ignored.
    fn departure_entry(&self, n: &Notification) -> Entry {
        let mut e = n.history_entry(if n.interactive() { Outcome::Ignored } else { Outcome::Read });
        e.named = self.named.contains(&n.id);
        if let Data::Inventory { object, .. } = n.data
            && !object.is_nil()
        {
            e.follow = Follow::Inventory(object);
        }
        e
    }

    /// Apply an answer: returns the messages to send and an URL to open.
    /// `folder_for` gives the inventory folder for an asset type (offers)
    /// and `calling_cards` the calling card folder (friendship).
    pub fn respond(
        &mut self,
        id: u64,
        r: Response,
        folder_for: impl Fn(i8) -> Uuid,
        calling_cards: Uuid,
    ) -> (Vec<NetCommand>, Option<String>) {
        let Some(pos) = self.list.iter().position(|n| n.id == id) else {
            return (Vec::new(), None);
        };
        // a notice's attachment saved (LLToastGroupNotifyPanel::onClickAttachment,
        // IOR_ACCEPT into the folder of its type): the notice and its toast
        // stay, the attachment shown saved
        if matches!(r, Response::Accept)
            && let Data::GroupNotice { attachment: Some(a), .. } = &mut self.list[pos].data
        {
            if a.saved {
                return (Vec::new(), None);
            }
            a.saved = true;
            let folder = folder_for(a.asset_type as i8);
            return (vec![super::group_data::offer_answer(a.from, a.tx, Some(folder))], None);
        }
        let n = self.list.remove(pos);
        let outcome = outcome_of(&n, &r);
        // Automatic acceptance can answer in the frame that creates the
        // offer, before take_departures has seen it. Retain its history
        // snapshot now, so its outcome is consumed on the next collection.
        if matches!(&n.data, Data::Inventory { .. }) && !n.transient && !self.seen.iter().any(|(seen, _)| *seen == id) {
            self.seen.push((id, n.history_entry(outcome)));
        }
        // a script prompt or a timer never enters `seen`, so take_departures would
        // never collect its outcome
        if !leaves_no_history(&n.data) {
            self.outcomes.insert(id, outcome);
        }
        let mut out = Vec::new();
        let mut url = None;
        let accept = matches!(r, Response::Accept);
        match (&n.data, &r) {
            (_, Response::Dismiss) => {
                // closing an offer declines it, like Firestorm's toasts
                match &n.data {
                    Data::Friend { from, tx, offline } => out.push(self.friend_answer(*from, *tx, *offline, false, calling_cards)),
                    // Closing a resident's offer refuses nothing: what it
                    // delivered stays (inventory_offer_callback, "close
                    // button probably"), and the giver reads "accepted" as
                    // with Firestorm's answer on arrival. An object's
                    // offer is declined.
                    Data::Inventory {
                        from,
                        tx,
                        asset_type,
                        object,
                        task,
                        ..
                    } => {
                        let keep = !object.is_nil();
                        let folder = if keep { folder_for(*asset_type) } else { Uuid::nil() };
                        out.push(inventory_answer(*from, *tx, *task, keep, folder));
                    }
                    Data::Group { group, tx, offline, .. } => out.push(group_answer(*group, *tx, *offline, false)),
                    Data::GroupNotice { .. } => {
                        if let Some(a) = n.offered_attachment() {
                            out.push(super::group_data::offer_answer(a.from, a.tx, None));
                        }
                    }
                    Data::Dialog { .. } | Data::TextBox { .. } => {} // ignore = no reply
                    _ => {}
                }
            }
            (Data::Friend { from, tx, offline }, _) => out.push(self.friend_answer(*from, *tx, *offline, accept, calling_cards)),
            // callingcard_offer_callback: Accept into the Calling Cards
            // folder, Decline
            (Data::CallingCard { tx, region, .. }, _) => out.push(NetCommand::AnswerCallingCard {
                handle: *region,
                transaction: *tx,
                folder: accept.then_some(calling_cards),
            }),
            (
                Data::Inventory {
                    from,
                    tx,
                    asset_type,
                    task,
                    ..
                },
                _,
            ) => {
                let folder = if accept { folder_for(*asset_type) } else { Uuid::nil() };
                out.push(inventory_answer(*from, *tx, *task, accept, folder));
            }
            (Data::Group { group, tx, offline, .. }, _) => out.push(group_answer(*group, *tx, *offline, accept)),
            (
                Data::Dialog {
                    sender,
                    object,
                    channel,
                    buttons,
                    ..
                },
                Response::Button(i),
            ) => {
                if let Some(label) = buttons.get(*i) {
                    out.push(NetCommand::ScriptDialogReply {
                        sender: Some(*sender),
                        object_id: *object,
                        channel: *channel,
                        index: *i as i32,
                        label: label.clone(),
                    });
                }
            }
            // onClickIgnore answers with the plain template: no button is
            // chosen (option -1), so callback_script_dialog (Second Life
            // viewer, indra/newview/llviewermessage.cpp) sends nothing,
            // where an empty text submitted is an empty reply
            (Data::TextBox { .. }, Response::Ignore) => {}
            (Data::TextBox { sender, object, channel }, Response::SendText) => {
                let mut label = n.text.clone();
                clamp_text_box_reply(&mut label);
                out.push(NetCommand::ScriptDialogReply {
                    sender: Some(*sender),
                    object_id: *object,
                    channel: *channel,
                    index: 0,
                    label,
                });
            }
            (
                Data::Permissions {
                    task,
                    item,
                    questions,
                    region,
                    ..
                },
                _,
            ) => {
                // ScriptAnswerYes with the granted bits (0 = refuse), to the
                // simulator that asked
                out.push(NetCommand::ScriptAnswer {
                    task_id: *task,
                    item_id: *item,
                    questions: if accept { *questions } else { 0 },
                    region: *region,
                });
            }
            (Data::Url(u), Response::OpenUrl) => url = Some(u.clone()),
            _ => {}
        }
        (out, url)
    }

    /// Answer to a friendship offer (friendship_offer_callback): one made
    /// while we were offline goes through the region's capability, which
    /// needs who offered and our name instead of a transaction id.
    pub(super) fn friend_answer(&self, from: Uuid, tx: Uuid, offline: bool, accept: bool, calling_cards: Uuid) -> NetCommand {
        if offline {
            NetCommand::AnswerOfflineFriendship {
                from,
                transaction: tx,
                folder: calling_cards,
                accept,
                agent_name: self.own_name.clone(),
            }
        } else if accept {
            NetCommand::AcceptFriendship {
                transaction: tx,
                folder: calling_cards,
            }
        } else {
            NetCommand::DeclineFriendship { transaction: tx }
        }
    }
}

/// Longest llTextBox reply, in bytes: the `max_length` of the "message"
/// editor of panel_notify_textbox.xml (LLTextBase::mMaxTextByteLength, a
/// UTF-8 byte count), under the 255 bytes of ScriptDialogReply's ButtonLabel.
pub const TEXT_BOX_MAX_BYTES: usize = 250;

/// Keeps an llTextBox reply as the Legacy Viewer's multi-line editor would
/// send it (LLToastScriptTextbox::onClickSubmit takes the editor's text):
/// line ends as `\n`, cut at [`TEXT_BOX_MAX_BYTES`] on a character boundary
/// (utf8str_truncate). Same as the Legacy Viewer, a pasted Windows `\r\n` is
/// one line end: its clipboard read removes the CR first
/// (LLWindowWin32::pasteTextFromClipboard, removeWindowsCR; removeCRLF on
/// macOS), as egui-winit does, and a lone `\r` becomes `\n`
/// (LLTextEditor::cleanStringForPaste).
pub fn clamp_text_box_reply(text: &mut String) {
    if text.contains('\r') {
        *text = text.replace("\r\n", "\n").replace('\r', "\n");
    }
    text.truncate(text.floor_char_boundary(TEXT_BOX_MAX_BYTES));
}

/// A paste into the llTextBox reply, cleaned like
/// LLTextEditor::cleanStringForPaste (indra/llui/lltexteditor.cpp): `\r\n`
/// and `\r` line ends as `\n`, and a tab as four spaces (SPACES_PER_TAB).
pub fn clean_text_box_paste(text: &mut String) {
    if text.contains(['\r', '\t']) {
        *text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    }
}

/// A script's llDialog menu or llTextBox prompt: it waits in "To do" until
/// answered, then leaves no trace in the history (#1745; a `ScriptDialog`,
/// never in the notification well: indra/newview/skins/default/xui/en/notifications.xml).
fn script_prompt(data: &Data) -> bool {
    matches!(data, Data::Dialog { .. } | Data::TextBox { .. })
}

/// What is gone once it leaves "To do", and is never saved.
fn leaves_no_history(data: &Data) -> bool {
    script_prompt(data) || matches!(data, Data::Timer)
}

/// What an answer did, for the history.
pub(super) fn outcome_of(n: &Notification, r: &Response) -> Outcome {
    match r {
        // it is in the inventory whatever the click: shown or closed, read
        _ if matches!(n.data, Data::Delivery { .. }) => Outcome::Read,
        Response::Accept if matches!(n.data, Data::Inventory { .. }) => Outcome::Kept,
        Response::Accept | Response::Button(_) | Response::SendText | Response::OpenUrl | Response::Open => Outcome::Answered,
        Response::Decline | Response::Block | Response::BlockExperience => Outcome::Declined,
        Response::Dismiss => match &n.data {
            Data::Dialog { .. } | Data::TextBox { .. } | Data::Permissions { .. } => Outcome::Ignored,
            Data::Inventory { object, .. } if !object.is_nil() => Outcome::Kept,
            Data::GroupNotice { attachment: Some(a), .. } if a.saved => Outcome::Kept,
            _ if n.close_declines() => Outcome::Declined,
            _ => Outcome::Read,
        },
        Response::Ignore => Outcome::Ignored,
        Response::OpenExperience(_) => Outcome::Read,
    }
}

/// LLAssetType::AT_CATEGORY: the offer is a folder.
pub const AT_CATEGORY: i8 = 8;

/// Binary bucket of a resident's inventory offer (offer_agent_bucket_t,
/// process_improved_im in indra/newview/llimprocessing.cpp, originally
/// LGPL 2.1): the asset type, then the id of the item or folder. The server
/// has already copied it into our inventory when the offer arrives, so the
/// id is the one to fetch (inventory_offer_handler) or to discard.
pub fn offered_object(bucket: &[u8]) -> Option<(i8, Uuid)> {
    let (asset_type, id) = bucket.split_first()?;
    let id = Uuid::from_slice(id).ok().filter(|id| !id.is_nil())?;
    Some((*asset_type as i8, id))
}

pub(crate) fn inventory_answer(from: Uuid, tx: Uuid, task: bool, accept: bool, folder: Uuid) -> NetCommand {
    let dialog = match (task, accept) {
        (false, true) => im::INVENTORY_ACCEPTED,
        (false, false) => im::INVENTORY_DECLINED,
        (true, true) => im::TASK_INVENTORY_ACCEPTED,
        (true, false) => im::TASK_INVENTORY_DECLINED,
    };
    NetCommand::SendImDialog {
        to: from,
        dialog,
        id: tx,
        message: String::new(),
        // the destination folder travels in the binary bucket
        bucket: if accept { folder.as_bytes().to_vec() } else { Vec::new() },
    }
}

/// send_join_group_response: an invitation received while offline without
/// a session id (the offline messages capability gives none) is answered by
/// capability, the others by instant message.
fn group_answer(group: Uuid, tx: Uuid, offline: bool, accept: bool) -> NetCommand {
    if offline && tx.is_nil() {
        return NetCommand::AnswerOfflineGroupInvite { group, accept };
    }
    NetCommand::SendImDialog {
        to: group,
        dialog: if accept {
            im::GROUP_INVITATION_ACCEPT
        } else {
            im::GROUP_INVITATION_DECLINE
        },
        id: tx,
        message: String::new(),
        bucket: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_links_survive_history_storage_and_restore() {
        let mut list = Notifications::default();
        let id = list.push(Kind::Info, "Demo group", "Jane Doe", Data::None);
        list.link_name(id, "Demo group", NameTarget::Group(Uuid::from_u128(1)));
        list.link_name(id, "Jane Doe", NameTarget::Avatar(Uuid::from_u128(2)));
        let entry = list.list[0].history_entry(Outcome::Read);
        let saved = serde_json::to_string(&entry).expect("history serialized");
        let loaded: Entry = serde_json::from_str(&saved).expect("history parsed");
        let restored = list.restore(&loaded);
        assert_eq!(
            list.list.iter().find(|n| n.id == restored).expect("restored").name_links,
            entry.name_links
        );
        let old: Entry = serde_json::from_str(r#"{"time":1,"title":"Old notification"}"#).expect("old history");
        assert!(old.name_links.is_empty());
    }

    #[test]
    fn dialog_button_reply_and_removal() {
        let mut n = Notifications::default();
        let obj = Uuid::new_v4();
        let id = n.push(
            Kind::Script,
            "Menu",
            "Choisis",
            Data::Dialog {
                sender: ([127, 0, 0, 1], 13000).into(),
                object: obj,
                object_name: "Menu".into(),
                own_object: false,
                channel: -42,
                buttons: vec![aurora_i18n::tr!("common-yes").into(), aurora_i18n::tr!("common-no").into()],
            },
        );
        assert_eq!(n.unread(), 1);
        let (cmds, _) = n.respond(id, Response::Button(1), |_| Uuid::nil(), Uuid::nil());
        assert!(
            matches!(&cmds[..], [NetCommand::ScriptDialogReply { channel: -42, index: 1, label, .. }] if label == aurora_i18n::tr!("common-no"))
        );
        assert!(n.list.is_empty());
    }

    /// Objects that ask without end take each other's place, not that of an
    /// offer nor of the alert that just came.
    #[test]
    fn a_flood_of_script_menus_never_costs_an_offer_or_an_alert() {
        let mut n = Notifications::default();
        let offer = n.push(
            Kind::Friendship,
            "Jane Doe",
            "",
            Data::RlvaQuery {
                from: Uuid::from_u128(1),
                exceptions: false,
            },
        );
        let menus: Vec<u64> = (0..MAX + 20)
            .map(|i| n.push(Kind::Url, format!("Menu {i}"), "", Data::Url("https://example.com".into())))
            .collect();
        let alert = n.push(Kind::Alert, "Region restart", "", Data::None);
        let held = |n: &Notifications, id: u64| n.list.iter().any(|e| e.id == id);
        assert_eq!(n.list.len(), MAX);
        assert!(held(&n, offer) && held(&n, alert));
        assert!(!held(&n, menus[0]) && held(&n, menus[MAX + 19]), "the oldest menus went");
        // a friend online, a message do not take the place of a question
        let mut full = Notifications::default();
        let menus: Vec<u64> = (0..MAX)
            .map(|i| full.push(Kind::Url, format!("Menu {i}"), "", Data::Url("https://example.com".into())))
            .collect();
        let who = Uuid::from_u128(500);
        full.push_presence(who, "Jane Doe is online", true);
        full.push_message(who, who, "Jane Doe", "Hello", false);
        full.replace_complexity(Some(("Complexity".into(), String::new())), 10);
        assert!(menus.iter().all(|id| held(&full, *id)));
        // the next one that needs no answer goes before any question
        let menu = n.push(Kind::Url, "Menu", "", Data::Url("https://example.com".into()));
        assert!(held(&n, offer) && held(&n, menu) && !held(&n, alert));
    }

    /// A list full of offers: news that need no answer and a script's menu
    /// never take the place of one, only another offer does.
    #[test]
    fn news_never_cost_a_waiting_offer() {
        let mut n = Notifications::default();
        let offer = |n: &mut Notifications, i: u128| {
            let from = Uuid::from_u128(i);
            n.push(Kind::Friendship, "Jane Doe", "", Data::RlvaQuery { from, exceptions: false })
        };
        let first = offer(&mut n, 1);
        for i in 2..=MAX as u128 {
            offer(&mut n, i);
        }
        let who = Uuid::from_u128(500);
        n.push_presence(who, "Jane Doe is online", true);
        n.push_message(who, who, "Jane Doe", "Hello", false);
        n.push(Kind::Url, "Menu", "", Data::Url("https://example.com".into()));
        n.replace_complexity(Some(("Complexity".into(), String::new())), 10);
        assert_eq!(n.list.len(), MAX);
        assert_eq!(n.list[0].id, first);
        assert!(n.list.iter().all(|e| matches!(e.data, Data::RlvaQuery { .. })));
        let last = offer(&mut n, 200);
        assert_eq!(n.list.len(), MAX);
        assert!(n.list[0].id != first && n.list[MAX - 1].id == last);
    }

    /// A full list loses nothing to the radio, whatever it is full of, and
    /// the song that plays stays when something else arrives (#7765).
    #[test]
    fn a_song_never_costs_another_notice() {
        let news = |_: u128| Data::None;
        let menu = |_: u128| Data::Url("https://example.com".into());
        let offer = |i: u128| Data::RlvaQuery {
            from: Uuid::from_u128(i),
            exceptions: false,
        };
        let kinds: [&dyn Fn(u128) -> Data; 3] = [&news, &menu, &offer];
        for data in kinds {
            let mut n = Notifications::default();
            let songs = |n: &Notifications| n.list.iter().filter(|e| matches!(e.data, Data::Song)).count();
            // the song first, so that it is the oldest of the full list
            n.play_song("Now playing", "Low Tide - Lanterns");
            let ids: Vec<u64> = (1..=MAX as u128).map(|i| n.push(Kind::Info, "Notice", "", data(i))).collect();
            let others = |n: &Notifications| {
                n.list
                    .iter()
                    .filter(|e| !matches!(e.data, Data::Song))
                    .map(|e| e.id)
                    .collect::<Vec<_>>()
            };
            assert_eq!((others(&n), songs(&n)), (ids.clone(), 1));
            n.push(Kind::Info, "One more", "", data(500));
            assert_eq!((others(&n).len(), songs(&n)), (MAX, 1), "one of the others went, not the song");
            let ids = others(&n);
            for i in 0..5 {
                n.play_song("Now playing", format!("Song {i}"));
                assert_eq!((others(&n), songs(&n)), (ids.clone(), 1));
            }
            n.end_song();
            assert_eq!((others(&n), songs(&n)), (ids, 0));
        }
    }

    #[test]
    fn script_menus_stay_in_todo_but_do_not_enter_history() {
        let mut n = Notifications::default();
        n.push(
            Kind::Script,
            "Menu",
            "Choose a seat",
            Data::Dialog {
                sender: ([127, 0, 0, 1], 13000).into(),
                object: Uuid::new_v4(),
                object_name: "Seat menu".into(),
                own_object: false,
                channel: -42,
                buttons: vec!["Sit".into()],
            },
        );
        assert_eq!(n.listed().count(), 1);
        assert!(n.take_departures().is_empty());
        n.list.clear();
        assert!(n.take_departures().is_empty());
    }

    /// Quick Find's promise: what is typed there, a timer's name included,
    /// is written to no file.
    #[test]
    fn a_timer_s_notice_leaves_no_history_nor_outcome() {
        let mut n = Notifications::default();
        let mut departures = |ends: fn(&mut Notifications, u64), seen: bool| {
            let id = n.push(Kind::Info, "Timer ended: tea", "5 minutes", Data::Timer);
            assert_eq!(n.listed().filter(|n| n.id == id && !n.interactive()).count(), 1, "under the bell");
            if seen {
                assert!(n.take_departures().is_empty());
            }
            ends(&mut n, id);
            assert_eq!(n.listed().count(), 0);
            assert!(n.outcomes.is_empty());
            n.take_departures().len()
        };
        let dismiss: fn(&mut Notifications, u64) = |n, id| {
            n.respond(id, Response::Dismiss, |_| Uuid::nil(), Uuid::nil());
        };
        for seen in [true, false] {
            assert_eq!(departures(dismiss, seen), 0, "closed");
            assert_eq!(departures(|n, _| n.clear_all(), seen), 0, "Clear all");
        }
    }

    #[test]
    fn answered_script_prompts_leave_no_history_nor_outcome() {
        let mut n = Notifications::default();
        let sender: std::net::SocketAddr = ([127, 0, 0, 1], 13000).into();
        let menu = n.push(
            Kind::Script,
            "Menu",
            "Choose a seat",
            Data::Dialog {
                sender,
                object: Uuid::new_v4(),
                object_name: "Seat menu".into(),
                own_object: false,
                channel: -42,
                buttons: vec!["Sit".into()],
            },
        );
        let text_box = n.push(
            Kind::Script,
            "Prompt",
            "Name your pet",
            Data::TextBox {
                sender,
                object: Uuid::new_v4(),
                channel: -43,
            },
        );
        assert_eq!(n.listed().count(), 2);
        assert!(n.take_departures().is_empty());
        n.list.iter_mut().find(|x| x.id == text_box).expect("text box").text = "Rex".into();
        let (cmds, _) = n.respond(text_box, Response::SendText, |_| Uuid::nil(), Uuid::nil());
        assert!(
            matches!(&cmds[..], [NetCommand::ScriptDialogReply { channel: -43, label, .. }] if label == "Rex"),
            "{cmds:?}"
        );
        let (cmds, _) = n.respond(menu, Response::Button(0), |_| Uuid::nil(), Uuid::nil());
        assert_eq!(cmds.len(), 1);
        assert!(n.list.is_empty());
        assert!(n.take_departures().is_empty());
        assert!(n.outcomes.is_empty());
    }

    /// #6905: Ignore drops an llTextBox and the text typed in it and sends
    /// nothing, where Send with nothing typed sends an empty reply.
    #[test]
    fn an_ignored_text_box_sends_nothing_even_with_text_typed() {
        for typed in ["", "Rex"] {
            let mut n = Notifications::default();
            let mut text_box = || {
                let id = n.push(
                    Kind::Script,
                    "Prompt",
                    "Name your pet",
                    Data::TextBox {
                        sender: ([127, 0, 0, 1], 13000).into(),
                        object: Uuid::from_u128(5),
                        channel: 0,
                    },
                );
                n.list.iter_mut().find(|x| x.id == id).expect("text box").text = typed.into();
                id
            };
            let (ignored, sent) = (text_box(), text_box());
            let (cmds, url) = n.respond(ignored, Response::Ignore, |_| Uuid::nil(), Uuid::nil());
            assert!(cmds.is_empty() && url.is_none(), "{typed:?}: {cmds:?}");
            assert_eq!(n.list.iter().map(|x| x.id).collect::<Vec<_>>(), vec![sent]);
            let (cmds, _) = n.respond(sent, Response::SendText, |_| Uuid::nil(), Uuid::nil());
            assert!(
                matches!(&cmds[..], [NetCommand::ScriptDialogReply { label, .. }] if label == typed),
                "{typed:?}: {cmds:?}"
            );
            assert!(n.list.is_empty() && n.outcomes.is_empty());
            assert!(n.take_departures().is_empty());
        }
    }

    /// #2832: an llTextBox reply keeps its lines, with `\n` line ends, and
    /// the 250 bytes of the Legacy Viewer's editor, cut on a character.
    #[test]
    fn text_box_reply_keeps_lines_within_the_legacy_limit() {
        let clamp = |s: &str| {
            let mut s = s.to_owned();
            clamp_text_box_reply(&mut s);
            s
        };
        assert_eq!(clamp("Lady\nof the\nManor"), "Lady\nof the\nManor");
        assert_eq!(clamp("a\r\nb\rc"), "a\nb\nc");
        assert_eq!(clamp(&"x".repeat(300)).len(), TEXT_BOX_MAX_BYTES);
        // 249 bytes then a three-byte character: it does not fit, nor half of it
        let cut = clamp(&format!("{}日本", "x".repeat(249)));
        assert_eq!(cut, "x".repeat(249));
        assert_eq!(clamp(&format!("{}é", "x".repeat(248))).len(), 250);
        // a paste: tabs as four spaces, Windows and old Mac line ends as one `\n`
        let mut pasted = String::from("Name:\tAda\r\nTitle:\tLady\rEnd");
        clean_text_box_paste(&mut pasted);
        assert_eq!(pasted, "Name:    Ada\nTitle:    Lady\nEnd");

        let mut n = Notifications::default();
        let id = n.push(
            Kind::Script,
            "Prompt",
            "Your title",
            Data::TextBox {
                sender: ([127, 0, 0, 1], 13000).into(),
                object: Uuid::new_v4(),
                channel: -7,
            },
        );
        n.list.iter_mut().find(|x| x.id == id).expect("text box").text = format!("Line 1\r\nLine 2\n{}", "x".repeat(400));
        let (cmds, _) = n.respond(id, Response::SendText, |_| Uuid::nil(), Uuid::nil());
        assert!(
            matches!(&cmds[..], [NetCommand::ScriptDialogReply { label, index: 0, .. }]
                if label.starts_with("Line 1\nLine 2\nx") && label.len() == TEXT_BOX_MAX_BYTES),
            "{cmds:?}"
        );
    }

    #[test]
    fn inventory_accept_puts_folder_in_bucket() {
        let mut n = Notifications::default();
        let (from, tx, folder) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let id = n.push(
            Kind::Inventory,
            aurora_i18n::tr!("common-object"),
            "",
            Data::Inventory {
                from,
                tx,
                asset_type: 6,
                object: Uuid::nil(),
                task: false,
                task_offer: None,
            },
        );
        let (cmds, _) = n.respond(id, Response::Accept, |t| if t == 6 { folder } else { Uuid::nil() }, Uuid::nil());
        assert!(
            matches!(&cmds[..], [NetCommand::SendImDialog { dialog: im::INVENTORY_ACCEPTED, bucket, .. }] if bucket[..] == folder.as_bytes()[..])
        );
    }

    /// A notice told to name its resident shows everyone's names, the
    /// others those of their kind; a notice gone is forgotten.
    #[test]
    fn a_notice_names_its_resident_once_told_to() {
        use crate::world::names::NameScope;
        let mut n = Notifications::default();
        let offer = n.push(Kind::Inventory, "Jane Doe gives you a note", "", Data::None);
        let other = n.push(Kind::Inventory, "Jane Doe gives you a box", "", Data::None);
        assert_eq!(n.names_of(&n.list[0]), NameScope::World);
        n.name_resident(offer);
        assert!(n.names_resident(offer) && !n.names_resident(other));
        assert_eq!(n.names_of(&n.list[0]), NameScope::Roster);
        assert_eq!(n.names_of(&n.list[1]), NameScope::World);
        let scopes: Vec<_> = n.with_text_scopes().map(|(text, n)| (n.id, text.names)).collect();
        assert_eq!(scopes, [(offer, NameScope::Roster), (other, NameScope::World)]);
        // a notice that is not listed is never named, and the next one told
        // forgets those that left
        n.name_resident(99);
        assert!(!n.names_resident(99));
        n.list.retain(|n| n.id != offer);
        n.name_resident(other);
        assert!(!n.names_resident(offer) && n.names_resident(other));
    }

    #[test]
    fn offline_offers_are_answered_by_capability() {
        let mut n = Notifications {
            own_name: "Aurora Demo".into(),
            ..Default::default()
        };
        let (from, cards) = (Uuid::from_u128(7), Uuid::from_u128(8));
        // a friendship offer made while we were away has no transaction id
        let offer = |n: &mut Notifications, tx: Uuid, offline: bool| n.push(Kind::Friendship, "", "", Data::Friend { from, tx, offline });
        let id = offer(&mut n, Uuid::nil(), true);
        let (cmds, _) = n.respond(id, Response::Accept, |_| Uuid::nil(), cards);
        assert!(matches!(
            &cmds[..],
            [NetCommand::AnswerOfflineFriendship { from: f, transaction, folder, accept: true, agent_name }]
                if *f == from && transaction.is_nil() && *folder == cards && agent_name == "Aurora Demo"
        ));
        // closing it declines it, the same way
        let id = offer(&mut n, Uuid::nil(), true);
        let (cmds, _) = n.respond(id, Response::Dismiss, |_| Uuid::nil(), cards);
        assert!(matches!(&cmds[..], [NetCommand::AnswerOfflineFriendship { accept: false, .. }]));
        // an offer received while online keeps the message
        let tx = Uuid::from_u128(9);
        let id = offer(&mut n, tx, false);
        let (cmds, _) = n.respond(id, Response::Accept, |_| Uuid::nil(), cards);
        assert!(matches!(&cmds[..], [NetCommand::AcceptFriendship { transaction, folder }] if *transaction == tx && *folder == cards));

        // group invitations: by capability only when offline and without a
        // session id (what the offline messages capability gives)
        let group = Uuid::from_u128(0x6200);
        let invite = |n: &mut Notifications, tx: Uuid, offline: bool| {
            n.push(
                Kind::Group,
                "",
                "",
                Data::Group {
                    group,
                    tx,
                    offline,
                    fee: 0,
                    confirming: false,
                },
            )
        };
        let id = invite(&mut n, Uuid::nil(), true);
        let (cmds, _) = n.respond(id, Response::Accept, |_| Uuid::nil(), cards);
        assert!(matches!(&cmds[..], [NetCommand::AnswerOfflineGroupInvite { group: g, accept: true }] if *g == group));
        let id = invite(&mut n, Uuid::nil(), true);
        let (cmds, _) = n.respond(id, Response::Decline, |_| Uuid::nil(), cards);
        assert!(matches!(&cmds[..], [NetCommand::AnswerOfflineGroupInvite { accept: false, .. }]));
        // offline but with a session id (the legacy request): by message
        for (tx, offline) in [(tx, true), (tx, false)] {
            let id = invite(&mut n, tx, offline);
            let (cmds, _) = n.respond(id, Response::Accept, |_| Uuid::nil(), cards);
            assert!(matches!(&cmds[..], [NetCommand::SendImDialog { dialog: im::GROUP_INVITATION_ACCEPT, id, .. }] if *id == tx));
        }
    }

    /// "Clear all" (#6326) empties "To do" like the reference viewers'
    /// "Close all": what the well holds leaves unanswered (nothing accepted
    /// nor declined), while the offers answered from a conversation and the
    /// windows the well never holds (a script's menu, a region restart, a
    /// content rating prompt, a new version) stay.
    #[test]
    fn clear_all_leaves_well_notices_unanswered_and_keeps_conversation_offers() {
        let mut n = Notifications::default();
        let (from, tx, object) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let group = Uuid::from_u128(4);
        n.push(Kind::Info, "Lune paid you L$50", "", Data::None);
        n.push(
            Kind::Group,
            "Join Aurora Builders",
            "",
            Data::Group {
                group,
                tx,
                offline: false,
                fee: 0,
                confirming: false,
            },
        );
        n.push(
            Kind::Group,
            "Notice with a gift",
            "",
            Data::GroupNotice {
                group,
                attachment: Some(NoticeAttachment {
                    from,
                    tx,
                    name: "Lantern".into(),
                    asset_type: 6,
                    saved: false,
                }),
            },
        );
        let friend = n.push(
            Kind::Friendship,
            "Orion offers friendship",
            "",
            Data::Friend { from, tx, offline: false },
        );
        let lure = n.push(
            Kind::Teleport,
            "Orion offers a teleport",
            "",
            Data::Lure {
                from,
                invite: 7,
                change_rating: false,
            },
        );
        let offer = n.push(
            Kind::Inventory,
            "Orion gives you a lantern",
            "",
            Data::Inventory {
                from,
                tx,
                asset_type: 6,
                object,
                task: false,
                task_offer: None,
            },
        );
        let rlva = n.push(
            Kind::Permissions,
            "Orion asks for your restrictions",
            "",
            Data::RlvaQuery { from, exceptions: false },
        );
        let dialog = n.push(
            Kind::Script,
            "Menu",
            "",
            Data::Dialog {
                sender: std::net::SocketAddr::from(([127, 0, 0, 1], 13000)),
                object,
                object_name: "Board".into(),
                own_object: false,
                channel: -5,
                buttons: vec!["OK".into()],
            },
        );
        let restart = n.push(Kind::Alert, "Region restart", "", Data::RegionRestart);
        let rating = n.push(
            Kind::Teleport,
            "Teleport stopped by the content rating",
            "",
            Data::MaturityChange {
                rating: 21,
                prompt: super::super::teleport_access::Prompt::ChangeAndReteleport,
            },
        );
        let update = n.push(
            Kind::Info,
            "New version",
            "",
            Data::Update {
                version: "9.9.9".into(),
                ready: true,
                blocked: false,
            },
        );
        assert!(n.take_departures().is_empty());
        assert!(n.clearable());
        n.clear_all();
        let left: Vec<u64> = n.list.iter().map(|x| x.id).collect();
        assert_eq!(left, vec![friend, lure, offer, rlva, dialog, restart, rating, update]);
        assert!(!n.clearable(), "nothing left that Clear all removes: the button greys out");
        let gone = n.take_departures();
        assert_eq!(gone.len(), 3);
        let outcome = |title: &str| gone.iter().find(|e| e.title.starts_with(title)).map(|e| e.outcome);
        assert_eq!(outcome("Lune"), Some(Outcome::Read));
        assert_eq!(outcome("Join"), Some(Outcome::Ignored));
        assert_eq!(outcome("Notice"), Some(Outcome::Ignored));
    }

    #[test]
    fn clear_all_keeps_the_cost_question_of_a_group_being_joined() {
        let mut n = Notifications::default();
        let invitation = |group: u128, fee: i32| Data::Group {
            group: Uuid::from_u128(group),
            tx: Uuid::from_u128(2),
            offline: false,
            fee,
            confirming: false,
        };
        let paid = n.push(Kind::Group, "Join Aurora Builders", "", invitation(4, 50));
        n.push(Kind::Group, "Join Aurora Friends", "", invitation(5, 50));
        // Accept was pressed on the first one only
        let question = n.ask_group_fee(paid).expect("an invitation with a fee asks");
        n.clear_all();
        let left: Vec<u64> = n.list.iter().map(|x| x.id).collect();
        assert_eq!(left, vec![question]);
        assert!(!n.clearable());
    }

    #[test]
    fn clear_all_keeps_the_history_of_a_notice_from_the_same_frame() {
        // the invitation arrives in the frame of the click: take_departures
        // has not seen it yet, and it must still reach the history
        let mut n = Notifications::default();
        n.push(
            Kind::Group,
            "Join Aurora Builders",
            "",
            Data::Group {
                group: Uuid::from_u128(4),
                tx: Uuid::from_u128(2),
                offline: false,
                fee: 0,
                confirming: false,
            },
        );
        n.push(Kind::Info, "Lune paid you L$50", "", Data::None);
        n.clear_all();
        assert!(n.list.is_empty());
        let gone = n.take_departures();
        let outcome = |title: &str| gone.iter().find(|e| e.title.starts_with(title)).map(|e| e.outcome);
        assert_eq!(outcome("Join"), Some(Outcome::Ignored));
        assert_eq!(outcome("Lune"), Some(Outcome::Read));
    }

    /// The notice that ray tracing is paused keeps its button when it is put
    /// back in "To do", also from a history file; one without a button, and
    /// one an older viewer wrote, come back without.
    #[test]
    fn a_notice_put_back_keeps_the_setting_its_button_opens() {
        use crate::room_setting::RoomSetting;
        for setting in [None, Some(RoomSetting::RenderScale), Some(RoomSetting::DlssMode)] {
            let mut n = Notifications::default();
            n.push(Kind::Alert, "Paused", "Lower it.", Data::GraphicsRoom(setting));
            n.take_departures();
            n.clear_info();
            let gone = n.take_departures();
            assert_eq!(gone.len(), 1);
            let saved = serde_json::to_value(&gone[0]).expect("json");
            assert_eq!(saved.get("room").is_some(), setting.is_some(), "written only where there is one");
            let read: Entry = serde_json::from_value(saved).expect("entry");
            let back = n.restore(&read);
            let data = n.list.iter().find(|x| x.id == back).map(|x| &x.data);
            match setting {
                Some(s) => assert!(matches!(data, Some(Data::GraphicsRoom(Some(r))) if *r == s), "{data:?}"),
                None => assert!(matches!(data, Some(Data::None)), "{data:?}"),
            }
        }
        let older: Entry = serde_json::from_str(r#"{"time":1,"title":"Paused","follow":"restore"}"#).expect("entry");
        assert_eq!(older.room, None);
    }

    /// One song at a time in "To do", never counted: the one before is in
    /// the history, and so is the last one once the music stops (#7765).
    #[test]
    fn a_song_takes_the_place_of_the_one_before() {
        let songs = |n: &Notifications| n.listed().map(|x| x.body.clone()).collect::<Vec<_>>();
        let bodies = |gone: Vec<Entry>| gone.into_iter().map(|e| e.body).collect::<Vec<_>>();
        let mut n = Notifications::default();
        n.play_song("Now playing", "Low Tide - Lanterns");
        assert_eq!((songs(&n), n.unread()), (vec!["Low Tide - Lanterns".to_owned()], 0));
        assert!(n.take_departures().is_empty());
        n.play_song("Now playing", "Kite Season - Open Skies");
        assert_eq!((songs(&n), n.unread()), (vec!["Kite Season - Open Skies".to_owned()], 0));
        let gone = n.take_departures();
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].body, "Low Tide - Lanterns");
        // over: read, and not to be put back in "To do"
        assert_eq!((gone[0].outcome, &gone[0].follow), (Outcome::Read, &Follow::None));
        // what is not a song still counts, and a song leaves it alone
        let paid = n.push(Kind::Info, "Lune paid you L$50", "", Data::None);
        assert_eq!(n.unread(), 1);
        n.take_departures();
        // two songs before the next look: the first is not lost
        n.play_song("Now playing", "Velvet Static - Night Drive");
        n.play_song("Now playing", "The Quiet Harbour - Paper Boats");
        assert_eq!(
            bodies(n.take_departures()),
            vec!["Kite Season - Open Skies".to_owned(), "Velvet Static - Night Drive".to_owned()]
        );
        n.end_song();
        assert_eq!(bodies(n.take_departures()), vec!["The Quiet Harbour - Paper Boats".to_owned()]);
        assert_eq!(n.listed().map(|x| x.id).collect::<Vec<_>>(), vec![paid]);
        n.end_song();
        assert!(n.take_departures().is_empty());
    }

    /// What leaves the list goes to the history with its outcome; a
    /// friend's toast never does; information can be put back.
    #[test]
    fn departures_reach_the_history_with_their_outcome() {
        let mut n = Notifications::default();
        let (from, tx, object) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let info = n.push(Kind::Info, "Lune paid you L$50", "", Data::None);
        let offer = n.push(
            Kind::Inventory,
            "Orion gives you a lantern",
            "",
            Data::Inventory {
                from,
                tx,
                asset_type: 6,
                object,
                task: false,
                task_offer: None,
            },
        );
        n.push_presence(from, "Orion is online.", true);
        assert!(n.take_departures().is_empty());
        n.respond(offer, Response::Accept, |_| Uuid::nil(), Uuid::nil());
        n.clear_info();
        let gone = n.take_departures();
        assert_eq!(gone.len(), 2);
        let kept = gone.iter().find(|e| e.title.starts_with("Orion")).expect("offer");
        assert_eq!((kept.outcome, &kept.follow), (Outcome::Kept, &Follow::Inventory(object)));
        let read = gone.iter().find(|e| e.title.starts_with("Lune")).expect("info");
        assert_eq!((read.outcome, &read.follow), (Outcome::Read, &Follow::Restore));
        assert!(n.list.iter().all(|x| x.id != info));
        // put back in "To do"
        let back = n.restore(read);
        assert!(n.listed().any(|x| x.id == back && x.title == read.title));
        // a refused teleport offer keeps a way to its place
        let lure = n.push(
            Kind::Teleport,
            "Tess offers a teleport",
            "Lagoon secondlife:///app/teleport/Aurora/128/130/25",
            Data::Lure {
                from,
                invite: 9,
                change_rating: false,
            },
        );
        n.take_departures();
        n.note(lure, Outcome::Declined);
        n.list.retain(|x| x.id != lure);
        let gone = n.take_departures();
        assert_eq!(gone[0].outcome, Outcome::Declined);
        assert_eq!(gone[0].follow, Follow::Place("secondlife:///app/teleport/Aurora/128/130/25".into()));
    }

    /// A Marketplace delivery is information with a way to the inventory:
    /// one card names it, several share one card and point to the inbox, and
    /// the history keeps "Show in inventory" however the card was closed.
    #[test]
    fn marketplace_deliveries_reach_the_bell_and_keep_their_way_to_the_inventory() {
        let mut n = Notifications::default();
        let inbox = Uuid::from_u128(50);
        assert_eq!(n.push_deliveries(&[], inbox), None);
        let one = Uuid::from_u128(1);
        let single = n.push_deliveries(&[(one, "Lantern".into())], inbox).expect("card");
        let card = n.list.iter().find(|x| x.id == single).expect("listed");
        assert_eq!(card.body, "Lantern");
        assert!(matches!(card.data, Data::Delivery { object } if object == one));
        assert!(!card.interactive() && !card.close_declines() && !card.transient && !card.quiet);
        let named: Vec<(Uuid, String)> = (2..9).map(|i| (Uuid::from_u128(i), format!("Gift {i}"))).collect();
        let several = n.push_deliveries(&named, inbox).expect("card");
        let card = n.list.iter().find(|x| x.id == several).expect("listed");
        assert!(matches!(card.data, Data::Delivery { object } if object == inbox));
        assert_eq!(card.body, "Gift 2, Gift 3, Gift 4, Gift 5, Gift 6, …");
        assert_ne!(card.title, n.list[0].title, "several deliveries are counted");
        assert!(n.take_departures().is_empty());
        n.respond(single, Response::Open, |_| Uuid::nil(), Uuid::nil());
        n.respond(several, Response::Dismiss, |_| Uuid::nil(), Uuid::nil());
        let gone = n.take_departures();
        assert_eq!(gone.len(), 2);
        for (entry, object) in gone.iter().zip([one, inbox]) {
            assert_eq!((entry.outcome, &entry.follow), (Outcome::Read, &Follow::Inventory(object)));
        }
    }

    #[test]
    fn offered_object_needs_the_type_and_a_full_id() {
        let id = Uuid::from_u128(0x1234_5678);
        let mut bucket = vec![5u8];
        bucket.extend_from_slice(id.as_bytes());
        assert_eq!(offered_object(&bucket), Some((5, id)));
        // objects' offers only carry the type; a nil id is nothing to fetch
        assert_eq!(offered_object(&[6]), None);
        assert_eq!(offered_object(&[]), None);
        assert_eq!(offered_object(&[0; 17]), None);
        bucket.push(0);
        assert_eq!(offered_object(&bucket), None);
    }

    #[test]
    fn permissions_refused_sends_zero() {
        let mut n = Notifications::default();
        let id = n.push(
            Kind::Permissions,
            "",
            "",
            Data::Permissions {
                task: Uuid::nil(),
                item: Uuid::nil(),
                questions: 0x10,
                region: 42,
                experience: None,
                caution: None,
            },
        );
        let question = n.list.iter().find(|question| question.id == id).expect("permission question");
        assert!(!question.close_declines());
        assert_eq!(outcome_of(question, &Response::Dismiss), Outcome::Ignored);
        assert_eq!(outcome_of(question, &Response::Decline), Outcome::Declined);
        let (cmds, _) = n.respond(id, Response::Decline, |_| Uuid::nil(), Uuid::nil());
        assert!(matches!(
            &cmds[..],
            [NetCommand::ScriptAnswer {
                questions: 0,
                region: 42,
                ..
            }]
        ));
        assert_eq!(
            permission_lines(0x10 | 0x20),
            vec![
                aurora_i18n::tr!("world-notifications-animate-your-avatar"),
                aurora_i18n::tr!("world-notifications-attach-to-your-avatar")
            ]
        );
    }
}
