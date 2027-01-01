// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h, newview/llavatarlist.cpp,
//   newview/llavatarlist.h, llmessage/llavatarname.cpp,
//   llmessage/llavatarname.h, llmessage/llavatarnamecache.cpp,
//   llmessage/llavatarnamecache.h, newview/llblocklist.cpp,
//   newview/llblocklist.h, llmessage/llcachename.cpp, llmessage/llcachename.h,
//   newview/llconversationloglist.cpp, newview/llconversationloglist.h,
//   newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterimnearbychathandler.h, newview/llfloaterinspect.cpp,
//   newview/llfloaterinspect.h, newview/llimprocessing.cpp,
//   newview/llinspectobject.cpp, newview/llinspectobject.h,
//   newview/llnetmap.cpp, newview/llnetmap.h, newview/llpanelgrouproles.cpp,
//   newview/llpanelpermissions.cpp, newview/llpanelpermissions.h,
//   newview/llpanelprofile.cpp, newview/llpanelprofile.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, llui/llurlentry.cpp,
//   newview/llviewermessage.cpp, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llworld.cpp, newview/llworld.h
//     Copyright (C) 2001-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, Resident name toggle) and Tonya
//     Souther (FS:TS, legacy usernames in name tags)
//   newview/fsfloatersearch.cpp, newview/fsfloatersearch.h
//     Copyright (C) 2012, Cinder Roxley
//     originally LGPL 2.1 only
//   newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp,
//   newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatar display names, ported from LLAvatarName / LLAvatarNameCache
//! (Second Life viewer and Firestorm, originally LGPL 2.1, Linden Research, Inc.):
//! People API names through the GetDisplayNames capability, legacy names
//! (UUIDNameRequest) as fallback, cache kept between sessions like
//! avatar_name_cache.xml.

use aurora_llsd::Llsd;
use aurora_net::AvatarNameData;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Time-to-live of a temporary entry (legacy name, failed lookup).
const TEMP_CACHE_ENTRY_LIFETIME: f64 = 60.0;
/// Maximum time an unrefreshed entry is kept.
const MAX_UNREFRESHED_TIME: f64 = 20.0 * 60.0;
/// Expiration when the reply has no Cache-Control max-age.
const DEFAULT_EXPIRES: f64 = 60.0 * 60.0;
/// A request still unanswered after this is sent again.
const PENDING_TIMEOUT: f64 = 5.0 * 60.0;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Which group titles the name tags show (the Legacy Viewer's
/// GroupTitlesTagMode, LLVOAvatar::sRenderGroupTitles): all by default.
/// AllExceptMine combines the former RenderHideGroupTitle switch with All (#803).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum GroupTitles {
    None,
    Mine,
    AllExceptMine,
    #[default]
    All,
}

impl GroupTitles {
    pub const ALL: [GroupTitles; 4] = [GroupTitles::None, GroupTitles::Mine, GroupTitles::AllExceptMine, GroupTitles::All];

    pub fn label(self) -> &'static str {
        match self {
            GroupTitles::None => aurora_i18n::tr!("ui-options-group-titles-none"),
            GroupTitles::Mine => aurora_i18n::tr!("ui-options-group-titles-mine"),
            GroupTitles::AllExceptMine => aurora_i18n::tr!("ui-options-group-titles-except-mine"),
            GroupTitles::All => aurora_i18n::tr!("ui-options-group-titles-all"),
        }
    }

    /// The tag of an avatar shows its group title.
    pub fn shows(self, own: bool) -> bool {
        match self {
            GroupTitles::None => false,
            GroupTitles::Mine => own,
            GroupTitles::AllExceptMine => !own,
            GroupTitles::All => true,
        }
    }
}

/// How names are written (Firestorm defaults).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NameOptions {
    /// UseDisplayNames.
    pub use_display_names: bool,
    /// NameTagShowUsernames: the username next to / under the display name.
    pub show_usernames: bool,
    /// FSNameTagShowLegacyUsernames: "Firstname Lastname" instead of the
    /// account name ("firstname.lastname").
    pub legacy_format: bool,
    /// FSTrimLegacyNames: hide the "Resident" last name.
    pub trim_resident: bool,
}

impl Default for NameOptions {
    fn default() -> Self {
        Self {
            use_display_names: true,
            show_usernames: true,
            legacy_format: true,
            trim_resident: true,
        }
    }
}

/// Where a resident's name is about to be shown: what RLVa's `@shownames`
/// hides depends on it. The Legacy Viewer has no rule in its name cache:
/// each of its windows asks RlvActions::canShowName (rlvactions.cpp), some
/// with a condition of their own, and the windows that ask nothing (friends
/// list, group members, profiles, IM sessions) show the real name. Here the
/// caller names its case and `NameScope::shows` is the one rule for all.
///
/// A lookup that names no scope is `World`: stricter than the Legacy Viewer
/// where that one asks nothing, never looser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameScope {
    /// Someone met in the world: name tag, local chat, radar and nearby
    /// lists, mini-map, hover tip, avatar menus, the notices that are not
    /// about a conversation (`notifications::Kind::names`). Hidden unless
    /// excepted, wherever they are (canShowName(SNC_DEFAULT, id) alone:
    /// LLVOAvatar::idleUpdateNameTagText, LLNetMap::draw,
    /// LLToolPie::handleTooltipObject…).
    World,
    /// The owner of an object, in the windows about that object: hidden
    /// unless excepted, around or not (LLFloaterInspect::refresh,
    /// LLInspectObject::updateCreator, LLPanelPermissions::refresh).
    Owner,
    /// The creator of an object owned by `owner` (nil for none or a group):
    /// hidden only when it would tell who is around, the creator owning the
    /// object or standing in a region around (the same three functions:
    /// `owner == creator || RlvUtil::isNearbyAgent(creator)`).
    Creator { owner: Uuid },
    /// Someone known besides the world, and what opens from there: the
    /// friends list, group members and roles, the recent people, contact
    /// sets, search results, the blocked list, a profile and its partner,
    /// an IM session, a group's or a conference's (lines, header,
    /// participants, transcript, call) and the notices of a message, a
    /// call, a teleport or friendship offer, a group or a friend going on
    /// or off line. Never hidden (FSFloaterContacts,
    /// LLPanelGroupMembersSubTab, LLPanelProfile, FSFloaterIM,
    /// FSFloaterSearch, LLBlockList and LLConversationLogList have no
    /// `@shownames` test, nor do the plain LLAvatarList of the recent
    /// people and of the contact sets, nor process_improved_im for these
    /// messages, llimprocessing.cpp).
    Roster,
}

impl NameScope {
    /// The real name of `id` is shown under `@shownames=n`. `excepted`:
    /// oneself or an `@shownames:<uuid>` exception (canShowName); `nearby`:
    /// in a region around (RlvUtil::isNearbyAgent, rlvcommon.cpp), asked
    /// only where it counts.
    pub fn shows(self, id: &Uuid, excepted: bool, nearby: impl FnOnce() -> bool) -> bool {
        excepted
            || match self {
                NameScope::World | NameScope::Owner => false,
                NameScope::Creator { owner } => owner != *id && !nearby(),
                NameScope::Roster => true,
            }
    }
}

/// A text about to be shown under RLVa's `@shownames` and `@showloc`: the
/// names its avatar links and mentions give (`names`), and whether what is
/// written in it is rewritten (the names of the residents around, the
/// regions and the parcel replaced by their stand-ins).
///
/// The Legacy Viewer rewrites what no resident typed: an object's chat and
/// instant messages, the system's messages, its own notices
/// (LLFloaterIMNearbyChatHandler::processChat tests
/// `CHAT_SOURCE_AGENT != mSourceType` before RlvUtil::filterNames and
/// filterLocation, llfloaterimnearbychathandler.cpp; process_alert_core,
/// llviewermessage.cpp). What a resident typed is shown as typed, in the
/// nearby chat as in an IM session ("avatar => filter only their name",
/// process_chat_from_simulator; process_improved_im runs neither filter),
/// and so is what a script wrote in its dialog, its text box or its link
/// prompt (process_script_dialog and process_load_url have no RLVa test).
/// A scope alone (`NameScope::into`) is a rewritten text.
///
/// A `/mention` link is rewritten where RlvUtil::filterMentions
/// (rlvcommon.cpp) runs: on every line of the nearby chat, a resident's
/// included (LLFloaterIMNearbyChatHandler::processChat), and at the end of
/// RlvUtil::filterNames, so in every rewritten text. Nothing runs it on a
/// script's prompt, where LLUrlEntryAgentMention (indra/llui/llurlentry.cpp,
/// no RLVa test) writes "@" and the resident's name: `mentions` is
/// `NameScope::Roster` there, and `names` everywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextScope {
    pub names: NameScope,
    /// The names its `/mention` links give.
    pub mentions: NameScope,
    pub rewritten: bool,
}

impl TextScope {
    /// A text shown as written, its links named as `names` names them: what
    /// a resident typed.
    pub fn verbatim(names: NameScope) -> Self {
        Self {
            names,
            mentions: names,
            rewritten: false,
        }
    }

    /// A script's prompt (`notifications::Kind::as_received`): shown as
    /// written, a mention in it naming its resident.
    pub fn as_received(names: NameScope) -> Self {
        Self {
            names,
            mentions: NameScope::Roster,
            rewritten: false,
        }
    }
}

impl From<NameScope> for TextScope {
    fn from(names: NameScope) -> Self {
        Self {
            names,
            mentions: names,
            rewritten: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AvatarName {
    /// Account name ("jane.doe", "janedoe").
    pub username: String,
    pub display_name: String,
    pub legacy_first: String,
    pub legacy_last: String,
    /// The display name is only the username (none chosen).
    pub is_default: bool,
    /// Built from legacy data: not saved, refreshed soon.
    pub temporary: bool,
    /// Unix time after which the name is requested again.
    pub expires: f64,
    /// Unix time before which the display name cannot change again.
    pub next_update: f64,
}

impl AvatarName {
    pub fn from_data(d: &AvatarNameData, expires: f64) -> AvatarName {
        AvatarName {
            username: d.username.clone(),
            display_name: d.display_name.clone(),
            legacy_first: d.legacy_first.clone(),
            legacy_last: d.legacy_last.clone(),
            is_default: d.is_default,
            temporary: false,
            expires,
            next_update: d.next_update,
        }
    }

    /// LLAvatarName::fromString: a temporary name from the legacy service.
    pub fn from_legacy(first: &str, last: &str, lifetime: f64) -> AvatarName {
        let (first, last) = (first.trim(), last.trim());
        let resident = last.is_empty() || last.eq_ignore_ascii_case("resident");
        let (username, display_name) = if resident {
            // very old names have a dummy "Resident" last name: hidden
            (first.to_owned(), first.to_owned())
        } else {
            (format!("{first}.{last}").to_lowercase(), format!("{first} {last}"))
        };
        AvatarName {
            username,
            display_name,
            legacy_first: first.to_owned(),
            legacy_last: last.to_owned(),
            is_default: true,
            temporary: true,
            expires: now() + lifetime,
            next_update: 0.0,
        }
    }

    /// LLAvatarName::getUserNameForDisplay: "Firstname Lastname", or
    /// "Firstname" for Resident names when trimmed.
    pub fn user_name_for_display(&self, o: &NameOptions) -> String {
        let (f, l) = (&self.legacy_first, &self.legacy_last);
        if f.is_empty() && l.is_empty() {
            self.display_name.clone()
        } else if (l.is_empty() || l == "Resident") && o.trim_resident {
            f.clone()
        } else if l.is_empty() {
            format!("{f} Resident")
        } else {
            format!("{f} {l}")
        }
    }

    /// LLAvatarName::getUserName: "Firstname Lastname", or "Firstname" for
    /// Resident names, whatever the trim option.
    pub fn user_name(&self) -> String {
        let (f, l) = (&self.legacy_first, &self.legacy_last);
        if l.is_empty() || l == "Resident" {
            if f.is_empty() { self.display_name.clone() } else { f.clone() }
        } else {
            format!("{f} {l}")
        }
    }

    /// `name`, a legacy name ("Jane Doe", "Jane Resident", "Jane"), is this
    /// resident's user name, whatever its case, with a "Resident" last name
    /// written out or not: the test LLAvatarNameCache::findIdByName finds a
    /// transcript's sender by (`AvatarNames::find_id_by_name`, on the
    /// `build_legacy_name` of what the file wrote).
    pub fn has_user_name(&self, name: &str) -> bool {
        let name = name.trim();
        let bare = name.strip_suffix(" Resident").unwrap_or(name);
        if name.is_empty() {
            return false;
        }
        // `user_name`, compared without building it: a transcript's senders
        // are looked for among every cached name
        let (f, l) = (&self.legacy_first, &self.legacy_last);
        if l.is_empty() || l == "Resident" {
            let user = if f.is_empty() { &self.display_name } else { f };
            return user.eq_ignore_ascii_case(bare);
        }
        let (bare, f, l) = (bare.as_bytes(), f.as_bytes(), l.as_bytes());
        bare.len() == f.len() + 1 + l.len()
            && bare[f.len()] == b' '
            && bare[..f.len()].eq_ignore_ascii_case(f)
            && bare[f.len() + 1..].eq_ignore_ascii_case(l)
    }

    /// LLAvatarName::getLegacyName: "Firstname Lastname" with the last name
    /// whatever it is ("Resident" too), the display name without either.
    pub fn legacy_name(&self) -> String {
        if self.legacy_first.is_empty() && self.legacy_last.is_empty() {
            self.display_name.clone()
        } else {
            format!("{} {}", self.legacy_first, self.legacy_last)
        }
    }

    /// LLAvatarName::getDisplayName.
    pub fn display(&self, o: &NameOptions) -> String {
        if o.use_display_names {
            self.display_name.clone()
        } else {
            self.user_name_for_display(o)
        }
    }

    /// LLAvatarName::getCompleteName (with parentheses): "Jane Doe (janedoe)".
    pub fn complete(&self, o: &NameOptions) -> String {
        if !o.use_display_names {
            return self.user_name_for_display(o);
        }
        let (f, l) = (&self.legacy_first, &self.legacy_last);
        if self.username.is_empty() || self.is_default {
            // defaulted display name: only the easier to read form
            if o.trim_resident || f.is_empty() {
                self.display_name.clone()
            } else if l.is_empty() {
                format!("{f} Resident")
            } else {
                format!("{f} {l}")
            }
        } else if o.legacy_format && !f.is_empty() {
            let dn = &self.display_name;
            if o.trim_resident && (l == "Resident" || l.is_empty()) {
                format!("{dn} ({f})")
            } else if l.is_empty() {
                format!("{dn} ({f} Resident)")
            } else {
                format!("{dn} ({f} {l})")
            }
        } else if o.show_usernames {
            format!("{} ({})", self.display_name, self.username)
        } else {
            self.display_name.clone()
        }
    }

    /// Name tag lines (LLVOAvatar::idleUpdateNameTagText): the name, then
    /// the username in small when a display name was chosen.
    pub fn tag_lines(&self, o: &NameOptions) -> (String, Option<String>) {
        if !o.use_display_names {
            return (self.user_name_for_display(o), None);
        }
        let main = if self.is_default {
            self.user_name_for_display(o)
        } else {
            self.display_name.clone()
        };
        let second = (o.show_usernames && !self.is_default).then(|| {
            if o.legacy_format && !self.legacy_first.is_empty() {
                self.user_name_for_display(o)
            } else {
                self.username.clone()
            }
        });
        (main, second)
    }

    /// Username shown after the display name in chat headers
    /// (FSChatHistoryHeader: " - username" when a display name was chosen).
    pub fn chat_username(&self, o: &NameOptions) -> Option<String> {
        if !o.use_display_names || !o.show_usernames || self.is_default {
            return None;
        }
        if self.legacy_first.is_empty() && self.legacy_last.is_empty() {
            // A People API reply can supply only the account and display names.
            return (!self.username.is_empty()).then(|| self.username.clone());
        }
        Some(self.user_name_for_display(o))
    }

    fn to_llsd(&self) -> Llsd {
        let mut m = Llsd::new_map();
        m.insert("username", self.username.clone());
        m.insert("display_name", self.display_name.clone());
        m.insert("legacy_first_name", self.legacy_first.clone());
        m.insert("legacy_last_name", self.legacy_last.clone());
        m.insert("is_display_name_default", self.is_default);
        m.insert("display_name_expires", Llsd::Date(self.expires));
        m.insert("display_name_next_update", Llsd::Date(self.next_update));
        m
    }

    fn from_llsd(v: &Llsd) -> AvatarName {
        let mut d = AvatarNameData::from_llsd(v);
        d.id = Uuid::nil();
        AvatarName::from_data(&d, v["display_name_expires"].as_f64())
    }
}

/// The legacy name in a complete name written to a transcript: "Jane Doe
/// (jane.doe)" gives "Jane Doe", "Jane (janedoe)" gives "Janedoe" (or
/// "Janedoe Resident" untrimmed); a name without parentheses is kept
/// (LLCacheName::buildLegacyName, indra/llmessage/llcachename.cpp,
/// originally LGPL 2.1).
pub fn build_legacy_name(complete: &str, trim_resident: bool) -> String {
    let (Some(open), Some(close)) = (complete.rfind(" ("), complete.rfind(')')) else {
        return complete.to_owned();
    };
    if close != complete.len() - 1 || close < open + 2 {
        return complete.to_owned();
    }
    let inner = &complete[open + 2..close];
    if inner.is_empty() {
        return complete.to_owned();
    }
    let cap = |s: &str| {
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
    };
    let (first, last) = inner.split_once('.').unwrap_or((inner, ""));
    match (cap(first), last.is_empty()) {
        (f, false) => format!("{f} {}", cap(last)),
        (f, true) if trim_resident => f,
        (f, true) => format!("{f} Resident"),
    }
}

/// LLAvatarNameCache.
#[derive(Default)]
pub struct AvatarNames {
    rlva_private: bool,
    rlva_allowed: HashSet<Uuid>,
    /// The avatars of the regions around while `rlva_private`
    /// (LLWorld::getAvatars), for the scopes that hide only those.
    rlva_nearby: HashSet<Uuid>,
    cache: HashMap<Uuid, AvatarName>,
    /// Names erased from `cache` this session (expired, replaced or
    /// refetched), kept until logout: a J3 / L3 warning can still name a
    /// resident by an old name after the cache forgot it (#5837).
    forgotten: HashMap<Uuid, Vec<AvatarName>>,
    /// Names looked up while missing or expired: requested at the next poll.
    ask: Mutex<HashSet<Uuid>>,
    /// Requests in flight (sent at, unix time).
    pending: HashMap<Uuid, f64>,
    last_expire_check: f64,
    /// The region has no GetDisplayNames: legacy names only, kept longer.
    pub legacy_protocol: bool,
    /// Ids to ask the legacy service for (UUIDNameRequest).
    pub legacy_asks: Vec<Uuid>,
    /// Tell in the chat when someone changes their display name
    /// (FSShowDisplayNameUpdateNotification).
    pub notify_changes: bool,
    pub options: NameOptions,
    /// Bumped whenever a name changes.
    pub generation: u64,
    /// Contact set aliases (LGGContactSets pseudonyms, unquoted; "--- ---"
    /// = display name removed) and the cached names they rewrite, which
    /// `get` returns instead (the CustomNameCheckCallback of Firestorm's
    /// LLAvatarNameCache).
    aliases: HashMap<Uuid, String>,
    aliased: HashMap<Uuid, AvatarName>,
}

/// Name with a contact set alias: the alias in quotes as display name, or
/// the legacy name when the display name is removed.
fn with_alias(n: &AvatarName, alias: &str) -> AvatarName {
    let mut a = n.clone();
    if alias == super::contact_sets::DN_REMOVED {
        a.is_default = true;
        a.display_name = if a.legacy_last.is_empty() || a.legacy_last == "Resident" {
            a.legacy_first.clone()
        } else {
            format!("{} {}", a.legacy_first, a.legacy_last)
        };
        if a.display_name.is_empty() {
            a.display_name = n.display_name.clone();
        }
    } else {
        a.is_default = false;
        a.display_name = format!("'{alias}'");
    }
    a
}

/// The name fields a copy can show: an updated expiry alone is not a new
/// name to keep in `forgotten`.
fn same_name(a: &AvatarName, b: &AvatarName) -> bool {
    a.username == b.username && a.display_name == b.display_name && a.legacy_first == b.legacy_first && a.legacy_last == b.legacy_last
}

impl AvatarNames {
    pub fn set_rlva_privacy(&mut self, private: bool, allowed: HashSet<Uuid>) {
        if self.rlva_private != private || self.rlva_allowed != allowed {
            self.rlva_private = private;
            self.rlva_allowed = allowed;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// The avatars of the regions around, while names are private.
    pub fn set_rlva_nearby(&mut self, nearby: HashSet<Uuid>) {
        if self.rlva_nearby != nearby {
            self.rlva_nearby = nearby;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// A number that changes with what `shows` answers (RLVa's
    /// `@shownames`, its exceptions, the residents around), for the views
    /// that keep names a while (the inventory's creator column).
    pub fn privacy_key(&self) -> u64 {
        if !self.rlva_private {
            return 0;
        }
        self.hidden_key().wrapping_add(sum_of(&self.rlva_nearby).rotate_left(29))
    }

    /// The same without who is around: `@shownames` and its exceptions, all
    /// that `NameScope::World` reads. 0 while no name is hidden.
    pub fn hidden_key(&self) -> u64 {
        if !self.rlva_private {
            return 0;
        }
        1u64.wrapping_add(sum_of(&self.rlva_allowed))
    }

    /// `scope` shows the real name of `id` (see `NameScope`).
    pub fn shows(&self, scope: NameScope, id: &Uuid) -> bool {
        !self.rlva_private || scope.shows(id, self.rlva_allowed.contains(id), || self.rlva_nearby.contains(id))
    }

    /// `id` stands in a region around while names are private
    /// (`set_rlva_nearby`).
    pub fn rlva_around(&self, id: &Uuid) -> bool {
        self.rlva_nearby.contains(id)
    }

    /// `shows` for the Legacy windows that test `mID != gAgent.getID()`
    /// where the others ask RlvActions::canShowName: `me` alone is named,
    /// an `@shownames:<uuid>` exception is hidden as anyone.
    pub fn shows_but_exceptions(&self, scope: NameScope, id: &Uuid, me: &Uuid) -> bool {
        !self.rlva_private || scope.shows(id, id == me, || self.rlva_nearby.contains(id))
    }

    /// Canonical data for privacy filtering; never a display accessor.
    pub fn raw(&self, id: &Uuid) -> Option<&AvatarName> {
        self.cache.get(id)
    }

    /// Every name the cache holds or forgot this session, expired ones
    /// included and in no order: the residents a text written by the viewer
    /// may name, for the privacy filters that rewrite it before it leaves
    /// the viewer (the Dev Toolbox's copies). Never a display accessor, and
    /// it queues nothing: `@shownames` hides a name on screen, but a copy
    /// must not carry it.
    pub fn known(&self) -> impl Iterator<Item = (Uuid, &AvatarName)> + '_ {
        let cached = self.cache.iter().map(|(id, n)| (*id, n));
        let forgotten = self.forgotten.iter().flat_map(|(id, names)| names.iter().map(move |n| (*id, n)));
        cached.chain(forgotten)
    }

    /// Keep a name the copy may still meet after it leaves the cache.
    fn forget(&mut self, id: Uuid, name: AvatarName) {
        let kept = self.forgotten.entry(id).or_default();
        if !kept.iter().any(|n| same_name(n, &name)) {
            kept.push(name);
        }
    }
    /// The display name RlvUtil::filterNames (indra/newview/rlvcommon.cpp)
    /// replaces for `id`: the one LLAvatarNameCache::get gives with the
    /// contact sets' custom name check (indra/llmessage/llavatarnamecache.cpp,
    /// LGGContactSets::checkCustomName): the alias in quotes, or the legacy
    /// name, "Resident" included, when the display name is removed. None
    /// until the name is cached. Canonical data for privacy filtering.
    pub fn rlva_filter_display_name(&self, id: &Uuid) -> Option<String> {
        let n = self.cache.get(id)?;
        Some(match self.aliases.get(id) {
            Some(alias) if alias == super::contact_sets::DN_REMOVED => format!("{} {}", n.legacy_first, n.legacy_last),
            Some(alias) => format!("'{alias}'"),
            None => n.display_name.clone(),
        })
    }

    /// The cached name (even expired, which queues a refresh); a missing
    /// one is queued for the next request. The name of someone met in the
    /// world (`NameScope::World`): `get_in` for the other cases.
    pub fn get(&self, id: &Uuid) -> Option<&AvatarName> {
        self.get_in(NameScope::World, id)
    }

    /// `get` for a name shown in `scope`.
    pub fn get_in(&self, scope: NameScope, id: &Uuid) -> Option<&AvatarName> {
        if id.is_nil() {
            return None;
        }
        let n = self.cache.get(id);
        if n.is_none_or(|n| n.expires < now()) && !self.is_pending(id) {
            self.ask.lock().insert(*id);
        }
        if !self.shows(scope, id) {
            return Some(self.anonymous(id));
        }
        n.map(|n| self.aliased.get(id).unwrap_or(n))
    }

    /// The stand-in of a resident whose name RLVa hides
    /// (RlvStrings::getAnonym, rlvcommon.h: by the legacy name of the cached
    /// record, never by a contact set's alias); by the id until the name is
    /// cached. Queues nothing.
    pub fn anonymous(&self, id: &Uuid) -> &'static AvatarName {
        match self.cache.get(id) {
            Some(n) => super::rlva::privacy::anonymous_named(&n.legacy_name()),
            None => super::rlva::privacy::anonymous(*id),
        }
    }

    /// New contact set aliases: every name is rewritten again.
    pub fn set_aliases(&mut self, aliases: HashMap<Uuid, String>) {
        if aliases == self.aliases {
            return;
        }
        self.aliases = aliases;
        self.aliased = self
            .aliases
            .iter()
            .filter_map(|(id, a)| Some((*id, with_alias(self.cache.get(id)?, a))))
            .collect();
        self.generation += 1;
    }

    fn realias(&mut self, id: &Uuid) {
        match (self.cache.get(id), self.aliases.get(id)) {
            (Some(n), Some(a)) => {
                let n = with_alias(n, a);
                self.aliased.insert(*id, n);
            }
            _ => {
                self.aliased.remove(id);
            }
        }
    }

    /// Queue a lookup if the name is missing or expired.
    pub fn want(&self, id: &Uuid) {
        let _ = self.get(id);
    }

    /// The avatar whose user name is `name`, among the cached ones
    /// (LLAvatarNameCache::findIdByName; a "Resident" last name written out
    /// matches too, and the case does not count: buildLegacyName capitalises
    /// what a transcript wrote in lower case, and user names are unique
    /// whatever their case). Queues nothing: a name not cached stays unknown.
    pub fn find_id_by_name(&self, name: &str) -> Option<Uuid> {
        if name.trim().is_empty() {
            return None;
        }
        self.cache.iter().find(|(_, n)| n.has_user_name(name)).map(|(id, _)| *id)
    }

    /// `find_id_by_name` among `ids` only: the names a reply has just
    /// cached (`World::resolve_history_senders`), without going through the
    /// whole cache. Queues nothing either.
    pub fn find_id_by_name_among(&self, name: &str, ids: &[Uuid]) -> Option<Uuid> {
        if name.trim().is_empty() {
            return None;
        }
        ids.iter()
            .copied()
            .find(|id| self.cache.get(id).is_some_and(|n| n.has_user_name(name)))
    }

    /// `from`, given as `id`'s complete name ("Jane Doe (janedoe)"),
    /// without its username: the display name alone, as chat shows it while
    /// Preferences › Chat hides usernames (`World::chat_name`). None when
    /// `from` is not that complete name (the stand-in of RLVa's
    /// `@shownames`, a name written before the cache knew it) or names no
    /// username: a stand-in is never told by the id behind it.
    pub fn without_username(&self, id: &Uuid, from: &str) -> Option<String> {
        let n = self.get_in(NameScope::Roster, id)?;
        n.chat_username(&self.options)?;
        (n.complete(&self.options) == from).then(|| n.display(&self.options))
    }

    /// Complete name ("Jane Doe (janedoe)") if known.
    pub fn complete(&self, id: &Uuid) -> Option<String> {
        self.complete_in(NameScope::World, id)
    }

    /// `complete` for a name shown in `scope`.
    pub fn complete_in(&self, scope: NameScope, id: &Uuid) -> Option<String> {
        self.get_in(scope, id).map(|n| n.complete(&self.options))
    }

    fn is_pending(&self, id: &Uuid) -> bool {
        self.pending.get(id).is_some_and(|t| *t > now() - PENDING_TIMEOUT)
    }

    /// Ids to request now (marked in flight).
    pub fn take_asks(&mut self) -> Vec<Uuid> {
        let t = now();
        let asks: Vec<Uuid> = self.ask.lock().drain().collect();
        let v: Vec<Uuid> = asks.into_iter().filter(|id| !self.is_pending(id)).collect();
        for id in &v {
            self.pending.insert(*id, t);
        }
        v
    }

    /// LLAvatarNameCache::processName. Returns the previous entry.
    fn process(&mut self, id: Uuid, name: AvatarName) -> Option<AvatarName> {
        if id.is_nil() {
            return None;
        }
        self.pending.remove(&id);
        self.generation += 1;
        let old = self.cache.insert(id, name);
        if let Some(old) = old.clone()
            && self.cache.get(&id).is_some_and(|new| !same_name(&old, new))
        {
            self.forget(id, old.clone());
        }
        self.realias(&id);
        old
    }

    /// GetDisplayNames reply (handleAvNameCacheSuccess).
    pub fn on_display_names(&mut self, names: &[AvatarNameData], bad_ids: &[Uuid], max_age: Option<u64>) {
        let expires = now() + max_age.map(|s| s as f64).unwrap_or(DEFAULT_EXPIRES);
        for d in names {
            self.process(d.id, AvatarName::from_data(d, expires));
        }
        if !bad_ids.is_empty() {
            log::warn!("GetDisplayNames: {} unresolved ids", bad_ids.len());
        }
        self.on_failed(bad_ids);
    }

    /// handleAgentError: a cached (expired) name is kept a minute more,
    /// otherwise the legacy name is fetched.
    pub fn on_failed(&mut self, ids: &[Uuid]) {
        for id in ids {
            if id.is_nil() {
                continue;
            }
            match self.cache.get_mut(id) {
                Some(n) => {
                    self.pending.remove(id);
                    n.expires = now() + TEMP_CACHE_ENTRY_LIFETIME;
                }
                None => self.legacy_asks.push(*id),
            }
        }
    }

    /// Legacy name (UUIDNameReply): stands in until the People API answers
    /// (legacyNameFetch), or for good without the capability
    /// (legacyNameCallback, 20 minutes).
    pub fn on_legacy(&mut self, id: Uuid, first: &str, last: &str) {
        if self.cache.get(&id).is_some_and(|n| !n.temporary) {
            return;
        }
        let lifetime = if self.legacy_protocol {
            MAX_UNREFRESHED_TIME
        } else {
            TEMP_CACHE_ENTRY_LIFETIME
        };
        self.process(id, AvatarName::from_legacy(first, last, lifetime));
    }

    /// DisplayNameUpdate: the new name replaces the cached one. Returns the
    /// notice to show ("[OLD_NAME] ([SLID]) is now named [NEW_NAME].").
    pub fn on_update(&mut self, d: &AvatarNameData, old_display_name: &str) -> String {
        let n = AvatarName::from_data(d, now() + DEFAULT_EXPIRES);
        // getUserName(): "Firstname Lastname" or "Firstname"
        let slid = if n.legacy_first.is_empty() {
            n.display_name.clone()
        } else if n.legacy_last.is_empty() || n.legacy_last == "Resident" {
            n.legacy_first.clone()
        } else {
            format!("{} {}", n.legacy_first, n.legacy_last)
        };
        let msg = aurora_i18n::tr!(
            "world-names-is-now-named",
            old_display_name = old_display_name.to_string(),
            slid = slid.to_string(),
            value0 = n.display_name.to_string()
        );
        self.process(d.id, n);
        msg
    }

    /// Forget a name (our own, refused as out of date) and ask it again.
    pub fn refetch(&mut self, id: &Uuid) {
        if let Some(old) = self.cache.remove(id) {
            self.forget(*id, old);
        }
        self.aliased.remove(id);
        self.pending.remove(id);
        self.generation += 1;
        self.want(id);
    }

    /// LLAvatarNameCache::eraseUnrefreshed, every 20 minutes.
    pub fn idle(&mut self) {
        let t = now();
        let max_unrefreshed = t - MAX_UNREFRESHED_TIME;
        if self.last_expire_check == 0.0 || self.last_expire_check < max_unrefreshed {
            self.last_expire_check = t;
            let expired: Vec<Uuid> = self
                .cache
                .iter()
                .filter(|(_, n)| n.expires < max_unrefreshed)
                .map(|(id, _)| *id)
                .collect();
            for id in &expired {
                if let Some(name) = self.cache.remove(id) {
                    self.forget(*id, name);
                }
            }
            let cache = &self.cache;
            self.aliased.retain(|id, _| cache.contains_key(id));
            if !expired.is_empty() {
                self.generation += 1;
            }
            log::info!("avatar names: {} expired, {} cached", expired.len(), self.cache.len());
        }
    }

    /// importFile, read without waiting for a save under way: the file is published
    /// whole, so a read sees the last copy or the new one, and names missing
    /// from the last one are asked of the server as usual.
    pub fn load(&mut self, path: &Path) {
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let Ok(v) = aurora_llsd::from_xml(&bytes) else {
            log::warn!("avatar name cache unreadable, removed: {}", path.display());
            let _ = std::fs::remove_file(path);
            return;
        };
        if let Some(m) = v["agents"].as_map() {
            for (k, e) in m.iter() {
                if let Ok(id) = Uuid::parse_str(k) {
                    self.cache.insert(id, AvatarName::from_llsd(e));
                    self.realias(&id);
                }
            }
        }
        self.generation += 1;
        log::info!("avatar name cache: {} names loaded", self.cache.len());
    }

    /// exportFile: temporary and long expired names are left out.
    pub fn save(&self, path: &Path) {
        if self.cache.is_empty() {
            return;
        }
        let max_unrefreshed = now() - MAX_UNREFRESHED_TIME;
        let mut agents = Llsd::new_map();
        for (id, n) in &self.cache {
            if !n.temporary && n.expires >= max_unrefreshed {
                agents.insert(id.to_string(), n.to_llsd());
            }
        }
        let mut data = Llsd::new_map();
        data.insert("agents", agents);
        // published whole: a write cut short (two viewers ending at once, a
        // crash) left a truncated file, which `load` then removed with every
        // name in it. Written by the save thread (saves.rs), which waits for
        // a file another program holds; no disk flush, as before: it is a
        // cache.
        let (path, bytes) = (path.to_owned(), aurora_llsd::to_xml(&data));
        crate::saves::replace(path.clone(), move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = crate::atomic_file::publish(&path, &bytes) {
                log::warn!("avatar name cache not saved: {e}");
            }
        });
    }
}

/// A number for a set, whatever its order: the sum of each id's hash.
fn sum_of(ids: &HashSet<Uuid>) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    let hasher = BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default();
    ids.iter().fold(0u64, |sum, id| sum.wrapping_add(hasher.hash_one(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(dn: &str, user: &str, first: &str, last: &str, default: bool) -> AvatarName {
        AvatarName {
            username: user.into(),
            display_name: dn.into(),
            legacy_first: first.into(),
            legacy_last: last.into(),
            is_default: default,
            temporary: false,
            expires: 0.0,
            next_update: 0.0,
        }
    }

    #[test]
    fn transcript_names_give_the_legacy_name() {
        assert_eq!(build_legacy_name("Jane Doe (jane.doe)", true), "Jane Doe");
        assert_eq!(build_legacy_name("Jane (janedoe)", true), "Janedoe");
        assert_eq!(build_legacy_name("Jane (janedoe)", false), "Janedoe Resident");
        assert_eq!(build_legacy_name("Bob Smith", true), "Bob Smith");
        // parentheses inside a display name, not at the end: kept
        assert_eq!(build_legacy_name("Bob (the builder) Smith", true), "Bob (the builder) Smith");
        assert_eq!(build_legacy_name("Bob ()", true), "Bob ()");
        assert_eq!(build_legacy_name("", true), "");
    }

    #[test]
    fn every_cached_name_is_known_even_expired_and_without_asking() {
        let mut names = AvatarNames::default();
        let (jane, bob) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let mut expired = named("Jane Doe", "janedoe", "janedoe", "Resident", false);
        expired.expires = 1.0;
        names.cache.insert(jane, expired);
        names.cache.insert(bob, named("Bob", "bob.smith", "Bob", "Smith", false));
        let mut known: Vec<(Uuid, String)> = names.known().map(|(id, n)| (id, n.display_name.clone())).collect();
        known.sort();
        assert_eq!(known, [(jane, "Jane Doe".to_owned()), (bob, "Bob".to_owned())]);
        // a copy never asks the grid for a name, and an expired one is kept
        assert!(names.take_asks().is_empty());
    }

    #[test]
    fn a_name_the_cache_forgets_stays_known_for_the_session() {
        let mut names = AvatarNames::default();
        let (jane, bob) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let mut expired = named("Jane Doe", "janedoe", "janedoe", "Resident", false);
        expired.expires = 1.0;
        names.cache.insert(jane, expired);
        names.idle();
        assert!(names.raw(&jane).is_none(), "the cache erased Jane");
        // an old name replaced by a new one stays too
        names.cache.insert(bob, named("Bob Old", "bob.smith", "Bob", "Smith", false));
        names.process(bob, named("Bob New", "bob.smith", "Bob", "Smith", false));
        // and a name dropped for a refetch
        let eve = Uuid::from_u128(4);
        names
            .cache
            .insert(eve, named("Eve Example", "eve.example", "Eve", "Example", false));
        names.refetch(&eve);
        let mut known: Vec<(Uuid, String)> = names.known().map(|(id, n)| (id, n.display_name.clone())).collect();
        known.sort();
        assert_eq!(
            known,
            [
                (jane, "Jane Doe".to_owned()),
                (bob, "Bob New".to_owned()),
                (bob, "Bob Old".to_owned()),
                (eve, "Eve Example".to_owned()),
            ]
        );
    }

    #[test]
    fn an_avatar_is_found_by_its_user_name() {
        let mut names = AvatarNames::default();
        let (jane, bob) = (Uuid::from_u128(2), Uuid::from_u128(3));
        names.cache.insert(jane, named("Jane Doe", "janedoe", "janedoe", "Resident", false));
        names.cache.insert(bob, named("Bob", "bob.smith", "Bob", "Smith", false));
        assert_eq!(names.find_id_by_name("janedoe"), Some(jane));
        assert_eq!(names.find_id_by_name("janedoe Resident"), Some(jane));
        assert_eq!(names.find_id_by_name("Bob Smith"), Some(bob));
        // the display name is not a user name, and a name not cached is unknown
        assert_eq!(names.find_id_by_name("Jane Doe"), None);
        assert_eq!(names.find_id_by_name("Alice Liddell"), None);
        assert_eq!(names.find_id_by_name(""), None);
        // a transcript's complete name, through its legacy name
        assert_eq!(names.find_id_by_name(&build_legacy_name("Bob (bob.smith)", true)), Some(bob));
        assert_eq!(names.find_id_by_name(&build_legacy_name("Jane Doe (janedoe)", false)), Some(jane));
    }

    /// `has_user_name` answers as a comparison with `user_name` would.
    #[test]
    fn a_user_name_is_compared_as_it_is_written() {
        let residents = [
            named("Bob", "bob.smith", "Bob", "Smith", false),
            named("Jane", "janedoe", "janedoe", "Resident", false),
            named("Zoé", "zoe", "Zoé", "Été", false),
            named("Lone", "lone", "", "", false),
            named("Odd", "odd", "", "Smith", false),
        ];
        let written = [
            "Bob Smith",
            "BOB SMITH",
            "BobS mith",
            "Bob  Smit",
            "Bob",
            "Smith",
            "Bob Smith Resident",
            "janedoe",
            "JaneDoe Resident",
            "Zoé Été",
            "zoé Été",
            "Zoe Ete",
            "Lone",
            "Resident",
        ];
        for r in &residents {
            for name in written {
                let bare = name.strip_suffix(" Resident").unwrap_or(name);
                assert_eq!(
                    r.has_user_name(name),
                    r.user_name().eq_ignore_ascii_case(bare),
                    "{name:?} for {r:?}"
                );
            }
        }
        assert!(residents[0].has_user_name("BOB SMITH") && !residents[0].has_user_name("BobS mith"));
        assert!(residents[2].has_user_name("zoé Été") && !residents[2].has_user_name("Zoe Ete"));
    }

    #[test]
    fn complete_names_like_firestorm() {
        let o = NameOptions::default();
        let a = named("Jane Doe", "janedoe", "janedoe", "Resident", false);
        assert_eq!(a.complete(&o), "Jane Doe (janedoe)");
        assert_eq!(a.tag_lines(&o), ("Jane Doe".into(), Some("janedoe".into())));
        let b = named("Bob", "bob.smith", "Bob", "Smith", false);
        assert_eq!(b.complete(&o), "Bob (Bob Smith)");
        let c = named("janedoe", "janedoe", "janedoe", "Resident", true);
        assert_eq!(c.complete(&o), "janedoe");
        assert_eq!(c.tag_lines(&o), ("janedoe".into(), None));
        let plain = NameOptions { legacy_format: false, ..o };
        assert_eq!(b.complete(&plain), "Bob (bob.smith)");
        let off = NameOptions {
            use_display_names: false,
            ..o
        };
        assert_eq!(b.complete(&off), "Bob Smith");
        let untrimmed = NameOptions { trim_resident: false, ..o };
        assert_eq!(a.complete(&untrimmed), "Jane Doe (janedoe Resident)");
    }

    #[test]
    fn group_titles_show_on_the_tags_the_mode_names() {
        assert_eq!(GroupTitles::default(), GroupTitles::All);
        for (mode, own, other) in [
            (GroupTitles::None, false, false),
            (GroupTitles::Mine, true, false),
            (GroupTitles::AllExceptMine, false, true),
            (GroupTitles::All, true, true),
        ] {
            assert_eq!(mode.shows(true), own, "own title in {mode:?}");
            assert_eq!(mode.shows(false), other, "other title in {mode:?}");
        }
    }

    #[test]
    fn people_api_reply() {
        let xml = br#"<?xml version="1.0"?><llsd><map><key>agents</key><array><map>
            <key>display_name_next_update</key><date>2010-04-16T21:34:02+00:00Z</date>
            <key>display_name_expires</key><date>2010-04-16T21:32:26.142178+00:00Z</date>
            <key>display_name</key><string>MickBot390 LLQABot</string>
            <key>sl_id</key><string>mickbot390.llqabot</string>
            <key>id</key><string>0012809d-7d2d-4c24-9609-af1230a37715</string>
            <key>is_display_name_default</key><boolean>false</boolean>
            </map></array></map></llsd>"#;
        let v = aurora_llsd::from_xml(xml).unwrap();
        let d = AvatarNameData::from_llsd(&v["agents"][0]);
        assert_eq!(d.username, "mickbot390.llqabot");
        assert_eq!(d.display_name, "MickBot390 LLQABot");
        assert!(!d.is_default);
        assert_eq!(d.next_update, 1_271_453_642.0);
    }

    #[test]
    fn legacy_names() {
        let n = AvatarName::from_legacy("janedoe", "Resident", 60.0);
        assert_eq!((n.username.as_str(), n.display_name.as_str()), ("janedoe", "janedoe"));
        let n = AvatarName::from_legacy("Bob", "Smith", 60.0);
        assert_eq!((n.username.as_str(), n.display_name.as_str()), ("bob.smith", "Bob Smith"));
        assert!(n.temporary && n.is_default);
    }

    #[test]
    fn contact_set_aliases() {
        let (jane, bob) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut names = AvatarNames::default();
        names.process(jane, named("Jane Doe", "janedoe", "janedoe", "Resident", false));
        names.set_aliases(HashMap::from([
            (jane, "Janou".to_owned()),
            (bob, crate::world::contact_sets::DN_REMOVED.to_owned()),
        ]));
        let o = NameOptions::default();
        assert_eq!(names.complete(&jane).as_deref(), Some("'Janou' (janedoe)"));
        // a name arriving later gets its alias too: the display name removed
        names.process(bob, named("Bobby", "bob.smith", "Bob", "Smith", false));
        let b = names.get(&bob).expect("cached");
        assert!(b.is_default);
        assert_eq!(b.display(&o), "Bob Smith");
        // the alias gone, the real names come back
        names.set_aliases(HashMap::new());
        assert_eq!(names.get(&jane).map(|n| n.display(&o)).as_deref(), Some("Jane Doe"));
    }
}
