// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/alfloaterregiontracker.cpp
//     Copyright (C) 2014, Alchemy Viewer Project
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley and Drake Arconis (Alchemy viewer, region
//     tracker)
//   newview/animationexplorer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2013, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/aoengine.cpp, newview/aoengine.h
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/fsassetblacklist.cpp, newview/fsassetblacklist.h
//     Copyright (C) 2012, Wolfspirit Magic
//     Copyright (C) 2016, Ansariel Hiller
//     originally LGPL 2.1 only
//   newview/fschathistory.cpp, newview/fschathistory.h,
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/llagent.cpp, newview/llagent.h, newview/llagentaccess.cpp,
//   newview/llagentaccess.h, newview/llagentcamera.cpp,
//   newview/llagentcamera.h, newview/llagentui.cpp, newview/llagentui.h,
//   newview/llattachmentsmgr.cpp, newview/llattachmentsmgr.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   llmessage/llavatarnamecache.cpp, llmessage/llavatarnamecache.h,
//   llmessage/llcachename.cpp, llmessage/llcachename.h,
//   newview/llcallingcard.cpp, llui/llchat.h,
//   newview/llchatservicehistory.cpp, newview/llchatservicehistory.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   llmessage/llexperiencecache.cpp, llmessage/llexperiencecache.h,
//   newview/llexperiencelog.cpp, newview/llexperiencelog.h,
//   newview/llfloater360capture.cpp, newview/llfloater360capture.h,
//   newview/llfloaterbvhpreview.cpp, newview/llfloaterbvhpreview.h,
//   newview/llfloaterhoverheight.cpp, newview/llfloaterhoverheight.h,
//   newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterimnearbychathandler.h, newview/llfloaterregioninfo.cpp,
//   newview/llfloaterregioninfo.h, newview/llfloaterworldmap.cpp,
//   newview/llfloaterworldmap.h, llinventory/llfoldertype.cpp,
//   llinventory/llfoldertype.h, newview/llfollowcam.cpp,
//   newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   newview/llhudeffectlookat.cpp, newview/llhudeffectlookat.h,
//   newview/llhudeffectresetskeleton.cpp, newview/llhudeffectresetskeleton.h,
//   newview/llhudeffecttrail.cpp, newview/llimprocessing.cpp,
//   newview/llimprocessing.h, newview/llimview.cpp,
//   llmessage/llinstantmessage.h, newview/llinventorymodelbackgroundfetch.cpp,
//   newview/lllogchat.cpp, newview/lllogchat.h, newview/llmutelist.cpp,
//   newview/llmutelist.h, newview/llnetmap.cpp, newview/llnetmap.h,
//   newview/llnotificationscripthandler.cpp,
//   newview/llnotificationtiphandler.cpp, newview/llpanelgroupcreate.cpp,
//   newview/llpanelgroupcreate.h, newview/llpanelgroupgeneral.cpp,
//   newview/llpanelgroupgeneral.h, newview/llpreviewanim.cpp,
//   newview/llpreviewanim.h, newview/llrecentpeople.cpp,
//   newview/llrecentpeople.h, newview/llscriptfloater.cpp,
//   newview/llscriptfloater.h, newview/llslurl.cpp, newview/llslurl.h,
//   newview/llstartup.cpp, newview/llstartup.h, newview/llstatusbar.cpp,
//   newview/llstatusbar.h, newview/llteleporthistory.cpp,
//   newview/llteleporthistory.h, newview/llteleporthistorystorage.cpp,
//   newview/llteleporthistorystorage.h,
//   llmessage/lltemplatemessagebuilder.cpp, newview/lltexturectrl.cpp,
//   newview/lltoastgroupnotifypanel.cpp, newview/lltoastgroupnotifypanel.h,
//   newview/lltoastimpanel.cpp, newview/lltoastimpanel.h,
//   llui/llurlregistry.cpp, llui/llurlregistry.h, newview/llviewerchat.cpp,
//   newview/llviewerchat.h, newview/llviewermenu.cpp,
//   newview/llviewermessage.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerobjectlist.cpp,
//   newview/llviewerobjectlist.h, newview/llviewerparcelmgr.cpp,
//   newview/llviewerparcelmgr.h, newview/llviewerregion.cpp,
//   newview/llviewerregion.h, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h, newview/llworld.cpp,
//   newview/llworld.h, newview/llworldmap.cpp
//     Copyright (C) 2001-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, joined group
//     invitations, no flash for a dropped one, Legacy Bake), Cinder
//     Roxley (FS:CR, offline IM conversations, script
//     dialog flash, back SLURL), PanteraPolnocy (FS:PP, return notice off,
//     online and chat sounds, experience notice sound; keyword alerts in
//     nearby chat, object IMs and friends' online lines after a patch by
//     Manami Hokkigai), Kadah Coba (FS:KC,
//     static eyes, object IM flash), Tonya Souther (FS:TS, online notices in
//     chat) after a patch by Peyton Menges, Kitty Barnett (SL:KB, Refresh
//     Attachments), Arrehn Oberlander (FS:AO, always fly), Selo Jacobus
//     (FIRE-2434, unnamed objects marked), Oren Hurvitz (FS:Oren, var
//     region SLURLs) and Armin Weatherwax (AW, OpenSim limits)
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/fsgrouptitleregionmgr.cpp, newview/fsgrouptitleregionmgr.h,
//   newview/fskeywords.cpp, newview/fskeywords.h, newview/fslslbridge.cpp,
//   newview/fslslbridge.h
//     Copyright (C) 2011-2026, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, keyword alerts)
//   newview/fsslurl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     originally LGPL 2.1 only
//   newview/growlmanager.cpp
//     Copyright (c) 2010 Katharine Berry All rights reserved
//     3-clause BSD
//   newview/lfsimfeaturehandler.cpp
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//   newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
//   newview/app_settings/growl_notifications.xml,
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/teleport_strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Second Life viewer] newview/llvoavatarself.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmessage/llregionflags.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerdisplayname.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FIRE-3605, display name notices
//     optional)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Viewer-side world model fed by network events.

pub mod animation_log;
pub mod anti_spam;
pub mod appearance;
pub mod appearance_xml;
pub mod attachment_inventory;
pub mod attention;
pub mod avatar_marks;
pub mod blocking;
pub mod body;
pub mod bubble_chat;
pub mod calling_cards;
pub mod object_motion_trace;
pub mod shape_tween;

pub mod ao_preview;
mod arrival_wait;
pub mod avatar_cache;
pub mod beacons;
pub mod beams;
pub mod bridge;
pub mod calls;
pub mod chat_log;
pub mod chat_service;
pub mod collisions;
pub mod complexity_notice;
pub mod contact_markers;
pub mod contact_sets;
pub mod derender;
pub mod dialog_names;
pub mod direct_history;
pub mod edit_echo;
pub mod eep;
pub mod eep_env;
pub mod eep_photo;
pub mod eep_push;
pub mod env;
pub mod env_apply;
pub mod env_day_edit;
pub mod env_edit;
pub mod env_select;
pub mod estate;
pub mod experience_log;
pub mod experiences;
pub mod favorites;
pub mod fit_poses;
pub mod flying_at_exit;
pub mod footprints;
mod friend_join;
mod friend_offers;
pub mod friend_rights;
pub mod friends_only;
pub mod group_ban_all;
pub mod group_data;
pub mod group_money;
pub mod groups;
pub mod home;
pub mod hover_height;
pub mod hud_lock;
pub mod hud_scale;
mod im_announce;
pub mod inventory;
pub mod inventory_offers;
pub mod land;
pub mod land_buy;
pub mod land_moderation;
pub mod land_stage;
pub mod landmarks;
pub mod legacy_lists;
mod link_offers;
pub mod lookat;
pub mod lsl_syntax;
pub mod lslbridge;
pub mod mannequins;
pub mod marketplace;
pub mod maturity;
pub mod mirror;
pub mod motion;
pub mod mutes;
pub mod names;
pub mod night_sky;
pub mod notice_topics;
pub mod notification_history;
pub mod notifications;
pub mod object_im_filter;
pub mod objects;
pub mod omnifilter;
pub mod open_ims;
pub mod outfit;
pub mod outfit_backup;
pub mod outfit_folders;
pub mod outfit_paste;
pub mod parcel_env;
pub mod parcel_visibility;
pub mod parked;
pub mod partial_blocks;
pub mod particle_filters;
pub mod payments;
pub mod place_details;
pub mod place_snapshots;
pub mod pointat;
pub mod portals;
pub mod poser_consent;
pub mod profiles;
pub mod radar;
pub mod received_items;
pub mod recent;
pub mod region_alerts;
pub mod region_messages;
pub mod region_restart;
pub mod region_titles;
pub mod region_tracker;
pub mod rlva;
pub mod rlva_selftest;
pub mod script_debug;
pub mod script_dialog_limit;
pub mod search;
pub mod sent_copies;
pub mod session_echo;
pub mod sim_console;
pub mod social;
pub mod social_history;
pub mod sound_parcels;
pub mod staff;
pub mod status;
pub mod suitcase;
pub mod system_messages;
pub mod teleport_access;
pub mod teleport_cancel;
pub mod teleport_failure;
pub mod teleport_invites;
mod teleport_region;
pub mod temp_attachments;
pub mod terrain;
pub mod tphistory;
pub mod transcripts;
pub mod user_info;
pub mod voice_moderation;
pub mod wearable_favorites;
pub mod windlight_presets;
pub mod worldmap;
pub mod worn_listed;

#[cfg(test)]
mod automated_chat_tests;
#[cfg(test)]
mod dialog_name_tests;
#[cfg(test)]
mod fee_permission_tests;
#[cfg(test)]
mod flash_tests;
#[cfg(test)]
mod god_mode_tests;
#[cfg(test)]
mod group_echo_tests;
#[cfg(test)]
mod group_notice_tests;
#[cfg(test)]
mod last_speaker_tests;
#[cfg(test)]
mod object_name_tests;
#[cfg(test)]
pub(crate) mod rlva_location_tests;
#[cfg(test)]
mod toasts_tests;

use crate::agent::AgentState;
use crate::scene::avatar::AvatarLibrary;
use crate::scene::textures::TexSource;
use crate::ui_sound::{ImKind, ImMessage, UiSound};
use aurora_net::{
    AvatarAppearance, ChatMessage, ChatSourceType, ChatType, InstantMessage, LoginResponse, NetEvent, RegionHandle, RegionInfo, SunInfo,
};
use glam::Vec3;
use objects::{ObjKey, Object, ObjectStore};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Instant, SystemTime};
use terrain::Heightmap;
use uuid::Uuid;

pub struct Region {
    pub handle: RegionHandle,
    pub name: String,
    pub info: Option<Arc<RegionInfo>>,
    pub heightmap: Heightmap,
    pub wind: aurora_net::terrain::WindGrid,
    pub dirty_chunks: HashSet<u32>,
    /// Terrain patches received so far: what the grass standing on it was
    /// placed for (scene/plants.rs).
    pub terrain_revision: u64,
    pub terrain_surface: terrain::SurfaceState,
    pub caps: Arc<HashMap<String, String>>,
    /// Voice server of the region (SimulatorFeatures): "webrtc", "vivox" or empty.
    pub voice_server: String,
    pub avatar_hover_height: bool,
    /// SimulatorFeatures' LSLSyntaxId once they came (nil: none named).
    pub lsl_syntax_id: Option<Uuid>,
    /// SimulatorFeatures' LuaScriptsEnabled: the region runs SLua scripts.
    pub lua_scripts: bool,
    /// RenderMaterials limits of the region (SimulatorFeatures).
    pub materials_limits: crate::scene::legacy_mat::RegionLimits,
    /// Object capacity (SimStats ObjectCapacity, LLViewerRegion::getMaxTasks);
    /// 0 until known.
    pub max_tasks: u32,
    /// An OpenSim grid's status feed and page (SimulatorFeatures'
    /// OpenSimExtras GridStatusRSS, GridStatus); empty when not given.
    pub grid_status: (String, String),
    /// OpenSimExtras' currency-base-uri: this region's currency helper.
    pub currency_base_uri: String,
    /// What an OpenSim region says of its grid (GridURL, search and map
    /// servers): after a Hypergrid teleport, the grid we are on now.
    pub opensim: aurora_net::OpenSimExtras,
    /// Its SimulatorFeatures came: `opensim` is what the region says of its
    /// grid, not what was there before they came.
    pub features_known: bool,
    /// OpenSimExtras' currency: this region's money symbol.
    pub currency_symbol: String,
    /// OpenSimExtras' ExportSupported: the export permission applies here.
    pub export_supported: bool,
    /// SimulatorFeatures' GroupChatPostLinksEnabled: the group ability to
    /// post links in chat applies here, so the role editor shows it.
    pub group_chat_post_links: bool,
    /// SimulatorFeatures' GameControlEnabled: the region reads
    /// GameControlData (LLViewerRegion::gameControlEnabled).
    pub game_control: bool,
    /// SimulatorFeatures' MaxAgentAttachments, the attachment limit of an
    /// OpenSim region (`World::attachment_limit`). None until the features
    /// arrive, and when they name none.
    pub max_agent_attachments: Option<u32>,
    pub max_link_children: Option<u32>,
    /// OpenRegionInfo (Aurora-Sim based grids): the Region / Estate
    /// window's "Region settings".
    pub open_settings: Option<aurora_net::open_region::OpenRegionSettings>,
    pub animated_object_max_tris: u32,
}

fn dirty_east_edge(region: &mut Region, y0: u32, y1: u32) {
    let chunks_x = region.heightmap.size_x / terrain::CHUNK_CELLS;
    let chunks_y = region.heightmap.size_y / terrain::CHUNK_CELLS;
    if chunks_x == 0 || chunks_y == 0 || y0 >= y1 {
        return;
    }
    // a chunk owns its 33 vertices, so a sample on a chunk boundary is also
    // the last vertex of the chunk below (as Heightmap::apply_patch)
    let first = (y0.saturating_sub(1) / terrain::CHUNK_CELLS).min(chunks_y - 1);
    let last = ((y1 - 1) / terrain::CHUNK_CELLS).min(chunks_y - 1);
    for cy in first..=last {
        region.dirty_chunks.insert(cy * chunks_x + chunks_x - 1);
    }
}

fn dirty_north_edge(region: &mut Region, x0: u32, x1: u32) {
    let chunks_x = region.heightmap.size_x / terrain::CHUNK_CELLS;
    let chunks_y = region.heightmap.size_y / terrain::CHUNK_CELLS;
    if chunks_x == 0 || chunks_y == 0 || x0 >= x1 {
        return;
    }
    let first = (x0.saturating_sub(1) / terrain::CHUNK_CELLS).min(chunks_x - 1);
    let last = ((x1 - 1) / terrain::CHUNK_CELLS).min(chunks_x - 1);
    for cx in first..=last {
        region.dirty_chunks.insert((chunks_y - 1) * chunks_x + cx);
    }
}

fn dirty_northeast_corner(region: &mut Region) {
    let chunks_x = region.heightmap.size_x / terrain::CHUNK_CELLS;
    let chunks_y = region.heightmap.size_y / terrain::CHUNK_CELLS;
    if chunks_x > 0 && chunks_y > 0 {
        region.dirty_chunks.insert(chunks_y * chunks_x - 1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    Local(ChatType),
    /// Object chat with its type (normal, owner say, debug = script error, direct).
    Object(ChatType),
    System,
    Im,
    /// Instant message sent by an object (llInstantMessage).
    ObjectIm,
    /// Ours, with the volume of a nearby line (Normal elsewhere).
    Own(ChatType),
    /// The card of a teleport offer or request (`teleport_invites.rs`) or of
    /// an offer of friendship (`friend_offers.rs`),
    /// by its invitation: never written to the transcript.
    Invite(u64),
    /// The card of a resident's inventory offer (`inventory_offers.rs`), by
    /// its offer: never written to the transcript either.
    InventoryOffer(u64),
    /// The card of a resident's direct payment to us (`payments.rs`), by
    /// its payment: its text is written to the transcript by itself.
    Payment(u64),
}

impl ChatKind {
    /// One of our lines that is not a nearby one (an IM, a group's), or
    /// one said at the normal volume.
    pub const OWN: ChatKind = ChatKind::Own(ChatType::Normal);

    /// One of our own lines, whatever its volume.
    pub fn is_own(self) -> bool {
        matches!(self, ChatKind::Own(_))
    }

    /// How loud a resident's or object's line was said, ours included (LLChat's
    /// mChatType): whispered and shouted lines read the same whoever said
    /// them (FSChatHistory::appendMessage).
    pub fn volume(self) -> Option<ChatType> {
        match self {
            ChatKind::Local(t) | ChatKind::Own(t) | ChatKind::Object(t) => Some(t),
            _ => None,
        }
    }

    /// A notice of the viewer rather than someone's message: it stands
    /// apart from the groups of messages.
    pub fn is_notice(self) -> bool {
        matches!(
            self,
            ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_)
        )
    }

    /// A card (an invitation, an offer with their buttons, a payment).
    pub fn is_card(self) -> bool {
        matches!(self, ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_))
    }

    /// The text of a line of this kind, in a conversation that shows the
    /// names of `names` (`names::TextScope`): what a resident typed, we
    /// included, in the nearby chat or in an IM session, is shown as typed
    /// under RLVa's `@shownames` and `@showloc`; an object's line, the
    /// viewer's notices and the cards are rewritten.
    pub fn text_in(self, names: names::NameScope) -> names::TextScope {
        match self {
            ChatKind::Local(_) | ChatKind::Own(_) | ChatKind::Im => names::TextScope::verbatim(names),
            _ => names.into(),
        }
    }

    /// Not sent by a person: what an object or a script says (its owner-say
    /// and its llRegionSayTo to us included), its IMs, and the viewer's
    /// notices. The cards of residents' offers are people's (#741).
    pub fn is_automated(self) -> bool {
        matches!(self, ChatKind::Object(_) | ChatKind::ObjectIm | ChatKind::System)
    }
}

/// Where a line comes from: said during this session, or read back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Origin {
    #[default]
    Live,
    /// The end of the conversation's transcript on disk, shown when it
    /// opens (Firestorm's CHAT_STYLE_HISTORY).
    Log,
    /// The chat server's recent messages of a group
    /// (CHAT_STYLE_SERVER_HISTORY).
    ServerLog,
}

/// What RLVa's `@shownames` made of the resident who wrote a line, decided
/// once, when the line arrives: the Legacy Viewer writes the stand-in in
/// `chat.mFromName`, sets `mRlvNamesFiltered` and colours the line then
/// (process_chat_from_simulator, indra/newview/llviewermessage.cpp;
/// LGGContactSets::colorize, indra/newview/lggcontactsets.cpp), and nothing
/// rewrites a line already shown when the restriction comes or goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speaker {
    /// No restriction, or someone it does not reach.
    #[default]
    Named,
    /// Named (oneself aside, an `@shownames:<uuid>` exception), but around
    /// us under the restriction: not coloured as Linden staff
    /// (`World::rlva_speaker`).
    Around,
    /// `!RlvActions::canShowName(SNC_DEFAULT, id)`: no contact colour, and
    /// in the nearby chat the stand-in for a name, in plain text.
    Hidden,
}

#[derive(Debug, Clone)]
pub struct ChatLine {
    pub time: SystemTime,
    pub from: String,
    pub text: String,
    pub kind: ChatKind,
    pub source: Uuid,
    pub origin: Origin,
    /// A blocked resident's line, kept for the nearby chat's history only
    /// (FSShowMutedChatHistory, `settings::BlockedChat`): never above the
    /// chat bar, never counted, logged or alerted.
    pub blocked: bool,
    /// Said beyond the say range from where we stood when it arrived
    /// (LLViewerChat::getChatColor, indra/newview/llviewerchat.cpp): drawn
    /// dimmed by Preferences › Chat's factor (`ui::colors::beyond_range_alpha`).
    pub beyond_range: bool,
    /// How RLVa's `@shownames` left the resident who wrote the line when it
    /// arrived (`World::rlva_freeze_line`).
    pub speaker: Speaker,
    /// Read back into a private conversation, in the conversation or on a
    /// page of its History window, decided when the history loads, where
    /// the other resident is known (`peer` of `World::history_lines` and
    /// `World::service_lines`, `World::private_peer`): its sender's name,
    /// ours included, is looked up each time it is drawn, as a live line's,
    /// when the name the file gives is that resident's
    /// (`ui::chat::log_names_resolve`, `cached_line_sender`, #4261). False
    /// for every other line: the nearby chat's, a group's or a conference's
    /// history keep the name the file gives, in the conversation and in the
    /// History window.
    pub private_history: bool,
}

impl ChatLine {
    /// The line shows the stand-in of its speaker, which `from` holds
    /// (`mRlvNamesFiltered` of a resident's line): plain text, no picture,
    /// no menu. The nearby chat's alone: an IM session names its people.
    pub fn anonymous(&self) -> bool {
        self.speaker == Speaker::Hidden && matches!(self.kind, ChatKind::Local(_))
    }

    /// How the text of the line is shown in a conversation that shows the
    /// names of `names`: as it is, a mention in it naming its resident.
    /// What RLVa's `@shownames` and `@showloc` hide of a line said during
    /// this session is rewritten once, when it arrives
    /// (`World::rlva_freeze_line`:
    /// LLFloaterIMNearbyChatHandler::processChat,
    /// indra/newview/llfloaterimnearbychathandler.cpp, sets `mRlvNamesFiltered`
    /// and `mRlvLocFiltered` so that nothing runs twice), and a line already
    /// shown is left alone when a restriction comes or goes. The card of an
    /// offer or a payment is a notice with a state of its own: its text
    /// follows its kind (`ChatKind::text_in`) while it is shown. Nothing
    /// rewrites a line read back either:
    /// LLLogChat::loadChatHistory (indra/newview/lllogchat.cpp),
    /// FSFloaterNearbyChat::loadHistory
    /// (indra/newview/fsfloaternearbychat.cpp) and
    /// LLIMModel::LLIMSession::chatFromLogFile (indra/newview/llimview.cpp)
    /// have no RLVa test, and RlvUtil::filterMentions runs on the lines the
    /// simulator sends. What a restriction hid when the line was said is
    /// hidden in the file already (`World::transcript_text`).
    pub fn wording(&self, names: names::NameScope) -> names::TextScope {
        match (self.origin, self.kind) {
            (Origin::Live, ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_)) => self.kind.text_in(names),
            _ => names::TextScope::as_received(names),
        }
    }
}

/// The name an object speaks under in the nearby chat. A name of nothing but
/// spaces is an empty one, and with `mark` (FSMarkObjects) it becomes "(no
/// name)": a script that clears its name can no longer write a line that
/// reads like a resident's. process_chat_from_simulator
/// (indra/newview/llviewermessage.cpp, FIRE-2434).
pub fn object_speaker_name(name: String, mark: bool) -> String {
    match name.trim().is_empty() {
        false => name,
        true if mark => aurora_i18n::tr!("world-chat-unnamed-object").to_owned(),
        true => String::new(),
    }
}

/// The bytes of a teleport offer's text StartLure's Message can carry: a
/// Variable 1 field, of which the Legacy Viewer's message builder keeps 254
/// bytes and their NUL (LLTemplateMessageBuilder::addData,
/// indra/llmessage/lltemplatemessagebuilder.cpp).
const LURE_MESSAGE_BYTES: usize = 254;

/// A teleport offer's text as it leaves: within [`LURE_MESSAGE_BYTES`], cut
/// at a character boundary (the Legacy Viewer cuts the bytes wherever they
/// fall), so that what leaves is what the Chat Service keeps and what its
/// capture holds (#4891): an invitation of multibyte characters with our
/// SLURL overruns it well within the window's 178 characters.
fn lure_message(mut message: String) -> String {
    if message.len() > LURE_MESSAGE_BYTES {
        let mut end = LURE_MESSAGE_BYTES;
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        message.truncate(end);
    }
    message
}

/// Whether a nearby line makes its speaker the last one heard: a resident
/// other than us or an object, outside do not disturb (process_chat_from_simulator
/// calls LLAgent::heardChat for an audible line of anyone not muted, unless
/// do not disturb is on; heardChat skips our own id). The blocked never get
/// this far.
fn heard_from(kind: ChatKind, dnd: bool) -> bool {
    !dnd && matches!(kind, ChatKind::Local(_) | ChatKind::Object(_))
}

/// Drawn speed (m/s) under which our walk stops after a release, with
/// Aurora's movement (`World::update_own_locomotion`).
const GLIDE_WALKING: f32 = 0.5;

/// First known simulator signal, independent of visibility and asset loading.
/// Sequence changes and uninterrupted loops keep separate receipt clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayingAnimation {
    pub id: Uuid,
    pub sequence: i32,
    pub sequence_start: Instant,
    /// Preserved while the UUID remains signaled, reset after an observed stop.
    pub continuous_start: Instant,
}

impl PlayingAnimation {
    pub(crate) fn from_signal(id: Uuid, sequence: i32, now: Instant, previous: Option<&Self>) -> Self {
        Self {
            id,
            sequence,
            sequence_start: previous.filter(|p| p.sequence == sequence).map_or(now, |p| p.sequence_start),
            continuous_start: previous.map_or(now, |p| p.continuous_start),
        }
    }
}

/// An animation played locally on our avatar (LLPreviewAnim::play), over the
/// simulator's own motion of the same id, if it plays one.
#[derive(Debug, Clone, Copy)]
struct LocalPreview {
    signal: PlayingAnimation,
    server: Option<PlayingAnimation>,
    /// Played to its end: kept until the simulator no longer lists it, so
    /// that a list already on its way does not start it again.
    finished: bool,
}

/// The Local tab of the texture picker (LLFloaterTexturePicker::onBtnAdd,
/// onBtnRemove, onBtnUpload, indra/newview/lltexturectrl.cpp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAssetRequest {
    /// Choose files to preview locally: images, or glTF materials.
    Add {
        materials: bool,
    },
    Remove(Uuid),
    /// Open the importer on this local file, to upload it.
    Upload(Uuid),
}

/// The shown sky's sun and moon: their textures, scales and the moon's
/// brightness (the sky frame's), for the world map's globe.
#[derive(Debug, Clone, Copy, Default)]
pub struct SkyBodies {
    pub sun: uuid::Uuid,
    pub moon: uuid::Uuid,
    pub sun_scale: f32,
    pub moon_scale: f32,
    pub moon_brightness: f32,
}

/// How far from its owner's avatar a line said by an object we cannot see
/// may come from and still count as worn (`World::worn_by_owner`).
const WORN_SPEAKER_REACH: f32 = 2.0;

pub struct World {
    /// Whether the current session is on Second Life rather than OpenSim.
    pub second_life: bool,
    /// mScreen's Y scale (LLVOAvatarSelf::updateCharacter).
    pub hud_aspect: f32,
    /// Where the HUDs are laid out in the window (left, top, right, bottom
    /// pixels; `None`: the whole window). `hud_aspect` is its aspect.
    pub hud_area: Option<[f32; 4]>,
    /// The HUDs shown are the photo's only subject: they are enlarged and
    /// centred in `hud_area`, the photo's frame (`Scene::hud_fill`). Set at
    /// each frame (`snapshot::isolate::huds_fill_frame`).
    pub hud_fill: bool,
    /// The view they fill it in, for the parts of a photo after its first:
    /// a panel that turns or loads meanwhile does not frame them anew.
    pub hud_fill_view: Option<aurora_render::HudView>,
    /// HUD zoom is local to the current session (LLAgentCamera).
    pub hud_zoom: f32,
    pub hud_scales: hud_scale::HudScales,
    pub hud_locks: hud_lock::HudLocks,
    /// Names of our temporary attachments (temp_attachments.rs).
    pub temp_attachment_names: temp_attachments::TempAttachmentNames,
    pub hover_height: hover_height::HoverHeight,
    /// The favourites in the account's order (`favorites.rs`).
    pub favorites: favorites::Favorites,
    /// What left the notification list, kept per account (the center's
    /// History).
    pub notification_history: notification_history::History,
    pub login: Option<Arc<LoginResponse>>,
    pub agent_id: Uuid,
    pub regions: HashMap<RegionHandle, Region>,
    pub main_region: Option<RegionHandle>,
    pub objects: ObjectStore,
    pub(crate) scripted_camera: crate::camera::follow::Sources,
    /// When the clocks of the regions were last advanced (`advance_motion`).
    motion_tick: Instant,
    /// GLTF material overrides by object, (face, override) pairs. Kept apart
    /// from the objects like LL's region override cache: a message may come
    /// before its object, and the scene merges them when it builds the faces.
    pub gltf_overrides: HashMap<ObjKey, Arc<[(u8, aurora_assets::material::PbrOverride)]>>,
    /// Objects that changed key without being removed (old, new), in
    /// order, until the build tool takes them (`take_rekeyed`): its
    /// selection follows an object across a border. At most
    /// [`REKEYS_KEPT`]; a logout drops them with the rest (`reset`).
    rekeyed: Vec<(ObjKey, ObjKey)>,
    pub chat: VecDeque<ChatLine>,
    /// The origin of each object's chat line (its object and the line's
    /// time), as the Legacy Viewer links each line to its own `objectim`
    /// SLURL; bounded by chat history.
    pub chat_objects: HashMap<(Uuid, SystemTime), crate::slapp::RemoteObject>,
    /// What each avatar said lately, for the bubbles above its head.
    pub bubble_chat: bubble_chat::BubbleChat,
    /// What each object said lately in nearby chat, for the bubbles above
    /// it (Preferences › Chat, an Aurora option).
    pub object_bubble_chat: bubble_chat::BubbleChat,
    /// Follows `chat` for the view.
    pub chat_clock: transcripts::LineClock,
    pub chat_unread: usize,
    /// A resident said something in nearby chat since the app last looked:
    /// it may flash the Conversations button (FSNotifyNearbyChatFlash).
    pub nearby_news: bool,
    /// The last resident or object heard in nearby chat, ourselves and the
    /// blocked left out, nothing recorded in do not disturb (LLAgent::heardChat
    /// from process_chat_from_simulator): what Look at Last Chatter frames.
    pub last_speaker: Option<Uuid>,
    /// What the nearby chat's entry counts as unread (`counts_as_unread`): the
    /// residents' and the objects' lines of `chat_unread`, or only the
    /// people's while `quiet_automated_chat` is on.
    pub chat_badge: usize,
    /// Lines not sent by a person neither count as unread nor alert
    /// (Preferences › Chat, #741, off), given every frame by the app.
    pub quiet_automated_chat: bool,
    /// With it, a keyword in those lines still alerts (Preferences › Chat,
    /// #6291, off), given every frame by the app.
    pub compact_keyword_alerts: bool,
    /// What becomes of a blocked resident's nearby chat (Preferences ›
    /// Chat, hidden by default), given every frame by the app.
    pub blocked_chat: crate::settings::BlockedChat,
    /// A resident starting to type to us opens the conversation with an
    /// announcement (FSAnnounceIncomingIM, `im_announce.rs`), given every
    /// frame by the app.
    pub announce_incoming_im: bool,
    /// How many script dialogs an object keeps open (Preferences › Chat ›
    /// Notifications, `script_dialog_limit.rs`), given every frame by the
    /// app through `set_script_dialog_limit`.
    script_dialog_limit: Option<script_dialog_limit::Limit>,
    /// Fly override (the Legacy Viewer's FSAlwaysFly, read by LLAgent::canFly
    /// in indra/newview/llagent.cpp): the parcel's and the region's no-fly
    /// no longer stop a takeoff nor land the avatar. Never saved, off at
    /// every launch; kept across a relog, like the Legacy setting.
    pub fly_override: bool,
    /// What the notices of the nearby chat are about, for their icon.
    pub notice_topics: notice_topics::Topics,
    /// Conversation transcripts of the account logged in.
    pub chat_log: chat_log::ChatLog,
    /// The Chat Service's direct-IM history (direct_history.rs).
    pub chat_service: direct_history::ChatService,
    /// The last import's result, for the app.
    pub import_report: Option<chat_log::import::Report>,
    /// History of the nearby chat (asked once per login).
    nearby_history: transcripts::HistoryState,
    pub script_debug: script_debug::Messages,
    /// Objects' Debug and OwnerSay lines for the editor sync's run-time
    /// events (`crate::editor_sync`).
    pub editor_sync_chat: crate::editor_sync::ChatTap,
    pub sun: Option<(SunInfo, Instant)>,
    pub agent: AgentState,
    /// Session-only UI readback of the active avatar follow.
    pub following_avatar: Option<Uuid>,
    /// The controls our scripts took (llTakeControls): who gets the left
    /// button's clicks (app/script_clicks.rs).
    pub script_controls: aurora_net::script_controls::ScriptControls,
    pub coarse: HashMap<RegionHandle, Vec<(Uuid, Vec3)>>,
    /// The agent's region before its last change, until the arrival.
    region_left: Option<RegionHandle>,
    /// Objects of the regions out of reach, until their simulator closes
    /// them or they are in reach again (parked.rs).
    parked: HashMap<RegionHandle, parked::Parked>,
    /// Metres beyond which a region is parked (parked::reach_for).
    reach: f64,
    appearances: HashMap<Uuid, (AvatarAppearance, u64)>,
    /// The worn objects each avatar's last AvatarAppearance listed, kept
    /// even when the message itself is dropped (stale, no parameters): the
    /// Legacy Viewer fills mSimAttachments in parseAppearanceMessage, before
    /// those checks. Read by the Dev Toolbox's J2 (world/worn_listed.rs) and
    /// the worn objects cache (world/avatar_cache).
    listed_worn: HashMap<Uuid, Vec<(Uuid, u8)>>,
    appearance_counter: u64,
    /// Bakes the scene swapped in, by avatar (`refresh_bakes`).
    bake_refreshes: HashMap<Uuid, u64>,
    shape_preview: Option<Vec<u8>>,
    preview_bakes: HashMap<usize, Uuid>,
    /// Our own bakes as last sent (local_bakes.rs). The region does not send
    /// our appearance back after a change (OpenSim sends it to the others),
    /// so ours shows them as LLVOAvatarSelf shows its own composites.
    local_bakes: HashMap<usize, Uuid>,
    shape_preview_generation: u64,
    /// Other avatars' shapes gliding to a new appearance (shape_tween.rs).
    pub shape_tweens: shape_tween::ShapeTweens,
    pub alerts: VecDeque<String>,
    /// The last simulator alerts with a running number, which jobs waiting
    /// for a refusal read (`alerts` is emptied by the interface).
    pub recent_alerts: VecDeque<(u64, String)>,
    /// The announced restart of the agent's region (region_restart.rs).
    pub region_restart: region_restart::Tracker,
    pub movement_complete: bool,
    /// AURORA_DEMO_OUTFIT_RESTORE: the demo region answers the outfit
    /// restore, which then starts without the inventory capability.
    pub demo_outfit_region: bool,
    pub avatar_lib: Arc<AvatarLibrary>,
    /// Animated joint matrices (skeleton space, rest -> posed) of the avatars
    /// near the camera, so attachments follow their bone.
    pub avatar_poses: HashMap<Uuid, Vec<glam::Mat4>>,
    pub avatar_models: HashMap<Uuid, glam::Mat4>,
    /// Root offset from body size, shape hover and mesh pelvis fixups.
    /// A ground animesh entry holds only its mesh pelvis fixup.
    /// The adjustable hover height stays live, independent of pose timing.
    pub avatar_shape_dz: HashMap<Uuid, f32>,
    /// Animesh drawn pulled back toward their object or shrunk
    /// (`scene::draw_limits`), by root object id; the others have none.
    pub animesh_fixups: HashMap<Uuid, crate::scene::draw_limits::Fixup>,
    /// Local water-wave heave of our drawn avatar, independent of physics/hover.
    pub water_float: crate::movement::water_float::Follower,
    /// Floating objects drawn riding the wind's sea (scene/water_ride.rs).
    pub water_ride: crate::movement::water_ride::Rides,
    /// Drawn body orientation per standing avatar (LLVOAvatar::updateOrientation).
    pub bodies: HashMap<Uuid, body::Body>,
    /// The seated avatars turned on purpose, drawn so until the simulator
    /// reports their rotation (Compass, Face nearest avatar).
    pub seat_snaps: HashMap<Uuid, body::SeatSnap>,
    /// Where avatars look (ours and the ones others send).
    pub look_at: lookat::LookAts,
    pub point_at: pointat::PointAts,
    /// Selection and give beams, ours and the others' (`beams`).
    pub beams: beams::Beams,
    /// Object messages from elsewhere (Preferences › Privacy, issue #623).
    pub object_im_filter: object_im_filter::Settings,
    /// The Omnifilter's rules (`crate::omnifilter`, `world/omnifilter.rs`).
    pub omnifilter: crate::omnifilter::Engine,
    /// Answers of matched dialogs waiting for their rule's delay.
    omnifilter_replies: Vec<(Instant, omnifilter::Reply)>,
    /// Links a rule opened, for the app.
    omnifilter_urls: Vec<String>,
    pub anti_spam: anti_spam::Registry,
    pub teleporting: bool,
    /// Teleports ended by their arrival (LLViewerParcelMgr's teleport
    /// finished callback), counted for what follows them: the world map
    /// centres on the agent (LLFloaterWorldMap::onTeleportFinished). A
    /// teleport begun and ended in the same frame still counts.
    pub teleports_finished: u64,
    /// A teleport began or moved on since the app last asked
    /// (`teleport_moved`, `take_teleport_began`).
    teleport_began: bool,
    /// Since when a teleport to another region waits for that region's
    /// lists of our animations (`OWN_ANIMATIONS_WAIT` at most): the AO does
    /// not act on the list of the region left (`awaiting_own_animations`).
    own_animations_awaited: Option<Instant>,
    /// The seat motions stopped while a teleport was already under way (the
    /// simulator unseats us after its TeleportStart, for a teleport it
    /// started: llTeleportAgent): the region left may have handed us over
    /// before it read the stop. Stopped again if the arrival region lists
    /// them (`restop_seat_motions`, #6796).
    teleport_seat_stops: Vec<Uuid>,
    /// Inside teleportCore's own get-off (`get_off_for_teleport`): its stops
    /// leave before the request, not mid-teleport.
    in_teleport_core: bool,
    /// Only a teleport to another region needs a loading screen. Unknown
    /// destinations wait for TeleportFinish to identify the destination.
    pub tp_show_progress: bool,
    /// Teleport progress (0..0.6 until arrival) and its step, failure flag.
    pub tp_progress: f32,
    pub tp_status: String,
    pub tp_failed: bool,
    /// The simulator's last teleport failure, for its popup (`teleport_failure`).
    pub tp_failure: Option<teleport_failure::Failure>,
    /// Whether the teleport screen offers Cancel, and a cancel sent.
    pub tp_cancel: teleport_cancel::TeleportCancel,
    /// Outfit restore at login (Current Outfit folder).
    pub outfit: outfit::OutfitRestore,
    /// Worn objects drawn from the cache while the region sends them.
    pub avatar_cache: avatar_cache::AvatarCache,
    /// Objects already reported by a diagnostic (logged once).
    diag_reported: HashSet<Uuid>,
    pub events_this_frame: usize,
    /// The login answer's `message` (LLAgent::mMOTD), trimmed: Contents ›
    /// Message of the day writes it again to the nearby chat.
    pub motd: String,
    pub balance: Option<i32>,
    /// The grid's money symbol, from the login (`app::buy_currency::grid_currency`).
    pub grid_currency: String,
    /// m² of land the account holds (MoneyBalanceReply SquareMetersCommitted,
    /// LLStatusBar::getSquareMetersCommitted).
    pub land_committed: i32,
    /// m² the account may hold (SquareMetersCredit): what is left is
    /// LLStatusBar::getSquareMetersLeft.
    pub land_credit: i32,
    pub upload_cost: Option<i32>,
    pub local_assets: HashMap<Uuid, (String, bool)>,
    /// Insertion order in the persisted local library, independent of GPU upload completion.
    pub local_asset_order: HashMap<Uuid, usize>,
    /// The texture picker's Local tab buttons (drained by the app's importer).
    pub local_asset_requests: Vec<LocalAssetRequest>,
    /// ExtEnvironment answers of the frame (the update's id, error), for the
    /// environment editors' "Apply To Parcel / Region" (drained by the app).
    pub environment_answers: Vec<(Uuid, Result<(), String>)>,
    /// Health in percent (HealthMessage; only changes on damage-enabled land).
    pub health: f32,
    /// The last LL_SIM_STAT_FPS of a SimStats, from any region: it paces
    /// GameControlData (`game_control::Engine::set_server_fps`).
    pub sim_fps: Option<f32>,
    /// A parcel owner or an estate manager froze us (ViewerFrozenMessage):
    /// shown on the navigation bar while it lasts.
    pub frozen: bool,
    /// The god level the region gave us (GrantGodlikePowers, Advanced ›
    /// Request Admin Status): 0 none; shown on the navigation bar.
    pub god_level: u8,
    /// What the simulator killed while the photo mode held the world still
    /// (`freeze_motion`): each object's key and id, removed on thaw.
    held_kills: Vec<(ObjKey, Uuid)>,
    /// The animation editor's Person B (couple mode), set by the app each
    /// frame: when they teleport away or log off, they stay drawn as they
    /// were, with what they wear, until couple mode ends (`hold_partner`).
    pub couple_partner: Option<Uuid>,
    /// Where the animation editor moved Person B on screen: a shift in the
    /// region (metres) and a turn about their pelvis (radians). Their body
    /// is drawn there; their animation and the simulator are untouched.
    pub couple_place: (Vec3, f32),
    /// Person B's skeleton model when couple mode took them: they stay
    /// there while they walk, turn or sit in the world, `couple_place`
    /// moving them from it.
    couple_anchor: Option<(Uuid, glam::Mat4)>,
    /// The partner's kills held meanwhile.
    held_partner: Vec<(ObjKey, Uuid)>,
    /// The stand-in Person B, a mirror of our avatar (mirror.rs).
    mirror: Option<mirror::Mirror>,
    /// The AO window's preview copy of our avatar (ao_preview.rs).
    ao_preview: Option<ao_preview::AoPreview>,
    /// The import window's animation preview copy of our avatar
    /// (ao_preview.rs, `CopySlot::Import`).
    import_preview: Option<ao_preview::AoPreview>,
    /// LiveMesh's Fit lab: mannequins dressed as our avatar (mannequins.rs).
    fit_lab: mannequins::FitLab,
    /// Interface sounds to play (drained by the app).
    pub ui_sounds: Vec<UiSound>,
    /// Conversation messages received (their sound depends on the IM modes).
    pub im_messages: Vec<ImMessage>,
    /// Taskbar flashes and system notifications asked for (drained by the
    /// app, `app/attention.rs`).
    pub attention: Vec<attention::Attention>,
    /// L$ balance changes (previous, new), for the money sounds.
    pub balance_changes: Vec<(Option<i32>, i32)>,
    /// Health changes (previous, new), for the hurt sounds.
    pub health_changes: Vec<(f32, f32)>,
    /// Avatars that just started typing (typing sound, LLVOAvatar::startMotion).
    pub typing_started: Vec<Uuid>,
    /// Avatars whose viewer said they type in the nearby chat
    /// (`NetEvent::NearbyTyping`, LLVOAvatar::mTyping), until their stop,
    /// their line, or their leaving.
    nearby_typing: HashSet<Uuid>,
    /// Objects heard speaking while worn by their owner (renamers, gags,
    /// @redirchat relays) and that owner, whose picture their lines show.
    pub worn_speakers: HashMap<Uuid, Uuid>,
    pub social: social::Social,
    /// Contact sets and aliases (LGGContactSets), per account.
    pub contact_sets: contact_sets::ContactSets,
    /// The residents marked with a colour this session (radar and
    /// mini-map Mark menus, LLNetMap::sAvatarMarksMap).
    pub avatar_marks: avatar_marks::AvatarMarks,
    /// The residents we dealt with lately (People › Recent).
    pub recent: recent::RecentPeople,
    /// Contact sets generation whose aliases the name cache has.
    aliases_synced: u64,
    /// Block list (LLMuteList).
    pub mutes: mutes::MuteList,
    /// The residents whose particles a local filter hides (`partial_blocks`).
    pub particle_owners: partial_blocks::ParticleOwners,
    pub poser_consent: poser_consent::State,
    pub portals: portals::State,
    /// Firestorm LSL bridge messages kept out of nearby chat.
    pub lsl_bridge: lslbridge::LslBridge,
    pub rlva: rlva::Rlva,
    pub rlva_privacy: rlva::privacy::TextFilter,
    /// `rlva_privacy` without the places: the names alone, for the name of
    /// an object that speaks (`rlva_object_name`).
    pub rlva_name_privacy: rlva::privacy::TextFilter,
    /// `rlva_privacy` without the names: what the places that name their
    /// residents (`NameScope::Roster`) still hide under `@showloc`.
    pub rlva_place_privacy: rlva::privacy::TextFilter,
    pub rlva_hover_privacy: rlva::privacy::TextFilter,
    rlva_location_hidden: bool,
    /// Derendered objects and residents, and the asset blacklist.
    pub derender: derender::Derender,
    /// The ground the meshes cover, for the maps.
    pub footprints: footprints::Footprints,
    /// "Show Friends Only" beside it (`friends_only.rs`).
    pub friends_only: friends_only::State,
    /// Our groups and the group / conference chat sessions.
    pub groups: groups::GroupChats,
    /// Voice calls with residents, groups and conferences.
    pub calls: calls::Calls,
    /// Online status (away, do not disturb...) and automatic responses.
    pub status: status::Status,
    pub inventory: inventory::Inventory,
    pub active_gestures: std::collections::BTreeSet<Uuid>,
    /// The inventory cache being read by its thread since the login reply
    /// (`poll_inventory_cache`), and when the read started.
    inventory_cache: Option<(crossbeam_channel::Receiver<Option<inventory::CachedInventory>>, Instant)>,
    /// The whole inventory, fetched in the background from login on.
    inventory_background: inventory::background::BackgroundFetch,
    /// Inventory changes outside the inventory window (`take_inventory_edits`).
    inventory_edits: Vec<aurora_net::inventory::operations::Mutation>,
    pub attachment_inventory: attachment_inventory::AttachmentInventory,
    pub received_items: received_items::ReceivedItems,
    /// Playing animations per avatar / animesh.
    pub animations: HashMap<Uuid, Vec<PlayingAnimation>>,
    /// AO remapping applies only to our rendered pose, never movement signals.
    pub ao_pose: Option<Vec<PlayingAnimation>>,
    /// Aurora's movement: our walk, run, crouch and fly started and
    /// stopped with the keys over the simulator's signals (own_motion.rs),
    /// and the list drawn instead of `animations` while it differs.
    own_locomotion: crate::own_motion::Locomotion,
    own_drawn: Option<Vec<PlayingAnimation>>,
    /// When the network read the event being applied (`apply_received`).
    received: Option<Instant>,
    /// The instant the world shows while the Director renders a film, behind
    /// the real one when a frame takes longer to draw than to watch
    /// (`App::director_render_hold`); `None` otherwise.
    pub film_now: Option<Instant>,
    /// The animations played locally, oldest first: each runs until its own
    /// stop, like the motions LLVOAvatar::startMotion starts.
    local_previews: Vec<LocalPreview>,
    /// (motion, start, sample) for the importer's locally controlled timeline.
    pub animation_preview_clock: Option<(Uuid, Instant, Instant)>,
    /// Our animation sources, kept until the simulator stops the motion.
    animation_sources: HashMap<Uuid, HashSet<Uuid>>,
    /// The motions sources started on our avatar (Animation explorer).
    pub animation_log: animation_log::AnimationLog,
    /// Motions to stop after leaving a seat or losing a source (drained by app).
    pub animation_stops: Vec<Uuid>,
    /// Skeletons other avatars asked us to reset, with their animations or
    /// not (ViewerEffect ResetSkeleton, drained by app).
    pub skeleton_resets: Vec<(Uuid, bool)>,
    /// EEP environments (region, parcel, local) and their crossfades.
    pub eep: eep_env::EnvSelector,
    /// Monotonic clock of the environment crossfades.
    env_clock: Instant,
    /// Accumulated cloud scroll (LLEnvironment::mCloudScrollDelta).
    pub cloud_scroll: glam::Vec2,
    /// Directions of the shown sun and moon (the sky frame's), for their
    /// beacons.
    pub sky_directions: (glam::Vec3, glam::Vec3),
    /// Their textures and scales, for the world map's globe.
    pub sky_bodies: SkyBodies,
    /// Name of the parcel the agent stands on.
    pub parcel_name: String,
    /// Full description of that parcel (navigation bar icons, media, voice).
    pub parcel: Option<Arc<aurora_net::ParcelInfo>>,
    pub parcel_visibility: parcel_visibility::Visibility,
    /// Environments saved for parcels.
    pub parcel_env: parcel_env::ParcelEnv,
    /// The photo's isolation (`snapshot::isolate`): read with the parcel
    /// filter by `parcel_object_visibility`.
    pub photo_isolation: crate::snapshot::isolate::Isolation,
    /// Where the avatars of a strobe's recording are drawn in the frame, in
    /// render space (`scene::replay`).
    pub replayed: HashMap<Uuid, (Vec3, glam::Quat)>,
    /// Inventory item of the Aurora bridge while its factory sets it up
    /// (`bridge::Bridge::update`), nil otherwise: its worn object is the
    /// Library container until the simulator applies its new look, and the
    /// HUD pass leaves it out (`concealed`, `Scene::build_huds`).
    pub concealed_attachment: Uuid,
    /// The HUDs that stay on screen, by the id of their root, while the
    /// others are hidden (Show HUDs off: the ones RLVa locks; the photo's
    /// isolation: the ones chosen); None while every HUD shows. Set at each
    /// frame, read through `hud_put_away`.
    pub kept_huds: Option<Vec<Uuid>>,
    /// Local dressing-room visibility; independent of photo choices.
    pub avatar_studio: bool,
    /// Avatar Studio's display-only hover height (metres) that our avatar's
    /// entry of `avatar_poses` carries, as the scene last posed it.
    pub avatar_studio_lift: f32,
    /// Avatar Studio's Hover Height for the animation editor's Person B
    /// (their own, or the user's when they follow it): `couple_shift`.
    pub couple_hover: f32,
    /// The base our avatar's IK edit session poses on, as the scene last
    /// applied it (`scene::ik::EditBase`); `None` outside an edit session.
    pub ik_edit_base: Option<std::sync::Arc<crate::scene::ik::EditBase>>,
    /// About Land: the selected parcel, covenant, group / experience names.
    pub land: land::Land,
    /// The Region / Estate window's region and estate.
    pub estate: estate::Estate,
    /// Media texture overrides and parcel media messages (media module).
    pub media: crate::media::WorldMedia,
    /// The account's media filter list and its questions (media and music).
    pub media_filter: crate::media::filter::MediaFilter,
    /// Avatar profiles and the ids still to request.
    pub profiles: profiles::Profiles,
    /// Notification center (bell).
    pub notifications: notifications::Notifications,
    /// Teleport offers and requests from other residents, and their answers.
    pub teleport_invites: teleport_invites::TeleportInvites,
    /// Residents' inventory offers, as cards in their conversations.
    pub inventory_offers: inventory_offers::InventoryOffers,
    /// Scripts' link offers in the notification centre, whose owner's name
    /// may still be on its way (`link_offers.rs`).
    link_offers: Vec<link_offers::LinkOffer>,
    /// Residents' direct payments, as cards in their conversations.
    pub payments: payments::Payments,
    /// The content rating chosen during the session and its sync with the
    /// server.
    pub maturity: maturity::MaturityPreference,
    /// A teleport refused for its content rating: the request to restart
    /// and the prompt (`teleport_access.rs`).
    pub teleport_access: teleport_access::TeleportAccess,
    /// World › Set Home to Here waiting for the simulator's answer.
    pub set_home: home::SetHome,
    /// Preferences › Privacy's account settings kept by the grid.
    pub user_info: user_info::UserInfoState,
    /// The region console of estate managers (SimConsoleAsync).
    pub sim_console: sim_console::SimConsole,
    /// The LSL syntax ids already asked for this session (lsl_syntax.rs).
    lsl_syntax_asked: HashSet<Uuid>,
    /// Experiences: details, questions waiting for them, permissions.
    pub experiences: experiences::Experiences,
    /// Teleport history (navigation bar back / forward).
    pub tp_history: tphistory::TeleportHistory,
    /// Dated history of the Places window (teleport_history.txt).
    pub tp_storage: tphistory::HistoryStorage,
    /// Arrival waiting for its parcel name before it is saved in
    /// `tp_storage` (LLViewerParcelMgr's teleport finished signal): global
    /// position and when it happened.
    tp_record: Option<(glam::DVec3, Instant)>,
    /// A saved place whose grid was not known yet: its global position and
    /// region, given its `hop://` SLURL when the region's SimulatorFeatures
    /// come.
    tp_slurl_pending: Option<(glam::DVec3, String, Vec3)>,
    /// On an OpenSim grid, the login grid as a Hypergrid address
    /// (`grids::home`, set by the app); None on Second Life.
    pub home_grid: Option<String>,
    /// A region of this session gave a GridURL that is not blank, readable
    /// or not (OpenSim): one that gives none may be on another grid, reached
    /// by Hypergrid.
    pub grid_named: bool,
    /// Between the change of region of a border crossing and its arrival.
    crossing: bool,
    /// The last arrival was a border crossing: the agent was not placed.
    pub arrived_by_crossing: bool,
    /// A TeleportLocal waits for its arrival (process_teleport_local).
    local_teleport: bool,
    /// The last arrival ended a teleport inside the region (TeleportLocal,
    /// not TeleportFinish): the camera may stay where it is
    /// (`Camera::on_teleport_arrival`).
    pub arrived_by_local_teleport: bool,
    /// The last arrival was in another region than the one before (a
    /// teleport away or a border crossing), not the login.
    pub arrived_in_another_region: bool,
    /// Inventory folders asked again after a failed fetch since the agent
    /// last changed region (`InventoryFetchFailed`).
    inventory_retried: HashSet<Uuid>,
    origin_shift: Vec3,
    /// Since when our avatar wears objects the region it is in has not sent
    /// (`drop_left_behind`).
    left_behind_since: Option<Instant>,
    /// The items of those objects asked again on their point, once each
    /// while some are left behind, and when they were last looked at.
    left_behind_asked: HashSet<Uuid>,
    left_behind_checked: Option<Instant>,
    /// Items a detach was sent for and that nothing wore again since
    /// (`note_outfit_command`): a left-behind copy of one is not asked for.
    taken_off: HashSet<Uuid>,
    /// Landmark assets and the handles of their regions.
    pub landmarks: landmarks::Landmarks,
    /// World map regions, items, tracking and parcel overlays.
    pub map: worldmap::WorldMap,
    /// Regions watched by the per-account Region Tracker window.
    pub region_tracker: region_tracker::RegionTracker,
    region_tracker_path: Option<std::path::PathBuf>,
    /// Place details windows of place links (their parcel requests).
    pub place_details: place_details::PlaceDetails,
    /// Parcel snapshots of the favourites and the Places rows without a
    /// thumbnail.
    pub place_snapshots: place_snapshots::PlaceSnapshots,
    /// "Search": result lists and details of the directory search.
    pub search: search::Search,
    /// Members, roles, titles and notices of the groups whose profile is
    /// open (LLGroupMgr).
    pub group_data: group_data::GroupMgr,
    /// A ban (or its lifting) on its way to all our groups.
    pub ban_all: group_ban_all::BanAll,
    /// The group title worn by region, and every group's titles for the
    /// Group titles window (FSGroupTitleRegionMgr).
    pub region_titles: region_titles::RegionTitles,
    /// The parcels and accounts of the group whose "Land and L$" tab shows.
    pub group_money: group_money::GroupMoney,
    arrived_once: bool,
    /// Since when a teleport or crossing awaits its arrival (`arrival_wait.rs`).
    arrival_wait_since: Option<Instant>,
    /// The instant messages kept while offline were asked for (once per
    /// login).
    offline_im_requested: bool,
    /// Which group titles the name tags show (from the settings).
    pub group_titles: names::GroupTitles,
    /// Script count and simulator version alerts (region_alerts.rs).
    pub region_alerts: region_alerts::RegionAlerts,
    /// Bumps, pushes and hits (collisions.rs).
    pub collisions: collisions::Collisions,
    /// Always fly after a teleport (FSFlyAfterTeleport, from the settings).
    pub fly_after_teleport: bool,
    /// "Teleport completed from <SLURL>" in nearby chat after a teleport to
    /// another region (FSShowBackSLURL, from the settings).
    pub show_back_slurl: bool,
    /// An object with an empty name speaks as "(no name)" (FSMarkObjects,
    /// from the settings; `object_speaker_name`).
    pub mark_unnamed_objects: bool,
    /// Preferences › Chat's "Show usernames in chat" turned off
    /// (`AURORA_CHAT_USERNAMES` for a launch), from the settings: the names
    /// chat paints outside the message headers go through `chat_name`.
    pub chat_hide_usernames: bool,
    /// Objects' "returned to your inventory" messages dropped
    /// (FSDisableReturnObjectNotification, from the settings).
    pub hide_object_returns: bool,
    /// The residents drawn otherwise than by the complexity rules: 1 never
    /// fully, 2 always fully (Settings::render_exceptions), copied from the
    /// settings each frame for the menus of the people lists.
    pub render_exceptions: std::collections::HashMap<Uuid, u8>,
    /// The place a teleport leaves (grid, region, position), taken at its
    /// TeleportFinish (LLAgent::setTeleportState(TELEPORT_MOVING) saves the
    /// "back" SLURL there) and said on its arrival, its SLURL made then as
    /// the Legacy Viewer's getSLURLString is.
    tp_back_slurl: Option<(Option<String>, String, Vec3)>,
    /// The account's list of open private and group conversations (open_ims.rs).
    social_history: social_history::History,
    /// Fixed before login; distinct from the transcript folder key.
    pub social_grid: String,
    /// Conversations of the last session, read at login, that the app
    /// reopens when the setting asks for it.
    pub reopen_ims: Vec<open_ims::Conversation>,
    /// Disk cache root (inventory cache).
    pub cache_dir: Option<std::path::PathBuf>,
    /// What the session says of the host bakes (`TexSource::Host`), in the
    /// order it came, drained by the frame.
    host_images: Vec<HostImage>,
}

/// What the session says of a host bake.
#[derive(Debug, PartialEq, Eq)]
pub struct HostImage {
    pub id: Uuid,
    pub region: RegionHandle,
    /// The want's.
    pub generation: u64,
    pub answer: HostAnswer,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HostAnswer {
    File(Vec<u8>),
    /// The simulator does not have it.
    Missing,
    /// It was missing, and another circuit has its region now: to ask again.
    Reopened,
}

/// Lines kept in memory for one conversation (the nearby chat is one). The
/// view only lays out the lines in sight, so the bound is about memory;
/// older lines are in the conversation's transcript.
const MAX_CHAT: usize = 2000;
/// An arrival without teleport this far from where the agent is was not a
/// walk into a neighbour: the agent is placed as for a teleport.
const CROSSING_MAX_GAP: f32 = 64.0;
/// The longest the AO waits, after a teleport to another region, for that
/// region's first list of our animations (`World::awaiting_own_animations`).
const OWN_ANIMATIONS_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// The typing notices of a conversation with one resident (llinstantmessage.h).
pub const IM_TYPING_START: u8 = 41;
pub const IM_TYPING_STOP: u8 = 42;

/// "(Saved <date>) " before a message kept while we were offline, with the
/// moment it was sent (Second Life time, like the times of the chat).
fn saved_prefix(timestamp: u32) -> String {
    if timestamp == 0 {
        return String::new();
    }
    let t = chat_log::format::Slt::from_unix(i64::from(timestamp));
    let month = crate::ui::land::months()[(t.month.clamp(1, 12) - 1) as usize];
    aurora_i18n::tr!(
        "world-im-saved",
        day = t.day.to_string(),
        month = month.to_string(),
        year = t.year.to_string(),
        time = format!("{:02}:{:02}", t.hour, t.minute)
    ) + " "
}

/// The largest region a grid can have (Constants.MaximumRegionSize,
/// OpenSim): a corrupt patch number must not make a land grid of gigabytes.
pub const MAX_REGION_SIZE: u32 = 4096;

/// Key changes kept for the build tool between two of its frames
/// (`World::take_rekeyed`): far more than the crossings of a frame.
const REKEYS_KEPT: usize = 1024;

/// A region handle that can be asked for a host bake. Zero is unset, and
/// the preview region is not a simulator.
fn usable_host_region(region: RegionHandle) -> Option<RegionHandle> {
    (region != 0 && region != objects::PREVIEW_REGION).then_some(region)
}

/// Where a baked texture is fetched.
///
/// `LLVOAvatar::getBakedTextureImage` (Firestorm, `newview/llvoavatar.cpp`) and
/// `LLVOAvatarSelf::setNewBakedTexture` (Firestorm, `newview/llvoavatarself.cpp`),
/// for the grids without an appearance service (the Second Life viewer has
/// that service alone): an empty one is `FTT_HOST_BAKE` from the avatar's
/// object host. `getImageURL` with a service builds
/// `appearance_service/texture/<avatar>/<bake>/<uuid>`.
pub(crate) fn source_for_bake(service: &str, region: Option<RegionHandle>, avatar: Uuid, bake: &str, tex: Uuid) -> TexSource {
    if !service.is_empty() {
        let base = if service.ends_with('/') {
            service.to_owned()
        } else {
            format!("{service}/")
        };
        return TexSource::Bake {
            url: format!("{base}texture/{avatar}/{bake}/{tex}"),
        };
    }
    match region.and_then(usable_host_region) {
        Some(region) => TexSource::Host { region, avatar },
        None => TexSource::Asset,
    }
}

#[cfg(test)]
mod bake_source_tests {
    use super::source_for_bake;
    use crate::scene::textures::TexSource;
    use uuid::Uuid;

    #[test]
    fn an_empty_appearance_service_fetches_the_bake_from_the_host() {
        let avatar = Uuid::from_u128(1);
        let tex = Uuid::from_u128(2);
        assert_eq!(
            source_for_bake("", Some(0x100), avatar, "head", tex),
            TexSource::Host { region: 0x100, avatar }
        );
        assert_eq!(source_for_bake("", None, avatar, "head", tex), TexSource::Asset);
        assert_eq!(source_for_bake("", Some(0), avatar, "head", tex), TexSource::Asset);
        assert_eq!(
            source_for_bake("", Some(crate::world::objects::PREVIEW_REGION), avatar, "head", tex),
            TexSource::Asset
        );
        let url = match source_for_bake("https://bake.example", Some(0x100), avatar, "head", tex) {
            TexSource::Bake { url } => url,
            other => panic!("expected a bake url, got {other:?}"),
        };
        assert_eq!(url, format!("https://bake.example/texture/{avatar}/head/{tex}"));
        let url = match source_for_bake("https://bake.example/", None, avatar, "head", tex) {
            TexSource::Bake { url } => url,
            other => panic!("expected a bake url, got {other:?}"),
        };
        assert_eq!(url, format!("https://bake.example/texture/{avatar}/head/{tex}"));
    }
}

impl World {
    /// At exit: the objects of the live store and of the regions parked
    /// after a far teleport (`Parked`, kept about 50 s until their
    /// simulator is removed) are let go without freeing them on the main
    /// thread (`ObjectStore::leak_at_exit`). Nothing in them saves a file.
    pub(crate) fn leak_at_exit(&mut self) {
        self.objects.leak_at_exit();
        std::mem::forget(std::mem::take(&mut self.parked));
    }

    pub fn add_tracked_region(&mut self, name: &str, label: &str) {
        if self.region_tracker.add(name, label) {
            self.save_tracked_regions();
        }
    }

    pub fn remove_tracked_region(&mut self, name: &str) {
        self.region_tracker.remove(name);
        self.save_tracked_regions();
    }

    /// Written by a save thread (saves.rs), from a copy of the list.
    fn save_tracked_regions(&self) {
        let Some(path) = self.region_tracker_path.clone() else {
            return;
        };
        let list = self.region_tracker.clone();
        crate::saves::replace(path.clone(), move || {
            if let Err(error) = list.save(&path) {
                log::warn!(
                    "region tracker: could not save {} ({error}); kept, tried again later",
                    path.display()
                );
            }
        });
    }

    /// ALFloaterRegionTracker::refresh, while its window is open: every
    /// region asked by name (sendNamedRegionRequest, for its online / down
    /// state) and a known one's avatars (LLSimInfo::updateAgentCount), each
    /// at most once a minute.
    pub fn refresh_tracked_regions(&mut self) {
        let names: Vec<_> = self.region_tracker.regions().iter().map(|r| r.name.clone()).collect();
        for name in names {
            self.map.want_named_region(&name);
            if let Some(key) = self.map.region_by_name(&name) {
                self.map.want_agents(key);
            }
        }
    }

    /// How far the water lifts the drawn avatar `id`: our own surface float
    /// while swimming, and for anyone the deck of a riding boat it stands
    /// on (scene/water_ride.rs).
    pub fn water_visual_dz(&self, id: &Uuid) -> f32 {
        let float = if *id == self.agent_id && !self.teleporting && self.movement_complete && !self.agent.is_sitting() {
            self.water_float.offset()
        } else {
            0.0
        };
        float + self.water_ride.standing(id).z
    }

    /// `water_visual_dz`, and how far a riding boat's deck tilting under
    /// them carries whoever stands on it sideways (z the first).
    pub fn water_visual_shift(&self, id: &Uuid) -> Vec3 {
        self.water_ride.standing(id).with_z(self.water_visual_dz(id))
    }
    /// LLFloaterRegionInfo::refreshFromRegion on `handle`: the panels ask
    /// (estate, access, covenant, experiences, environment), then, when the
    /// window opens, RequestRegionInfo (requestRegionInfo).
    pub fn refresh_region_window(&mut self, handle: RegionHandle, request_info: bool) {
        self.estate.open(handle);
        let covenant = self.land.covenant_request(handle);
        self.estate.push(covenant);
        if request_info {
            self.estate.request_region_info(handle);
        }
    }

    pub fn new(avatar_lib: Arc<AvatarLibrary>) -> World {
        World {
            second_life: false,
            hud_aspect: 1.0,
            hud_area: None,
            hud_fill: false,
            hud_fill_view: None,
            hud_zoom: 1.0,
            hud_scales: Default::default(),
            hud_locks: Default::default(),
            temp_attachment_names: Default::default(),
            hover_height: Default::default(),
            favorites: Default::default(),
            notification_history: Default::default(),
            ui_sounds: Vec::new(),
            im_messages: Vec::new(),
            attention: Vec::new(),
            balance_changes: Vec::new(),
            health_changes: Vec::new(),
            typing_started: Vec::new(),
            nearby_typing: HashSet::new(),
            worn_speakers: HashMap::new(),
            login: None,
            agent_id: Uuid::nil(),
            regions: HashMap::new(),
            main_region: None,
            objects: ObjectStore::default(),
            scripted_camera: Default::default(),
            motion_tick: Instant::now(),
            gltf_overrides: HashMap::new(),
            rekeyed: Vec::new(),
            chat: VecDeque::new(),
            chat_objects: HashMap::new(),
            bubble_chat: Default::default(),
            object_bubble_chat: Default::default(),
            chat_clock: Default::default(),
            chat_unread: 0,
            nearby_news: false,
            last_speaker: None,
            chat_badge: 0,
            quiet_automated_chat: false,
            compact_keyword_alerts: false,
            blocked_chat: crate::settings::BlockedChat::Hidden,
            announce_incoming_im: false,
            script_dialog_limit: None,
            fly_override: false,
            notice_topics: Default::default(),
            chat_log: Default::default(),
            chat_service: Default::default(),
            import_report: None,
            nearby_history: Default::default(),
            script_debug: script_debug::Messages::default(),
            editor_sync_chat: Default::default(),
            sun: None,
            agent: AgentState::default(),
            following_avatar: None,
            script_controls: Default::default(),
            coarse: HashMap::new(),
            region_left: None,
            parked: HashMap::new(),
            reach: parked::OUT_OF_REACH,
            appearances: HashMap::new(),
            listed_worn: HashMap::new(),
            avatar_poses: HashMap::new(),
            avatar_models: HashMap::new(),
            avatar_shape_dz: HashMap::new(),
            animesh_fixups: HashMap::new(),
            water_float: Default::default(),
            water_ride: Default::default(),
            bodies: HashMap::new(),
            seat_snaps: HashMap::new(),
            look_at: lookat::LookAts::default(),
            point_at: pointat::PointAts::default(),
            beams: beams::Beams::default(),
            object_im_filter: object_im_filter::Settings::default(),
            omnifilter: Default::default(),
            omnifilter_replies: Vec::new(),
            omnifilter_urls: Vec::new(),
            anti_spam: Default::default(),
            appearance_counter: 1,
            bake_refreshes: HashMap::new(),
            shape_preview: None,
            preview_bakes: HashMap::new(),
            local_bakes: HashMap::new(),
            shape_preview_generation: 0,
            shape_tweens: Default::default(),
            alerts: VecDeque::new(),
            recent_alerts: VecDeque::new(),
            region_restart: Default::default(),
            movement_complete: false,
            demo_outfit_region: false,
            avatar_lib,
            teleporting: false,
            teleports_finished: 0,
            teleport_began: false,
            tp_show_progress: false,
            tp_progress: 0.0,
            tp_status: String::new(),
            tp_failed: false,
            tp_failure: None,
            tp_cancel: Default::default(),
            own_animations_awaited: None,
            teleport_seat_stops: Vec::new(),
            in_teleport_core: false,
            outfit: Default::default(),
            avatar_cache: Default::default(),
            diag_reported: HashSet::new(),
            events_this_frame: 0,
            motd: String::new(),
            balance: None,
            grid_currency: "L$".into(),
            land_committed: 0,
            land_credit: 0,
            upload_cost: None,
            local_assets: HashMap::new(),
            local_asset_order: HashMap::new(),
            local_asset_requests: Vec::new(),
            environment_answers: Vec::new(),
            health: 100.0,
            sim_fps: None,
            frozen: false,
            god_level: 0,
            held_kills: Vec::new(),
            couple_partner: None,
            couple_place: (Vec3::ZERO, 0.0),
            couple_anchor: None,
            held_partner: Vec::new(),
            mirror: None,
            ao_preview: None,
            import_preview: None,
            fit_lab: Default::default(),
            social: social::Social::default(),
            contact_sets: Default::default(),
            avatar_marks: Default::default(),
            recent: Default::default(),
            aliases_synced: 0,
            mutes: mutes::MuteList::default(),
            particle_owners: Default::default(),
            poser_consent: poser_consent::State::default(),
            portals: portals::State::default(),
            lsl_bridge: lslbridge::LslBridge::default(),
            rlva: rlva::Rlva::default(),
            rlva_privacy: Default::default(),
            rlva_name_privacy: Default::default(),
            rlva_place_privacy: Default::default(),
            rlva_hover_privacy: Default::default(),
            rlva_location_hidden: false,
            derender: derender::Derender::default(),
            footprints: Default::default(),
            friends_only: Default::default(),
            groups: groups::GroupChats::default(),
            calls: calls::Calls::default(),
            status: status::Status::default(),
            inventory: inventory::Inventory::default(),
            active_gestures: Default::default(),
            inventory_cache: None,
            inventory_background: Default::default(),
            inventory_edits: Vec::new(),
            attachment_inventory: Default::default(),
            received_items: Default::default(),
            animations: HashMap::new(),
            ao_pose: None,
            own_locomotion: Default::default(),
            own_drawn: None,
            received: None,
            film_now: None,
            local_previews: Vec::new(),
            animation_preview_clock: None,
            animation_sources: HashMap::new(),
            animation_log: Default::default(),
            animation_stops: Vec::new(),
            skeleton_resets: Vec::new(),
            eep: eep_env::EnvSelector::default(),
            env_clock: Instant::now(),
            cloud_scroll: glam::Vec2::ZERO,
            sky_directions: (glam::Vec3::Z, glam::Vec3::NEG_Z),
            sky_bodies: SkyBodies::default(),
            parcel_name: String::new(),
            parcel_visibility: Default::default(),
            parcel_env: Default::default(),
            photo_isolation: Default::default(),
            replayed: HashMap::new(),
            concealed_attachment: Uuid::nil(),
            kept_huds: None,
            avatar_studio: false,
            avatar_studio_lift: 0.0,
            couple_hover: 0.0,
            ik_edit_base: None,
            parcel: None,
            land: land::Land::default(),
            estate: estate::Estate::default(),
            media: Default::default(),
            media_filter: Default::default(),
            tp_history: tphistory::TeleportHistory::default(),
            tp_storage: Default::default(),
            tp_record: None,
            tp_slurl_pending: None,
            home_grid: None,
            grid_named: false,
            crossing: false,
            arrived_by_crossing: false,
            local_teleport: false,
            arrived_by_local_teleport: false,
            arrived_in_another_region: false,
            inventory_retried: HashSet::new(),
            origin_shift: Vec3::ZERO,
            left_behind_since: None,
            left_behind_asked: HashSet::new(),
            left_behind_checked: None,
            taken_off: HashSet::new(),
            landmarks: Default::default(),
            map: worldmap::WorldMap::default(),
            region_tracker: Default::default(),
            region_tracker_path: None,
            place_details: Default::default(),
            place_snapshots: Default::default(),
            search: Default::default(),
            group_data: Default::default(),
            ban_all: Default::default(),
            region_titles: Default::default(),
            group_money: Default::default(),
            notifications: notifications::Notifications::default(),
            teleport_invites: teleport_invites::TeleportInvites::default(),
            inventory_offers: inventory_offers::InventoryOffers::default(),
            link_offers: Vec::new(),
            payments: payments::Payments::default(),
            maturity: maturity::MaturityPreference::default(),
            teleport_access: Default::default(),
            set_home: home::SetHome::default(),
            user_info: user_info::UserInfoState::default(),
            sim_console: sim_console::SimConsole::default(),
            lsl_syntax_asked: HashSet::new(),
            experiences: experiences::Experiences::default(),
            profiles: profiles::Profiles::default(),
            arrived_once: false,
            arrival_wait_since: None,
            offline_im_requested: false,
            group_titles: Default::default(),
            region_alerts: Default::default(),
            collisions: Default::default(),
            fly_after_teleport: false,
            show_back_slurl: true,
            mark_unnamed_objects: false,
            chat_hide_usernames: false,
            hide_object_returns: false,
            render_exceptions: Default::default(),
            tp_back_slurl: None,
            social_history: Default::default(),
            social_grid: String::new(),
            reopen_ims: Vec::new(),
            cache_dir: None,
            host_images: Vec::new(),
        }
    }

    /// Back to the login screen. Nothing said to the account that leaves
    /// stays for the next one: the conversations and the nearby chat go, and
    /// the transcripts close (only their writer and settings are kept).
    pub fn reset(&mut self) {
        self.finish_social_history();
        let lib = self.avatar_lib.clone();
        let cache_dir = self.cache_dir.take();
        // LLChatServiceHistory::stop; the manager stays, so that no ticket
        // of this login is taken for one of the next
        self.chat_service_logout();
        let chat_service = std::mem::take(&mut self.chat_service);
        let mut chat_log = std::mem::take(&mut self.chat_log);
        chat_log.logout();
        // a setting, not the session's: the arrival's lines follow it too
        let quiet = self.quiet_automated_chat;
        let compact_keyword_alerts = self.compact_keyword_alerts;
        let blocked_chat = self.blocked_chat;
        let fly_override = self.fly_override;
        // the rules are the computer's, not the session's
        let omnifilter = std::mem::take(&mut self.omnifilter);
        // the avatar cache's store, which the next login reads
        let avatar_cache = self.avatar_cache.next_login();
        *self = World::new(lib);
        self.omnifilter = omnifilter;
        self.avatar_cache = avatar_cache;
        self.chat_log = chat_log;
        self.chat_service = chat_service;
        self.cache_dir = cache_dir;
        self.quiet_automated_chat = quiet;
        self.compact_keyword_alerts = compact_keyword_alerts;
        self.blocked_chat = blocked_chat;
        self.fly_override = fly_override;
    }

    /// LLTeleportHistory::onTeleportFinished → LLTeleportHistoryStorage:
    /// the arrival is saved once the parcel of the new place is known.
    fn record_arrival(&mut self) {
        let Some((global, _)) = self.tp_record.take() else {
            return;
        };
        if self.rlva.has("showloc") {
            return;
        }
        let region = self
            .main_region
            .and_then(|h| self.regions.get(&h))
            .map(|r| r.name.clone())
            .unwrap_or_default();
        // @showloc released: the place it emptied is the one we stand in
        // (RlvUIEnabler::onToggleShowLoc → LLTeleportHistory::updateCurrentLocation)
        if let Some(handle) = self.main_region {
            self.tp_history.locate_current(tphistory::TpEntry {
                region: region.clone(),
                handle,
                position: self.agent.position,
                parcel: String::new(),
                at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64),
                grid: self.grid_of(handle),
            });
        }
        // the arrows' list names the place by its parcel too
        self.tp_history.name_parcel(&self.parcel_name);
        let title = tphistory::location_title(&self.parcel_name, &region);
        if title.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        // OpenSim: the SLURL names the place's grid, for going back to it
        // after a Hypergrid teleport (LLTeleportHistoryPersistentItem::mSLURL)
        let local = self
            .main_region
            .map(|h| {
                let (ox, oy) = aurora_net::handle_to_origin(h);
                Vec3::new((global.x - ox as f64) as f32, (global.y - oy as f64) as f32, global.z as f32)
            })
            .unwrap_or(Vec3::ZERO);
        let grid = self.main_region.and_then(|h| self.grid_of(h));
        let slurl = match &grid {
            Some(grid) => crate::slurl::make_on(Some(grid), &region, local),
            None => String::new(),
        };
        self.tp_slurl_pending = (grid.is_none() && self.home_grid.is_some()).then(|| (global, region.clone(), local));
        self.tp_storage.add(&title, global, now, slurl);
    }

    /// On an OpenSim grid, the grid a region is on (`grids::here`): its
    /// GridURL, else the login grid. None on Second Life, or until the
    /// region's SimulatorFeatures came.
    pub fn grid_of(&self, handle: RegionHandle) -> Option<String> {
        let home = self.home_grid.as_deref()?;
        let region = self.regions.get(&handle)?;
        region.lsl_syntax_id?;
        crate::grids::here(Some(home), Some(&region.opensim))
    }

    /// LLAgentUI::buildSLURL (indra/newview/llagentui.cpp): where the agent
    /// is now, on the main region's grid. None before the first arrival or
    /// with no region name yet. Under RLVa `@showloc` a connected region is
    /// "(Hidden region)" (`rlva_slurl_on`).
    pub(crate) fn back_slurl(&self) -> Option<String> {
        let (grid, region, pos) = self.back_place()?;
        Some(self.rlva_slurl_on(grid.as_deref(), &region, pos))
    }

    /// Where the agent is now: grid, region and position of `back_slurl`.
    fn back_place(&self) -> Option<(Option<String>, String, Vec3)> {
        if !self.arrived_once {
            return None;
        }
        let handle = self.main_region?;
        let name = self.regions.get(&handle).map(|r| r.name.as_str()).filter(|n| !n.is_empty())?;
        Some((self.grid_of(handle), name.to_owned(), self.agent.position))
    }

    /// LLSLURL::getSLURLString (indra/newview/llslurl.cpp, fsslurl.cpp):
    /// the SLURL of a place on `grid`, "(Hidden region)" with no position
    /// under RLVa `@showloc` for a region the agent is connected to
    /// (RlvUtil::isNearbyRegion, rlvcommon.cpp: the exact name).
    pub(crate) fn rlva_slurl_on(&self, grid: Option<&str>, region: &str, pos: Vec3) -> String {
        if self.rlva_hides_region(region) {
            crate::slurl::hidden_on(grid, aurora_i18n::tr!("rlva-hidden-region"))
        } else {
            crate::slurl::make_on(grid, region, pos)
        }
    }

    /// The region a teleport offer names ("Join me in [REGION]"): "(Hidden)"
    /// under RLVa `@showloc` (handle_lure, indra/newview/llviewermessage.cpp:
    /// Hidden::Generic, not Hidden::Region).
    pub fn rlva_lure_region(&self) -> String {
        if self.rlva.has("showloc") {
            aurora_i18n::tr!("rlva-hidden-generic").to_owned()
        } else {
            self.region_name()
        }
    }

    /// RLVa `@showloc` hides `region`, one the agent is connected to:
    /// `hasBehaviour(RLV_BHVR_SHOWLOC) && RlvUtil::isNearbyRegion`
    /// (rlvcommon.cpp: the exact name of a region of LLWorld).
    pub(crate) fn rlva_hides_region(&self, region: &str) -> bool {
        self.rlva.has("showloc") && !region.is_empty() && self.regions.values().any(|r| r.name == region)
    }

    /// What `slurl::make` hides under RLVa `@showloc`: the "(Hidden
    /// region)" label and the names of the regions the agent is connected
    /// to (`slurl::set_hidden_regions`); None without the restriction.
    pub fn rlva_slurl_hidden_regions(&self) -> Option<(String, Vec<String>)> {
        self.rlva.has("showloc").then(|| {
            (
                aurora_i18n::tr!("rlva-hidden-region").to_owned(),
                self.regions.values().map(|r| r.name.clone()).filter(|n| !n.is_empty()).collect(),
            )
        })
    }

    /// process_agent_movement_complete (indra/newview/llviewermessage.cpp,
    /// FSShowBackSLURL): the teleport's "completed_from" message
    /// (teleport_strings.xml) in nearby chat, a ChatSystemMessageTip.
    /// Under RLVa `@showloc` the line is said too, the place left
    /// "(Hidden region)" while still connected (`rlva_slurl_on`, as
    /// getSLURLString makes `[T_SLURL]` there).
    fn say_back_slurl(&mut self, slurl: &str) {
        if !self.show_back_slurl {
            return;
        }
        self.system_notice(
            aurora_i18n::tr!("world-mod-teleport-completed-from", slurl = slurl.to_owned()),
            notice_topics::Topic::Teleport,
        );
    }

    /// An arrival whose parcel did not come within a few seconds is saved
    /// with what is known (the region name).
    pub fn flush_arrival(&mut self, now: Instant) {
        if self.tp_record.is_some_and(|(_, at)| now.duration_since(at).as_secs_f32() > 5.0) {
            self.record_arrival();
        }
        self.drop_left_behind(now);
    }

    /// Remove every object of a region and what is stored by their key.
    /// LLViewerObjectList::killObject never destroys gAgentAvatarp: our
    /// avatar moves to the agent's region with what it wears, which the
    /// destination then sends under its own ids.
    fn remove_region_objects(&mut self, handle: RegionHandle, parked: &[Uuid]) {
        self.get_off_seat_in_region(handle);
        let kept = match (self.objects.index_of_uuid(&self.agent_id), self.main_region) {
            (Some(own), Some(main)) if main != handle => {
                self.objects.carry(own, handle, main);
                self.objects.subtree(own)
            }
            _ => Vec::new(),
        };
        self.scripted_camera.clear_region(handle, |id| {
            self.objects
                .index_of_uuid(&id)
                .is_some_and(|i| kept.contains(&i) || self.objects.get(i).is_some_and(|o| o.key.region != handle))
        });
        self.stop_region_animation_sources(handle, &kept, parked);
        self.objects.remove_region(handle, &kept);
        self.move_rekeyed();
        self.gltf_overrides.retain(|k, _| k.region != handle);
        self.derender.forget_region(handle);
        self.forget_gone_look_ats();
    }

    /// The look-ats of the avatars and toward the objects that just left
    /// the store (`lookat::LookAts::forget`), and the typing of those
    /// avatars (gone with their LLVOAvatar).
    pub(crate) fn forget_gone_look_ats(&mut self) {
        let objects = &self.objects;
        self.look_at.forget(|id| objects.index_of_uuid(id).is_some());
        self.point_at.forget(|id| objects.index_of_uuid(id).is_some());
        self.beams
            .forget(std::time::Instant::now(), |id| objects.index_of_uuid(id).is_some());
        self.nearby_typing.retain(|id| objects.index_of_uuid(id).is_some());
    }

    /// The avatar types in the nearby chat: its viewer said so, or it plays
    /// the typing animation (what the demo's crowd shows). The Legacy
    /// Viewer reads only the former (LLVOAvatar::isTyping), which a viewer
    /// sends even with its typing animation turned off.
    pub fn is_typing_nearby(&self, avatar: &Uuid) -> bool {
        self.nearby_typing.contains(avatar) || self.animations_of(avatar).iter().any(|a| a.id == radar::ANIM_AGENT_TYPE)
    }

    /// What is stored by object key follows the objects that changed key
    /// without being removed (border crossing, renumbering).
    fn move_rekeyed(&mut self) {
        for (old, new) in self.objects.take_rekeyed() {
            if let Some(sides) = self.gltf_overrides.remove(&old) {
                self.gltf_overrides.insert(new, sides);
            }
            self.rekeyed.push((old, new));
        }
        // only frames in the world take them: none may pile up meanwhile
        if self.rekeyed.len() > REKEYS_KEPT {
            let extra = self.rekeyed.len() - REKEYS_KEPT;
            self.rekeyed.drain(..extra);
        }
    }

    /// The objects that changed key since last taken (old, new), in order.
    /// The build tool takes them every frame in the world: the Legacy
    /// Viewer keeps the same LLViewerObject, and so its selection, when an
    /// object changes region (LLViewerObjectList::processObjectUpdate).
    pub fn take_rekeyed(&mut self) -> Vec<(ObjKey, ObjKey)> {
        std::mem::take(&mut self.rekeyed)
    }

    /// process_kill_object: our avatar is never killed, and neither is what
    /// it wears during a teleport or when another region than the agent's
    /// asks for it (the one left by a teleport or a border crossing):
    /// Firestorm's FSExperimentalLostAttachmentsFix, FIRE-12004, on by
    /// default. Otherwise the agent's region detaches what it says.
    fn kill_is_ignored(&self, key: &ObjKey) -> bool {
        let Some(mut idx) = self.objects.index_of(key) else {
            return false;
        };
        let Some(own) = self.objects.index_of_uuid(&self.agent_id) else {
            return false;
        };
        if idx == own {
            return true;
        }
        if Some(key.region) == self.main_region && !self.teleporting {
            return false;
        }
        for _ in 0..objects::MAX_PARENT_DEPTH {
            match self.objects.get(idx).and_then(|o| self.objects.parent_of(o)) {
                Some(p) if p == own => return true,
                Some(p) => idx = p,
                None => return false,
            }
        }
        false
    }

    /// What our avatar wore that the region it arrived in has not sent
    /// again yet (a kill ignored above, or a region slow to send it).
    ///
    /// The Legacy Viewer never drops them on a timer:
    /// LLViewerObject::setRegion (indra/newview/llviewerobject.cpp) takes
    /// the avatar's attachments along to the agent's region, and they stay
    /// until that region sends them under its own ids or kills them. Aurora
    /// removed them 15 s after the avatar came: on a busy region the whole
    /// outfit went and was built again when the objects came later
    /// (issue #3071), the Aurora bridge with it.
    ///
    /// Once the region has had `LEFT_BEHIND_AFTER`, an object still linked
    /// in the Current Outfit is asked again on its point, once
    /// (LLAttachmentsMgr::refreshAttachments, indra/newview/llattachmentsmgr.cpp,
    /// which the Legacy Viewer runs when a region kills a worn object
    /// just after a teleport), and kept until the region sends it, or the
    /// object it rezzes for that item. One taken off on purpose, no longer
    /// in the Current Outfit, or with no item of ours (temporary) is
    /// removed, as before: nothing would bring it back or take it off.
    /// A pending Current Outfit read or a missing item record is not an
    /// unlink. Keep the carried object while waiting for inventory.
    fn drop_left_behind(&mut self, now: Instant) {
        const LEFT_BEHIND_AFTER: f32 = 15.0;
        // (what is kept is looked at again this often, not every frame)
        const RECHECK: f32 = 1.0;
        let Some(avatar) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            self.forget_left_behind();
            return;
        };
        let (key, region) = (avatar.key, avatar.key.region);
        // Render-only previews have a private namespace; a simulator can
        // never confirm their arrival or require their removal.
        let stale = |w: &World, i: &usize| w.objects.get(*i).is_some_and(|o| o.key.region != region && !o.is_client_preview());
        if !self.objects.children_of(&key).iter().any(|i| stale(self, i)) {
            self.forget_left_behind();
            return;
        }
        let since = *self.left_behind_since.get_or_insert(now);
        // (not counted while the avatar itself still waits for that region)
        if key.local_id == objects::CARRIED_LOCAL_ID {
            self.left_behind_since = Some(now);
            return;
        }
        if now.duration_since(since).as_secs_f32() < LEFT_BEHIND_AFTER
            || self
                .left_behind_checked
                .is_some_and(|at| now.duration_since(at).as_secs_f32() < RECHECK)
        {
            return;
        }
        self.left_behind_checked = Some(now);
        let (left, sent): (Vec<usize>, Vec<usize>) = self.objects.children_of(&key).iter().copied().partition(|i| stale(self, i));
        // the items of the objects the region did send: a left-behind copy
        // of one of them is a ghost of what the region rezzed again
        let arrived: HashSet<Uuid> = sent.iter().filter_map(|i| self.objects.get(*i)?.attachment_item_id()).collect();
        let linked: Option<HashSet<Uuid>> = outfit::current_outfit_objects(&self.inventory).map(|ids| ids.into_iter().collect());
        let mut gone = Vec::new();
        let mut asked = Vec::new();
        for i in left {
            let Some(o) = self.objects.get(i) else { continue };
            let Some(item) = o
                .attachment_item_id()
                .filter(|item| !item.is_nil() && *item != o.full_id && !arrived.contains(item))
                .filter(|item| !self.taken_off.contains(item))
            else {
                gone.push(i);
                continue;
            };
            let Some(linked) = &linked else { continue };
            if !linked.contains(&item) {
                gone.push(i);
            } else if let Some(item) = self.inventory.items.get(&item)
                && self.left_behind_asked.insert(item.id)
            {
                let mut request = outfit::attach_request(item, self.agent_id);
                request.point = o.attachment_point();
                asked.push(request);
            }
        }
        if !asked.is_empty() {
            let names: Vec<Uuid> = asked.iter().map(|r| r.item_id).collect();
            log::info!(
                "{} worn objects not sent yet by the region arrived in: kept, asked again: {}",
                asked.len(),
                outfit::names(&self.inventory, &names)
            );
            self.outfit.commands.push(aurora_net::NetCommand::RezAttachments(asked));
        }
        if !gone.is_empty() {
            log::info!("{} worn objects not sent by the region arrived in: removed", gone.len());
            for i in gone {
                self.release_linkset_camera(i, true);
                for part in self.objects.subtree(i) {
                    if let Some(key) = self.objects.get(part).map(|o| o.key) {
                        self.gltf_overrides.remove(&key);
                    }
                }
                self.objects.remove_idx(i);
            }
            self.forget_gone_look_ats();
        }
    }

    /// Nothing is left behind any more: the next arrival starts again.
    fn forget_left_behind(&mut self) {
        self.left_behind_since = None;
        self.left_behind_checked = None;
        self.left_behind_asked.clear();
    }

    pub fn main_origin(&self) -> Option<(u32, u32)> {
        self.main_region.map(aurora_net::handle_to_origin)
    }

    /// The agent's region changes; returns whether it did. Positions are
    /// relative to it: as LLAgent::setRegion, an agent walking or flying
    /// into a neighbour keeps its place in the world, and the camera follows
    /// (`take_origin_shift`). A teleport places the agent on its arrival.
    fn set_main_region(&mut self, handle: RegionHandle) -> bool {
        let old = self.main_region.replace(handle);
        self.ensure_region(handle, (256, 256));
        if old == Some(handle) {
            return false;
        }
        self.region_left = old;
        // LLEnvironment::onRegionChange: experience environments do not
        // survive a teleport or a region crossing
        if old.is_some() {
            self.eep.clear_experience(Uuid::nil(), eep_env::TRANSITION_DEFAULT);
        }
        self.objects.clear_material_previews();
        self.inventory_retried.clear();
        if let Some(old) = old {
            let (ox, oy) = aurora_net::handle_to_origin(old);
            let (nx, ny) = aurora_net::handle_to_origin(handle);
            self.scripted_camera
                .shift(Vec3::new((ox as f64 - nx as f64) as f32, (oy as f64 - ny as f64) as f32, 0.0));
        }
        if let Some(old) = old
            && self.arrived_once
            && !self.teleporting
        {
            let (ox, oy) = aurora_net::handle_to_origin(old);
            let (nx, ny) = aurora_net::handle_to_origin(handle);
            let shift = Vec3::new((ox as f64 - nx as f64) as f32, (oy as f64 - ny as f64) as f32, 0.0);
            self.agent.shift(shift);
            self.origin_shift += shift;
            self.crossing = true;
        }
        true
    }

    /// Whether the agent's position is a place in the main region. False
    /// between a teleport's change of region (TeleportFinish) and its
    /// arrival (AgentMovementComplete): `set_main_region` moves the agent
    /// with the region on a border crossing only, so until the arrival
    /// places it the position is still the one in the region left. What
    /// turns it into a global position (voice) waits for the arrival.
    pub fn agent_placed(&self) -> bool {
        self.movement_complete || !self.teleporting
    }

    /// Whether we came into the main region across its border, on foot or in
    /// a vehicle, and not by a teleport or a login: known from the change of
    /// region on, before the arrival says so.
    pub fn crossed_a_border(&self) -> bool {
        self.crossing || (self.arrived_by_crossing && !self.teleporting)
    }

    /// Whether the agent is on its way to another region: a teleport under
    /// way, or a border crossing the new region has not confirmed yet
    /// (AgentMovementComplete).
    pub fn between_regions(&self) -> bool {
        self.teleporting || self.crossing
    }

    /// How far what is kept in main-region coordinates outside the world
    /// (the camera) must move since last asked, after a border crossing.
    pub fn take_origin_shift(&mut self) -> Vec3 {
        std::mem::take(&mut self.origin_shift)
    }

    /// A teleport began or moved to its next step (LLAgent::setTeleportState,
    /// indra/newview/llagent.cpp, originally LGPL 2.1, with a state past
    /// TELEPORT_NONE, local teleports included). Firestorm hides the photo
    /// window there while FreezeTime is on, which thaws the world: the
    /// photo mode's frozen world ends at the next frame
    /// (`take_teleport_began`), so we never arrive frozen, our avatar held
    /// where it left.
    fn teleport_moved(&mut self) {
        self.teleporting = true;
        self.teleport_began = true;
    }

    /// Whether a teleport began or moved on since last asked
    /// (`teleport_moved`); a start and its arrival handled in the same
    /// frame still count.
    pub fn take_teleport_began(&mut self) -> bool {
        std::mem::take(&mut self.teleport_began)
    }

    /// Behaviour of LLAgent::teleportCore(is_local), indra/newview/llagent.cpp:
    /// track local teleports without showing progress. Intentional difference
    /// requested for Aurora: local teleports are also silent.
    pub fn begin_teleport(&mut self, show_progress: bool) {
        self.cancel_friend_join_flight();
        self.cancel_friend_join();
        self.map.cancel_avatar_teleport();
        self.teleport_moved();
        self.arrival_wait_since = None;
        self.tp_show_progress = show_progress;
        self.tp_failed = false;
        self.tp_cancel.on_request();
        self.teleport_seat_stops.clear();
        self.tp_progress = 0.05;
        self.tp_status = aurora_i18n::tr!("world-mod-requesting-teleport").into();
        if show_progress {
            self.ui_sounds.push(UiSound::TeleportOut);
        }
        self.get_off_for_teleport();
        // teleportCore: gObjectList.resetDerenderList()
        self.clear_temporary_derenders();
    }

    /// After a teleport to another region, until that region's first list of
    /// our animations (at most `OWN_ANIMATIONS_WAIT`): the list still held
    /// is the region left's. The AO's sit and stand follow the stock states
    /// of the arrival's list, as the Legacy AO's overrides do
    /// (AOEngine::override from LLVOAvatar::processAnimationStateChanges).
    /// The AO waits for that list before sending anything: its stops then
    /// reach a region that has the animations, and a stale stock sit cannot
    /// start its sit again.
    pub fn awaiting_own_animations(&self, now: Instant) -> bool {
        self.own_animations_awaited
            .is_some_and(|since| now.saturating_duration_since(since) < OWN_ANIMATIONS_WAIT)
    }

    /// Offset of a region's origin relative to the render origin (main region).
    pub fn region_offset(&self, h: RegionHandle) -> Option<Vec3> {
        if h == objects::PREVIEW_REGION {
            return Some(Vec3::ZERO);
        }
        let (mx, my) = self.main_origin()?;
        let (x, y) = aurora_net::handle_to_origin(h);
        Some(Vec3::new(x as f32 - mx as f32, y as f32 - my as f32, 0.0))
    }

    /// Our global position (meters), for picks.
    pub fn agent_global(&self) -> Option<glam::DVec3> {
        let (x, y) = self.main_origin()?;
        let p = self.agent.position;
        Some(glam::DVec3::new(x as f64 + p.x as f64, y as f64 + p.y as f64, p.z as f64))
    }

    /// The content the agent may and wants to see (LLAgentAccess), from
    /// the login reply, with the preference chosen during the session.
    pub fn agent_access(&self) -> aurora_net::search::AgentAccess {
        let mut access = self.login.as_ref().map_or_else(Default::default, |l| {
            aurora_net::search::AgentAccess::from_login(
                &l.raw["agent_access_max"].to_string_value(),
                &l.raw["agent_region_access"].to_string_value(),
            )
        });
        // a god may set and enter any rating (LLAgentAccess::canSetMaturity,
        // canAccessAdult: isGodlike() first)
        if self.god_level > 0 {
            access.max = aurora_net::search::SIM_ACCESS_ADULT;
        }
        if let Some(preferred) = self.maturity.preferred {
            access.preferred = preferred.min(access.max);
        }
        access
    }

    /// Change the content rating the agent wants (the Preferences' choice,
    /// LLAgent::handleMaturity): sent to the server, which may keep another.
    pub fn set_maturity_preference(&mut self, maturity: u8) {
        let current = self.agent_access().preferred;
        if maturity == current && self.maturity.synced() {
            return;
        }
        log::info!("maturity: asking for {}", aurora_net::search::access_short_string(maturity));
        self.maturity.request(maturity, current);
    }

    /// The server's answer about the preference: on a failure the teleport
    /// waiting for it ends and MaturityChangeError says what the server
    /// kept (reportPreferredMaturityError).
    fn on_maturity_answer(&mut self, result: Option<u8>) {
        let held = self.maturity.holds_teleport();
        if let maturity::Outcome::Failed { preferred, actual } = self.maturity.answer(result) {
            log::warn!(
                "maturity: the server keeps {} instead of {}",
                aurora_net::search::access_short_string(actual),
                aurora_net::search::access_short_string(preferred)
            );
            if held {
                self.teleporting = false;
                self.tp_show_progress = false;
            }
            let name = |m: u8| crate::ui::bars::maturity_name(m).to_lowercase();
            self.notifications.push(
                notifications::Kind::Alert,
                aurora_i18n::tr!("world-maturity-change-error-title"),
                aurora_i18n::tr!("world-maturity-change-error", preferred = name(preferred), actual = name(actual)),
                notifications::Data::None,
            );
        }
    }

    /// Every classified category of the grid, (id, name) by id.
    pub fn classified_categories(&self) -> Vec<(u32, String)> {
        let mut v: Vec<(u32, String)> = self
            .login
            .as_ref()
            .map(|l| {
                l.raw["classified_categories"]
                    .as_array()
                    .iter()
                    .map(|c| (c["category_id"].as_i32().max(0) as u32, c["category_name"].to_string_value()))
                    .filter(|(id, name)| *id != 0 && !name.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Classified categories of the grid (login "classified_categories").
    pub fn classified_category(&self, id: u32) -> String {
        self.login
            .as_ref()
            .and_then(|l| {
                l.raw["classified_categories"]
                    .as_array()
                    .iter()
                    .find(|c| c["category_id"].as_i32() == id as i32)
                    .map(|c| c["category_name"].to_string_value())
            })
            .unwrap_or_default()
    }

    pub fn main(&self) -> Option<&Region> {
        self.main_region.and_then(|h| self.regions.get(&h))
    }

    /// LLViewerRegion::canManageEstate (Second Life viewer,
    /// indra/newview/llviewerregion.cpp): a god, an estate manager of the
    /// region or its owner.
    pub fn can_manage_estate(&self, h: RegionHandle) -> bool {
        self.god_level > 0
            || self
                .regions
                .get(&h)
                .and_then(|r| r.info.as_ref())
                .is_some_and(|i| i.is_estate_manager || i.owner == self.agent_id)
    }

    /// Whether a teleport to coordinates in that region lands where asked:
    /// its REGION_FLAGS_ALLOW_DIRECT_TELEPORT (Second Life viewer,
    /// indra/llmessage/llregionflags.h), or an estate manager's override.
    /// A region whose handshake has not come yet is left to the simulator.
    ///
    /// Only Second Life's flags are trusted: OpenSim's statistics message
    /// rebuilds them without this one (`EstateManagementModule.
    /// GetRegionFlags`), replacing the handshake's true value every few
    /// seconds. Elsewhere the simulator decides, as the reference viewers
    /// always let it.
    pub fn allows_direct_teleport(&self, h: RegionHandle, second_life: bool) -> bool {
        if !second_life {
            return true;
        }
        let flags = self.regions.get(&h).and_then(|r| r.info.as_ref()).map(|i| i.region_flags);
        Self::direct_teleport_allowed(flags, self.can_manage_estate(h))
    }

    fn direct_teleport_allowed(region_flags: Option<u32>, manages_estate: bool) -> bool {
        manages_estate || region_flags.is_none_or(|f| f & aurora_net::region_flags::ALLOW_DIRECT_TELEPORT != 0)
    }

    /// The handle of the known region holding the global point under
    /// `origin` plus `pos`, else `origin` itself: a large region's interior
    /// 256 m tiles are not regions of their own.
    pub fn containing_region(&self, origin: RegionHandle, pos: Vec3) -> RegionHandle {
        self.region_at_offset(origin, pos).map_or(origin, |(r, _)| r.handle)
    }

    /// Cached inventory can precede arrival and the login seed's services.
    /// Match Session::EditInventory's metadata-write/readback preconditions:
    /// the fetch service alone, as a grid without AIS edits over the circuit.
    pub fn inventory_writable(&self) -> bool {
        self.movement_complete
            && !self.teleporting
            && self.inventory.held.is_none()
            && self
                .main()
                .is_some_and(|region| region.caps.get("FetchInventoryDescendents2").is_some_and(|url| !url.is_empty()))
    }

    /// Whether we bake our own avatar: the region does not
    /// (`UpdateAvatarAppearance`) but takes our bakes (`UploadBakedTexture`).
    /// Only on the region's full answer: a neighbour's first seed answer can
    /// stand for the main region's for a while after a crossing (#750), and
    /// a partial one must never make a region that bakes get our own bakes.
    pub fn bakes_locally(&self) -> bool {
        self.main().is_some_and(|region| aurora_net::local_bakes::supported(&region.caps))
    }

    /// `inventory_writable` on a grid with AIS, for what must stay away from
    /// the others (the bridge: FSLSLBridge does not create itself on OpenSim).
    pub fn inventory_writable_with_ais(&self) -> bool {
        self.inventory_writable()
            && self
                .main()
                .is_some_and(|region| region.caps.get("InventoryAPIv3").is_some_and(|url| !url.is_empty()))
    }

    /// What a grid without AIS needs of the local inventory to carry out a
    /// command (operations.rs `Known`), as it leaves for the session.
    pub fn prepare_inventory_command(&self, cmd: &mut aurora_net::NetCommand) {
        match cmd {
            aurora_net::NetCommand::EditInventory { change, .. } => {
                for op in &change.operations {
                    let aurora_net::inventory::operations::Operation::Patch { id, folder, .. } = op else {
                        continue;
                    };
                    if *folder {
                        if let Some(known) = self.inventory.folders.get(id) {
                            change.known.folders.insert(*id, known.info.clone());
                        }
                    } else if let Some(known) = self.inventory.items.get(id) {
                        change.known.items.insert(*id, known.clone());
                    }
                }
            }
            aurora_net::NetCommand::UpdateOutfitCategory { change, .. } => {
                change.type_default = self.inventory.folders.get(&change.folder).map(|known| known.info.type_default);
            }
            _ => {}
        }
    }

    pub fn main_water_height(&self) -> f32 {
        self.main().and_then(|r| r.info.as_ref()).map(|i| i.water_height).unwrap_or(20.0)
    }

    fn inventory_cache_path(&self) -> Option<std::path::PathBuf> {
        // The fetch demo starts cold on purpose: a cache from an earlier run
        // would restore the folders and the walk would have nothing to load.
        if std::env::var_os("AURORA_DEMO").is_some() && inventory::demo::big().is_some_and(|big| big.fetch) {
            return None;
        }
        let dir = self.cache_dir.as_ref()?;
        (!self.agent_id.is_nil()).then(|| crate::cache::path(dir, "inventory", &self.agent_id, "inv"))
    }

    /// Apply the inventory cache once its thread has read it (every frame
    /// after the login reply), then let the waiting folder requests go.
    pub fn poll_inventory_cache(&mut self) {
        let Some((reader, since)) = &self.inventory_cache else {
            return;
        };
        let cache = match reader.try_recv() {
            Ok(cache) => cache,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            Err(crossbeam_channel::TryRecvError::Disconnected) => None,
        };
        let waited = since.elapsed().as_secs_f32() * 1000.0;
        let t = Instant::now();
        let folders = cache.map_or(0, |c| self.inventory.apply_cache(c));
        log::info!(
            "inventory cache: {folders} folders up to date (read in {waited:.0} ms off the main thread, applied in {:.1} ms)",
            t.elapsed().as_secs_f32() * 1000.0
        );
        self.inventory_cache = None;
        self.inventory.release_requests();
    }

    /// The background inventory fetch's reads for this frame. It starts once
    /// the cache is applied (the folders it restored need no fetch) and the
    /// agent's region has its capabilities.
    pub fn pump_inventory_background(&mut self) -> Vec<aurora_net::NetCommand> {
        if self.inventory_cache.is_some() || self.inventory.root.is_nil() || self.main().is_none_or(|r| r.caps.is_empty()) {
            return Vec::new();
        }
        self.inventory_background.start(&self.inventory);
        self.inventory.repair_lost_hierarchy();
        // OpenSim has no AIS: FetchInventoryDescendents2 reads one level
        self.inventory_background
            .set_legacy(!self.main_has_cap("InventoryAPIv3"), !self.main_has_cap("LibraryAPIv3"));
        // (items a busy server would not give are asked again after their
        // pause, whether or not another read comes)
        self.inventory.expire_given_up(std::time::Instant::now());
        let commands = self.inventory_background.pump(&mut self.inventory, self.agent_id);
        self.inventory.set_background_idle(self.inventory_background.is_idle());
        commands
    }

    /// The background inventory walk's state (Dev Toolbox N4).
    pub fn inventory_loading_report(&self) -> String {
        self.inventory_background.report(&self.inventory, std::time::Instant::now())
    }

    /// Persist the fetched inventory (next login skips unchanged folders).
    pub fn save_inventory_cache(&self) {
        // not applied yet: the file holds more than the inventory in memory
        if self.inventory_cache.is_some() && !self.inventory.outgoing.has_originals() {
            return;
        }
        if let Some(path) = self.inventory_cache_path() {
            self.inventory.save_cache(&path);
        }
    }

    pub fn viewer_asset_url(&self) -> Option<String> {
        if let Some(u) = self.main().and_then(|r| r.caps.get("ViewerAsset")) {
            return Some(u.clone());
        }
        self.regions.values().find_map(|r| r.caps.get("ViewerAsset").cloned())
    }

    /// The agent stands inside its region (process_enable_simulator: with
    /// the neighbours off, they still connect while crossing a border).
    pub fn agent_inside_main_region(&self) -> bool {
        let Some(r) = self.main_region.and_then(|h| self.regions.get(&h)) else {
            return true;
        };
        let p = self.agent.position;
        p.x >= 0.0 && p.y >= 0.0 && p.x < r.heightmap.size_x as f32 && p.y < r.heightmap.size_y as f32
    }

    /// Terrain height under a render-space position.
    pub fn ground_height(&self, p: Vec3) -> Option<f32> {
        for r in self.regions.values() {
            let off = self.region_offset(r.handle)?;
            let lx = p.x - off.x;
            let ly = p.y - off.y;
            if lx >= 0.0 && ly >= 0.0 && lx < r.heightmap.size_x as f32 && ly < r.heightmap.size_y as f32 {
                return Some(r.heightmap.sample(lx, ly));
            }
        }
        None
    }

    /// The water height of the loaded region under a render-space position
    /// (its own, as scene/water.rs draws it), None outside them.
    pub fn water_height_at(&self, p: Vec3) -> Option<f32> {
        self.regions.values().find_map(|r| {
            let off = self.region_offset(r.handle)?;
            let (lx, ly) = (p.x - off.x, p.y - off.y);
            let inside = lx >= 0.0 && ly >= 0.0 && lx < r.heightmap.size_x as f32 && ly < r.heightmap.size_y as f32;
            inside.then(|| r.info.as_ref().map(|i| i.water_height)).flatten()
        })
    }

    /// Lowest height the centre of an avatar can be drawn at, `local` being
    /// its position in its region: LLViewerObject::interpolateLinearMotion
    /// keeps an extrapolated avatar half its height above the land.
    pub fn avatar_floor(&self, o: &Object, local: Vec3) -> Option<f32> {
        let off = self.region_offset(o.key.region)?;
        Some(self.ground_height(off + local)? + 0.5 * o.scale.z)
    }

    /// LLAgent::propagate (indra/newview/llagent.cpp): holding descend near
    /// the floor ends flight below 4 m/s horizontally. Resolve terrain and
    /// the simulator's object contact plane as LLWorld::resolveStepHeightGlobal
    /// does (llworld.cpp), with LLVOAvatar's 0.25 m foot tolerance.
    pub fn auto_land(&mut self, input: &crate::agent::MoveInput) {
        if !self.agent.flying
            || !input.down
            || input.up
            || self.agent.is_sitting()
            || !self.movement_complete
            || self.teleporting
            || self.crossing
            || !self.agent.velocity.is_finite()
            || self.agent.velocity.truncate().length_squared() >= 16.0
        {
            return;
        }
        let Some(avatar) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return;
        };
        // Use physical reports, never the prediction's lead, visual hover or
        // animated feet: these must not end a flight ahead of its support.
        let position = self.agent.server_pos;
        let height = avatar.scale.z;
        if Some(avatar.key.region) != self.main_region || !position.is_finite() || !height.is_finite() || height <= 0.0 {
            return;
        }
        let terrain = self.ground_height(position).filter(|z| z.is_finite());
        let contact = avatar
            .foot_plane
            .filter(|p| p.is_finite() && p.z > 0.1)
            // The plane is n.p = w, in main-region coordinates. The 5 cm
            // allowance follows resolveStepHeightGlobal's Havok correction.
            .map(|p| (p.w - p.x * position.x - p.y * position.y - 0.05) / p.z)
            .filter(|z| z.is_finite());
        let floor = match (terrain, contact) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if floor.is_some_and(|floor| position.z - height * 0.5 - floor <= 0.25) {
            // Clearing FLY is sufficient; STOP would brake the remaining momentum.
            self.agent.flying = false;
        }
    }

    /// Let the clocks of the regions run up to `now` (motion.rs): each at
    /// the time dilation of its simulator, slowing to a stop when its
    /// circuit goes silent. A region without a simulator in `sims` (the
    /// offline demo, a region parked or just announced) runs at full rate.
    /// Corrections that have faded end here, and so do the waits of our
    /// transform edits for their answer (edit_echo.rs). Then the roots
    /// avatars sit on take a step of their damping, those `selected` in the
    /// build tools excepted (ObjectStore::damp_seats).
    pub fn advance_motion(
        &mut self,
        now: Instant,
        sims: &[aurora_net::stats::SimulatorMotion],
        selected: impl Fn(&ObjKey) -> bool,
        view: impl Fn(usize) -> Option<motion::DampingView>,
    ) {
        let dt = now.saturating_duration_since(self.motion_tick).as_secs_f64();
        object_motion_trace::poll();
        self.motion_tick = now;
        for &handle in self.regions.keys() {
            let rate = sims
                .iter()
                .find(|s| s.handle == Some(handle))
                .map_or(1.0, |s| motion::clock_rate(s.time_dilation, s.packet_age()));
            self.objects.advance_motion(handle, dt * f64::from(rate));
            self.objects.note_motion_tick(now, handle, rate);
        }
        self.objects.damp_drawables(dt as f32, &selected, view);
        self.objects.expire_corrections(now);
        self.objects.expire_sent_edits(now);
        self.objects.damp_seats(now, dt as f32, selected);
    }

    /// The objects the simulator killed (process_kill_object,
    /// indra/newview/llviewermessage.cpp, originally LGPL 2.1).
    fn kill_objects(&mut self, handle: RegionHandle, local_ids: &[u32]) {
        let land_watches = self.land.watches(handle);
        let mut land_changed = false;
        for &id in local_ids {
            let key = ObjKey {
                region: handle,
                local_id: id,
            };
            if self.kill_is_ignored(&key) {
                continue;
            }
            self.derender.forget_key(&key);
            land_changed |= land_watches
                && self
                    .objects
                    .index_of(&key)
                    .and_then(|i| self.objects.get(i))
                    .is_some_and(|o| !o.is_avatar());
            if let Some(i) = self.objects.index_of(&key) {
                self.rlva_attachment_killed(i);
                self.unregister_attachment(i);
                // (who sits on it stays, with what it wears: the
                // simulator does not send them again)
                self.get_off_linkset(i);
                let subtree = self.objects.subtree(i);
                for &child in &subtree {
                    if let Some((source, key)) = self.objects.get(child).map(|o| (o.full_id, o.key)) {
                        self.scripted_camera.clear(source);
                        self.stop_motion_from_source(source);
                        // (LLViewerRegion::killCacheEntry, Second Life viewer,
                        // indra/newview/llviewerregion.cpp, each child too:
                        // its local id may be another object's next)
                        self.gltf_overrides.remove(&key);
                    }
                }
                // (an avatar leaving, an object deleted or taken, a
                // worn item taken off)
                self.objects.killed.push(subtree);
            }
            self.objects.remove(&key);
            // a cache hit replays the cached ones, a full update comes with them
            self.gltf_overrides.remove(&key);
        }
        self.forget_gone_look_ats();
        if land_changed {
            self.land.objects_changed(handle, Instant::now());
        }
    }

    /// While the photo mode holds the world still (issue #1154), what the
    /// simulator kills stays drawn until the thaw, like the moves it
    /// reports (`ObjectStore::hold_poses`): a derezzed prop, a temporary
    /// object or an avatar leaving does not spoil the shot being lined up.
    /// What the user does goes at once: what our avatar wears (an
    /// attachment taken off) and the objects we own (deleted or taken).
    /// The Legacy Viewer's FreezeTime still removes them: a visible
    /// difference asked for by the testers. Returns the kills to apply now.
    fn hold_kills(&mut self, handle: RegionHandle, local_ids: Vec<u32>) -> Vec<u32> {
        if !self.objects.holds_poses() {
            return local_ids;
        }
        let own = self.objects.index_of_uuid(&self.agent_id);
        let mut now = Vec::new();
        for id in local_ids {
            let key = ObjKey {
                region: handle,
                local_id: id,
            };
            let held = self.objects.index_of(&key).and_then(|idx| {
                let o = self.objects.get(idx)?;
                // (UpdateFlags tells it in every update; the owner only
                // comes with a sound or particles)
                let ours = o.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER != 0
                    || o.owner_id == self.agent_id
                    || own.is_some_and(|own| self.hangs_from(idx, own));
                (!ours).then_some(o.full_id)
            });
            match held {
                Some(full_id) => self.held_kills.push((key, full_id)),
                None => now.push(id),
            }
        }
        now
    }

    /// The kill of the couple partner's avatar is held: the animation
    /// editor keeps posing them after they left (a teleport, a log-off),
    /// as they were, standing still. Their consent still applies: a
    /// withdrawal ends couple mode, which lets them go (`set_couple_partner`).
    /// Returns the kills to apply now.
    fn hold_partner(&mut self, handle: RegionHandle, local_ids: Vec<u32>) -> Vec<u32> {
        let Some(partner) = self.couple_partner else { return local_ids };
        let mut now = Vec::with_capacity(local_ids.len());
        for id in local_ids {
            let key = ObjKey {
                region: handle,
                local_id: id,
            };
            let held = self
                .objects
                .index_of(&key)
                .filter(|idx| self.objects.get(*idx).is_some_and(|o| o.full_id == partner && o.is_avatar()));
            match held {
                Some(idx) => {
                    if let Some(object) = self.objects.get_mut(idx) {
                        object.velocity = Vec3::ZERO;
                        object.acceleration = Vec3::ZERO;
                        object.angular_velocity = Vec3::ZERO;
                    }
                    log::info!("couple partner left: kept drawn while the animation editor poses them");
                    self.held_partner.push((key, partner));
                }
                None => now.push(id),
            }
        }
        now
    }

    /// The region-space move of Person B's body, for a body whose skeleton
    /// model is now `model`: back to where they stood when couple mode took
    /// them, whatever they do in the world since, then by `couple_place`,
    /// the turn about their pelvis. Avatar Studio's Hover Height lifts B
    /// by `couple_hover` (the agent's own hover unless B has one). None for anyone else,
    /// or when B is drawn where the world has them.
    pub fn couple_shift(&self, id: Uuid, model: glam::Mat4) -> Option<glam::Mat4> {
        let lift = if self.avatar_studio { self.couple_hover } else { 0.0 };
        self.couple_shift_lifted(id, model, lift)
    }

    /// `couple_shift` without the Studio's display lift: where B stands
    /// for the couple's placement note, which leaves A's lift out too.
    pub fn couple_move(&self, id: Uuid, model: glam::Mat4) -> Option<glam::Mat4> {
        self.couple_shift_lifted(id, model, 0.0)
    }

    fn couple_shift_lifted(&self, id: Uuid, model: glam::Mat4, lift: f32) -> Option<glam::Mat4> {
        if self.couple_partner != Some(id) {
            return None;
        }
        let (mut offset, yaw) = self.couple_place;
        if lift.is_finite() {
            offset.z += lift;
        }
        if !offset.is_finite() || !yaw.is_finite() || model.determinant().abs() <= 1e-8 {
            return None;
        }
        let base = self.couple_base(id).unwrap_or(model);
        let pelvis = base.transform_point3(self.avatar_lib.pelvis);
        let placed =
            glam::Mat4::from_translation(pelvis + offset) * glam::Mat4::from_rotation_z(yaw) * glam::Mat4::from_translation(-pelvis) * base;
        // where the body is drawn, from where the world has it now
        let shift = placed * model.inverse();
        (shift.is_finite() && !shift.abs_diff_eq(glam::Mat4::IDENTITY, 1e-5)).then_some(shift)
    }

    /// Person B's body as couple mode holds it, before `couple_place`: the
    /// skeleton model they had when they became B.
    pub fn couple_base(&self, id: Uuid) -> Option<glam::Mat4> {
        match self.couple_anchor {
            Some((anchored, model)) if anchored == id && self.couple_partner == Some(id) => Some(model),
            _ => self.avatar_models.get(&id).copied(),
        }
    }

    /// The animation editor's couple partner, each frame. A partner whose
    /// kill was held goes once they are no longer the partner, unless their
    /// key went to another object since (they came back).
    pub fn set_couple_partner(&mut self, partner: Option<Uuid>) {
        self.couple_partner = partner;
        // B is held where they stood when they became B (their model once
        // the scene has one)
        match partner {
            Some(id) if self.couple_anchor.is_none_or(|(anchored, _)| anchored != id) => {
                self.couple_anchor = self.avatar_models.get(&id).map(|model| (id, *model));
            }
            None => self.couple_anchor = None,
            _ => {}
        }
        if self.held_partner.is_empty() {
            return;
        }
        let (keep, release): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_partner)
            .into_iter()
            .partition(|(_, id)| Some(*id) == partner);
        self.held_partner = keep;
        for (key, id) in release {
            if self
                .objects
                .index_of(&key)
                .and_then(|i| self.objects.get(i))
                .is_some_and(|o| o.full_id == id)
            {
                self.kill_objects(key.region, &[key.local_id]);
            }
        }
    }

    /// `idx` is `ancestor` or hangs from it (a prim of what an avatar wears).
    fn hangs_from(&self, mut idx: usize, ancestor: usize) -> bool {
        for _ in 0..64 {
            if idx == ancestor {
                return true;
            }
            match self.objects.get(idx).and_then(|o| self.objects.parent_of(o)) {
                Some(p) => idx = p,
                None => return false,
            }
        }
        false
    }

    /// Freeze the world at `at` for a photo, or thaw it (issue #1154,
    /// LLFloater360Capture::freezeWorld, indra/newview/llfloater360capture.cpp,
    /// originally LGPL 2.1): the objects and the avatars that move keep their
    /// place, ours with them (the agent places it, not a report).
    pub fn freeze_motion(&mut self, at: Option<Instant>) {
        let Some(at) = at else {
            self.objects.release_poses();
            // what left meanwhile goes now, unless its key went to another
            // object since (a new rez, or the same avatar back at another key)
            let kills = std::mem::take(&mut self.held_kills);
            if !kills.is_empty() {
                log::info!("world thawed: {} objects killed meanwhile removed", kills.len());
            }
            for (key, id) in kills {
                if self
                    .objects
                    .index_of(&key)
                    .and_then(|i| self.objects.get(i))
                    .is_some_and(|o| o.full_id == id)
                {
                    self.kill_objects(key.region, &[key.local_id]);
                }
            }
            return;
        };
        let own = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|idx| self.objects.get(idx))
            .filter(|o| o.parent_id == 0 && self.agent.has_local_control())
            .and_then(|o| {
                Some((
                    o.key,
                    (self.agent.position - self.region_offset(o.key.region)?, self.agent.body_rotation()),
                ))
            });
        self.objects.hold_poses(at, own);
    }

    /// A region that blocks flying lands our avatar when it arrives there or
    /// when the region's flags change (process_agent_movement_complete and
    /// process_region_info, indra/newview/llviewermessage.cpp): a flight
    /// restored at login, or carried into a no-fly region, ends. Not under
    /// the fly override: setFlying(canFly()) keeps the flight there.
    fn land_if_fly_blocked(&mut self, handle: RegionHandle) {
        let blocked = !self.fly_override
            && Some(handle) == self.main_region
            && self
                .regions
                .get(&handle)
                .and_then(|r| r.info.as_ref())
                .is_some_and(|i| i.region_flags & aurora_net::region_flags::BLOCK_FLY != 0);
        if blocked && self.agent.flying {
            log::info!("region {handle:x} blocks flying: landing");
            self.agent.flying = false;
        }
    }

    /// LLViewerObject::interpolateLinearMotion terrain and visible-region
    /// constraints. The default Firestorm crossing fix is disabled, so known
    /// neighboring regions do not impose a separate prediction time limit.
    pub fn predict_agent(&mut self, time_dilation: f32, packet_age: f32) {
        // (a border crossing does not stop the agent while the new region
        // completes the move)
        if !self.agent.has_local_control() || !(self.movement_complete || self.crossing) {
            return;
        }
        let start = self.agent.predicted_position();
        self.agent.predict(time_dilation, packet_age);
        let mut end = self.agent.predicted_position();
        if end == start {
            return;
        }
        let half_height = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|idx| self.objects.get(idx))
            .map_or(0.84, |o| 0.5 * o.scale.z);
        if let Some(ground) = self.ground_height(end) {
            end.z = end.z.max(ground + half_height);
        }
        let clipped = self.clip_to_visible_regions(start, end);
        self.agent.constrain_prediction(clipped, clipped != end);
    }

    /// When our avatar's report counts from: with Aurora's movement, when
    /// the network read it (item 6 of the network audit); with Firestorm's,
    /// the frame that applies it, as on Firestorm (`mLastInterpUpdateSecs`).
    /// The other objects take the reading time in both (`ObjectStore::report_clock`).
    fn agent_report_time(&self) -> Instant {
        match self.received {
            Some(received) if self.agent.predicting() => received,
            _ => Instant::now(),
        }
    }

    /// Keep the prediction's lead of our avatar (own_motion.rs) where the
    /// simulator could take it: in the regions we know, and on the land,
    /// whose slope it follows when walking.
    pub fn constrain_agent_lead(&mut self) {
        let lead = self.agent.wanted_lead();
        if lead == Vec3::ZERO {
            self.agent.set_lead(Vec3::ZERO);
            return;
        }
        let from = self.agent.predicted_position();
        let mut to = self.clip_to_visible_regions(from, from + lead);
        let half_height = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|idx| self.objects.get(idx))
            .map_or(0.84, |o| 0.5 * o.scale.z);
        let (here, there) = (self.ground_height(from), self.ground_height(to));
        if let (Some(here), Some(there)) = (here, there) {
            if !self.agent.flying && from.z - (here + half_height) < 0.3 {
                // walking: up and down the slope, as the simulator will
                to.z += there - here;
            }
            to.z = to.z.max(there + half_height);
        }
        self.agent.set_lead(to - from);
    }

    /// Start or stop our walk, run, crouch and fly animations with the keys
    /// (`intent`), with Aurora's movement on; off, or seated, in a teleport
    /// or before the arrival, the simulator's signals as they are.
    /// `window`: how long a local start or stop waits for the simulator.
    pub fn update_own_locomotion(
        &mut self,
        intent: Option<crate::own_motion::Intent>,
        window: f32,
        now: Instant,
        ao_basis: Option<PlayingAnimation>,
    ) {
        let standing = self.agent.has_local_control() && !self.agent.ground_sit;
        if !self.agent.predicting() || !standing || self.teleporting || !self.movement_complete {
            self.own_locomotion.reset();
            self.own_drawn = None;
            return;
        }
        let base = self.animations.get(&self.agent_id).map(Vec::as_slice).unwrap_or_default();
        // The AO can stop a replaced stock clip on the simulator. Retain its
        // semantic basis for local key-release prediction without altering the
        // received animation list or overriding a newer simulator state.
        let basis;
        let base = if let Some(signal) = ao_basis.filter(|_| {
            !base
                .iter()
                .any(|a| crate::ao::State::from_motion(a.id).is_some_and(|s| s != crate::ao::State::Typing))
        }) {
            basis = base.iter().copied().chain(std::iter::once(signal)).collect::<Vec<_>>();
            basis.as_slice()
        } else {
            base
        };
        // the walk goes on while the drawn avatar glides to its stop: the
        // feet do not slide
        let gliding = self.agent.drawn_velocity().truncate().length() > GLIDE_WALKING;
        let wanted = crate::own_motion::locomotion_animation(intent).or(if gliding { self.own_locomotion.wanted() } else { None });
        let moving = crate::own_motion::Moving {
            flying: self.agent.flying,
            // (the simulator's last report: does it still move our avatar)
            simulator: self.agent.velocity.truncate().length() > GLIDE_WALKING,
            drawn: gliding,
        };
        self.own_drawn = self.own_locomotion.overlay(base, wanted, moving, window, now);
    }

    /// Native Movelock must not force Standing while either the simulator or
    /// the drawn avatar is still coasting. Share the ordinary walk-stop speed;
    /// airborne anchoring also waits for vertical flight motion to settle.
    pub fn own_motion_moving(&self) -> bool {
        let speed_squared = |v: Vec3| {
            if self.agent.flying {
                v.length_squared()
            } else {
                v.truncate().length_squared()
            }
        };
        speed_squared(self.agent.velocity).max(speed_squared(self.agent.settling_velocity())) > GLIDE_WALKING.powi(2)
    }

    /// Our avatar's signals as the AO and the pose take them: the
    /// simulator's, with the keys' walk or stop over them
    /// (`update_own_locomotion`).
    pub fn own_signals(&self) -> &[PlayingAnimation] {
        match &self.own_drawn {
            Some(drawn) => drawn,
            None => self.animations.get(&self.agent_id).map(Vec::as_slice).unwrap_or_default(),
        }
    }

    /// Port of LLWorld::clipToVisibleRegions (indra/newview/llworld.cpp,
    /// originally LGPL 2.1). Coordinates here are relative to our main region.
    pub(crate) fn clip_to_visible_regions(&self, start: Vec3, end: Vec3) -> Vec3 {
        let region_at = |p: Vec3| {
            self.regions.values().find_map(|r| {
                let origin = self.region_offset(r.handle)?;
                let size = Vec3::new(r.heightmap.size_x as f32, r.heightmap.size_y as f32, 0.0);
                let local = p - origin;
                (local.x >= 0.0 && local.y >= 0.0 && local.x < size.x && local.y < size.y).then_some((origin, size))
            })
        };
        if region_at(end).is_some() {
            return end;
        }
        let Some((origin, size)) = region_at(start) else {
            return start;
        };
        let delta = end - start;
        let abs_delta = delta.abs();
        let local = end - origin;
        let factor = if local.x < 0.0 {
            if local.y < local.x {
                -local.y / abs_delta.y
            } else {
                -local.x / abs_delta.x
            }
        } else if local.x > size.x {
            if local.y > local.x {
                (local.y - size.y) / abs_delta.y
            } else {
                (local.x - size.x) / abs_delta.x
            }
        } else if local.y < 0.0 {
            -local.y / abs_delta.y
        } else if local.y > size.y {
            (local.y - size.y) / abs_delta.y
        } else {
            1.0
        };
        let mut clipped = local - delta * factor;
        clipped.x = clipped.x.clamp(0.0, size.x - 1e-5);
        clipped.y = clipped.y.clamp(0.0, size.y - 1e-5);
        clipped.z = clipped.z.clamp(0.0, self.max_object_height() - 1e-5);
        origin + clipped
    }

    /// Like LLWorld::getRegionFromPosAgent (indra/newview/llworld.cpp), but
    /// ChatFromSimulator positions are relative to the sending circuit's
    /// region (message_template.msg), not the agent's current region.
    /// Returns the known region under that position and its local position.
    fn region_at_offset(&self, origin: RegionHandle, pos: Vec3) -> Option<(&Region, Vec3)> {
        if !pos.is_finite() {
            return None;
        }
        let x = (origin >> 32) as f64 + f64::from(pos.x);
        let y = (origin & 0xffff_ffff) as f64 + f64::from(pos.y);
        self.regions.iter().find_map(|(&handle, r)| {
            let (x0, y0) = ((handle >> 32) as f64, (handle & 0xffff_ffff) as f64);
            let (w, d) = (f64::from(r.heightmap.size_x), f64::from(r.heightmap.size_y));
            (x >= x0 && x < x0 + w && y >= y0 && y < y0 + d).then(|| (r, Vec3::new((x - x0) as f32, (y - y0) as f32, pos.z)))
        })
    }

    /// The object of a chat line about to be pushed, for its name's
    /// inspector (`AppLink::ObjectIm`): kept while the line is. Returns the
    /// line's time, made unique for the object so each line keeps its own.
    fn remember_chat_object(&mut self, object: crate::slapp::RemoteObject) -> SystemTime {
        let mut time = SystemTime::now();
        while self.chat_objects.contains_key(&(object.id, time)) {
            time += std::time::Duration::from_micros(1);
        }
        if self.chat_objects.len() >= MAX_CHAT {
            let retained: HashSet<_> = self.chat.iter().map(|line| (line.source, line.time)).collect();
            self.chat_objects.retain(|key, _| retained.contains(key));
        }
        self.chat_objects.insert((object.id, time), object);
        time
    }

    /// The origin kept with an object's chat line (owner, location).
    pub fn chat_object(&self, line: &ChatLine) -> Option<&crate::slapp::RemoteObject> {
        self.chat_objects.get(&(line.source, line.time))
    }

    fn push_chat(&mut self, line: ChatLine) {
        if self.counts_as_unread(line.kind) {
            self.chat_badge += 1;
        }
        self.nearby_push(line);
        self.chat_unread += 1;
    }

    /// A line of this kind raises the nearby chat's unread count: a
    /// resident's or an object's, never a notice of the viewer (a friend
    /// online or offline, the radar, a teleport).
    fn counts_as_unread(&self, kind: ChatKind) -> bool {
        kind != ChatKind::System && self.alerts(kind)
    }

    /// A line of this kind may alert (keyword sound, flash, system
    /// notification): always, or only a person's while the option asks for
    /// it (#741).
    pub(crate) fn alerts(&self, kind: ChatKind) -> bool {
        !(self.quiet_automated_chat && kind.is_automated())
    }

    /// A keyword in a line of this kind alerts: as `alerts`, or whoever says
    /// it while the second option asks for it (#6291), as in Firestorm, which
    /// has no quiet option and alerts on every line.
    pub(crate) fn keyword_alerts(&self, kind: ChatKind) -> bool {
        self.compact_keyword_alerts || self.alerts(kind)
    }

    /// The nearby chat is read.
    pub fn nearby_read(&mut self) -> usize {
        self.chat_badge = 0;
        std::mem::take(&mut self.chat_unread)
    }

    /// Count on the Conversations button of the bottom bar: the unread IMs,
    /// group chats and conferences, like Firestorm's chiclet counters. Nearby
    /// chat keeps its own counter in the conversation list only, or a busy
    /// region would never let the button rest.
    pub fn conversations_badge(&self) -> usize {
        self.social.total_unread()
    }

    /// Ask for an avatar's profile (once).
    pub fn want_profile(&mut self, id: Uuid) {
        self.profiles.want(id);
    }

    /// Profiles to request now.
    pub fn take_profile_requests(&mut self) -> Vec<Uuid> {
        self.profiles.take_requests()
    }

    /// Pick deletions, classifieds and friend rights changed from a profile window:
    /// the local copy follows before the command is sent.
    pub fn profile_command(&mut self, cmd: &aurora_net::NetCommand) {
        use aurora_net::NetCommand;
        match cmd {
            NetCommand::PickDelete(id) => self.profiles.pick_deleted(self.agent_id, *id),
            NetCommand::ClassifiedDelete(id) => self.profiles.classified_deleted(self.agent_id, *id),
            NetCommand::ClassifiedUpdate(c) => self.profiles.classified_saved(self.agent_id, (**c).clone()),
            NetCommand::GrantUserRights { friend, rights } => {
                if let Some(f) = self.social.friends.iter_mut().find(|f| f.id == *friend) {
                    f.rights_given = *rights;
                }
                self.status.rights_set_by_hand(*friend, *rights);
            }
            _ => {}
        }
    }

    /// Contact set aliases into the name cache after a change (setPseudonym
    /// erases and fetches the name again in Firestorm).
    pub fn sync_contact_aliases(&mut self) {
        if self.aliases_synced == self.contact_sets.generation {
            return;
        }
        self.aliases_synced = self.contact_sets.generation;
        let aliases = self.contact_sets.pseudonyms().iter().map(|(id, a)| (*id, a.clone())).collect();
        self.social.avatar_names.set_aliases(aliases);
        self.refresh_all_inventory_offer_names();
        self.refresh_link_offer_owners(None);
    }

    /// Save profile fields (the profile window): shown at once, sent with
    /// the returned command.
    pub fn save_profile(&mut self, target: Uuid, data: aurora_llsd::Llsd) -> aurora_net::NetCommand {
        self.profiles.apply_local(target, &data);
        aurora_net::NetCommand::UpdateProfile { target, data }
    }

    /// Save a group's identity (the group window): our copy follows before
    /// the command is sent, as LLPanelGroupGeneral::apply changes
    /// LLGroupMgr's data before sendUpdateGroupInfo, which expects no reply.
    pub fn save_group_info(&mut self, group: Uuid, info: aurora_net::groups::GroupInfo) {
        if let Some(g) = self.search.groups.get_mut(&group) {
            g.charter.clone_from(&info.charter);
            g.show_in_list = info.show_in_list;
            g.insignia = info.insignia;
            g.membership_fee = info.membership_fee;
            g.open_enrollment = info.open_enrollment;
            g.allow_publish = info.allow_publish;
            g.mature_publish = info.mature_publish;
        }
        self.follow_group_insignia(group, info.insignia);
        self.group_data.update_info(group, info);
    }

    /// A group's insignia, known from its profile or saved by us: our
    /// membership (conversations, group lists) and the profiles' group
    /// lists show it, not the one of the login's AgentGroupDataUpdate (the
    /// Legacy Viewer's group icons read LLGroupMgr's latest data).
    fn follow_group_insignia(&mut self, group: Uuid, insignia: Uuid) {
        if let Some(g) = self.groups.groups.iter_mut().find(|g| g.id == group) {
            g.insignia = insignia;
        }
        self.profiles.group_insignia(group, insignia);
    }

    /// LLExperienceLog::notify (the ExperienceEvent notification).
    pub fn notify_experience_event(&mut self, entry: &experience_log::LogEntry) {
        let experience = self
            .experiences
            .details
            .get(&entry.experience)
            .filter(|d| !d.invalid() && !d.name.trim().is_empty())
            .map_or_else(|| entry.experience.to_string(), |d| d.name.trim().to_owned());
        let what = experience_log::permission_long(entry.permission);
        let text = aurora_i18n::tr!(
            "ui-experiences-log-notice",
            what = what,
            experience = experience,
            object = dialog_names::shown(&entry.object_name).into_owned(),
            parcel = entry.parcel_name.clone()
        );
        self.system_message(text.to_string());
    }

    /// The Legacy Viewer's InventoryLimitReachedAIS alert, once per session.
    fn announce_inventory_limit(&mut self) {
        let (folders, status) = self.inventory_background.take_too_big();
        if folders.is_empty() {
            return;
        }
        let body = match status {
            Some(status) => aurora_i18n::tr!("inventory-limit-body-status", status = status.to_string()),
            None => aurora_i18n::tr!("inventory-limit-body").to_string(),
        };
        log::warn!("inventory limit alert: {body}");
        self.notifications.push(
            notifications::Kind::Alert,
            aurora_i18n::tr!("inventory-limit-title"),
            body,
            notifications::Data::None,
        );
    }

    pub fn system_message(&mut self, text: impl Into<String>) {
        self.system_notice(text, notice_topics::Topic::Info);
    }

    /// set_god_level (llviewermenu.cpp): the level the region granted, said
    /// as the EnteringGodMode / LeavingGodMode notifications say it.
    pub fn set_god_level(&mut self, level: u8) {
        let old = std::mem::replace(&mut self.god_level, level);
        if old == level {
            return;
        }
        let text = if level > 0 {
            aurora_i18n::tr!("god-mode-entering", level = i64::from(level))
        } else {
            aurora_i18n::tr!("god-mode-leaving", level = i64::from(old))
        };
        log::info!("admin status: god level {old} -> {level}");
        self.system_notice(text, notice_topics::Topic::Region);
    }

    /// A notice of the viewer in the nearby chat, about `topic` (the icon
    /// of its compact row, #741).
    pub fn system_notice(&mut self, text: impl Into<String>, topic: notice_topics::Topic) {
        let line = ChatLine {
            time: SystemTime::now(),
            from: String::new(),
            text: text.into(),
            kind: ChatKind::System,
            source: Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        self.notice_topics.note(&line, topic);
        self.push_chat(line);
    }

    /// A notice of the viewer in a conversation (a call, an automatic
    /// reply), about `topic`, never unread.
    pub fn conversation_notice(&mut self, session: Uuid, text: impl Into<String>, topic: notice_topics::Topic) {
        let line = ChatLine {
            time: SystemTime::now(),
            from: String::new(),
            text: text.into(),
            kind: ChatKind::System,
            source: Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        self.notice_topics.note(&line, topic);
        self.conversation_push(session, line, false);
    }

    /// The region, made at `size` or grown to it. Grown, because events can
    /// come before the handshake that gives the size: arrival and early land
    /// made a large OpenSim region 256 x 256 for good, its land past that
    /// dropped. LLWorld::addRegion is told the size from the start.
    fn ensure_region(&mut self, h: RegionHandle, size: (u32, u32)) -> &mut Region {
        // the network layer already holds the sizes; this keeps every caller safe
        let size = (size.0.clamp(256, MAX_REGION_SIZE), size.1.clamp(256, MAX_REGION_SIZE));
        let inserted = !self.regions.contains_key(&h);
        let grew = if let Some(region) = self.regions.get_mut(&h)
            && region.heightmap.grow(size.0, size.1)
        {
            region.dirty_chunks.extend(0..region.heightmap.chunk_count());
            region.terrain_revision += 1;
            region.terrain_surface.applied = None;
            true
        } else {
            false
        };
        self.regions.entry(h).or_insert_with(|| Region {
            handle: h,
            name: String::new(),
            info: None,
            heightmap: Heightmap::new(size.0.max(256), size.1.max(256)),
            wind: Default::default(),
            dirty_chunks: HashSet::new(),
            terrain_revision: 0,
            terrain_surface: Default::default(),
            caps: Arc::new(HashMap::new()),
            voice_server: String::new(),
            avatar_hover_height: false,
            lsl_syntax_id: None,
            lua_scripts: false,
            materials_limits: Default::default(),
            max_tasks: 0,
            grid_status: Default::default(),
            currency_base_uri: String::new(),
            max_link_children: None,
            open_settings: None,
            animated_object_max_tris: 0,
            opensim: Default::default(),
            features_known: false,
            currency_symbol: String::new(),
            export_supported: false,
            group_chat_post_links: false,
            game_control: false,
            max_agent_attachments: None,
        });
        if inserted || grew {
            self.dirty_terrain_dependents(h);
        }
        self.regions.get_mut(&h).expect("region exists")
    }

    pub(crate) fn terrain_edge_heights(&self, handle: RegionHandle) -> terrain::EdgeHeights {
        let Some(region) = self.regions.get(&handle) else {
            return Default::default();
        };
        let (ox, oy) = aurora_net::handle_to_origin(handle);
        let mut edges = terrain::EdgeHeights {
            east: vec![None; region.heightmap.size_y as usize + 1],
            north: vec![None; region.heightmap.size_x as usize + 1],
        };
        // only the regions touching each line are sampled (one pass over all
        // regions, then a few candidates per vertex)
        let east_x = ox + region.heightmap.size_x;
        let north_y = oy + region.heightmap.size_y;
        let touching = |line: u32, along_x: bool| -> Vec<&Region> {
            self.regions
                .values()
                .filter(|n| {
                    let (nx, ny) = aurora_net::handle_to_origin(n.handle);
                    if along_x {
                        ny <= line && line < ny + n.heightmap.size_y
                    } else {
                        nx <= line && line < nx + n.heightmap.size_x
                    }
                })
                .collect()
        };
        let east_regions = touching(east_x, false);
        let north_regions = touching(north_y, true);
        for (y, sample) in edges.east.iter_mut().enumerate() {
            let (gx, gy) = (east_x, oy + y as u32);
            *sample = east_regions.iter().find_map(|neighbor| {
                let (nx, ny) = aurora_net::handle_to_origin(neighbor.handle);
                let (x, y) = (gx.checked_sub(nx)?, gy.checked_sub(ny)?);
                if x < neighbor.heightmap.size_x && y < neighbor.heightmap.size_y {
                    neighbor.heightmap.received_height(x, y)
                } else {
                    None
                }
            });
        }
        for (x, sample) in edges.north.iter_mut().enumerate() {
            let (gx, gy) = (ox + x as u32, north_y);
            *sample = north_regions.iter().find_map(|neighbor| {
                let (nx, ny) = aurora_net::handle_to_origin(neighbor.handle);
                let (x, y) = (gx.checked_sub(nx)?, gy.checked_sub(ny)?);
                if x < neighbor.heightmap.size_x && y < neighbor.heightmap.size_y {
                    neighbor.heightmap.received_height(x, y)
                } else {
                    None
                }
            });
        }
        edges
    }

    fn dirty_terrain_dependents(&mut self, handle: RegionHandle) {
        let (ox, oy) = aurora_net::handle_to_origin(handle);
        let Some(changed) = self.regions.get(&handle) else { return };
        let (ex, ey) = (ox + changed.heightmap.size_x, oy + changed.heightmap.size_y);
        let handles: Vec<_> = self.regions.keys().copied().filter(|h| *h != handle).collect();
        for candidate in handles {
            let Some(region) = self.regions.get_mut(&candidate) else { continue };
            let (cx, cy) = aurora_net::handle_to_origin(candidate);
            let (cex, cey) = (cx + region.heightmap.size_x, cy + region.heightmap.size_y);
            // an edge has size + 1 vertices: its last one is at cey / cex
            if cex == ox {
                let (lo, hi) = (oy.max(cy), ey.min(cey + 1));
                if lo < hi {
                    dirty_east_edge(region, lo - cy, hi - cy);
                }
            }
            if cey == oy {
                let (lo, hi) = (ox.max(cx), ex.min(cex + 1));
                if lo < hi {
                    dirty_north_edge(region, lo - cx, hi - cx);
                }
            }
            if cex == ox && cey == oy {
                dirty_northeast_corner(region);
            }
        }
    }

    fn dirty_terrain_patch_dependents(&mut self, handle: RegionHandle, patches: &[(u32, u32, u32)]) {
        let (ox, oy) = aurora_net::handle_to_origin(handle);
        if !self.regions.contains_key(&handle) {
            return;
        }
        let west_edges: Vec<_> = patches
            .iter()
            .filter(|(x, _, _)| *x == 0)
            .map(|(_, y, size)| (oy + y, oy + y + size))
            .collect();
        let south_edges: Vec<_> = patches
            .iter()
            .filter(|(_, y, _)| *y == 0)
            .map(|(x, _, size)| (ox + x, ox + x + size))
            .collect();
        let has_southwest_corner = patches.iter().any(|(x, y, _)| *x == 0 && *y == 0);
        if west_edges.is_empty() && south_edges.is_empty() {
            return;
        }
        let handles: Vec<_> = self.regions.keys().copied().filter(|h| *h != handle).collect();
        for candidate in handles {
            let Some(region) = self.regions.get_mut(&candidate) else { continue };
            let (cx, cy) = aurora_net::handle_to_origin(candidate);
            let (cex, cey) = (cx + region.heightmap.size_x, cy + region.heightmap.size_y);
            if cex == ox {
                for &(lo, hi) in &west_edges {
                    let lo = lo.max(cy);
                    let hi = hi.min(cey + 1);
                    if lo < hi {
                        dirty_east_edge(region, lo - cy, hi - cy);
                    }
                }
            }
            if cey == oy {
                for &(lo, hi) in &south_edges {
                    let lo = lo.max(cx);
                    let hi = hi.min(cex + 1);
                    if lo < hi {
                        dirty_north_edge(region, lo - cx, hi - cx);
                    }
                }
            }
            if has_southwest_corner && cex == ox && cey == oy {
                dirty_northeast_corner(region);
            }
        }
    }

    /// Visual parameter values (shape) of an avatar's last appearance.
    pub fn visual_params(&self, avatar: &Uuid) -> Option<&[u8]> {
        if let Some(values) = self.mannequin_params(avatar) {
            return Some(values);
        }
        let avatar = &self.appearance_of(avatar);
        if *avatar == self.agent_id
            && let Some(values) = &self.shape_preview
        {
            return Some(values);
        }
        if let Some(values) = self.shape_tweens.shown(avatar) {
            return Some(values);
        }
        self.shown_appearance(avatar).map(|(a, _)| a.visual_params.as_slice())
    }

    /// The avatar's last appearance from the region or, until one comes,
    /// the look the avatar cache kept for it (world/avatar_cache): what is
    /// drawn. What reads the region's own (the outfit's COF checks, the
    /// list of worn objects, the appearance editor) reads `appearances`.
    fn shown_appearance(&self, avatar: &Uuid) -> Option<&(AvatarAppearance, u64)> {
        self.appearances.get(avatar).or_else(|| self.avatar_cache.kept_look(avatar))
    }

    /// Redraw the avatar's skin and what it wears with bakes on mesh.
    fn mark_avatar_materials_dirty(&mut self, avatar: &Uuid) {
        let Some(idx) = self.objects.index_of_uuid(avatar) else {
            return;
        };
        if let Some(o) = self.objects.get(idx) {
            let key = o.key;
            let kids: Vec<usize> = self.objects.children_of(&key).to_vec();
            for k in kids {
                self.mark_tree_material_dirty(k);
            }
        }
        if let Some(o) = self.objects.get_mut(idx) {
            o.material_dirty = true;
        }
    }

    /// Whether `avatar` stands within `range` of the agent (a seated one:
    /// its seat).
    fn near_agent(&self, avatar: &Uuid, range: f32) -> bool {
        let Some(mut o) = self.objects.index_of_uuid(avatar).and_then(|i| self.objects.get(i)) else {
            return false;
        };
        if let Some(seat) = self.objects.parent_of(o).and_then(|p| self.objects.get(p)) {
            o = seat;
        }
        self.region_offset(o.key.region)
            .is_some_and(|off| (o.position + off).distance(self.agent.position) < range)
    }

    /// A draft never replaces the authoritative appearance received meanwhile.
    pub fn preview_shape(&mut self, values: Option<Vec<u8>>) {
        if self.shape_preview != values {
            self.shape_preview = values;
            self.shape_preview_generation = self.shape_preview_generation.wrapping_add(1);
        }
    }

    pub fn server_visual_params(&self) -> &[u8] {
        self.appearances
            .get(&self.agent_id)
            .map_or(&[], |(a, _)| a.visual_params.as_slice())
    }

    pub fn server_appearance(&self) -> Option<&AvatarAppearance> {
        self.appearances.get(&self.agent_id).map(|(appearance, _)| appearance)
    }

    /// Hover height of an avatar's last appearance (m).
    pub fn appearance_hover(&self, avatar: &Uuid) -> f32 {
        let avatar = &self.appearance_of(avatar);
        if *avatar == self.agent_id {
            return if self.hover_height_available() {
                self.hover_height.drawn()
            } else {
                0.0
            };
        }
        self.shown_appearance(avatar)
            .map(|(a, _)| a.hover_height)
            .filter(|h| h.is_finite())
            .unwrap_or(0.0)
            .clamp(hover_height::MIN, hover_height::MAX)
    }

    pub fn hover_height_available(&self) -> bool {
        // LLFloaterHoverHeight::updateEditEnabled gates local editing on the
        // feature, independently of sendHoverHeight's capability lookup.
        self.main().is_some_and(|region| region.avatar_hover_height)
    }

    /// The region a hover height is written to (LLVOAvatarSelf::sendHoverHeight,
    /// indra/newview/llvoavatarself.cpp), once it has confirmed the arrival.
    /// The Second Life viewer sends a height after a region change from
    /// LLVOAvatarSelf::updateRegion, when the new region's updates have moved
    /// our avatar into it. A post that left at CrossedRegion or
    /// TeleportFinish, before AgentMovementComplete, was refused about once
    /// in two (grid reading of 2026-12-11: 6 of 11, HTTP 4xx).
    pub fn hover_height_target(&self) -> Option<RegionHandle> {
        self.main()
            .filter(|region| self.movement_complete && region.avatar_hover_height && region.caps.contains_key("AgentPreferences"))
            .map(|region| region.handle)
    }

    /// COF version of the last appearance received for an avatar.
    pub fn appearance_cof_version(&self, avatar: &Uuid) -> i32 {
        self.appearances
            .get(&self.appearance_of(avatar))
            .map(|(a, _)| a.cof_version)
            .unwrap_or(-1)
    }

    /// Worn objects the simulator listed in the avatar's last appearance
    /// (LLVOAvatar::mSimAttachments); 0 when it listed none.
    pub fn announced_attachments(&self, avatar: &Uuid) -> usize {
        self.appearances
            .get(&self.appearance_of(avatar))
            .map_or(0, |(a, _)| a.attachments.len())
    }

    /// Inventory items attached to our avatar (AttachItemID name-values).
    pub fn worn_attachment_items(&self) -> HashSet<Uuid> {
        let Some(idx) = self.objects.index_of_uuid(&self.agent_id) else {
            return HashSet::new();
        };
        let Some(me) = self.objects.get(idx) else {
            return HashSet::new();
        };
        self.objects
            .children_of(&me.key)
            .iter()
            .filter_map(|i| self.objects.get(*i))
            .filter_map(|o| o.attachment_item_id())
            .filter(|id| !id.is_nil())
            .collect()
    }

    /// How many objects our avatar wears, HUDs included, each linkset once:
    /// LLVOAvatar::getAttachmentCount (indra/newview/llvoavatar.cpp) adds up
    /// the attached objects of every attachment point, never their child
    /// prims. The arrival's patience counts 3 s for each (`arrival_wait.rs`).
    pub fn own_attachment_count(&self) -> usize {
        let Some(me) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return 0;
        };
        self.objects
            .children_of(&me.key)
            .iter()
            .filter(|i| self.objects.get(**i).is_some_and(|o| o.is_attachment() && !o.is_client_preview()))
            .count()
    }

    /// The root prim of the object our avatar wears from inventory item
    /// `item` (LLVOAvatar::getWornAttachment).
    pub fn worn_attachment(&self, item: &Uuid) -> Option<usize> {
        if item.is_nil() {
            return None;
        }
        let me = self.objects.get(self.objects.index_of_uuid(&self.agent_id)?)?;
        self.objects
            .children_of(&me.key)
            .iter()
            .copied()
            .find(|i| self.objects.get(*i).and_then(|o| o.attachment_item_id()) == Some(*item))
    }

    /// Whether object `index` is a prim of the object our avatar wears from
    /// `concealed_attachment`: the HUD pass neither draws nor picks it.
    /// Anything that is not worn is answered without reading a name value.
    pub fn concealed(&self, index: usize) -> bool {
        let item = self.concealed_attachment;
        if item.is_nil() {
            return false;
        }
        let Some(o) = self.objects.get(index).filter(|o| o.parent_id != 0) else {
            return false;
        };
        let parent = |o: &Object| self.objects.parent_of(o).and_then(|i| self.objects.get(i));
        let root = |o: &Object| o.attachment_item_id() == Some(item) && parent(o).is_some_and(|p| p.full_id == self.agent_id);
        root(o) || parent(o).is_some_and(root)
    }

    /// Worn items whose object handles touches (enable_attachment_touch:
    /// flagHandleTouch of the attachment's root, and RlvActions::canTouch).
    pub fn touchable_attachment_items(&self) -> HashSet<Uuid> {
        let Some(me) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return HashSet::new();
        };
        self.objects
            .children_of(&me.key)
            .iter()
            .filter_map(|i| self.objects.get(*i))
            .filter(|o| o.update_flags & crate::ui::context::flags::HANDLE_TOUCH != 0)
            .filter(|o| self.rlva_can_touch(o.key.region, o.key.local_id))
            .filter_map(|o| o.attachment_item_id())
            .filter(|id| !id.is_nil())
            .collect()
    }

    pub fn worn_attachment_points(&self) -> HashMap<Uuid, u8> {
        self.objects
            .index_of_uuid(&self.agent_id)
            .and_then(|idx| self.objects.get(idx))
            .map(|me| {
                self.objects
                    .children_of(&me.key)
                    .iter()
                    .filter_map(|idx| self.objects.get(*idx))
                    .filter_map(|o| {
                        o.attachment_item_id()
                            .filter(|id| !id.is_nil())
                            .map(|id| (id, o.attachment_point()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Logged in and the login outfit restore still bringing the outfit
    /// back: what is worn is not the outfit yet. A restore that cannot
    /// start (arrived in a region without the inventory capability, as the
    /// demo region) is not waited for, nor one that has put everything
    /// on and only waits out its retry window.
    pub fn outfit_restoring(&self) -> bool {
        self.login.is_some()
            && (!self.outfit.is_done() || self.outfit.has_pending_login_restore())
            && !self.outfit_attachments_worn()
            && (self.outfit.started()
                || !self.movement_complete
                || self.demo_outfit_region
                || self.main().is_some_and(|r| r.caps.contains_key("FetchInventoryDescendents2")))
    }

    /// The login outfit restore has every object worn, read from the
    /// objects worn now (the restore's own record waits for the next
    /// outfit poll).
    pub fn outfit_attachments_worn(&self) -> bool {
        self.outfit.is_attaching() && self.outfit.attachments_worn(&self.outfit_attachment_items())
    }

    /// Run the outfit restore and the wears waiting for their items; its
    /// network commands are left in `self.outfit.commands`.
    pub fn update_outfit(&mut self, second_life: bool, now: Instant) {
        if !self.outfit.needs_update(now) {
            return;
        }
        let ready = self.demo_outfit_region
            || self.movement_complete && self.main().is_some_and(|r| r.caps.contains_key("FetchInventoryDescendents2"));
        let first_login = self
            .login
            .as_ref()
            .is_some_and(|l| l.raw["login-flags"].at(0)["ever_logged_in"].as_str() == "N");
        // LLStartUp's sInitialOutfit, read from the login response
        let initial_outfit = self.login.as_ref().filter(|_| first_login).and_then(|l| {
            let outfit = l.raw["initial-outfit"].at(0);
            outfit::registration_outfit(outfit["folder_name"].as_str(), outfit["gender"].as_str())
        });
        let inputs = outfit::OutfitInputs {
            initial_outfit,
            worn: self.outfit_attachment_items(),
            received_cof_version: self.appearance_cof_version(&self.agent_id),
            inventory: &mut self.inventory,
            agent: self.agent_id,
            ready,
            first_login,
            second_life,
        };
        self.outfit.update(inputs, now);
    }

    /// Tells the outfit restore which worn objects are taken off on
    /// purpose (a detach sent by the resident, a script or RLVa), and
    /// `drop_left_behind` which ones must not be asked for again.
    pub fn note_outfit_command(&mut self, command: &aurora_net::NetCommand) {
        match command {
            aurora_net::NetCommand::DetachAttachments(items) => {
                self.outfit.on_detach_requested(items);
                self.attachment_inventory.detaching(items);
                self.taken_off.extend(items.iter().copied());
            }
            aurora_net::NetCommand::RezAttachments(items) => {
                for item in items {
                    self.taken_off.remove(&item.item_id);
                }
            }
            aurora_net::NetCommand::DetachObject { handle, local_id } => {
                if let Some(item) = self
                    .objects
                    .index_of(&objects::ObjKey {
                        region: *handle,
                        local_id: *local_id,
                    })
                    .and_then(|i| self.objects.get(i))
                    .and_then(|o| o.attachment_item_id())
                {
                    self.outfit.on_detach_requested(&[item]);
                    self.attachment_inventory.detaching(&[item]);
                    self.taken_off.insert(item);
                }
            }
            _ => {}
        }
    }

    /// "Force appearance update (rebake)": the server side (see
    /// `OutfitRestore::rebake`); its commands are left in
    /// `self.outfit.commands`, the textures are the scene's.
    pub fn rebake(&mut self) {
        let step = self.main().is_some_and(|r| r.caps.contains_key("IncrementCOFVersion"));
        let received = self.appearance_cof_version(&self.agent_id);
        self.outfit.rebake(&self.inventory, step, received);
    }

    pub fn appearance_generation(&self, avatar: &Uuid) -> u64 {
        // a mannequin's moves with ours (mannequins.rs: its shape is made
        // again from ours each time ours changes)
        if let Some(generation) = self.mannequin_generation(avatar) {
            return generation;
        }
        let avatar = &self.appearance_of(avatar);
        self.shown_appearance(avatar).map(|(_, g)| *g).unwrap_or(0)
            + self.bake_refreshes.get(avatar).copied().unwrap_or(0)
            + self.shape_tweens.generation(avatar)
            + if *avatar == self.agent_id {
                self.shape_preview_generation
            } else {
                0
            }
    }

    /// A bake the scene held back while it loaded shows now
    /// (scene/shown_bakes.rs): the avatar and what shows its bakes are
    /// built again, as when an appearance comes.
    pub fn refresh_bakes(&mut self, avatar: &Uuid) {
        *self.bake_refreshes.entry(*avatar).or_default() += 1;
        if let Some(idx) = self.objects.index_of_uuid(avatar) {
            if let Some(o) = self.objects.get(idx) {
                let kids: Vec<usize> = self.objects.children_of(&o.key).to_vec();
                for k in kids {
                    self.mark_tree_material_dirty(k);
                }
            }
            if let Some(o) = self.objects.get_mut(idx) {
                o.material_dirty = true;
            }
        }
    }

    /// Publish one complete local editor generation without changing the
    /// authoritative appearance received from the server.
    /// Show the bakes we just sent on our own avatar.
    pub fn show_local_bakes(&mut self, bakes: HashMap<usize, Uuid>) {
        if self.local_bakes != bakes {
            self.local_bakes = bakes;
            let agent = self.agent_id;
            self.refresh_bakes(&agent);
        }
    }

    pub fn preview_bakes(&mut self, bakes: HashMap<usize, Uuid>) {
        if self.preview_bakes != bakes {
            self.preview_bakes = bakes;
            let agent = self.agent_id;
            self.refresh_bakes(&agent);
        }
    }

    /// Baked texture id for an avatar (by object index) and TE slot.
    pub fn bake_texture(&self, avatar_idx: usize, te_index: usize) -> Option<Uuid> {
        let o = self.objects.get(avatar_idx)?;
        if self.is_local_copy(&o.full_id) {
            return self.bake_texture(self.objects.index_of_uuid(&self.agent_id)?, te_index);
        }
        if o.full_id == self.agent_id
            && let Some(id) = self.preview_bakes.get(&te_index).or_else(|| self.local_bakes.get(&te_index))
        {
            return Some(*id);
        }
        self.server_bake_texture(avatar_idx, te_index)
    }

    /// The bake worn, not the wearable editor's preview: our own local bake
    /// as last sent, else the server's.
    pub fn worn_bake_texture(&self, avatar_idx: usize, te_index: usize) -> Option<Uuid> {
        let o = self.objects.get(avatar_idx)?;
        if self.is_mirror(&o.full_id) {
            return self.worn_bake_texture(self.objects.index_of_uuid(&self.agent_id)?, te_index);
        }
        if o.full_id == self.agent_id
            && let Some(id) = self.local_bakes.get(&te_index)
        {
            return Some(*id);
        }
        self.server_bake_texture(avatar_idx, te_index)
    }

    pub fn server_bake_texture(&self, avatar_idx: usize, te_index: usize) -> Option<Uuid> {
        let o = self.objects.get(avatar_idx)?;
        if self.is_local_copy(&o.full_id) {
            return self.server_bake_texture(self.objects.index_of_uuid(&self.agent_id)?, te_index);
        }
        if let Some((a, _)) = self.shown_appearance(&o.full_id)
            && let Some(te) = &a.texture_entry
        {
            return te.faces.get(te_index).map(|f| f.texture);
        }
        o.te.as_ref().and_then(|te| te.faces.get(te_index).map(|f| f.texture))
    }

    pub fn bake_source(&self, avatar: Uuid, bake: &str, tex: Uuid) -> TexSource {
        let avatar = self.appearance_of(&avatar);
        let service = self.login.as_ref().map(|l| l.agent_appearance_service.as_str()).unwrap_or("");
        source_for_bake(service, self.host_bake_region(avatar), avatar, bake, tex)
    }

    /// The simulator that holds this avatar's bakes: the object's region,
    /// otherwise the region we are in. A preview attachment is not a grid.
    fn host_bake_region(&self, avatar: Uuid) -> Option<RegionHandle> {
        self.avatar_host_region(avatar)
            .or_else(|| self.main_region.and_then(usable_host_region))
    }

    /// The simulator an avatar is on now, from its object: where its
    /// unfinished host bakes are asked (`TextureStreamer::retarget_host_bakes`).
    pub(crate) fn avatar_host_region(&self, avatar: Uuid) -> Option<RegionHandle> {
        self.objects
            .index_of_uuid(&avatar)
            .and_then(|i| self.objects.get(i))
            .and_then(|object| usable_host_region(object.key.region))
    }

    /// What the session says of the host bakes, for the texture streamer: in
    /// the order it came, as a bake asked again may be missing there too.
    pub fn take_host_images(&mut self) -> Vec<HostImage> {
        std::mem::take(&mut self.host_images)
    }

    /// Apply one network event. Returns events the app layer must handle.
    pub fn apply(&mut self, ev: NetEvent) -> Option<NetEvent> {
        self.received = None;
        self.apply_event(ev)
    }

    /// `apply` of an event the network read at `received`: the motion of
    /// the objects and of our avatar it reports starts from that moment,
    /// not from the frame that got to it (item 6 of the network audit;
    /// Firestorm takes the frame time, `mLastInterpUpdateSecs`).
    pub fn apply_received(&mut self, ev: NetEvent, received: Instant) -> Option<NetEvent> {
        self.received = Some(received);
        let out = self.apply_event(ev);
        self.received = None;
        out
    }

    fn apply_event(&mut self, ev: NetEvent) -> Option<NetEvent> {
        self.events_this_frame += 1;
        let mut ev = self.hold_for_parked(ev)?;
        if self.anti_spam_event(&mut ev) {
            return None;
        }
        match ev {
            NetEvent::LoggedIn(l) => {
                self.agent_id = l.agent_id;
                self.anti_spam.reset();
                // a new session: no script holds a control yet
                self.script_controls = Default::default();
                self.agent.rotate_grabbed = false;
                // the account is known: its transcripts open
                self.chat_log.login_named(l.agent_id, Some((&l.first_name, &l.last_name)));
                // LLChatServiceHistory::start, in the account's own folder
                self.chat_service_login();
                if self.chat_log.cfg.import_at_login
                    && let Some(grid) = self.chat_log.identity().map(|id| id.grid.clone())
                {
                    self.chat_log.import_found(chat_log::import::Account {
                        first: l.first_name.clone(),
                        last: l.last_name.clone(),
                        grid,
                        labels: self.chat_log.grid_labels().to_vec(),
                    });
                }
                // LLVOAvatar::getFullname, sent when an offline friendship
                // offer is accepted
                self.notifications.own_name = format!("{} {}", l.first_name, l.last_name);
                self.agent.position = Vec3::new(128.0, 128.0, 30.0);
                self.agent.set_look_at(l.look_at);
                self.social = social::Social::from_login(&l.raw);
                let account = crate::settings::account_dir(&l.agent_id);
                (self.region_tracker, self.region_tracker_path) = region_tracker::RegionTracker::open(account.join(region_tracker::FILE));
                self.contact_sets = contact_sets::ContactSets::load(account.join(contact_sets::CONTACT_SETS_FILE));
                self.groups.load_favorites(account.join(groups::FAVORITE_GROUPS_FILE));
                self.group_data.load_read(account.join(group_data::NOTICES_READ_FILE));
                self.status.invisible = status::Invisible::load(account.join(status::INVISIBLE_FILE));
                let hidden = self.status.resume_invisible(&mut self.social, &mut self.groups.out);
                if hidden > 0 {
                    log::info!("invisible: hidden again from {hidden} friend(s) the login still showed us to");
                }
                let given = self.status.resume_give_back(&mut self.social, &mut self.groups.out);
                if given > 0 {
                    log::info!("invisible: online right given back again to {given} friend(s) the login still showed hidden");
                }
                self.social_history = social_history::History::load(
                    &crate::settings::accounts_dir(),
                    l.agent_id,
                    &self.social_grid,
                    self.chat_log.cfg.log_conversations,
                );
                self.experiences.log = experience_log::ExperienceLog::load(account.join(experience_log::FILE), &experience_log::now().0);
                self.calls.load_volumes(account.join(calls::VOLUMES_FILE));
                self.tp_storage = tphistory::HistoryStorage::load(account.join(tphistory::TELEPORT_HISTORY_FILE));
                self.hud_scales = hud_scale::HudScales::load(account.join(hud_scale::FILE));
                self.hud_locks = hud_lock::HudLocks::load(account.join(hud_lock::FILE));
                self.derender = derender::Derender::load(account.join(derender::FILE));
                self.friends_only.reload = true;
                self.media_filter = crate::media::filter::MediaFilter::load(account.join(crate::media::filter::FILE));
                self.aliases_synced = u64::MAX;
                self.sync_contact_aliases();
                self.inventory = inventory::Inventory::from_login(&l.raw);
                self.inventory.owner = self.agent_id;
                self.inventory_background = Default::default();
                // read off the main thread; until `poll_inventory_cache`
                // applies it, folder requests wait (the root's included)
                self.inventory_cache = self.inventory_cache_path().map(|path| {
                    self.inventory.hold_requests();
                    (inventory::read_cache_in_background(path), Instant::now())
                });
                let root = self.inventory.root;
                self.inventory.request(root);
                self.map.set_home_from_login(l.raw["home"].as_str());
                crate::ui::bars::clock::set_grid_time(&l.raw["seconds_since_epoch"].to_string_value());
                self.login = Some(l.clone());
                Some(NetEvent::LoggedIn(l))
            }
            NetEvent::MainRegionChanged { handle } => {
                if self.set_main_region(handle) {
                    // no agent update before the new region completes the move
                    self.movement_complete = false;
                    if self.teleporting {
                        self.own_animations_awaited = Some(Instant::now());
                    }
                    // LLViewerParcelMgr::onTeleportFinished: the new region's
                    // parcel is awaited; the one left must not lend its rules
                    // (flight, build, the bar's icons) in the meantime. The
                    // session sends it after this event, never before.
                    if self.parcel.take().is_some() {
                        log::info!("agent parcel: cleared, region {handle:x} entered");
                    }
                    self.parcel_name.clear();
                }
                // back in a region left moments ago: its objects first, its
                // simulator only sends what changed since
                self.unpark_region(handle);
                None
            }
            NetEvent::GodLevel(level) => {
                self.set_god_level(level);
                None
            }
            NetEvent::RegionHandshake(info) => {
                self.tp_history.name_current(info.handle, &info.name);
                let r = self.ensure_region(info.handle, (info.size_x, info.size_y));
                r.name = info.name.clone();
                if r.info.as_ref().is_some_and(|old| {
                    old.terrain_start_height != info.terrain_start_height || old.terrain_height_range != info.terrain_height_range
                }) {
                    r.dirty_chunks.extend(0..r.heightmap.chunk_count());
                }
                r.terrain_surface.applied = None;
                r.info = Some(info);
                None
            }
            NetEvent::BakeDestination { destination, ref caps } => {
                // A replacement seed starts with an empty map. A retained
                // circuit may already have its own capabilities. Install
                // that snapshot before the new round can query the cache.
                if !caps.is_empty() || self.regions.contains_key(&destination.handle) {
                    self.ensure_region(destination.handle, (256, 256)).caps = caps.clone();
                }
                Some(ev)
            }
            NetEvent::Capabilities { handle, caps } => {
                self.ensure_region(handle, (256, 256)).caps = caps;
                // the folders that failed without them (a crossing, a
                // teleport) are asked again on the agent's new region
                if Some(handle) == self.main_region {
                    self.inventory.retry_failed();
                    self.inventory_background.resume(&self.inventory);
                }
                None
            }
            NetEvent::RegionLinkLimit { handle, max_children } => {
                self.ensure_region(handle, (256, 256)).max_link_children = max_children;
                None
            }
            NetEvent::OpenRegionSettings { handle, settings } => {
                self.ensure_region(handle, (256, 256)).open_settings = Some(*settings);
                None
            }
            NetEvent::SimulatorFeatures {
                handle,
                animated_object_max_tris,
                voice_server_type,
                avatar_hover_height,
                materials_rate,
                materials_max,
                lsl_syntax_id,
                lua_scripts,
                grid_status_feed,
                grid_status_page,
                currency_base_uri,
                opensim,
                currency_symbol,
                export_supported,
                group_chat_post_links,
                max_agent_attachments,
                game_control,
            } => {
                // (any GridURL that is not blank, even one `grids::authority`
                // cannot read: the grid gives one, so a later region whose
                // GridURL is blank may be on another grid. The region's own
                // `named` is stricter, `App::grid_said`.)
                self.grid_named |= opensim.grid_url_given;
                let r = self.ensure_region(handle, (256, 256));
                r.features_known = true;
                r.animated_object_max_tris = animated_object_max_tris;
                r.lsl_syntax_id = Some(lsl_syntax_id);
                r.lua_scripts = lua_scripts;
                r.grid_status = (grid_status_feed, grid_status_page);
                r.currency_base_uri = currency_base_uri;
                r.opensim = opensim;
                r.currency_symbol = currency_symbol;
                r.export_supported = export_supported;
                r.group_chat_post_links = group_chat_post_links;
                r.max_agent_attachments = max_agent_attachments;
                r.game_control = game_control;
                r.voice_server = voice_server_type;
                r.avatar_hover_height = avatar_hover_height;
                r.materials_limits = crate::scene::legacy_mat::RegionLimits::from_features(materials_rate, materials_max);
                // the place we arrived at learns its grid
                if Some(handle) == self.main_region
                    && let Some(grid) = self.grid_of(handle)
                {
                    self.tp_history.set_grid(handle, Some(grid.clone()));
                    if let Some((global, region, local)) = self.tp_slurl_pending.take() {
                        self.tp_storage
                            .set_slurl(global, crate::slurl::make_on(Some(&grid), &region, local));
                    }
                }
                None
            }
            NetEvent::SimulatorFeaturesUnknown { handle } => {
                // what a region has before its first SimulatorFeatures
                // answer (ensure_region)
                if let Some(r) = self.regions.get_mut(&handle) {
                    r.features_known = false;
                    r.animated_object_max_tris = 0;
                    r.lsl_syntax_id = None;
                    r.lua_scripts = false;
                    r.grid_status = Default::default();
                    r.currency_base_uri = String::new();
                    r.opensim = Default::default();
                    r.currency_symbol = String::new();
                    r.export_supported = false;
                    r.group_chat_post_links = false;
                    r.game_control = false;
                    r.voice_server = String::new();
                    r.avatar_hover_height = false;
                    r.materials_limits = Default::default();
                    r.max_agent_attachments = None;
                }
                None
            }
            NetEvent::HoverHeightUpdated { region, request, success } => {
                self.hover_height.reply(request, region, success);
                None
            }
            NetEvent::TeleportAccessBlocked(blocked) => {
                self.teleport_access.blocked(blocked);
                None
            }
            NetEvent::MaturityPreference(result) => {
                self.on_maturity_answer(result);
                None
            }
            NetEvent::HomeLocation(reply) => {
                self.on_home_location(reply);
                None
            }
            NetEvent::HomeAlert(alert) => {
                self.on_home_alert(alert);
                None
            }
            NetEvent::UserInfo(result) => {
                self.user_info.answer(result);
                None
            }
            NetEvent::UserInfoUpdateFailed(error) => {
                self.on_user_info_update_failed(error);
                None
            }
            NetEvent::LslSyntax { id, keywords, lua } => {
                self.on_lsl_syntax(id, keywords, lua);
                None
            }
            NetEvent::SimConsoleReply(reply) => {
                self.sim_console.reply(reply);
                None
            }
            NetEvent::VoiceModerationFailed { everyone } => {
                // messageHttpPost's failure_msg is only logged; a notice
                // says the click did nothing
                let text = if everyone {
                    aurora_i18n::tr!("world-mod-voice-moderation-all-failed")
                } else {
                    aurora_i18n::tr!("world-mod-voice-moderation-failed")
                };
                self.notifications.push(
                    notifications::Kind::Alert,
                    aurora_i18n::tr!("world-mod-voice-moderation"),
                    text.to_owned(),
                    notifications::Data::None,
                );
                None
            }
            NetEvent::AgentMovementComplete { handle, position, look_at } => {
                let region_changed = Some(handle) != self.main_region;
                log::info!(
                    "arrival: region {handle:x}{} position {position:.1?} (teleporting {}, first {})",
                    if region_changed { " (new)" } else { "" },
                    self.teleporting,
                    !self.arrived_once
                );
                // process_agent_movement_complete: only a teleport (or the
                // login) places the agent, turns it and stops it. Walking or
                // flying into a neighbour, it goes on where it is; an agent
                // the simulator puts far from there was moved all the same.
                let crossed = !self.teleporting && self.arrived_once;
                if region_changed {
                    self.set_main_region(handle);
                }
                self.crossing = false;
                self.arrived_by_crossing = crossed && self.agent.position.distance(position) < CROSSING_MAX_GAP;
                self.arrived_by_local_teleport = std::mem::take(&mut self.local_teleport) && !self.arrived_by_crossing;
                if !self.arrived_by_crossing {
                    self.agent.position = position;
                    self.agent.set_look_at(look_at);
                    self.agent.reset_motion();
                }
                // The coarse locations were sent around where the agent was.
                // The region left keeps its last list until its simulator
                // closes it (about 50 s), and the Legacy Viewer keeps showing
                // those avatars as present (LLWorld::getAvatars): zoom and
                // teleport aimed regions away (issue #1000). After a teleport
                // to another region (MainRegionChanged comes first) only the
                // arrival's list stays; the simulators still connected send
                // theirs again.
                self.arrived_in_another_region = self.region_left.take().is_some_and(|left| left != handle);
                if self.arrived_in_another_region && !self.arrived_by_crossing {
                    self.coarse.retain(|h, _| *h == handle);
                }
                self.movement_complete = true;
                // LLAgent::handleTeleportFinished, once the arrival is known
                // (LLViewerParcelMgr's teleport finished callback)
                if self.teleporting {
                    self.teleport_access_ended(true);
                    self.teleports_finished += 1;
                }
                if self.teleporting || !self.arrived_once {
                    let at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64);
                    // @showloc: the session keeps neither the name nor the
                    // way back to the place (LLTeleportHistory::updateCurrentLocation)
                    let entry = if self.rlva.has("showloc") {
                        tphistory::TpEntry::hidden(aurora_i18n::tr!("rlva-hidden-parcel"), at)
                    } else {
                        tphistory::TpEntry {
                            region: self.regions.get(&handle).map(|r| r.name.clone()).unwrap_or_default(),
                            handle,
                            position,
                            parcel: String::new(),
                            at,
                            grid: self.grid_of(handle),
                        }
                    };
                    self.tp_history.arrived(entry);
                    // LLViewerParcelMgr::onTeleportFinished: a local teleport keeps
                    // the agent parcel (the simulator only sends ParcelProperties
                    // when the parcel changes)
                    if region_changed || !self.arrived_once {
                        self.parcel = None;
                        self.parcel_name.clear();
                    }
                    let (ox, oy) = aurora_net::handle_to_origin(handle);
                    let global = glam::DVec3::new(ox as f64 + position.x as f64, oy as f64 + position.y as f64, position.z as f64);
                    // saved when the new parcel arrives; a local teleport
                    // within the same parcel gets none: flush_arrival
                    self.tp_record = Some((global, Instant::now()));
                }
                if self.teleporting {
                    self.tp_progress = 0.6;
                    self.tp_status = aurora_i18n::tr!("common-loading-region").into();
                }
                self.arrived_once = true;
                if self.teleporting {
                    self.friends_only_teleport_arrival();
                    self.tp_cancel.on_end();
                }
                if let Some((grid, region, pos)) = self.tp_back_slurl.take().filter(|_| self.teleporting) {
                    let slurl = self.rlva_slurl_on(grid.as_deref(), &region, pos);
                    self.say_back_slurl(&slurl);
                }
                self.teleporting = false;
                self.park_far_regions();
                self.land_if_fly_blocked(handle);
                self.friend_join_flight_arrived(handle);
                self.friend_join_arrived(handle);
                Some(NetEvent::AgentMovementComplete { handle, position, look_at })
            }
            NetEvent::SavedObjects { handle, objects } => {
                let (objects, others): (Vec<_>, Vec<_>) = objects.into_iter().partition(|u| self.objects.has_room_for_saved(handle, u));
                if !others.is_empty() {
                    self.derender.ask_again(handle, others.iter().map(|u| u.local_id).collect());
                }
                let local_ids: Vec<u32> = objects.iter().map(|o| o.local_id).collect();
                let applied = self.apply(NetEvent::ObjectUpdates { handle, objects });
                for local_id in local_ids {
                    self.objects.mark_saved(&ObjKey { region: handle, local_id });
                }
                applied
            }
            NetEvent::ObjectsUnchanged { handle, local_ids } => {
                let at = self.received.unwrap_or_else(Instant::now);
                self.objects.nothing_new(handle, &local_ids, at);
                None
            }
            NetEvent::ObjectUpdates { handle, objects } => {
                let me = self.agent_id;
                // "About Land" open on a parcel of this region: a
                // prim that was not there changes its counts
                let mut land_changed = false;
                let land_watches = self.land.watches(handle);
                for u in objects {
                    let hide_avatar = self.hides_non_friend(&u);
                    if let Some(dropped) = self.derender.filter_avatar(handle, &u, hide_avatar) {
                        if dropped.newly {
                            self.hide_key(dropped.key, dropped.by);
                        }
                        continue;
                    }
                    land_changed |= land_watches
                        && u.pcode == aurora_prim::params::LL_PCODE_VOLUME
                        && self
                            .objects
                            .index_of(&ObjKey {
                                region: handle,
                                local_id: u.local_id,
                            })
                            .is_none();
                    // diagnostic: bakes-on-mesh textures on something that is
                    // not a mesh (shown as its base prim shape)
                    if u.pcode == aurora_prim::params::LL_PCODE_VOLUME
                        && !u.volume.is_mesh()
                        && u.texture_entry
                            .as_ref()
                            .is_some_and(|te| te.faces.iter().any(|f| crate::scene::avatar::bake_slot_for(&f.texture).is_some()))
                        && self.diag_reported.insert(u.full_id)
                    {
                        log::warn!(
                            "object {} (parent {}, attach state {}) uses bake textures but has no mesh params: sculpt {:?}, extra {:?}, path {} profile {}",
                            u.full_id,
                            u.parent_id,
                            u.state,
                            u.extra.sculpt,
                            u.extra,
                            u.volume.path.curve_type,
                            u.volume.profile.curve_type
                        );
                    }
                    let is_me = u.full_id == me;
                    let avatar_id = u.full_id;
                    let pos = u.position;
                    let velocity = u.velocity;
                    let acceleration = u.acceleration;
                    let parent = u.parent_id;
                    if is_me {
                        self.on_seat_parent_change(handle, parent);
                    }
                    if u.parent_id == 0
                        && Some(handle) == self.main_region
                        && !self.teleporting
                        && let Some(idx) = self.objects.index_of_uuid(&u.full_id)
                    {
                        self.unregister_attachment(idx);
                    }
                    self.on_camera_parent_change(handle, &u);
                    let foot_plane = u.foot_plane;
                    self.objects.upsert_at(handle, u, self.received, Instant::now());
                    self.note_friend_join_object(handle, avatar_id, foot_plane);
                    if is_me {
                        let at = self.agent_report_time();
                        self.agent
                            .on_server_update_at(pos, velocity, acceleration, parent != 0, Some(handle) == self.main_region, at);
                    }
                }
                self.move_rekeyed();
                if land_changed {
                    self.land.objects_changed(handle, Instant::now());
                }
                None
            }
            NetEvent::TerseUpdates { handle, updates } => {
                let me = self.agent_id;
                for t in updates {
                    let key = ObjKey {
                        region: handle,
                        local_id: t.local_id,
                    };
                    if let Some(idx) = self.objects.index_of(&key) {
                        let mut mine = false;
                        let mut seated = false;
                        self.objects.apply_terse_at(idx, &t, self.received, Instant::now());
                        if let Some(o) = self.objects.get(idx) {
                            mine = o.full_id == me;
                            seated = o.parent_id != 0;
                            let id = o.full_id;
                            self.note_friend_join_object(handle, id, t.foot_plane);
                        }
                        if mine {
                            let at = self.agent_report_time();
                            self.agent.on_server_update_at(
                                t.position,
                                t.velocity,
                                t.acceleration,
                                seated,
                                Some(handle) == self.main_region,
                                at,
                            );
                        }
                    } else {
                        // kept out of the world: it comes back where it is now
                        self.derender.apply_terse(&key, &t);
                    }
                }
                None
            }
            NetEvent::SetFollowCam {
                handle,
                object,
                properties,
            } => {
                if let Some(origin) = self.region_offset(handle) {
                    self.scripted_camera.set(object, handle, &properties, origin);
                }
                None
            }
            NetEvent::ClearFollowCam { object } => {
                self.scripted_camera.clear(object);
                None
            }
            NetEvent::SitResponse {
                object,
                auto_pilot,
                sit_rotation,
                ..
            } => {
                self.face_sit(object, auto_pilot, sit_rotation);
                Some(ev)
            }
            NetEvent::ObjectsKilled { handle, local_ids } => {
                let local_ids = self.hold_partner(handle, local_ids);
                let local_ids = self.hold_kills(handle, local_ids);
                self.kill_objects(handle, &local_ids);
                None
            }
            NetEvent::GltfOverrides { handle, local_id, sides } => {
                let key = ObjKey { region: handle, local_id };
                if sides.is_empty() {
                    self.gltf_overrides.remove(&key);
                } else {
                    let sides: Arc<[_]> = sides
                        .iter()
                        .map(|(face, od)| (*face, aurora_assets::material::PbrOverride::from_llsd(od)))
                        .collect();
                    self.gltf_overrides.insert(key, sides);
                }
                if let Some(o) = self.objects.index_of(&key).and_then(|i| self.objects.get_mut(i)) {
                    o.material_dirty = true;
                    o.render.needs_records = true;
                }
                None
            }
            NetEvent::Terrain { handle, patches } => {
                let edge_patches: Vec<_> = patches.iter().map(|p| (p.x * p.size, p.y * p.size, p.size)).collect();
                // land can come before the handshake: its own place says
                // the region reaches at least that far
                let reach = |axis: fn(&aurora_net::terrain::TerrainPatch) -> u32| {
                    let end = patches.iter().map(|p| (axis(p) + 1).saturating_mul(p.size)).max().unwrap_or(0);
                    end.min(MAX_REGION_SIZE).next_multiple_of(256).max(256)
                };
                let size = (reach(|p| p.x), reach(|p| p.y));
                {
                    let r = self.ensure_region(handle, size);
                    for p in patches {
                        let dirty = r.heightmap.apply_patch(p.x, p.y, p.size, &p.heights);
                        r.dirty_chunks.extend(dirty);
                    }
                    r.terrain_revision += 1;
                }
                self.dirty_terrain_patch_dependents(handle, &edge_patches);
                None
            }
            NetEvent::Wind { handle, grid } => {
                self.ensure_region(handle, (256, 256)).wind = *grid;
                None
            }
            NetEvent::Chat(c) => {
                self.on_chat(c);
                None
            }
            // process_chat_from_simulator: an avatar not built yet (the
            // login) is skipped; never our own, echoed back
            NetEvent::NearbyTyping { avatar, typing } => {
                if !typing {
                    self.nearby_typing.remove(&avatar);
                } else if avatar != self.agent_id && self.objects.index_of_uuid(&avatar).is_some() {
                    self.nearby_typing.insert(avatar);
                }
                None
            }
            NetEvent::MuteList(src) => {
                self.on_mute_list(src);
                None
            }
            NetEvent::FriendshipTerminated(id) => {
                if self.social.end_friendship(&id) {
                    log::info!("friendship ended by {id}");
                }
                None
            }
            NetEvent::CallingCardOffered { from, transaction, handle } => {
                self.on_calling_card_offer(from, transaction, handle);
                None
            }
            NetEvent::CallingCardAnswered { accepted } => {
                self.on_calling_card_answer(accepted);
                None
            }
            ev @ (NetEvent::Groups(_)
            | NetEvent::ActiveGroup { .. }
            | NetEvent::GroupDropped(_)
            | NetEvent::SessionInvite(_)
            | NetEvent::SessionStarted { .. }
            | NetEvent::SessionAgents { .. }
            | NetEvent::SessionError { .. }
            | NetEvent::SessionModerationFailed { .. }
            | NetEvent::SessionClosed { .. }
            | NetEvent::ChatSessionReply { .. }) => {
                if let NetEvent::SessionClosed { session, .. } = &ev {
                    self.call_session_closed(*session);
                }
                self.on_group_event(ev)
            }
            ev @ (NetEvent::VoiceInvite(_) | NetEvent::CallReply { .. } | NetEvent::SessionVoiceChannel { .. }) => {
                self.on_call_event(ev);
                None
            }
            NetEvent::InstantMessage(im) => {
                self.on_im(im);
                None
            }
            NetEvent::OfflineMessagesFailed => {
                // requestOfflineMessagesCoro: "Falling back to legacy method."
                self.groups.out.push(aurora_net::NetCommand::RequestOfflineMessagesLegacy);
                None
            }
            NetEvent::OfflineGroupInviteAccepted(_) => {
                // response_group_invitation_coro: sendAgentDataUpdateRequest
                self.groups.out.push(aurora_net::NetCommand::RequestGroups);
                None
            }
            NetEvent::Appearance(a) => {
                let id = a.avatar_id;
                self.listed_worn.insert(id, a.attachments.clone());
                let own = id == self.agent_id;
                let received = if own {
                    // older than the version a rebake stepped to is stale;
                    // that version itself is the bake we asked for
                    self.appearance_cof_version(&id)
                        .max(self.outfit.stepped_cof_version().saturating_sub(1))
                } else {
                    -1
                };
                match appearance_verdict(&a, own, received) {
                    AppearanceVerdict::Apply => {}
                    AppearanceVerdict::Stale => {
                        log::warn!(
                            "stale own appearance received: COF version {} after {received}, dropped",
                            a.cof_version
                        );
                        return None;
                    }
                    AppearanceVerdict::Empty { refresh } => {
                        // no reliable basis to know where the bakes are
                        // not for the answer to our own rebake: that
                        // would step and ask again for as long as it is empty
                        let stepped = self.outfit.stepped_cof_version();
                        if refresh && !(stepped >= 0 && a.cof_version == stepped) {
                            log::info!("empty own appearance: forcing a refresh");
                            self.notifications.push(
                                notifications::Kind::Info,
                                aurora_i18n::tr!("common-appearance"),
                                aurora_i18n::tr!("world-appearance-cloud-fix"),
                                notifications::Data::None,
                            );
                            self.rebake();
                        } else {
                            log::debug!("appearance of {id} without parameters ignored");
                        }
                        return None;
                    }
                }
                // the look the avatar cache drew in its place goes
                let kept = self.avatar_cache.appearance_came(&id);
                // LLVOAvatar::processAvatarAppearance: another avatar's
                // shape glides to its new values (setAnimationTarget), its
                // first appearance lands at once; from what it shows now
                // when a glide is under way. Within shape_tween::RANGE only.
                // (Aurora's own: from the kept look too, which was drawn)
                if !own {
                    let from = self
                        .shape_tweens
                        .shown(&id)
                        .map(<[u8]>::to_vec)
                        .or_else(|| self.appearances.get(&id).map(|(old, _)| old.visual_params.clone()))
                        .or_else(|| kept.map(|k| k.visual_params));
                    match from {
                        Some(from) if self.near_agent(&id, shape_tween::RANGE) => {
                            self.shape_tweens.start(id, from, a.visual_params.clone(), Instant::now());
                        }
                        _ => self.shape_tweens.cancel(&id),
                    }
                }
                self.appearance_counter += 1;
                if own {
                    // (with the outfit restore lines: when our bakes came; the
                    // hover height is the one the region tells the other
                    // viewers: after a region change, what the region left
                    // handed on, it is not written again)
                    log::info!(
                        "own appearance received: COF version {}, bakes {}, hover height {:+.3} m",
                        a.cof_version,
                        if a.texture_entry.is_some() { "present" } else { "absent" },
                        a.hover_height
                    );
                }
                self.appearances.insert(id, (a, self.appearance_counter));
                // Attachments using bakes-on-mesh must refresh too.
                self.mark_avatar_materials_dirty(&id);
                None
            }
            NetEvent::Sun(s) => {
                self.sun = Some((s, Instant::now()));
                None
            }
            NetEvent::CoarseLocations { handle, positions } => {
                self.note_friend_join_coarse(handle, &positions);
                // LLViewerRegion::processCoarseUpdate updates the followed
                // friend's position, including the coarse (4 m) altitude.
                if let Some(a) = &self.map.avatar
                    && let Some((_, pos)) = positions.iter().find(|(id, _)| *id == a.id)
                {
                    // Full object updates retain exact height above the
                    // coarse protocol's 1,020 m ceiling.
                    let pos = self
                        .objects
                        .index_of_uuid(&a.id)
                        .and_then(|i| self.objects.get(i))
                        .filter(|o| o.key.region == handle)
                        .map_or(*pos, |o| o.position);
                    let (ox, oy) = aurora_net::handle_to_origin(handle);
                    self.map
                        .agent_found(a.id, ox as f64 + pos.x as f64, oy as f64 + pos.y as f64, Some(pos.z));
                }
                self.objects.note_coarse_avatars(positions.iter().map(|(id, _)| *id));
                self.coarse.insert(handle, positions);
                None
            }
            NetEvent::RegionRemoved { handle } => {
                // (its parked objects die with it too: LLViewerObject::markDead)
                let parked: Vec<Uuid> = self.parked.remove(&handle).map(|p| self.dying_with(&p)).unwrap_or_default();
                self.remove_region_objects(handle, &parked);
                self.dirty_terrain_dependents(handle);
                self.regions.remove(&handle);
                self.coarse.remove(&handle);
                None
            }
            NetEvent::TeleportProgress { message, flags } => {
                if self.tp_cancel.ignores_progress(self.teleporting) {
                    log::warn!("Unexpected teleport progress message '{message}' (teleport cancelled)");
                    return None;
                }
                self.tp_cancel.on_simulator_flags(flags);
                if !self.teleporting {
                    self.tp_show_progress = false;
                }
                // LL teleport_strings.xml "progress" keys
                let text = match message.as_str() {
                    "sending_dest" | "sending_home" | "sending_landmark" => aurora_i18n::tr!("common-sending-to-destination"),
                    "redirecting" | "relaying" => aurora_i18n::tr!("world-mod-redirecting-to-another-location"),
                    "resolving" => aurora_i18n::tr!("world-mod-searching-for-destination"),
                    "contacting" => aurora_i18n::tr!("common-contacting-the-new-region"),
                    "requesting" => aurora_i18n::tr!("world-mod-requesting-teleport"),
                    "completing" | "completed_from" => aurora_i18n::tr!("world-mod-finishing-teleport"),
                    "arriving" => aurora_i18n::tr!("world-mod-arriving"),
                    "pending" => aurora_i18n::tr!("world-mod-waiting-for-server"),
                    _ => aurora_i18n::tr!("world-mod-teleporting"),
                };
                self.teleport_moved();
                self.tp_progress = (self.tp_progress + 0.06).clamp(0.15, 0.42);
                self.tp_status = text.into();
                None
            }
            NetEvent::TeleportFinished { handle, flying } => {
                // process_teleport_finish: a TeleportFinish after our cancel
                // means the simulator ignored it or got it too late; the
                // teleport is done on its side and resumes here
                // (restoreCanceledTeleportRequest), without its sound again.
                let restored = self.tp_cancel.on_finish() && !self.teleporting;
                if restored {
                    log::info!("Restoring canceled teleport request");
                    self.tp_failed = false;
                }
                // the region left is still the main one: the session changes
                // it right after this event (switch_region)
                self.tp_back_slurl = self.back_place();
                self.teleport_moved();
                let remote = Some(handle) != self.main_region;
                // TeleportStart has no destination. Unlike Firestorm's
                // process_teleport_start, defer its sound until a region change
                // is confirmed, preserving silence for local script/lure TPs.
                // A known remote request already played it in begin_teleport.
                if remote && !self.tp_show_progress && !restored {
                    self.ui_sounds.push(UiSound::TeleportOut);
                }
                self.tp_show_progress = remote;
                // TeleportFinish: the arrival is TELEPORT_START_ARRIVAL's,
                // whatever a stale TeleportLocal said
                self.local_teleport = false;
                self.tp_progress = self.tp_progress.max(0.5);
                self.tp_status = aurora_i18n::tr!("common-connecting-to-region").into();
                // Legacy Viewer process_teleport_finish: apply both states,
                // including landing. Destination restrictions still take effect
                // on arrival (land_if_fly_blocked).
                self.set_flying(flying || self.fly_after_teleport);
                Some(NetEvent::TeleportFinished { handle, flying })
            }
            NetEvent::TeleportLocal { flying } => {
                if !self.teleporting {
                    self.cancel_friend_join_flight();
                    self.cancel_friend_join();
                    self.map.cancel_avatar_teleport();
                }
                // process_teleport_local, indra/newview/llviewermessage.cpp.
                // This also covers server-initiated teleports: the following
                // AgentMovementComplete must record the arrival in history.
                self.teleport_moved();
                self.tp_show_progress = false;
                self.local_teleport = true;
                // A friend hop preserves existing flight here, but defers
                // taking off (even if flagged by the server) until its
                // arrival position has been applied.
                let flying = self.friend_join_local_flight(flying).unwrap_or(flying || self.fly_after_teleport);
                self.set_flying(flying);
                None
            }
            NetEvent::TeleportStarted { flags } => {
                self.tp_cancel.on_simulator_flags(flags);
                if !self.teleporting {
                    self.cancel_friend_join_flight();
                    self.cancel_friend_join();
                    self.map.cancel_avatar_teleport();
                    self.tp_show_progress = false;
                    log::info!("TeleportStart (arrived {})", self.arrived_once);
                }
                self.teleport_moved();
                self.tp_failed = false;
                self.tp_progress = self.tp_progress.max(0.10);
                self.tp_status = aurora_i18n::tr!("common-teleport-accepted").into();
                self.system_notice(
                    aurora_i18n::tr!("world-mod-teleporting"),
                    crate::world::notice_topics::Topic::Teleport,
                );
                None
            }
            NetEvent::TeleportFailed { reason, code, region } => {
                self.cancel_friend_join_flight();
                self.cancel_friend_join();
                self.tp_history.failed();
                self.tp_cancel.on_end();
                self.tp_back_slurl = None;
                self.teleporting = false;
                self.teleport_seat_stops.clear();
                self.tp_failed = true;
                self.teleport_access_ended(false);
                // handle_teleport_access_blocked: a refusal for the rating gets
                // its prompt instead of the reason, and process_teleport_failed
                // returns before CouldNotTeleportReason (the call takes the
                // refusal: once only)
                let prompted = self.teleport_access_failed();
                if !prompted {
                    let said = teleport_failure::text(code.as_deref().unwrap_or_default(), &reason, &region);
                    self.system_notice(
                        aurora_i18n::tr!("world-mod-teleport-failed", reason = said.clone()),
                        crate::world::notice_topics::Topic::Teleport,
                    );
                    // CouldNotTeleportReason: the simulator's failures only,
                    // the viewer's own ones stay a notice
                    if let Some(code) = &code {
                        log::warn!("teleport failed: '{reason}' (code '{code}')");
                        let reason = reason.clone();
                        self.tp_failure = Some(teleport_failure::Failure { text: said, reason });
                    }
                }
                // (for the textures loaded ahead for that place: `Travel::Refused`)
                Some(NetEvent::TeleportFailed { reason, code, region })
            }
            NetEvent::ScriptControlChange(blocks) => {
                for (take, controls, pass_on) in blocks {
                    self.script_controls.apply(take, controls, pass_on);
                }
                // LLAgent::rotateGrabbed, read by AgentState::yaw_by
                self.agent.rotate_grabbed = self.script_controls.rotate_grabbed();
                None
            }
            NetEvent::Alert { message } if self.ban_all.mutes_alert(&message, Instant::now()) => {
                log::info!("alert muted during a ban in all groups: {message}");
                None
            }
            NetEvent::Alert { message } => {
                self.map.on_alert(&message);
                let restart = message.to_lowercase().contains("restart");
                self.ui_sounds.push(if restart { UiSound::Restart } else { UiSound::Alert });
                self.system_message(message.clone());
                let id = self.notifications.push(
                    notifications::Kind::Alert,
                    aurora_i18n::tr!("world-mod-simulator-alert"),
                    message.clone(),
                    notifications::Data::None,
                );
                // SystemMessageTip (process_alert_core)
                let notice = self.notice_of(id, attention::Open::Notifications);
                self.ask_attention(attention::Cause::Notice, notice);
                let serial = self.recent_alerts.back().map_or(1, |(n, _)| n + 1);
                if self.recent_alerts.len() >= 8 {
                    self.recent_alerts.pop_front();
                }
                self.recent_alerts.push_back((serial, message.clone()));
                self.alerts.push_back(message);
                None
            }
            NetEvent::ScriptDialog {
                object_id,
                object_name,
                owner_id,
                ..
            } if self.script_dialog_blocked(&object_id, &object_name, &owner_id) => None,
            // RLVa @sendchat (LLScriptHandler::processNotification,
            // llnotificationscripthandler.cpp): a dialog or text box whose
            // answer would be said on public chat is not shown at all.
            NetEvent::ScriptDialog { channel: 0, .. } if self.rlva.has("sendchat") => {
                self.system_notice(aurora_i18n::tr!("rlva-blocked-script-dialog"), notice_topics::Topic::Warning);
                None
            }
            // A permission question follows the same block rule as script
            // dialogs and URLs (`object_blocked`): a blocked object, by id or
            // by name, or the blocked owner of an object in the scene.
            // process_script_question checks the object id alone
            // (LLMuteList::isMuted(taskid)); the owner and name checks are
            // stricter. No other condition drops it (no click needed, object
            // out of view or unknown, another region, Do Not Disturb).
            NetEvent::ScriptQuestion { task_id, object_name, .. } if self.object_blocked(&task_id, &object_name) => None,
            // process_load_url: isMuted(object_id, object_name), isMuted(owner_id)
            NetEvent::LoadUrl {
                object_id,
                object_name,
                owner_id,
                ..
            } if self.script_dialog_blocked(&object_id, &object_name, &owner_id) => None,
            NetEvent::ScriptDialog {
                sender,
                object_id,
                object_name,
                owner_name,
                owner_id,
                message,
                channel,
                buttons,
            } if self.omnifilter_script_dialog(sender, object_id, &object_name, &owner_name, owner_id, &message, channel, &buttons) => None,
            NetEvent::ScriptDialog {
                sender,
                object_id,
                object_name,
                owner_name,
                owner_id: _,
                message,
                channel,
                buttons,
            } => {
                let textbox = buttons.first().is_some_and(|b| b == "!!llTextBox!!");
                let data = if textbox {
                    notifications::Data::TextBox {
                        sender,
                        object: object_id,
                        channel,
                    }
                } else {
                    let buttons = if buttons.is_empty() { vec!["OK".to_owned()] } else { buttons };
                    notifications::Data::Dialog {
                        sender,
                        object: object_id,
                        object_name: object_name.clone(),
                        own_object: self
                            .objects
                            .index_of_uuid(&object_id)
                            .and_then(|idx| self.objects.get(idx))
                            .is_some_and(|o| o.owner_id == self.agent_id),
                        channel,
                        buttons,
                    }
                };
                // the menu keeps the name for blocking; the card shows it on one
                // line, and the owner's above the script's message
                let (object_name, owner_name) = (dialog_names::shown(&object_name).into_owned(), self.dialog_owner(&owner_name));
                // the older prompt this one replaces closes, with no reply
                // (LLScriptFloaterManager::onAddNotification)
                let rule =
                    script_dialog_limit::replaces(self.script_dialog_limit.unwrap_or_default(), self.script_dialog_source(&object_id));
                self.notifications
                    .close_script_prompts(|old, old_channel| script_dialog_limit::replaced(rule, (old, old_channel), (object_id, channel)));
                let body = dialog_names::owned(&owner_name, &message);
                let id = self
                    .notifications
                    .push(notifications::Kind::Script, object_name.clone(), body, data);
                self.link_object_notification(id, object_id, &object_name, &owner_name);
                // LLScriptFloater ("script_floater") opening
                self.ui_sounds.push(UiSound::ScriptFloaterOpen);
                // FSFlashOnScriptDialog and the ScriptDialog notification
                // (LLScriptFloaterManager::onAddNotification)
                let notice = self.notice_of(id, attention::Open::Notifications);
                self.ask_attention(attention::Cause::ScriptDialog, notice);
                None
            }
            NetEvent::ScriptQuestion {
                task_id,
                item_id,
                object_name,
                owner_name,
                questions,
                experience,
                region,
            } => {
                let requested = questions;
                let (questions, auto_accept) = self.rlva_script_permissions(task_id, questions);
                // process_script_question keeps what RLVa stripped for the
                // answer (RlvUtil::filterScriptQuestions, "rlv_blocked")
                let notice = self.rlva_permission_notice(requested, questions, &object_name);
                self.rlva_hold_permission_notice(task_id, item_id, notice);
                if auto_accept && experience.is_nil() {
                    self.rlva.out.push(aurora_net::NetCommand::ScriptAnswer {
                        task_id,
                        item_id,
                        questions,
                        region,
                    });
                    // forceResponse(YES): answered yes at once
                    self.rlva_answer_permission_notice(task_id, item_id, true);
                    return None;
                }
                // process_script_question: an experience's question waits
                // for the experience's details (LLExperienceCache::get), a
                // caution permission keeps the ordinary dialog
                if !experience.is_nil() && !experiences::caution(questions) {
                    let question = experiences::ExperienceQuestion {
                        task: task_id,
                        item: item_id,
                        object_name,
                        owner_name,
                        questions,
                        experience,
                        region,
                    };
                    if let Some(ready) = self.experiences.question(question) {
                        self.push_experience_question(ready);
                    }
                } else {
                    self.ui_sounds.push(UiSound::ScriptFloaterOpen);
                    let (object_name, owner_name) = (dialog_names::shown(&object_name).into_owned(), self.dialog_owner(&owner_name));
                    // ScriptQuestionCaution (PermissionsCautionEnabled, on by
                    // default): taking L$ or privileged land access warns first
                    let caution = experiences::caution(questions).then(|| notifications::CautionPrompt {
                        object_name: object_name.clone(),
                        owner_name: owner_name.clone(),
                    });
                    let (title, body) = if caution.is_some() {
                        (
                            aurora_i18n::tr!("world-notifications-caution-title").to_owned(),
                            notifications::caution_body(questions, &object_name, &owner_name),
                        )
                    } else {
                        let lines = notifications::permission_lines(questions);
                        (
                            aurora_i18n::tr!("world-mod-requested-permissions").to_owned(),
                            aurora_i18n::tr!(
                                "extra-object-owned-by-requests-permission-to",
                                object_name = object_name.to_string(),
                                owner_name = owner_name.to_string(),
                                value0 = lines.join("\n• ").to_string()
                            ),
                        )
                    };
                    let id = self.notifications.push(
                        notifications::Kind::Permissions,
                        title,
                        body,
                        notifications::Data::Permissions {
                            task: task_id,
                            item: item_id,
                            questions,
                            region,
                            experience: None,
                            caution,
                        },
                    );
                    self.link_object_notification(id, task_id, &object_name, &owner_name);
                }
                None
            }
            NetEvent::ExperienceInfo(list) => {
                for question in self.experiences.arrived(list) {
                    self.push_experience_question(question);
                }
                None
            }
            NetEvent::ExperienceLog(event) => {
                let (day, time) = experience_log::now();
                let entry = self.experiences.log.record(&event, &day, &time).clone();
                if self.experiences.log.notify {
                    self.experiences.want(entry.experience);
                    self.notify_experience_event(&entry);
                }
                None
            }
            NetEvent::ExperienceAttachment { experience, object_name } => {
                if self.rlva.enabled() {
                    self.rlva.controllers.attachment(experience, object_name, Instant::now());
                    self.rlva_controllers_tick(Instant::now());
                }
                None
            }
            NetEvent::ExperiencePermission { experience, result, .. } => {
                self.experiences.permission(experience, result);
                for (experience, transition) in std::mem::take(&mut self.experiences.env_clears) {
                    self.eep.clear_experience(experience, transition);
                }
                None
            }
            NetEvent::ExperienceEnvironment { experience, message } => {
                self.eep.push_experience(experience, &message);
                None
            }
            NetEvent::ExperiencesRefused {
                handle,
                parcel,
                experiences,
            } => {
                // testExperiencesOnParcelCoro: "Agent no longer on queried
                // parcel"; local ids repeat from one region to the next
                if self.main_region == Some(handle) && self.parcel.as_ref().is_some_and(|p| p.local_id == parcel) {
                    for experience in experiences {
                        log::info!("experience {experience} is not allowed on parcel {parcel}: its environment goes");
                        self.eep.clear_experience(experience, eep_env::TRANSITION_FAST);
                    }
                }
                None
            }
            NetEvent::ExperienceList { kind, ids } => {
                self.experiences.list_arrived(kind, ids);
                None
            }
            NetEvent::ExperienceAdmin { experience, admin } => {
                self.experiences.admin_arrived(experience, admin);
                None
            }
            NetEvent::ExperienceUpdated { experience, result } => {
                self.experiences.updated(experience, result);
                None
            }
            NetEvent::GroupExperiences { group, ids } => {
                self.experiences.group_arrived(group, ids);
                None
            }
            NetEvent::LoadUrl {
                object_name,
                owner_id,
                owner_is_group,
                message,
                url,
                ..
            } if self.omnifilter_load_url(&object_name, owner_id, owner_is_group, &message, &url) => None,
            NetEvent::LoadUrl {
                object_name,
                object_id,
                owner_id,
                owner_is_group,
                message,
                url,
            } => {
                self.on_link_offer((object_id, &object_name), owner_id, owner_is_group, &message, url);
                None
            }
            NetEvent::ScriptTeleportRequest {
                object_name,
                region,
                position,
                flags,
            } => {
                log::info!("llMapDestination from {object_name:?}: {region} {position:.0?}, flags {flags:#x}");
                // the app opens the map (LLFloaterWorldMap::openFloater)
                self.map
                    .map_destination(&region, position, flags)
                    .then_some(NetEvent::ScriptTeleportRequest {
                        object_name,
                        region,
                        position,
                        flags,
                    })
            }
            NetEvent::MeanCollisions(list) => {
                self.on_mean_collisions(list);
                None
            }
            NetEvent::Names(list) => {
                let who: Vec<Uuid> = list.iter().map(|(id, _, _)| *id).collect();
                for (id, first, last) in list {
                    self.social.avatar_names.on_legacy(id, &first, &last);
                    self.social.names.insert(id, social::format_name(&first, &last));
                }
                self.refresh_inventory_offer_names(&who);
                self.resolve_history_senders(&who);
                self.refresh_link_offer_owners(Some(&who));
                None
            }
            NetEvent::DisplayNames { names, bad_ids, max_age } => {
                self.social.avatar_names.on_display_names(&names, &bad_ids, max_age);
                let who: Vec<Uuid> = names.iter().map(|n| n.id).chain(bad_ids.iter().copied()).collect();
                self.refresh_inventory_offer_names(&who);
                self.resolve_history_senders(&who);
                self.refresh_link_offer_owners(Some(&who));
                None
            }
            NetEvent::DisplayNamesFailed(ids) => {
                self.social.avatar_names.on_failed(&ids);
                None
            }
            NetEvent::DisplayNameUpdate { name, old_display_name } => {
                let notice = self.social.avatar_names.on_update(&name, &old_display_name);
                self.refresh_inventory_offer_names(&[name.id]);
                self.resolve_history_senders(&[name.id]);
                self.refresh_link_offer_owners(Some(&[name.id]));
                log::info!("display name update: {notice}");
                if self.social.avatar_names.notify_changes {
                    self.system_message(notice);
                }
                None
            }
            NetEvent::FriendsOnline { ids, online } => {
                self.social.set_online(&ids, online);
                self.flush_online_notices();
                None
            }
            NetEvent::AvatarAnimations {
                avatar,
                mut anims,
                mut sources,
            } => {
                let now = Instant::now();
                self.drop_blacklisted_animations(avatar, &mut anims, &mut sources);
                if avatar == self.agent_id {
                    // which of ours start and stop, for teleport reports (#2700)
                    let before = self.animations.get(&avatar).map(Vec::as_slice).unwrap_or_default();
                    let started: Vec<_> = anims.iter().map(|a| a.0).filter(|id| !before.iter().any(|p| p.id == *id)).collect();
                    let stopped: Vec<_> = before.iter().map(|p| p.id).filter(|id| !anims.iter().any(|a| a.0 == *id)).collect();
                    // a new sequence id on a still-listed animation is a
                    // restart (LLVOAvatar::processAnimationStateChanges), which
                    // neither list above shows (#2869)
                    let restarted: Vec<_> = anims
                        .iter()
                        .filter(|(id, seq)| before.iter().any(|p| p.id == *id && p.sequence != *seq))
                        .map(|a| a.0)
                        .collect();
                    log::info!(
                        "own animations: {} playing, started {started:?}, stopped {stopped:?}, restarted {restarted:?}",
                        anims.len()
                    );
                    self.restop_seat_motions(&anims);
                    self.own_animations_awaited = None;
                    self.agent.ground_sit = anims.iter().any(|(id, _)| *id == body::ANIM_SIT_GROUND_CONSTRAINED);
                    // Firestorm process_avatar_animation / processAnimationStateChanges:
                    // source blocks correspond by index, and previous source entries
                    // survive packets without sources while the animation is active.
                    self.animation_sources.retain(|_, motions| {
                        motions.retain(|id| anims.iter().any(|(active, _)| active == id));
                        !motions.is_empty()
                    });
                    for (source, (id, _)) in sources.into_iter().zip(&anims) {
                        // a seat parked with its region is still known, as the
                        // Second Life viewer keeps a region's objects until it
                        // closes: its death then stops what it plays (#6796)
                        if !source.is_nil()
                            && (self.objects.index_of_uuid(&source).is_some() || self.is_parked(&source))
                            && self.animation_sources.entry(source).or_default().insert(*id)
                        {
                            // RecentAnimationList::addAnimation, on a new pair only
                            self.animation_log.record(*id, source, source == self.agent_id, now);
                        }
                    }
                }
                // the animations of our worn objects played from the cache
                // (world/avatar_cache): those the region lists now go on
                // as they are, without a restart; the others stay
                let cached: Vec<PlayingAnimation> = if avatar == self.agent_id {
                    let cached = self.avatar_cache.played_motions().copied().collect();
                    self.avatar_cache.region_signals(anims.iter().map(|a| a.0));
                    cached
                } else {
                    Vec::new()
                };
                let starts = self.animation_start();
                let prev = self.animations.remove(&avatar).unwrap_or_default();
                // ANIM_AGENT_TYPE starting: the typing sound at the avatar
                const ANIM_AGENT_TYPE: Uuid = Uuid::from_u128(0xc541c47f_e0c0_058b_ad1a_d6ae3a4584d9);
                if anims.iter().any(|(id, _)| *id == ANIM_AGENT_TYPE) && !prev.iter().any(|p| p.id == ANIM_AGENT_TYPE) {
                    self.typing_started.push(avatar);
                }
                let mut list: Vec<_> = anims
                    .into_iter()
                    .map(|(id, seq)| {
                        let previous = prev.iter().find(|p| p.id == id).map(|p| {
                            if cached.iter().any(|c| c.id == id) {
                                PlayingAnimation { sequence: seq, ..*p }
                            } else {
                                *p
                            }
                        });
                        PlayingAnimation::from_signal(id, seq, starts, previous.as_ref())
                    })
                    .collect();
                if avatar == self.agent_id {
                    for motion in self.avatar_cache.played_motions() {
                        if !list.iter().any(|a| a.id == motion.id) {
                            list.push(*motion);
                        }
                    }
                }
                if avatar == self.agent_id {
                    for preview in &mut self.local_previews {
                        preview.server = list.iter().find(|a| a.id == preview.signal.id).copied();
                    }
                    self.local_previews.retain(|p| !p.finished || p.server.is_some());
                    for preview in &self.local_previews {
                        list.retain(|a| a.id != preview.signal.id);
                        list.push(preview.signal);
                    }
                }
                self.animations.insert(avatar, list);
                self.note_friend_join_animations(avatar);
                None
            }
            NetEvent::Environment {
                handle,
                parcel_id: requested,
                environment,
            } => {
                let answer = eep::EnvAnswer::from_llsd(&environment);
                let parcel_id = answer.parcel_id;
                for w in eep::water_out_of_range(&environment) {
                    log::info!("water values out of the Legacy ranges, clamped: {w:?}");
                }
                match answer.day.as_ref().filter(|d| d.is_valid()) {
                    Some(d) => {
                        log::info!(
                            "EEP day cycle (parcel {parcel_id}): {} sky keys, {} water keys, day {} s",
                            d.sky_tracks[0].len(),
                            d.water.len(),
                            d.length
                        );
                        if let Some(s) = d.sky_tracks[0].first().map(|k| &k.1) {
                            log::info!(
                                "sky: classic {} probe ambiance {} sunlight {:?} ambient {:?} gamma {} cloud shadow {} blue horizon {:?} haze {} / {}",
                                s.can_auto_adjust,
                                s.probe_ambiance,
                                s.sunlight,
                                s.ambient,
                                s.gamma,
                                s.cloud_shadow,
                                s.blue_horizon,
                                s.haze_horizon,
                                s.haze_density
                            );
                        }
                        // the region's water (in the Legacy ranges; the
                        // values it sent out of them are logged on reading):
                        // what a report of odd water needs
                        if let Some(w) = d.water.first().map(|k| &k.1) {
                            log::info!(
                                "water: fog {:?} density {} underwater mod {} fresnel scale {} offset {} blur {} normal scale {:?} normal map {}",
                                w.fog_color,
                                w.fog_density,
                                w.underwater_fog_mod,
                                w.fresnel_scale,
                                w.fresnel_offset,
                                w.blur_multiplier,
                                w.normal_scale,
                                w.normal_map
                            );
                        }
                    }
                    None => log::info!(
                        "environment of parcel {parcel_id} (requested {requested}) has no valid day cycle ({})",
                        if answer.day.is_some() {
                            "empty water or ground sky track"
                        } else {
                            "none"
                        }
                    ),
                }
                let ctx = eep_env::AnswerContext {
                    main_region: self.main_region,
                    agent_parcel: self.parcel.as_ref().map(|p| p.local_id),
                    teleporting: self.teleporting,
                };
                let outcome = self.eep.on_answer(handle, requested, answer, ctx);
                log::info!("EEP answer for parcel {parcel_id}: {outcome:?}");
                None
            }
            NetEvent::WaterHeight { handle, height } => {
                if let Some(r) = self.regions.get_mut(&handle)
                    && let Some(info) = r.info.as_mut()
                {
                    Arc::make_mut(info).water_height = height;
                }
                None
            }
            NetEvent::ParcelMediaCommand { flags, command, time } => {
                self.media
                    .commands
                    .push(crate::media::ParcelMediaMsg::Command { flags, command, time });
                None
            }
            NetEvent::ParcelMediaUpdate {
                url,
                media_id,
                auto_scale,
                mime,
                width,
                height,
                looping,
                ..
            } => {
                self.media.commands.push(crate::media::ParcelMediaMsg::Update {
                    url,
                    media_id,
                    auto_scale,
                    mime,
                    width,
                    height,
                    looping,
                });
                None
            }
            NetEvent::RegionFlags { handle, flags, max_tasks } => {
                if let Some(r) = self.regions.get_mut(&handle) {
                    r.max_tasks = max_tasks;
                    if let Some(info) = r.info.as_mut()
                        && info.region_flags != flags
                    {
                        Arc::make_mut(info).region_flags = flags;
                    }
                }
                self.land_if_fly_blocked(handle);
                None
            }
            NetEvent::Land(ev) => {
                if let aurora_net::land::LandEvent::AttachmentScripts(result) = &ev {
                    match result {
                        Ok((_, attachments)) => {
                            self.temp_attachment_names.learn(attachments);
                            self.rlva_controller_resources(attachments)
                        }
                        Err(_) => self.rlva_controller_resources(&[]),
                    }
                }
                let ctx = land::SelectionContext {
                    agent_region: self.main_region,
                    region_id: self
                        .land
                        .sel
                        .as_ref()
                        .and_then(|s| self.regions.get(&s.handle))
                        .and_then(|r| r.info.as_ref())
                        .map_or(Uuid::nil(), |i| i.region_id),
                };
                if let aurora_net::land::LandEvent::Selected { info, .. } = &ev
                    && !info.is_group_owned
                {
                    self.social.want_name(info.owner_id);
                }
                // the environment editors wait for the answer of what they applied
                if let aurora_net::land::LandEvent::Environment {
                    handle,
                    local_id,
                    request,
                    result,
                } = &ev
                {
                    if let Some(request) = request {
                        self.environment_answers
                            .push((*request, result.as_ref().map(|_| ()).map_err(Clone::clone)));
                    }
                    // and Region / Estate shows the region's
                    if *local_id == aurora_net::land::REGION_PARCEL_ID && self.estate.open == Some(*handle) {
                        self.estate.environment_answer(result.as_ref());
                    }
                }
                self.land.apply(ev, &ctx);
                None
            }
            NetEvent::Estate(ev) => {
                match &ev {
                    aurora_net::estate::EstateEvent::TerrainTransforms {
                        handle,
                        transforms: Ok(transforms),
                    } => {
                        if let Some(region) = self.regions.get_mut(handle) {
                            region.terrain_surface.transforms = *transforms;
                        }
                    }
                    aurora_net::estate::EstateEvent::Stats { stats, .. } => self.on_sim_stats_alert(stats),
                    aurora_net::estate::EstateEvent::SimVersion { version, .. } => self.on_sim_version_alert(version),
                    _ => {}
                }
                if self.estate.apply(ev)
                    && let Some(handle) = self.estate.open
                {
                    self.refresh_region_window(handle, false);
                }
                None
            }
            NetEvent::SimFrameRate(fps) => {
                self.sim_fps = Some(fps);
                None
            }
            NetEvent::Health(health) => {
                // the app compares with UISndHealthReductionThreshold
                self.health_changes.push((self.health, health));
                self.health = health;
                None
            }
            NetEvent::Frozen(frozen) => {
                if frozen != self.frozen {
                    log::info!("frozen: {frozen}");
                }
                self.frozen = frozen;
                None
            }
            NetEvent::FreezeAlert(alert) => {
                // the AvatarFrozen… notifications, worded in the viewer's language
                let message = match &alert {
                    aurora_net::freeze::Alert::Frozen { by, seconds: Some(s) } => {
                        aurora_i18n::tr!("world-mod-frozen-for", name = by.as_str(), seconds = *s)
                    }
                    aurora_net::freeze::Alert::Frozen { by, seconds: None } => {
                        aurora_i18n::tr!("world-mod-frozen", name = by.as_str())
                    }
                    aurora_net::freeze::Alert::Unfrozen { by } => aurora_i18n::tr!("world-mod-unfrozen", name = by.as_str()),
                };
                self.ui_sounds.push(UiSound::Alert);
                self.system_message(message.clone());
                let id = self.notifications.push(
                    notifications::Kind::Alert,
                    aurora_i18n::tr!("world-mod-simulator-alert"),
                    message.clone(),
                    notifications::Data::None,
                );
                let notice = self.notice_of(id, attention::Open::Notifications);
                self.ask_attention(attention::Cause::Notice, notice);
                self.alerts.push_back(message);
                None
            }
            NetEvent::AgentParcel(info) => {
                // one line per parcel entered, or when its flight rule changes
                let fly = info.flags & aurora_net::parcel_flags::ALLOW_FLY != 0;
                if self
                    .parcel
                    .as_ref()
                    .is_none_or(|p| p.local_id != info.local_id || (p.flags & aurora_net::parcel_flags::ALLOW_FLY != 0) != fly)
                {
                    log::info!(
                        "agent parcel: local id {} in region {:x}, flight {}",
                        info.local_id,
                        self.main_region.unwrap_or(0),
                        if fly { "allowed" } else { "forbidden" }
                    );
                }
                self.parcel_name = info.name.clone();
                if !info.is_group_owned {
                    self.social.want_name(info.owner_id);
                }
                self.parcel = Some(info);
                self.record_arrival();
                None
            }
            NetEvent::AgentParcelChanged { handle, local_id } => {
                if self.main_region == Some(handle) {
                    let pushing = self.eep.pushing_experiences();
                    self.experiences.check_parcel(handle, local_id, pushing);
                }
                None
            }
            NetEvent::ParcelVoiceInfo {
                handle,
                local_id,
                allowed,
                use_estate,
            } => {
                if self.main_region == Some(handle)
                    && let Some(parcel) = self.parcel.as_mut().filter(|p| p.local_id == local_id)
                {
                    use aurora_net::parcel_flags as pf;
                    let mut flags = parcel.flags & !pf::ALLOW_VOICE_CHAT;
                    if allowed {
                        flags |= pf::ALLOW_VOICE_CHAT;
                    }
                    if let Some(estate) = use_estate {
                        flags &= !pf::USE_ESTATE_VOICE_CHAN;
                        if estate {
                            flags |= pf::USE_ESTATE_VOICE_CHAN;
                        }
                    }
                    if flags != parcel.flags {
                        Arc::make_mut(parcel).flags = flags;
                    }
                }
                None
            }
            NetEvent::RegionIdHandle { region_id, handle } => {
                self.landmarks.on_region_handle(region_id, handle);
                None
            }
            NetEvent::AvatarProfile(p) => {
                self.profiles.insert(*p);
                None
            }
            NetEvent::PickInfo(p) => {
                self.profiles.pick_received(self.agent_id, *p, std::time::Instant::now());
                None
            }
            NetEvent::AvatarPicks { target, picks } => {
                self.profiles.merge_picks(target, picks);
                None
            }
            NetEvent::AvatarNotes { target, notes } => {
                self.profiles.merge_notes(target, notes);
                None
            }
            NetEvent::AvatarGroups { avatar, groups } => {
                self.profiles.merge_groups(avatar, groups);
                None
            }
            NetEvent::AvatarClassifieds { target, list } => {
                // replies come in several messages: merge
                let l = self.profiles.classified_lists.entry(target).or_default();
                for (id, name) in list {
                    if !l.iter().any(|(c, _)| *c == id) {
                        l.push((id, name));
                    }
                }
                None
            }
            NetEvent::ClassifiedInfo(c) => {
                self.search
                    .name_row(search::Tab::Classifieds, search::Key::Id(c.id), &c.name, Vec::new());
                self.profiles.classifieds.insert(c.id, *c);
                None
            }
            NetEvent::ClassifiedStats { id, stats } => {
                self.profiles.classified_stats.insert(id, stats);
                None
            }
            NetEvent::ParcelInfo(p) => {
                self.place_details.parcel_known(p.id, p.global, &self.map);
                self.profiles.parcels.insert(p.id, *p);
                None
            }
            NetEvent::DirReply(r) => {
                self.search.apply_reply(&r);
                if matches!(r.rows, aurora_net::search::DirRows::Groups(_)) {
                    self.search.refresh_group_counts(&self.group_data);
                }
                None
            }
            NetEvent::EventInfo(e) => {
                let date = search::Value::Dated {
                    text: e.date.clone(),
                    unix: e.date_utc,
                };
                self.search
                    .name_row(search::Tab::Events, search::Key::Event(e.id), &e.name, vec![date]);
                self.search.events.insert(e.id, *e);
                None
            }
            NetEvent::GroupBanInGroup { group, agent, ban, ok } => {
                self.on_group_ban_in_group(group, agent, ban, ok);
                None
            }
            ev @ (NetEvent::GroupMembers(_)
            | NetEvent::GroupRoles(_)
            | NetEvent::GroupRoleMembers(_)
            | NetEvent::GroupTitles { .. }
            | NetEvent::GroupNotices { .. }
            | NetEvent::GroupMembersFailed { .. }
            | NetEvent::GroupBanList { .. }) => {
                // the Group titles window's own requests
                if let NetEvent::GroupTitles { group, request, titles } = &ev {
                    let name = self.groups.group(group).map(|g| g.name.clone()).unwrap_or_default();
                    if self.region_titles.on_titles(*group, *request, titles, &name) {
                        return None;
                    }
                }
                self.group_data.on_event(&ev);
                if matches!(ev, NetEvent::GroupMembers(_)) {
                    self.search.refresh_group_counts(&self.group_data);
                }
                None
            }
            NetEvent::GroupLand(reply) => {
                // process_places_reply: only for a group of ours
                if reply.group.is_nil() || self.groups.is_member(&reply.group) {
                    self.group_money.on_land(&reply);
                } else {
                    log::warn!("PlacesReply for a group we are not in");
                }
                None
            }
            NetEvent::GroupAccount(reply) => {
                self.group_money.on_account(&reply);
                None
            }
            // LLGroupMgr::processJoinGroupReply / processLeaveGroupReply: the
            // group list again, the group's data forgotten, its profile
            // asked again
            // processEjectGroupMemberReply: a failure refreshes the group
            NetEvent::GroupEjected { group, success } => {
                if !success {
                    log::warn!("group {group}: ejection refused, the group is asked again");
                    let member = self.groups.is_member(&group);
                    self.group_data.refresh(group, member);
                }
                None
            }
            NetEvent::GroupJoined { group, success } | NetEvent::GroupLeft { group, success } => {
                if success {
                    self.groups.out.push(aurora_net::NetCommand::RequestGroups);
                    self.group_data.clear(&group);
                    self.group_money.clear(&group);
                    self.search.request_group(group);
                }
                None
            }
            // processCreateGroupReply: the list asked again, the new group
            // ours at once with every ability until it arrives (Firestorm's
            // "fake it"), its profile and our balance asked
            // (LLPanelGroupCreate::refreshCreatedGroup); the window follows
            NetEvent::GroupCreated { group, success, .. } => {
                let name = self.groups.creating.take().unwrap_or_default();
                if success && !group.is_nil() {
                    self.groups.out.push(aurora_net::NetCommand::RequestGroups);
                    self.groups.out.push(aurora_net::NetCommand::RequestBalance);
                    if !self.groups.is_member(&group) {
                        self.groups.groups.push(aurora_net::GroupMembership {
                            id: group,
                            name,
                            insignia: Uuid::nil(),
                            powers: u64::MAX,
                            accept_notices: true,
                            list_in_profile: true,
                            contribution: 0,
                        });
                    }
                    self.search.request_group(group);
                }
                Some(ev)
            }
            NetEvent::GroupProfile(g) => {
                self.follow_group_insignia(g.id, g.insignia);
                let group = g.id;
                self.search.groups.insert(g.id, *g);
                self.search.refresh_group_counts(&self.group_data);
                self.refresh_inventory_offer_names(&[group]);
                self.refresh_link_offer_owners(Some(&[group]));
                None
            }
            NetEvent::ProductInfo(types) => {
                self.search.apply_land_types(types);
                None
            }
            NetEvent::RemoteParcel { handle, position, result } => {
                self.map.apply_remote_parcel(handle, position, result.as_ref().ok().copied());
                self.place_snapshots
                    .apply_remote_parcel(handle, position, result, &self.profiles.parcels);
                self.place_details.apply_remote_parcel(handle, position, result);
                None
            }
            NetEvent::UserRights { agent, rights } => {
                // LLAvatarTracker::processChange
                for (related, r) in rights {
                    if agent == self.agent_id {
                        // what the server holds, whether shown or not
                        self.status.rights_confirmed(related, r, std::time::Instant::now());
                        // the answer to our grant: see friend_rights
                        let shown = match self.social.rights_sync.answered(related, r) {
                            friend_rights::Answer::Show(r) => Some(r),
                            friend_rights::Answer::Keep => None,
                            friend_rights::Answer::Send(w) => {
                                self.groups.out.push(aurora_net::NetCommand::GrantUserRights {
                                    friend: related,
                                    rights: w,
                                });
                                None
                            }
                        };
                        if let Some(r) = shown
                            && let Some(f) = self.social.friends.iter_mut().find(|f| f.id == related)
                        {
                            f.rights_given = r;
                        }
                    } else if let Some(f) = self.social.friends.iter_mut().find(|f| f.id == agent) {
                        // the online right is not part of the change
                        f.rights_has = r | (f.rights_has & 1);
                    }
                }
                None
            }
            NetEvent::ProfileSaveFailed { target, reason } => {
                self.system_message(aurora_i18n::tr!(
                    "world-mod-could-not-save-the-profile",
                    reason = reason.to_string()
                ));
                // show what the server really has
                self.profiles.refresh(target);
                None
            }
            NetEvent::Balance(b) => {
                // the app compares with UISndMoneyChangeThreshold
                self.balance_changes.push((self.balance, b));
                self.balance = Some(b);
                // (the Pay window: a grid may answer a payment with it alone)
                Some(NetEvent::Balance(b))
            }
            NetEvent::LandHoldings { credit, committed } => {
                self.land_committed = committed;
                self.land_credit = credit;
                None
            }
            NetEvent::InventoryContents(c) => {
                self.inventory.apply_snapshots(c, true);
                None
            }
            NetEvent::InventoryUdpContents(c) => {
                self.inventory.apply_udp_snapshots(c, true);
                None
            }
            NetEvent::InventoryTreeFetched {
                request,
                mut result,
                read_scope,
            } => {
                use aurora_net::inventory::ais::FetchFailure;
                if let Err(error) = &mut result
                    && error.kind == FetchFailure::TooBig
                    && read_scope.is_some_and(|scope| scope.strong_count() == 0)
                {
                    error.kind = FetchFailure::SupersededCapability;
                }
                if self.inventory_background.on_reply(&mut self.inventory, request, result) {
                    self.announce_inventory_limit();
                }
                None
            }
            NetEvent::InventoryFetchFailed {
                folders,
                too_big,
                status,
                read_scope,
            } => {
                self.inventory.failed(&folders);
                if too_big && read_scope.is_some_and(|scope| scope.strong_count() == 0) {
                    // The old capability's 403 tells us nothing about the size
                    // of this folder. Read it with the agent's current capability.
                    log::debug!(target: "inventory_region_handoff", "inventory folder refusal from a superseded capability: {} folders", folders.len());
                    for id in folders {
                        self.inventory.retry(id);
                    }
                } else if too_big {
                    // A folder the server refuses even alone: record it and
                    // stop asking for it (search and refresh skip it too).
                    self.inventory_background.note_too_big(&mut self.inventory, &folders, status);
                    self.announce_inventory_limit();
                } else {
                    // BGFolderHttpHandler::processFailure puts a failed folder
                    // back in the queue. A fetch sent on the capabilities of
                    // the region just left fails once the agent is in the
                    // next one: asked again once per change of region, then
                    // on the new region's capabilities (`retry_failed`)
                    for id in folders {
                        if self.inventory_retried.insert(id) {
                            self.inventory.retry(id);
                        }
                    }
                }
                None
            }
            NetEvent::InventoryItems(mut items) => {
                let ids: Vec<_> = items.iter().map(|item| item.id).collect();
                self.inventory.items_answered(&ids, false);
                self.inventory.drop_removed(&mut items, std::time::Instant::now());
                self.inventory.add_items(items);
                None
            }
            NetEvent::AttachmentInventoryItems { mut items, coalesced } => {
                let ids: Vec<_> = items.iter().map(|item| item.id).collect();
                self.inventory.items_answered(&ids, true);
                if coalesced {
                    self.inventory.items_answered(&ids, false);
                }
                self.inventory.drop_removed(&mut items, std::time::Instant::now());
                self.inventory.add_attachment_items(items);
                None
            }
            NetEvent::InventoryOrphansFetched { request, owner, result } => {
                if owner == self.agent_id && self.inventory_background.on_orphans_reply(request, result.is_ok()) {
                    match result {
                        Ok(contents) => {
                            self.inventory.server_updated(contents.folders, Vec::new());
                            self.inventory.repair_lost_folders();
                            let (attachments, orphans): (Vec<_>, Vec<_>) = contents.items.into_iter().partition(|item| {
                                self.worn_attachment(&item.id).and_then(|i| self.objects.get(i)).is_some_and(|o| {
                                    o.attachment_point() != 0 && !temp_attachments::is_temp_attachment(o.full_id, Some(item.id))
                                })
                            });
                            self.inventory.add_attachment_items(attachments);
                            self.inventory.add_orphan_items(orphans);
                        }
                        Err(reason) => log::warn!("lost inventory recovery failed: {reason}"),
                    }
                }
                None
            }
            NetEvent::AttachmentAssetSaved(item) => {
                if self.rlva.enabled() {
                    self.rlva.watchdog.saved(item, Instant::now());
                }
                None
            }
            NetEvent::InventoryUpdated { folders, items, bulk } => {
                self.reveal_added(&folders, &items);
                if bulk {
                    self.inventory.bulk_updated(folders, items);
                } else {
                    self.inventory.server_updated(folders, items);
                }
                None
            }
            NetEvent::InventoryDescendents {
                folder_id,
                version,
                folders,
                items,
            } => {
                // Reject stale listings before reveal_added: a stale partial
                // that names an already-deleted item must not turn a pending
                // Reveal::Added into Reveal::Known and block the real delivery.
                if !self.inventory.stale_descendents_listing(folder_id, version) {
                    self.reveal_added(&folders, &items);
                    self.inventory.descendents_updated(folder_id, version, folders, items);
                }
                None
            }
            NetEvent::InventoryDelivery { transaction, folders } => {
                if self.rlva.enabled() {
                    self.rlva.offers.delivered(transaction, &folders, &self.inventory);
                }
                None
            }
            NetEvent::InventoryRemoved { folders, items } => {
                self.inventory.server_removed(&folders, &items);
                None
            }
            NetEvent::InventoryMoved { id, parent, folder, name } => {
                self.inventory.server_moved(id, parent, folder, name);
                None
            }
            NetEvent::InventoryItemsFailed {
                items,
                attachment,
                coalesced,
            } => {
                self.inventory.items_answered(&items, attachment);
                if coalesced {
                    self.inventory.items_answered(&items, !attachment);
                }
                self.inventory.items_failed(&items);
                None
            }
            NetEvent::InventoryItemsMissing {
                items,
                attachment,
                coalesced,
            } => {
                log::debug!("{} inventory items do not exist (broken links)", items.len());
                self.inventory.items_answered(&items, attachment);
                if coalesced {
                    self.inventory.items_answered(&items, !attachment);
                }
                self.inventory.items_missing(items);
                None
            }
            NetEvent::AppearanceRequestResult {
                cof_version,
                success,
                expected,
            } => {
                self.outfit.on_bake_result(cof_version, success, expected);
                None
            }
            NetEvent::CofVersionIncremented(version) => {
                let received = self.appearance_cof_version(&self.agent_id);
                self.outfit.on_cof_stepped(version, &mut self.inventory, received);
                None
            }
            NetEvent::MapBlocks { blocks, .. } => {
                self.map.apply_blocks(blocks);
                None
            }
            NetEvent::MapItems { item_type, items } => {
                self.map.apply_items(item_type, items);
                None
            }
            NetEvent::AgentFound { prey, x, y } => {
                // FindAgent only gives global X/Y. A loaded target in the
                // same spot can supply Z; a distant reply must not reuse our
                // own altitude (for example, a skybox at 3,000 m).
                let altitude = self.avatar_map_position(prey).and_then(|pos| {
                    let (ox, oy) = self.main_origin()?;
                    let nearby = (ox as f64 + pos.x as f64 - x).hypot(oy as f64 + pos.y as f64 - y) < 8.0;
                    nearby.then_some(pos.z)
                });
                self.map.agent_found(prey, x, y, altitude);
                None
            }
            NetEvent::ParcelCollision {
                handle,
                kind,
                use_pass,
                bitmap,
            } => {
                self.map.apply_collision(handle, kind, use_pass, bitmap);
                None
            }
            NetEvent::ParcelOverlay {
                handle,
                size,
                sequence,
                data,
            } => {
                self.parcel_visibility.invalidate(handle);
                // handle 0: a simulator we have no circuit to; no region for it
                if handle != 0 {
                    self.ensure_region(handle, size);
                }
                self.map.apply_overlay(handle, size, sequence, &data);
                None
            }
            NetEvent::LookAt {
                effect,
                source,
                target,
                offset,
                kind,
                ..
            } => {
                // LLHUDEffectLookAt::unpackData: only from an avatar in the
                // world (an effect without its source dies at once)
                let known = self
                    .objects
                    .index_of_uuid(&source)
                    .and_then(|i| self.objects.get(i))
                    .is_some_and(|o| o.is_avatar());
                if source != self.agent_id && known {
                    self.look_at.receive(effect, source, target, offset, kind);
                }
                None
            }
            NetEvent::PointAt {
                effect,
                source,
                target,
                offset,
                kind,
                ..
            } => {
                let known = self
                    .objects
                    .index_of_uuid(&source)
                    .and_then(|i| self.objects.get(i))
                    .is_some_and(|o| o.is_avatar());
                if source != self.agent_id && known {
                    self.point_at.receive(effect, source, target, offset, kind);
                }
                None
            }
            NetEvent::Beam {
                effect,
                source,
                target,
                position,
                color,
                duration,
            } => {
                // LLHUDEffectSpiral::unpackData: its source and its target
                // object must be in the world; ours are drawn on their own
                if source != self.agent_id {
                    let objects = &self.objects;
                    self.beams
                        .receive(effect, source, target, position, color, duration, std::time::Instant::now(), |id| {
                            objects.index_of_uuid(id).is_some()
                        });
                }
                None
            }
            NetEvent::ResetSkeleton {
                source,
                target,
                animations,
            } => {
                if let Some(reset) = self.skeleton_reset_from(source, target, animations) {
                    self.skeleton_resets.push(reset);
                }
                None
            }
            NetEvent::ChatServiceResponse { id, status, body } => {
                self.chat_service_response(id, status, body);
                None
            }
            NetEvent::HostImage {
                id,
                region,
                generation,
                bytes,
            } => {
                self.host_images.push(HostImage {
                    id,
                    region,
                    generation,
                    answer: bytes.map_or(HostAnswer::Missing, HostAnswer::File),
                });
                None
            }
            NetEvent::HostImageReopened { id, region, generation } => {
                self.host_images.push(HostImage {
                    id,
                    region,
                    generation,
                    answer: HostAnswer::Reopened,
                });
                None
            }
            other => Some(other),
        }
    }

    /// An object and everything under it. A walk with a stack, bounded by
    /// the store's size: the store refuses parent loops
    /// (`ObjectStore::break_parent_loop`), and this never recurses on data a
    /// simulator sent.
    fn mark_tree_material_dirty(&mut self, idx: usize) {
        let mut stack = vec![idx];
        let mut budget = self.objects.len();
        while let Some(i) = stack.pop() {
            let Some(o) = self.objects.get_mut(i) else {
                continue;
            };
            o.material_dirty = true;
            let key = o.key;
            budget = budget.saturating_sub(1);
            if budget == 0 {
                break;
            }
            stack.extend_from_slice(self.objects.children_of(&key));
        }
    }

    fn on_chat(&mut self, c: ChatMessage) {
        // process_chat_from_simulator (llviewermessage.cpp) returns for a
        // blocked object, or an object of a blocked owner, before anything
        // else: its RLVa commands never reach RlvHandler either.
        if c.source_type == aurora_net::ChatSourceType::Object && self.chat_blocked(&c) {
            return;
        }
        let controller_allowed = self.rlva_controller_chat_allowed(c.source_id);
        if c.source_type == aurora_net::ChatSourceType::Object
            && c.chat_type == aurora_net::ChatType::OwnerSay
            && c.message.starts_with('@')
            && controller_allowed
        {
            self.rlva_prepare_version(c.source_id, &c.message);
        }
        let inventory = &self.inventory;
        let shared_folder = |path: &str| rlva::shared_folder_exists(inventory, path);
        if controller_allowed && self.rlva.receive_with(&c, Some(&shared_folder)) {
            self.rlva_resolve_sources();
            self.rlva_sync_environment_lock();
            self.inventory.rlva_preview_mask = self.rlva.preview_mask();
            self.refresh_rlva_privacy();
            self.rlva_watchdog_command(Instant::now());
            // RestrainedLoveDebug: process_chat_from_simulator shows what
            // ran, failed or was retained as the object's chat line
            let Some(line) = self.rlva.take_debug_line() else {
                return;
            };
            let mut c = c;
            c.message = line;
            self.on_chat_line(c);
            return;
        }
        self.on_chat_line(c);
    }

    /// An object's or a resident's chat line, past the RLVa commands.
    fn on_chat_line(&mut self, c: ChatMessage) {
        let worn = (c.source_type == ChatSourceType::Object).then(|| self.worn_by_owner(&c));
        let mut c = c;
        // `@shownames` and `@showloc` rewrite what an object or the system
        // says, never what a resident typed ("avatar => filter only their
        // name", process_chat_from_simulator; `names::TextScope`)
        if c.source_type != aurora_net::ChatSourceType::Agent
            && let std::borrow::Cow::Owned(text) = self.rlva_filter_text(&c.message)
        {
            c.message = text;
        }
        let own_attachment = self.rlva.enabled()
            && c.source_type == aurora_net::ChatSourceType::Object
            && c.owner_id == self.agent_id
            && self.rlva_own_attachment_root(c.source_id).is_some();
        if !own_attachment && !self.rlva.receive_chat(&mut c, self.agent_id) {
            return;
        }
        if c.message.is_empty() || self.lsl_bridge.hides(&c) {
            return;
        }
        // a blocked resident's line goes to the history alone, if at all
        if self.chat_blocked(&c) {
            self.blocked_chat_line(c);
            return;
        }
        if self.object_chat_filtered(&c) {
            return;
        }
        // process_chat_from_simulator: before the debug channel takes its
        // lines
        if !self.omnifilter_chat(&mut c) {
            return;
        }
        // forwardChatToIDE, where processChat sends it: after the filters,
        // before the debug window takes its lines
        self.editor_sync_chat.offer(&c);
        if self.script_debug.route(&c, self.agent_id, Instant::now()) || self.anti_spam_chat(&c) {
            return;
        }
        let kind = match c.source_type {
            ChatSourceType::System => ChatKind::System,
            ChatSourceType::Object => ChatKind::Object(c.chat_type),
            ChatSourceType::Agent => {
                if c.source_id == self.agent_id {
                    // said, whispered or shouted: shown like anyone's
                    // (FSChatHistory::appendMessage styles by mChatType)
                    ChatKind::Own(c.chat_type)
                } else {
                    // "We have a real utterance now": no more typing
                    self.nearby_typing.remove(&c.source_id);
                    // LLNearbyChatHandler::processChat: the speaker joins
                    // the recent people
                    // (not one whose name is hidden: RlvActions::canShowName
                    // there, llfloaterimnearbychathandler.cpp)
                    if self.rlva_can_name(c.source_id) {
                        self.met(c.source_id);
                    }
                    // LLAgent::heardChat (half the time, ll_rand(2))
                    let coin = Uuid::new_v4().as_bytes()[0] & 1 == 0;
                    self.look_at.heard_chat(c.source_id, coin);
                    // FIRE-36367 (process_chat_from_simulator): said, whispered
                    // or shouted by someone else (9 = CHAT_TYPE_DIRECT)
                    if !c.source_id.is_nil()
                        && matches!(
                            c.chat_type,
                            ChatType::Whisper | ChatType::Normal | ChatType::Shout | ChatType::Other(9)
                        )
                    {
                        self.ui_sounds.push(UiSound::NearbyChat);
                    }
                    // UISndChatMention (LLIMMgr's nearby chat toast): a
                    // resident's line that mentions us, out of do not disturb
                    if !self.status.dnd && crate::ui::chat::mentions(&c.message, &self.agent_id) {
                        self.ui_sounds.push(UiSound::ChatMention);
                    }
                    ChatKind::Local(c.chat_type)
                }
            }
        };
        // IDEVO: avatars by their complete name ("Jane Doe (janedoe)")
        let from = match c.source_type {
            ChatSourceType::Agent => {
                // a name not cached yet stays the one the line came with:
                // under `@shownames` its stand-in is RlvStrings::getAnonym
                // of it (`rlva_sender`), not the one `complete` gives the id
                let names = &self.social.avatar_names;
                let complete = names.complete(&c.source_id);
                match names.raw(&c.source_id) {
                    Some(_) => complete.unwrap_or(c.from_name),
                    None => c.from_name,
                }
            }
            ChatSourceType::Object => object_speaker_name(c.from_name, self.mark_unnamed_objects),
            _ => c.from_name,
        };
        // RLVa `@shownames`: who the line names is decided now, once
        // (`Speaker`): the stand-in of a hidden speaker, the name of an
        // object rewritten
        let (speaker, from) = self.rlva_sender(names::NameScope::World, kind, c.source_id, from);
        // a resident's line that mentions the agent
        // (LLUrlRegistry::containsAgentMention)
        if matches!(kind, ChatKind::Local(_)) && crate::ui::chat::mentions(&c.message, &self.agent_id) {
            let notice = attention::Notice {
                title: self.chat_name(&c.source_id, &from).into_owned(),
                body: c.message.clone(),
                open: attention::Open::NearbyChat,
            };
            self.ask_attention(attention::Cause::Mention, Some(notice));
        }
        // process_chat_from_simulator: every line but ours and the debug
        // channel's (FSKeywords::chatContainsKeyword). An object's line
        // alerts no more while #741's option is on, unless its keyword option
        // is on too (#6291); Alchemy's Chat Alerts fire on an object's line
        // too (llchathistory.cpp, CAT_NEARBYCHAT)
        if !matches!(kind, ChatKind::Own(_) | ChatKind::Object(ChatType::Debug)) && self.keyword_alerts(kind) {
            self.keyword_alert(c.source_id, &from, &c.message, true, attention::Open::NearbyChat);
        }
        // a resident's line, not ours nor an object's: the Conversations
        // button may flash (the blocked never got this far)
        self.nearby_news |= matches!(kind, ChatKind::Local(_));
        if heard_from(kind, self.status.dnd) {
            self.last_speaker = Some(c.source_id);
        }
        // the bubbles: a resident's line (ourselves included) above their
        // head, never while we are in do not disturb
        // (process_chat_from_simulator, LLVOAvatar::addChat); an object's
        // said, whispered or shouted line above it, by the same rules, in a
        // store of its own (the reference viewers have no such bubbles: only
        // an avatar gets addChat there). llOwnerSay, llRegionSayTo and the
        // debug channel stay in the chat.
        let dnd = self.status.dnd;
        let store = match kind {
            ChatKind::Local(_) | ChatKind::Own(_) => Some(&mut self.bubble_chat),
            ChatKind::Object(_) => Some(&mut self.object_bubble_chat),
            _ => None,
        };
        if let Some(store) = store.filter(|_| !dnd) {
            use bubble_chat::Voice;
            let voice = match c.chat_type {
                ChatType::Whisper => Some(Voice::Whisper),
                ChatType::Normal => Some(Voice::Normal),
                ChatType::Shout => Some(Voice::Shout),
                _ => None,
            };
            if let Some(voice) = voice {
                store.add(
                    c.source_id,
                    bubble_chat::Utterance {
                        text: c.message.clone(),
                        from: from.clone(),
                        voice,
                        said: Instant::now(),
                    },
                );
            }
        }
        // LLViewerChat::getObjectImSLURL uses the message's owner and
        // position, even when the speaking object is not in the scene: the
        // region under the position (LLWorld::getRegionFromPosAgent), none
        // when no region we know holds it.
        let mut time = SystemTime::now();
        if matches!(kind, ChatKind::Object(_)) && !c.source_id.is_nil() {
            // RLVa @showloc: the location is masked when the line arrives,
            // so a later region change cannot reveal it (the inspector also
            // hides one kept from before the restriction)
            let slurl = c
                .region
                .and_then(|region| self.region_at_offset(region, c.position))
                .filter(|(r, _)| !r.name.is_empty() && !self.rlva_private_region(&r.name))
                .map(|(r, pos)| {
                    format!(
                        "{}/{:.0}/{:.0}/{:.0}",
                        crate::slurl::encode(&r.name),
                        pos.x.round(),
                        pos.y.round(),
                        pos.z.round()
                    )
                })
                .unwrap_or_default();
            time = self.remember_chat_object(crate::slapp::RemoteObject {
                id: c.source_id,
                // as the line keeps it (`rlva_sender`): the `name` of the
                // objectim link is chat.mFromName, rewritten already
                name: self.rlva_object_name(&from).into_owned(),
                owner: c.owner_id,
                group_owned: false,
                // the `rlv_shownames` of the line's objectim link
                // (process_chat_from_simulator): an owner hidden now, who
                // is not us
                owner_hidden: self.rlva.has("shownames") && !self.rlva_can_name(c.owner_id),
                slurl,
            });
        }
        // LLViewerChat::getChatColor: a resident's or an object's line said
        // beyond the say range from where we stand now is dimmed (ours is
        // said where we stand; a line of an unknown region is not judged)
        let beyond_range = !kind.is_own()
            && c.region
                .and_then(|h| self.region_offset(h))
                .is_some_and(|offset| radar::beyond_say_range(c.position, offset, self.agent.position, radar::chat_ranges().say));
        if let Some(worn) = worn {
            if worn {
                self.worn_speakers.insert(c.source_id, c.owner_id);
            } else {
                // a guess the object proved wrong (it loaded rezzed), or
                // taken off since: the cube again
                self.worn_speakers.remove(&c.source_id);
            }
        }
        self.push_chat(ChatLine {
            time,
            from,
            text: c.message,
            kind,
            source: c.source_id,
            origin: Origin::Live,
            blocked: false,
            beyond_range,
            speaker,
            private_history: false,
        });
    }

    /// Whether the object saying `c` is worn by its owner. From the object
    /// tree when it is there; otherwise, since the simulator never sends
    /// another avatar's HUDs, a line said within `WORN_SPEAKER_REACH` of the
    /// owner's loaded avatar counts as worn (a HUD or an attachment not
    /// loaded yet speaks from its wearer's position).
    fn worn_by_owner(&self, c: &ChatMessage) -> bool {
        if self.objects.index_of_uuid(&c.source_id).is_some() {
            return self.attachment_wearer(c.source_id).is_some_and(|(wearer, _)| wearer == c.owner_id);
        }
        let said = c.region.and_then(|h| self.region_offset(h)).map(|offset| offset + c.position);
        let owner = self
            .objects
            .index_of_uuid(&c.owner_id)
            .and_then(|i| self.objects.get(i))
            .filter(|o| o.is_avatar())
            .and_then(|o| radar::native_position(self, o));
        said.zip(owner)
            .is_some_and(|(said, owner)| said.distance(owner) <= WORN_SPEAKER_REACH)
    }

    /// The avatar wearing `source` and the prim of `source`'s link set on the
    /// attachment point, from the object tree (none for a rezzed object).
    pub(crate) fn attachment_wearer(&self, source: Uuid) -> Option<(Uuid, Uuid)> {
        let mut index = self.objects.index_of_uuid(&source)?;
        for _ in 0..64 {
            let object = self.objects.get(index)?;
            let parent = self
                .objects
                .parent_of(object)
                .and_then(|index| self.objects.get(index).map(|parent| (index, parent)))?;
            if parent.1.is_avatar() {
                return (object.attachment_point() != 0).then_some((parent.1.full_id, object.full_id));
            }
            index = parent.0;
        }
        None
    }

    fn on_im(&mut self, mut im: InstantMessage) {
        // a message to the whole region, before the rules of conversations
        // (region_messages.rs)
        if region_messages::is_region_message(&im) {
            if !self.anti_spam_im(&im) && self.omnifilter_im(&mut im) {
                self.on_region_message(&im);
            }
            return;
        }
        self.own_session_copy(&im);
        if self.im_blocked(&im) {
            return;
        }
        if self.anti_spam_im(&im) {
            return;
        }
        // processNewMessage: every dialog, before it is handled. The body as
        // received matches a session message with its other copy (#6319):
        // a rule may give two different messages the same replacement.
        let received = im.message.clone();
        if !self.omnifilter_im(&mut im) {
            return;
        }
        // an offer's service copy keeps the body a rule replaced (#4891)
        self.chat_service.unfiltered_body = (received != im.message).then(|| received.clone());
        // IM queries obey the same friends-only policy, before recvim.
        if im.dialog == 0 && self.friends_only_drops(&im.from_agent_id, &im.from_name) {
            log::info!("message from a non-friend dropped (friends only)");
            return;
        }
        if self.rlva_im_query(&im) {
            return;
        }
        let rlva_filter = self.rlva_receive_im(&mut im);
        // IM_TYPING_START / STOP (llimprocessing.cpp: processIMTypingStart /
        // Stop): "is typing" in their conversation, never a line
        if matches!(im.dialog, IM_TYPING_START | IM_TYPING_STOP) {
            if !im.from_agent_id.is_nil() {
                if im.dialog == IM_TYPING_START {
                    self.announce_typing(&im);
                }
                self.social.set_typing(im.from_agent_id, im.dialog == IM_TYPING_START);
            }
            return;
        }
        if self.on_session_im(&im, &received) || self.on_status_im(&im) || self.on_im_offer(&im) {
            return;
        }
        // decided before the message opens its conversation
        let autoresponse = self.autoresponse_due(&im);
        // 0 = message from user, 19 = message from object; others are notices etc.
        if im.message.is_empty() {
            return;
        }
        if im.dialog == 0 && !im.from_agent_id.is_nil() {
            // their message ends their "is typing" (LLIMModel::addMessage)
            self.social.set_typing(im.from_agent_id, false);
            // LLIMMgr::addMessage: the sender joins the recent people
            self.met(im.from_agent_id);
            // an ordinary message: their automatic response is behind them
            self.social.auto_responded.remove(&im.from_agent_id);
            if !im.from_name.is_empty() {
                self.social.names.entry(im.from_agent_id).or_insert_with(|| im.from_name.clone());
            }
            // UISndNewIncomingIMSession (by the IM mode), or UISndChatMention
            self.im_messages.push(ImMessage {
                kind: ImKind::Private,
                session: im.from_agent_id,
                new_session: !self.social.has_session(&im.from_agent_id),
                mention: crate::ui::chat::mentions(&im.message, &self.agent_id),
            });
            // named whatever `@shownames`: an instant message is not the
            // nearby chat (process_improved_im tests nothing for it)
            let from = self
                .social
                .avatar_names
                .complete_in(names::NameScope::Roster, &im.from_agent_id)
                .unwrap_or_else(|| im.from_name.clone());
            self.social.session_mut(im.from_agent_id);
            let open = attention::Open::Conversation(im.from_agent_id);
            self.keyword_alert(im.from_agent_id, &from, &im.message, false, open);
            // a message kept while we were offline says when it was sent
            // ("(Saved <date>)" before the text, llimprocessing.cpp)
            let text = if im.offline {
                saved_prefix(im.timestamp) + &im.message
            } else {
                im.message.clone()
            };
            self.social.offline_ims |= im.offline;
            let line = ChatLine {
                time: SystemTime::now(),
                from,
                text,
                kind: ChatKind::Im,
                source: im.from_agent_id,
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            };
            let opened = !self.chat_log.conversations.known.contains(&im.from_agent_id);
            let (line_time, line_text) = (line.time, line.text.clone());
            self.conversation_push(im.from_agent_id, line, true);
            // the Chat Service's capture and activity, offline too
            // (processNewMessage, LL viewer 26.5)
            self.direct_incoming(im.from_agent_id, line_time, &line_text, &im.message, im.offline, im.timestamp);
            // under @recvim the grid's history still keeps the real text
            // (#5246): its copy is masked the same
            if rlva_filter == rlva::communication::Received::Masked {
                self.direct_masked(im.from_agent_id, &im.message);
            }
            // sessionAdded with has_offline_msg: the log marks it unread
            if im.offline && opened {
                self.log_conversation(im.from_agent_id, true);
            }
            if rlva_filter != rlva::communication::Received::Masked {
                self.send_autoresponse(&im, autoresponse);
            }
            return;
        }
        // the grid's own message: a notice, not a line from "System"
        // (system_messages.rs)
        if system_messages::is_system_im(&im) {
            self.on_system_im(&im.message);
            return;
        }
        // dialog 19 = MessageFromObject
        if self.hide_object_returns && object_im_filter::is_return_notice(&im) {
            log::info!("object return message hidden: {}", im.from_name);
            return;
        }
        if self.object_im_filtered(&im) {
            return;
        }
        let kind = if im.dialog == 19 { ChatKind::ObjectIm } else { ChatKind::Im };
        let from = if im.from_name.is_empty() {
            aurora_i18n::tr!("common-system").to_owned()
        } else {
            im.from_name
        };
        // IM_FROM_TASK (LLIMProcessing::processNewMessage): the line belongs
        // to the object, the IM's session id; the sender is its owner (a
        // group with from_group) and the binary bucket its location. With
        // the owner's id, the name's Inspect showed no object and its Block
        // muted the owner, hiding all their chat and objects. An older
        // region gives no session id: no object to link then.
        let source = if im.dialog == 19 { im.session_id } else { im.from_agent_id };
        // RLVa `@shownames`, IM_FROM_TASK of LLIMProcessing::processNewMessage
        // (indra/newview/llimprocessing.cpp): the owner of the object is
        // hidden, and the object's name rewritten, when they stand around
        // us now, an `@shownames:<uuid>` exception included; a group's
        // object keeps both. Kept with the line (`rlv_shownames`).
        let owner_hidden = im.dialog == 19 && self.rlva.has("shownames") && !im.from_group && self.rlva_is_nearby(im.from_agent_id);
        let from = if owner_hidden {
            self.rlva_object_name(&from).into_owned()
        } else {
            from
        };
        let mut time = SystemTime::now();
        if im.dialog == 19 && !im.session_id.is_nil() {
            // RLVa @showloc masks the location of an object's IM from a
            // nearby region when it is received, as the Legacy Viewer does:
            // kept with the line, not checked against the regions of later
            let slurl = object_im_filter::origin(&im.binary_bucket)
                .filter(|o| !self.rlva_private_region(&o.region))
                .map(|o| match o.pos {
                    Some(p) => format!(
                        "{}/{:.0}/{:.0}/{:.0}",
                        crate::slurl::encode(&o.region),
                        p.x.round(),
                        p.y.round(),
                        p.z.round()
                    ),
                    None => crate::slurl::encode(&o.region),
                })
                .unwrap_or_default();
            time = self.remember_chat_object(crate::slapp::RemoteObject {
                id: im.session_id,
                name: from.clone(),
                owner: im.from_agent_id,
                group_owned: im.from_group,
                owner_hidden,
                slurl,
            });
        }
        // an object's message kept while we were offline (IM_FROM_TASK)
        let text = if im.offline && im.dialog == 19 {
            saved_prefix(im.timestamp) + &im.message
        } else {
            im.message
        };
        // an object's message by FSFlashOnObjectIM, told like an IM by its
        // name (GrowlManager::onNearbyChatMessage)
        let cause = if im.dialog == 19 {
            attention::Cause::ObjectIm
        } else {
            attention::Cause::Message
        };
        // (neither while #741's option keeps objects quiet)
        if self.alerts(kind) {
            let notice = attention::Notice {
                title: from.clone(),
                body: text.clone(),
                open: attention::Open::NearbyChat,
            };
            self.ask_attention(cause, Some(notice));
        }
        // an object's IM is checked as nearby chat (processNewMessage,
        // IM_FROM_TASK), as its line is (#741, #6291)
        if im.dialog == 19 && self.keyword_alerts(kind) {
            self.keyword_alert(im.from_agent_id, &from, &text, true, attention::Open::NearbyChat);
        }
        self.push_chat(ChatLine {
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
        });
    }

    /// IM dialogs that are offers or notices go to the notification center.
    /// Returns true when handled.
    fn on_im_offer(&mut self, im: &InstantMessage) -> bool {
        use notifications::{Data, Kind, im as d};
        let from = if im.from_name.is_empty() {
            aurora_i18n::tr!("world-mod-someone").to_owned()
        } else {
            im.from_name.clone()
        };
        let before = self.notifications.last_id();
        let n = &mut self.notifications;
        match im.dialog {
            // teleport offers and requests (teleport_invites.rs)
            d::LURE_USER => self.on_teleport_offer(im, &from),
            d::TELEPORT_REQUEST => self.on_teleport_request(im, &from),
            d::GODLIKE_LURE_USER => self.on_godlike_lure(im, &from),
            d::LURE_ACCEPTED => self.on_teleport_offer_answered(im, true),
            d::LURE_DECLINED => self.on_teleport_offer_answered(im, false),
            d::FRIENDSHIP_OFFERED => self.on_friendship_offer(im, &from),
            d::TASK_INVENTORY_OFFERED => {
                if self.on_task_inventory_offer(im, &from) {
                    return true;
                }
            }
            d::INVENTORY_OFFERED => {
                let asset_type = im.binary_bucket.first().map(|b| *b as i8).unwrap_or(-1);
                // A resident's offer is in our inventory before we answer:
                // prefetch it (inventory_offer_handler, llimprocessing.cpp),
                // or it stays unseen until the next login. A folder cannot be
                // fetched by id; it lands in the root, reloaded instead.
                let object = notifications::offered_object(&im.binary_bucket).map_or(Uuid::nil(), |(_, id)| id);
                if !object.is_nil() {
                    self.groups.out.push(if asset_type == notifications::AT_CATEGORY {
                        aurora_net::NetCommand::FetchInventory {
                            folders: vec![self.inventory.root],
                            owner: self.agent_id,
                            library: false,
                        }
                    } else {
                        aurora_net::NetCommand::FetchItems {
                            items: vec![object],
                            owner: self.agent_id,
                        }
                    });
                }
                let what = inventory_offers::item_label(&im.message);
                // Who gives is named or not now, once
                // (inventory_offer_handler, indra/newview/llimprocessing.cpp):
                // the notice is written with their name or with their
                // stand-in in its place, the NAME and `rlvanonym` NAME_SLURL
                // of UserGiveItem. Nothing else of its text is rewritten:
                // the item keeps the name it was given with.
                let named = self.rlva_names_giver(im.from_agent_id, false);
                // The name as the name settings show it, not the legacy name
                // the message carries: Firestorm's and Alchemy's link label
                // (`…/completename`, NAME_LABEL) and the Second Life viewer's
                // (`…/about`, NAME_SLURL) both come from the name cache, and
                // the entry follows it once the name arrives
                // (`refresh_inventory_offer_names`).
                let giver = if named {
                    self.social.want_name(im.from_agent_id);
                    self.resident_giver_name(im.from_agent_id, &from)
                } else {
                    self.rlva_anonymous(im.from_agent_id).display_name.clone()
                };
                let n = &mut self.notifications;
                let entry = n.push(
                    Kind::Inventory,
                    aurora_i18n::tr!("world-mod-gives-you", from = giver.clone(), what = what.to_string()),
                    String::new(),
                    Data::Inventory {
                        from: im.from_agent_id,
                        tx: im.session_id,
                        asset_type,
                        object,
                        task: false,
                        task_offer: None,
                    },
                );
                if named {
                    n.link_name(entry, giver, notifications::NameTarget::Avatar(im.from_agent_id));
                }
                if self.receive_inventory_offer(im, entry) {
                    return true;
                }
                self.ui_sounds.push(UiSound::InventoryOffer);
                self.on_inventory_offer_card(im, &from, asset_type, entry);
            }
            // FSShowJoinedGroupInvitations (FIRE-20385): an invitation to a
            // group we are already in is dropped unless asked for, before the
            // window flashes, as in Firestorm
            d::GROUP_INVITATION if self.groups.is_member(&im.from_agent_id) && !self.groups.show_joined_invitations => {
                log::info!("group invitation to a group we are already in: not shown");
                return true;
            }
            d::GROUP_INVITATION => {
                // invite_bucket_t: the membership fee, shown with the
                // invitation and confirmed on Accept (send_join_group_response).
                // Without it nothing could name the cost of joining: a bucket
                // of another size is dropped, as in the reference viewers
                // (LLIMProcessing::processNewMessage), and before the window
                // flashes, as in Firestorm.
                let Some(fee) = notifications::group_invite_fee(&im.binary_bucket) else {
                    log::warn!("malformed group invitation dropped ({}-byte bucket)", im.binary_bucket.len());
                    return true;
                };
                let body = if fee > 0 {
                    format!("{}\n{}", im.message.trim_end(), notifications::group_fee_line(fee))
                } else {
                    im.message.clone()
                };
                self.ui_sounds.push(UiSound::GroupInvitation);
                n.push(
                    Kind::Group,
                    aurora_i18n::tr!("world-mod-invitation-to-join-a-group"),
                    body,
                    Data::Group {
                        group: im.from_agent_id,
                        tx: im.session_id,
                        offline: im.offline,
                        fee,
                        confirming: false,
                    },
                );
            }
            d::GROUP_NOTICE => {
                self.ui_sounds.push(UiSound::GroupNotice);
                self.push_group_notice(im, &from);
            }
            d::FRIENDSHIP_ACCEPTED => {
                self.social.form_friendship(im.from_agent_id);
                self.status
                    .hide_from_new_friend(&mut self.social, &mut self.groups.out, im.from_agent_id);
                n.push(
                    Kind::Friendship,
                    aurora_i18n::tr!("world-mod-accepted-your-friendship", from = from.to_string()),
                    String::new(),
                    Data::None,
                );
                // (not for one accepted while we were away)
                if !im.offline {
                    self.note_given(im.from_agent_id, true);
                }
            }
            d::INVENTORY_ACCEPTED | d::INVENTORY_DECLINED => {
                let verb = if im.dialog == d::INVENTORY_ACCEPTED {
                    aurora_i18n::tr!("world-mod-accepted")
                } else {
                    aurora_i18n::tr!("world-mod-declined")
                };
                // Named or not as an offer of theirs would be, decided
                // now: IM_INVENTORY_ACCEPTED and IM_INVENTORY_DECLINED of
                // process_improved_im (indra/newview/llimprocessing.cpp)
                // write RlvStrings::getAnonym in place of the name.
                let named = self.rlva_names_giver(im.from_agent_id, false);
                let who = if named {
                    from.to_string()
                } else {
                    self.rlva_anonymous(im.from_agent_id).display_name.clone()
                };
                let id = self.notifications.push(
                    Kind::Inventory,
                    aurora_i18n::tr!("world-mod-has-your-object", from = who, verb = verb.to_string()),
                    String::new(),
                    Data::None,
                );
                if named {
                    self.notifications.name_resident(id);
                }
            }
            d::MESSAGEBOX | d::FROM_TASK_AS_ALERT => {
                n.push(Kind::Alert, from, im.message.clone(), Data::None);
            }
            // a notice opened in the group profile's Notices tab
            d::GROUP_NOTICE_REQUESTED => return self.group_data.on_notice_im(im),
            d::GOTO_URL => {
                let url = String::from_utf8_lossy(&im.binary_bucket).trim_end_matches('\0').to_owned();
                n.push(Kind::Url, from, im.message.clone(), Data::Url(url));
            }
            _ => return false,
        }
        // every offer and notice flashes (the end of processNewMessage);
        // the system hears those of the Legacy list (growl_notifications.xml:
        // TeleportOffered*, TeleportRequest, OfferFriendship, FriendshipAccepted,
        // UserGiveItem, ObjectGiveItem, GroupNotice, InventoryAccepted /
        // Declined, SystemMessageTip)
        let told = matches!(
            im.dialog,
            d::LURE_USER
                | d::GODLIKE_LURE_USER
                | d::TELEPORT_REQUEST
                | d::FRIENDSHIP_OFFERED
                | d::FRIENDSHIP_ACCEPTED
                | d::INVENTORY_OFFERED
                | d::TASK_INVENTORY_OFFERED
                | d::INVENTORY_ACCEPTED
                | d::INVENTORY_DECLINED
                | d::GROUP_NOTICE
                | d::MESSAGEBOX
        );
        let last = self.notifications.last_id();
        // The notice that hides who gave, or who answered what we gave,
        // links no one: their stand-in is plain text, as the `rlvanonym`
        // link of the Legacy Viewer is (`name_giver_notice`).
        let hidden = self.rlva.enabled()
            && matches!(im.dialog, d::INVENTORY_OFFERED | d::INVENTORY_ACCEPTED | d::INVENTORY_DECLINED)
            && !self.notifications.names_resident(last);
        if last != before
            && !hidden
            && !matches!(
                im.dialog,
                d::TASK_INVENTORY_OFFERED | d::GROUP_NOTICE | d::FROM_TASK_AS_ALERT | d::GOTO_URL | d::MESSAGEBOX
            )
        {
            let target = if im.from_group || im.dialog == d::GROUP_INVITATION {
                notifications::NameTarget::Group(im.from_agent_id)
            } else {
                notifications::NameTarget::Avatar(im.from_agent_id)
            };
            // (a notice that already links its sender keeps that name: a
            // resident's offer names them as the name settings do, not by
            // the legacy name the message carries)
            let linked = self
                .notifications
                .list
                .iter()
                .any(|n| n.id == last && n.name_links.iter().any(|l| l.target == target));
            if !linked {
                self.notifications.link_name(last, im.from_name.clone(), target);
            }
        }
        // (not for one accepted while we were away)
        if last != before && im.dialog == d::INVENTORY_ACCEPTED && !im.offline {
            self.note_given(im.from_agent_id, true);
        }
        let notice = if told && last != before {
            self.notice_of(last, attention::Open::Notifications)
        } else {
            None
        };
        // an offer is told as one; an alert, a notice or an answer as a notice
        let cause = if matches!(
            im.dialog,
            d::LURE_USER
                | d::GODLIKE_LURE_USER
                | d::TELEPORT_REQUEST
                | d::FRIENDSHIP_OFFERED
                | d::INVENTORY_OFFERED
                | d::TASK_INVENTORY_OFFERED
                | d::GROUP_INVITATION
        ) {
            attention::Cause::Offer
        } else {
            attention::Cause::Message
        };
        self.ask_attention(cause, notice);
        true
    }

    /// A group notice received (IM_GROUP_NOTICE, process_improved_im in
    /// indra/newview/llimprocessing.cpp and LLToastGroupNotifyPanel,
    /// originally LGPL 2.1): titled by its group and subject, its sender
    /// first in the text ("Sent by"), the group's insignia beside it and its
    /// attachment offered on the card. A notice whose bucket cannot be read
    /// still shows, titled by its sender as before.
    fn push_group_notice(&mut self, im: &InstantMessage, from: &str) {
        use notifications::{Data, Kind, NameTarget, NoticeAttachment};
        // "subject|message"
        let parts = im.message.split_once('|');
        let (subject, body) = parts.unwrap_or((aurora_i18n::tr!("common-group-notice"), im.message.as_str()));
        let bucket = aurora_net::groups::notice_bucket(&im.binary_bucket);
        if bucket.is_none() {
            log::warn!("group notice: malformed binary bucket");
        }
        let group = bucket.as_ref().map(|b| b.group).filter(|g| !g.is_nil());
        let group_name = group.and_then(|g| {
            self.groups
                .group(&g)
                .map(|m| m.name.clone())
                .or_else(|| self.search.groups.get(&g).map(|s| s.name.clone()))
                .filter(|name| !name.is_empty())
        });
        let title = format!("{} : {subject}", group_name.as_deref().unwrap_or(from));
        let sent_by = aurora_i18n::tr!("world-mod-group-notice-sent-by", sender = from.to_string());
        let text = if body.is_empty() { sent_by } else { format!("{sent_by}\n{body}") };
        let data = match (group, &bucket) {
            (Some(group), Some(b)) => Data::GroupNotice {
                group,
                attachment: b.has_inventory.then(|| NoticeAttachment {
                    from: im.from_agent_id,
                    tx: im.session_id,
                    name: b.item_name.clone(),
                    asset_type: b.asset_type,
                    saved: false,
                }),
            },
            _ => Data::None,
        };
        // its line in the group's chat (FSGroupNoticesToIMLog), kept when
        // the card is closed
        if let Some(group) = group {
            self.group_notice_to_chat(group, from, parts.map_or("", |p| p.0), body);
        }
        let id = self.notifications.push(Kind::Group, title, text, data);
        if let (Some(group), Some(name)) = (group, group_name) {
            self.notifications.link_name(id, name, NameTarget::Group(group));
        }
        // the sender, unless the notice came under the group's own id
        if Some(im.from_agent_id) != group {
            self.notifications
                .link_name(id, im.from_name.clone(), NameTarget::Avatar(im.from_agent_id));
        }
    }

    /// "Save to inventory" of a notice's attachment: into the system folder
    /// of its type, as an offer accepted (LLOfferInfo::mFolderID).
    pub fn save_notice_attachment(&mut self, group: Uuid) {
        let Some(asset_type) = self
            .group_data
            .get(&group)
            .and_then(|g| g.notice.as_ref())
            .and_then(|n| n.attachment.as_ref())
            .map(|a| a.1)
        else {
            return;
        };
        let inv = &self.inventory;
        let folder = inv
            .folders
            .values()
            .find(|f| !f.library && f.info.type_default == i32::from(asset_type))
            .map_or(inv.root, |f| f.info.id);
        self.group_data.save_attachment(group, folder);
    }

    /// Where the object of a caution question is, for its nearby chat line
    /// (notify_cautioned_script_question): its region and its position
    /// there, hidden under RLVa @showloc, None when it is not in the scene.
    fn caution_place(&self, task: &Uuid) -> Option<(String, String)> {
        if self.rlva.has("showloc") {
            return Some((
                aurora_i18n::tr!("rlva-hidden-region").to_owned(),
                aurora_i18n::tr!("rlva-hidden-generic").to_owned(),
            ));
        }
        let mut object = self.objects.get(self.objects.index_of_uuid(task)?)?;
        let region = self.regions.get(&object.key.region)?.name.clone();
        let mut position = object.position;
        for _ in 0..64 {
            let Some(parent) = self.objects.parent_of(object).and_then(|i| self.objects.get(i)) else {
                break;
            };
            position = parent.position + parent.rotation * position;
            object = parent;
        }
        Some((region, format!("{:.1}, {:.1}, {:.1}", position.x, position.y, position.z)))
    }

    /// An owner's name as the dialogs of objects show it: without
    /// " Resident" when legacy names are trimmed (LLCacheName::cleanFullName
    /// in process_script_question, buildFullName in process_script_dialog),
    /// on one line ([`dialog_names::shown`]).
    fn dialog_owner(&self, name: &str) -> String {
        let name = if self.social.avatar_names.options.trim_resident {
            name.strip_suffix(" Resident").unwrap_or(name)
        } else {
            name
        };
        dialog_names::shown(name).into_owned()
    }

    /// Preferences › Chat › Notifications' "Script dialogs per object". A
    /// change closes every open script dialog and text box without an
    /// answer, as the Legacy Viewer's commit signal on
    /// ScriptDialogLimitations (LLScriptFloaterManager::clearScriptNotifications);
    /// the first value given is only taken.
    pub fn set_script_dialog_limit(&mut self, limit: script_dialog_limit::Limit) {
        if self.script_dialog_limit.replace(limit).is_some_and(|was| was != limit) {
            self.notifications.close_script_prompts(|_, _| true);
        }
    }

    /// Where the object of a script dialog is, for its limit: the Legacy
    /// Viewer's getAttachmentItemID and isHUDAttachment, read on its
    /// linkset (`script_dialog_limit.rs`); an object not in view is in world.
    fn script_dialog_source(&self, object: &Uuid) -> script_dialog_limit::Source {
        use script_dialog_limit::Source;
        match self.objects.index_of_uuid(object).map(|idx| crate::build::select_type(self, idx)) {
            Some(crate::build::SelectType::Hud) => Source::Hud,
            Some(crate::build::SelectType::Attachment) => Source::Attachment,
            Some(crate::build::SelectType::World) | None => Source::InWorld,
        }
    }

    fn link_object_notification(&mut self, id: u64, object: Uuid, name: &str, owner_name: &str) {
        use notifications::NameTarget;
        self.notifications.link_name(id, name, NameTarget::Object(object));
        if let Some(owner) = self
            .objects
            .index_of_uuid(&object)
            .and_then(|i| self.objects.get(i))
            .map(|o| o.owner_id)
        {
            let group = self.groups.groups.iter().any(|g| g.id == owner)
                || self.land.group_names.contains_key(&owner)
                || self.search.groups.contains_key(&owner);
            self.notifications.link_name(
                id,
                owner_name,
                if group {
                    NameTarget::Group(owner)
                } else {
                    NameTarget::Avatar(owner)
                },
            );
        }
    }

    /// The Calling Cards folder, sent with a friendship offer
    /// (LLAvatarActions::requestFriendship).
    pub fn calling_card_folder(&self) -> Uuid {
        let inv = &self.inventory;
        inv.folders
            .values()
            .find(|f| !f.library && f.info.type_default == 2)
            .map(|f| f.info.id)
            .unwrap_or(inv.root)
    }

    /// ScriptQuestionExperience (process_script_experience_details): the
    /// experience's question once its details are known, grid-wide or not.
    fn push_experience_question(&mut self, q: experiences::ExperienceQuestion) {
        let details = self.experiences.details.get(&q.experience);
        let name = details
            .map(|d| d.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| q.experience.to_string());
        let scope = if details.is_some_and(|d| d.grid_wide()) {
            aurora_i18n::tr!("world-experiences-grid-scope")
        } else {
            aurora_i18n::tr!("world-experiences-land-scope")
        };
        let lines = notifications::permission_lines(q.questions);
        let object = dialog_names::shown(&q.object_name).into_owned();
        let owner = self.dialog_owner(&q.owner_name);
        let body = aurora_i18n::tr!(
            "world-experiences-question",
            object_name = object.clone(),
            owner_name = owner.clone(),
            scope = scope.to_owned(),
            experience = name.clone(),
            questions = lines.join("\n• ")
        );
        let id = self.notifications.push(
            notifications::Kind::Permissions,
            aurora_i18n::tr!("world-experiences-question-title", name = name.clone()),
            body,
            notifications::Data::Permissions {
                task: q.task,
                item: q.item,
                questions: q.questions,
                region: q.region,
                experience: Some(notifications::ExperiencePrompt {
                    id: q.experience,
                    name: name.clone(),
                    object_name: q.object_name.clone(),
                }),
                caution: None,
            },
        );
        self.notifications
            .link_name(id, name, notifications::NameTarget::Experience(q.experience));
        self.link_object_notification(id, q.task, &object, &owner);
        // process_script_experience_details: UISndQuestionExperience, off by
        // default like the Legacy Viewer's (Aurora played the script
        // dialog's sound here before the sound existed)
        self.ui_sounds.push(UiSound::QuestionExperience);
    }

    /// Answer a notification: messages to send and a URL to open.
    pub fn respond_notification(&mut self, id: u64, r: notifications::Response) -> (Vec<aurora_net::NetCommand>, Option<String>) {
        let data = self.notifications.list.iter().find(|n| n.id == id).map(|n| n.data.clone());
        if let Some(notifications::Data::RlvaQuery { from, exceptions }) = data {
            self.rlva_answer_im_query(from, exceptions, &r);
            self.notifications.respond(id, r, |_| Uuid::nil(), Uuid::nil());
            return (Vec::new(), None);
        }
        // the experience's profile opens over its question, which stays
        if let notifications::Response::OpenExperience(experience) = r {
            self.experiences.open_profile(experience);
            return (Vec::new(), None);
        }
        // send_join_group_response: joining for a fee is confirmed first,
        // naming the cost (JoinGroupCanAfford); short of L$, the invitation
        // stays and says so (JoinGroupCannotAfford, LLGroupActions::join)
        if matches!(r, notifications::Response::Accept)
            && let Some(notifications::Data::Group {
                fee, confirming: false, ..
            }) = &data
            && *fee > 0
        {
            let fee = *fee;
            if self.balance.is_some_and(|balance| balance < fee) {
                self.notifications.push(
                    notifications::Kind::Alert,
                    aurora_i18n::tr!("ui-group-profile-join-title"),
                    aurora_i18n::tr!("ui-group-profile-join-cannot-afford", cost = aurora_i18n::integer(i64::from(fee))),
                    notifications::Data::None,
                );
            } else {
                self.notifications.ask_group_fee(id);
            }
            return (Vec::new(), None);
        }
        // script_question_cb: a yes says what RLVa stripped from the
        // question (RlvUtil::notifyBlocked with its "rlv_blocked")
        if let Some(notifications::Data::Permissions { task, item, .. }) = &data
            && matches!(
                r,
                notifications::Response::Accept
                    | notifications::Response::Decline
                    | notifications::Response::Block
                    | notifications::Response::BlockExperience
            )
        {
            self.rlva_answer_permission_notice(*task, *item, matches!(r, notifications::Response::Accept));
        }
        // notify_cautioned_script_question: the answer to a caution
        // question is told in the nearby chat
        if let Some(notifications::Data::Permissions {
            task,
            questions,
            caution: Some(prompt),
            ..
        }) = &data
            && matches!(
                r,
                notifications::Response::Accept
                    | notifications::Response::Decline
                    | notifications::Response::Block
                    | notifications::Response::BlockExperience
            )
        {
            let place = self.caution_place(task);
            let granted = matches!(r, notifications::Response::Accept);
            self.system_notice(
                notifications::caution_chat_line(*questions, prompt, place, granted),
                if granted {
                    notice_topics::Topic::Info
                } else {
                    notice_topics::Topic::Warning
                },
            );
        }
        // script_question_cb: "Block object" (Mute) and "Block experience"
        // refuse the question first, then block
        if let Some(notifications::Data::Permissions { task, experience, .. }) = &data
            && matches!(r, notifications::Response::Block | notifications::Response::BlockExperience)
        {
            let (out, _) = self
                .notifications
                .respond(id, notifications::Response::Decline, |_| Uuid::nil(), Uuid::nil());
            match (&r, experience) {
                (notifications::Response::Block, Some(prompt)) => {
                    if let Err(error) = self.block(*task, &prompt.object_name, mutes::MuteType::Object) {
                        self.system_message(error);
                    }
                    // script_question_mute: the object's other questions go too
                    let blocked = *task;
                    self.notifications
                        .list
                        .retain(|n| !matches!(&n.data, notifications::Data::Permissions { task, .. } if *task == blocked));
                }
                (notifications::Response::BlockExperience, Some(prompt)) => {
                    self.experiences
                        .change(prompt.id, aurora_net::experience::ExperiencePermissionChange::Block);
                }
                _ => {}
            }
            return (out, None);
        }
        // script_question_cb: accepting an experience's question allows it
        // (the "experience_permission" event the profile listens to)
        if let (
            notifications::Response::Accept,
            Some(notifications::Data::Permissions {
                experience: Some(prompt), ..
            }),
        ) = (&r, &data)
        {
            self.experiences
                .permissions
                .insert(prompt.id, aurora_net::experience::ExperiencePermission::Allowed);
        }
        if matches!(r, notifications::Response::Block) {
            if let Some(notifications::Data::Inventory {
                from,
                task: true,
                task_offer: Some(offer),
                ..
            }) = &data
            {
                return (self.mute_task_inventory_owner(id, *from, offer), None);
            }
            if let Some(notifications::Data::Dialog {
                object,
                object_name,
                own_object: false,
                ..
            }) = self.notifications.list.iter().find(|n| n.id == id).map(|n| n.data.clone())
                && let Err(error) = self.block(object, &object_name, mutes::MuteType::Object)
            {
                self.system_message(error);
            }
            return (Vec::new(), None);
        }
        // voice calls (LLIncomingCallDialog::processCallResponse): accept,
        // decline (closing too) or "Start IM"
        if let Some(notifications::Data::Call { invite }) = &data {
            let invite = (**invite).clone();
            self.notifications.respond(id, r.clone(), |_| Uuid::nil(), Uuid::nil());
            let answer = match r {
                notifications::Response::Accept => calls::InviteAnswer::Accept,
                notifications::Response::Button(0) => calls::InviteAnswer::Text,
                _ => calls::InviteAnswer::Decline,
            };
            self.invite_card_answered(invite, answer);
            return (std::mem::take(&mut self.groups.out), None);
        }
        // a teleport refused for its rating (teleport_access.rs)
        if let Some(notifications::Data::MaturityChange { rating, prompt }) = data {
            let accept = matches!(r, notifications::Response::Accept);
            self.notifications.respond(id, r, |_| Uuid::nil(), Uuid::nil());
            self.answer_teleport_access(rating, prompt, accept);
            return (Vec::new(), None);
        }
        // teleport offers and requests: answered through their invitation,
        // closing the notification declines (as Firestorm's toasts do)
        if let Some(notifications::Data::Lure { invite, .. } | notifications::Data::TeleportRequest { invite, .. }) =
            self.notifications.list.iter().find(|n| n.id == id).map(|n| n.data.clone())
        {
            let accept = matches!(r, notifications::Response::Accept);
            self.notifications.list.retain(|n| n.id != id);
            return (self.answer_teleport_invite(invite, accept), None);
        }
        // callingcard_offer_callback: a decline also sends our do not
        // disturb response
        if matches!(r, notifications::Response::Decline)
            && let Some(notifications::Data::CallingCard { from, .. }) = &data
        {
            self.calling_card_declined(*from);
        }
        // friendship_offer_callback: formFriendship on accept
        if matches!(r, notifications::Response::Accept)
            && let Some(notifications::Data::Friend { from, .. }) =
                self.notifications.list.iter().find(|n| n.id == id).map(|n| n.data.clone())
        {
            self.befriend(from);
        }
        let inv = &self.inventory;
        let folder_of = |t: i32| {
            inv.folders
                .values()
                .find(|f| !f.library && f.info.type_default == t)
                .map(|f| f.info.id)
                .unwrap_or(inv.root)
        };
        // SL folder types match the asset types for the system folders
        let calling = folder_of(2);
        let folders: Vec<(i8, Uuid)> = [0i8, 1, 3, 5, 6, 7, 10, 13, 20, 21, 49, 56, 57]
            .iter()
            .map(|t| (*t, folder_of(*t as i32)))
            .collect();
        let root = inv.root;
        // refusing a resident's offer also discards what it already put in
        // our inventory; closing the notification keeps it
        let discard = match self.notifications.list.iter().find(|n| n.id == id).map(|n| &n.data) {
            Some(notifications::Data::Inventory { asset_type, object, .. })
                if !object.is_nil() && matches!(r, notifications::Response::Decline) =>
            {
                Some((*asset_type, *object))
            }
            _ => None,
        };
        // ShowInInventory: what a kept offer gives is shown in the inventory
        let kept = match self.notifications.list.iter().find(|n| n.id == id) {
            Some(notifications::Notification {
                data: notifications::Data::Inventory { object, task, .. },
                ..
            }) if matches!(r, notifications::Response::Accept) => Some((*object, *task)),
            // a notice's attachment: what the server adds next
            // (LLOpenTaskGroupOffer)
            Some(n) if matches!(r, notifications::Response::Accept) && n.offered_attachment().is_some() => Some((Uuid::nil(), true)),
            _ => None,
        };
        // a resident's offer: its card in the conversation takes the answer
        let offer_outcome = self
            .notifications
            .list
            .iter()
            .find(|n| n.id == id && matches!(n.data, notifications::Data::Inventory { task: false, .. }))
            .map(|n| notifications::outcome_of(n, &r));
        let accept = matches!(r, notifications::Response::Accept);
        let mut out = self.notifications.respond(
            id,
            r,
            |t| folders.iter().find(|(ft, _)| *ft == t).map(|(_, f)| *f).unwrap_or(root),
            calling,
        );
        self.route_script_dialog_replies_with_avatar(&mut out.0);
        self.friendship_answered(id, accept);
        self.rlva_shared_offer_answer(id, &mut out.0);
        self.received_items.answer(id, &mut out.0);
        if let Some((asset_type, object)) = discard {
            self.discard_offer(asset_type, object);
        }
        if let Some(outcome) = offer_outcome {
            self.inventory_offer_answered(id, outcome);
        }
        if let Some((object, task)) = kept {
            self.reveal_kept_offer(object, task);
        }
        out
    }

    /// After a region crossing, worn attachments and the vehicle we sit on
    /// live on the current simulator. Clear `ScriptDialogReply.sender` so
    /// session.rs routes those replies to `self.main` instead of the old
    /// region's circuit. Stationary neighbour-region objects keep their
    /// original sender.
    fn route_script_dialog_replies_with_avatar(&self, commands: &mut [aurora_net::NetCommand]) {
        for command in commands {
            let object_id = match command {
                aurora_net::NetCommand::ScriptDialogReply {
                    sender: Some(_),
                    object_id,
                    ..
                } => *object_id,
                _ => continue,
            };
            let Some(idx) = self.objects.index_of_uuid(&object_id) else {
                continue;
            };
            if !self.script_dialog_object_travels_with_avatar(idx) {
                continue;
            }
            if let aurora_net::NetCommand::ScriptDialogReply { sender, .. } = command {
                *sender = None;
            }
        }
    }

    /// Worn by us, or part of the linkset we are sitting on.
    fn script_dialog_object_travels_with_avatar(&self, idx: usize) -> bool {
        if crate::ui::context::wearer(self, idx) == Some(self.agent_id) {
            return true;
        }
        let Some(me) = self.objects.index_of_uuid(&self.agent_id) else {
            return false;
        };
        let Some(avatar) = self.objects.get(me) else {
            return false;
        };
        if avatar.parent_id == 0 {
            return false;
        }
        self.objects.linkset_root(me) == self.objects.linkset_root(idx)
    }

    /// A refused resident's offer is already in our inventory: it goes to
    /// the Trash (LLDiscardAgentOffer, indra/newview/llviewermessage.cpp,
    /// originally LGPL 2.1). The change is queued for the app and does not
    /// need the item to be fetched yet.
    pub(super) fn discard_offer(&mut self, asset_type: i8, object: Uuid) {
        use aurora_net::inventory::operations::{Mutation, Operation};
        use inventory::actions;
        let inv = &self.inventory;
        // 14: LLFolderType::FT_TRASH
        let Some(trash) = actions::system(inv, 14) else {
            log::warn!("refused inventory offer {object} left in place: no Trash folder");
            return;
        };
        if actions::under(inv, object, trash) {
            return;
        }
        // until it is fetched, it is where the server files its type (the
        // root for a folder: both share their numbers with the asset types)
        let from = actions::parent(inv, object)
            .or_else(|| actions::system(inv, i32::from(asset_type)))
            .unwrap_or(inv.root);
        self.inventory_edits.push(Mutation {
            operations: vec![Operation::Patch {
                id: object,
                folder: asset_type == notifications::AT_CATEGORY,
                body: aurora_llsd::llsd_map! { "parent_id" => trash },
            }],
            refresh: vec![from, trash],
            ..Default::default()
        });
    }

    /// Inventory changes decided outside the inventory window, for the app
    /// to send.
    pub fn take_inventory_edits(&mut self) -> Vec<aurora_net::inventory::operations::Mutation> {
        std::mem::take(&mut self.inventory_edits)
    }

    /// Run before a confirmed detach unlinks/removes its root, while the
    /// avatar parent and AttachItemID are still available. Child prims,
    /// temporary attachments and other avatars cannot change our COF.
    fn unregister_attachment(&mut self, idx: usize) {
        let Some(object) = self.objects.get(idx).filter(|o| !o.is_avatar()) else {
            return;
        };
        let ours = self
            .objects
            .parent_of(object)
            .and_then(|p| self.objects.get(p))
            .is_some_and(|p| p.is_avatar() && p.full_id == self.agent_id);
        let item = object.attachment_item_id();
        if !ours {
            return;
        }
        // LLVOAvatarSelf::detachObject (indra/newview/llvoavatarself.cpp,
        // LGPL 2.1): temporary attachments have no inventory item, but their
        // root and linked scripts still own motions that must be stopped.
        self.stop_linkset_motions(idx);
        if let Some(item) = item {
            self.attachment_inventory.detached(item);
        }
        if let Some(item) = item
            && self.outfit.keeps_cof_link(item)
        {
            // before the login restore has read the COF, or replaced by the
            // region while it puts the outfit on: the link stays, and the
            // restore wears it again (mAttachmentInvLinkEnabled)
            return;
        }
        if let Some(item) = item
            && let Some(change) = appearance::unlink_attachment(&mut self.inventory, item)
        {
            self.inventory_edits.push(change);
        }
    }

    /// Name of an avatar by id (from its object name-values).
    pub fn avatar_name(&self, id: &Uuid) -> Option<String> {
        if !id.is_nil() && !self.rlva_can_name(*id) {
            return Some(self.rlva_anonymous(*id).display_name.clone());
        }
        self.scene_name(id)
    }

    /// The name the scene gives an avatar, whatever RLVa hides: for the
    /// callers that applied `@shownames` themselves.
    fn scene_name(&self, id: &Uuid) -> Option<String> {
        let idx = self.objects.index_of_uuid(id)?;
        self.objects.get(idx)?.display_name()
    }

    /// Friends' online / offline notices once their names are known
    /// (LLAvatarNameCache::get with a callback).
    pub fn flush_online_notices(&mut self) {
        for (id, n, online) in self.social.take_online_notices() {
            // a set with "Show notifications" brings them as a toast and in
            // nearby chat when the global choices are off
            // (LLNotificationTipHandler::processNotification,
            // on_avatar_name_cache_notify; FIRE-3522)
            let for_set = self.contact_sets.notify_for(&id);
            let toast = self.notifications.toasts.presence || (self.contact_sets.notices_toast && for_set);
            let in_chat = self.notifications.toasts.presence_in_chat || (self.contact_sets.notices_chat && for_set);
            // FIRE-2731 (on_avatar_name_cache_notify)
            self.ui_sounds
                .push(if online { UiSound::FriendOnline } else { UiSound::FriendOffline });
            // the line of an open conversation with them, so a message is not
            // written to someone who just left
            // (LLIMModel::proccessOnlineOfflineNotification, llimview.cpp):
            // never opens one
            if self.social.has_session(&id) {
                self.session_system(id, n.clone());
            }
            // the toast of LLNotificationTipHandler (ChatOnlineNotification),
            // never during login, in do not disturb nor for a blocked resident
            if toast && self.notifications.started && !self.status.dnd && !self.mutes.is_muted_id(&id) {
                let notification = self.notifications.push_presence(id, n.clone(), online);
                self.notifications.link_name(
                    notification,
                    self.social.name_in(names::NameScope::Roster, &id),
                    notifications::NameTarget::Avatar(id),
                );
            }
            // FriendOnlineOffline for the system (never during login)
            if self.notifications.started && !self.mutes.is_muted_id(&id) {
                let notice = attention::Notice {
                    title: n.clone(),
                    body: String::new(),
                    open: attention::Open::Conversation(id),
                };
                self.ask_attention(attention::Cause::Presence(online), Some(notice));
            }
            // the line of nearby chat (OnlineOfflinetoNearbyChat), only when
            // asked for: the toast already says it
            if in_chat {
                // checked as nearby chat (LLAvatarTracker::processNotify),
                // unless notices are kept quiet (#741) without their keyword
                // option (#6291). Firestorm's: Alchemy's Chat Alerts never
                // fire on a system line (CAT_GENERAL, llchathistory.cpp), but
                // keywords are Firestorm's feature here
                if self.keyword_alerts(ChatKind::System) {
                    let from = self.social.name_in(names::NameScope::Roster, &id);
                    self.keyword_alert(id, &from, &n, true, attention::Open::NearbyChat);
                }
                // the name is a link to the resident (social::online_chat_line)
                self.system_notice(social::online_chat_line(id, online), notice_topics::Topic::Radar);
            }
        }
    }

    /// The line `m` just added to its conversation, when a resident wrote
    /// it (no system lines, no objects, nothing of ours or of the blocked).
    fn resident_line(&self, m: &ImMessage) -> Option<&ChatLine> {
        let line = self.social.ims.iter().find(|s| s.other == m.session).and_then(|s| s.lines.back())?;
        (!line.source.is_nil() && line.source != self.agent_id && line.kind == ChatKind::Im && !self.mutes.is_muted_id(&line.source))
            .then_some(line)
    }

    /// `m` makes the Conversations button flash while the window is closed
    /// (FSFloaterIMContainer::addFlashingSession, from notify_of_message in
    /// llimview.cpp): a resident's message, never in do not disturb. Group
    /// chats too, whatever their toast.
    pub fn message_flashes_conversations(&self, m: &ImMessage) -> bool {
        !self.status.dnd && self.resident_line(m).is_some()
    }

    /// A message received in a conversation that is not in sight
    /// (`in_sight`: its tab shown in the Conversations window): a toast, and
    /// when asked for an entry under the bell until the conversation is
    /// read, as notify_of_message decides (llimview.cpp) — never in do not
    /// disturb with the Legacy Viewer's toasts, group chats by their own
    /// preference.
    pub fn notify_message(&mut self, m: &ImMessage, in_sight: bool) {
        let prefs = self.notifications.toasts;
        let wanted = match m.kind {
            ImKind::Group => prefs.group_im,
            ImKind::Private | ImKind::Conference => prefs.im,
        };
        // Aurora's paused bell still keeps them in "To do", silently; a
        // toast alone has nothing to show then
        if !wanted || in_sight || (self.status.dnd && !(self.notifications.aurora && prefs.im_in_bell)) {
            return;
        }
        let Some(line) = self.resident_line(m) else {
            return;
        };
        let (from, text) = (line.source, line.text.clone());
        let group = m.kind != ImKind::Private;
        // an emote reads "Jane waves", as LLToastIMPanel writes it
        let emote = attention::emote_line(&line.from, &text);
        let (title, body) = if group {
            (
                self.session_title(&m.session),
                emote.unwrap_or_else(|| format!("{}: {text}", line.from)),
            )
        } else {
            (line.from.clone(), emote.unwrap_or(text))
        };
        let notification = self.notifications.push_message(m.session, from, title, body, prefs.im_in_bell);
        self.notifications.link_name(
            notification,
            self.social.name_in(names::NameScope::Roster, &from),
            notifications::NameTarget::Avatar(from),
        );
        if m.kind == ImKind::Group {
            self.notifications.link_name(
                notification,
                self.session_title(&m.session),
                notifications::NameTarget::Group(m.session),
            );
        }
    }

    /// Show `conversation` in the Conversations window. `to_type` gives its
    /// field the keyboard too, as FSFloaterIM::show → setFocus(true) →
    /// focusFirstItem (indra/newview/fsfloaterim.cpp) does for a conversation
    /// the user asked for; a call shows it alone, leaving the keyboard where
    /// it was.
    pub fn focus_conversation(&mut self, conversation: Uuid, to_type: bool) {
        self.social.focus_im = Some(conversation);
        self.social.focus_im_to_type = to_type;
    }

    /// A friend's or a message's card clicked: it is acknowledged (gone from
    /// the bell, the conversation read) and the conversation to show is
    /// returned — the friend's IM (LLAvatarActions::startIM) or the session
    /// of the messages (FSFloaterIM::show).
    pub fn open_from_notification(&mut self, id: u64) -> Option<Uuid> {
        let n = self.notifications.list.iter().find(|n| n.id == id)?;
        let session = match n.data {
            notifications::Data::Presence { who, online: true } => {
                self.social.session_mut(who);
                who
            }
            notifications::Data::Message { session, .. } => session,
            _ => return None,
        };
        self.notifications.list.retain(|n| n.id != id);
        if let Some(s) = self.social.ims.iter_mut().find(|s| s.other == session) {
            s.unread = 0;
        }
        self.acknowledge_read_messages();
        // a click on the toast or the card: ready to type in
        self.focus_conversation(session, true);
        Some(session)
    }

    /// Each frame: the file of the history once read, and what left the
    /// notification list since.
    pub fn record_notification_history(&mut self) {
        self.notification_history.poll();
        self.close_orphan_inventory_offers();
        for e in self.notifications.take_departures() {
            self.notification_history.add(e);
        }
    }

    /// The message entries whose conversation has been read leave the bell.
    pub fn acknowledge_read_messages(&mut self) {
        let ims = &self.social.ims;
        self.notifications
            .acknowledge_messages(|s| ims.iter().find(|i| i.other == *s).is_none_or(|i| i.unread == 0));
    }

    /// Complete name of an avatar ("Jane Doe (janedoe)"), else its legacy
    /// name (name-values, UUIDNameReply).
    pub fn person_name(&self, id: &Uuid) -> Option<String> {
        self.person_name_in(names::NameScope::World, id)
    }

    /// `person_name` for a name shown in `scope`.
    pub fn person_name_in(&self, scope: names::NameScope, id: &Uuid) -> Option<String> {
        self.social
            .avatar_names
            // (the stand-in of a resident `scope` hides: the names below
            // are those of the residents it shows)
            .complete_in(scope, id)
            .or_else(|| self.scene_name(id))
            .or_else(|| self.social.names.get(id).cloned())
    }

    /// A resident's complete name `from` as chat shows it: the display name
    /// alone while Preferences › Chat hides usernames
    /// (`AvatarNames::without_username`), in the lines and cards over the
    /// world, the cards of a conversation and the alerts of its lines.
    pub fn chat_name<'a>(&self, id: &Uuid, from: &'a str) -> std::borrow::Cow<'a, str> {
        match self
            .chat_hide_usernames
            .then(|| self.social.avatar_names.without_username(id, from))
            .flatten()
        {
            Some(name) => std::borrow::Cow::Owned(name),
            None => std::borrow::Cow::Borrowed(from),
        }
    }

    pub fn region_name(&self) -> String {
        self.main().map(|r| r.name.clone()).unwrap_or_default()
    }

    /// The agent's region granted the capability `name`
    /// (LLViewerRegion::isCapabilityAvailable).
    pub fn main_has_cap(&self, name: &str) -> bool {
        self.main().is_some_and(|r| r.caps.contains_key(name))
    }

    /// The currency helper the agent's region names in place of the grid's
    /// (LFSimFeatureHandler::helperUriOverride); None when it names none.
    pub fn currency_base_uri(&self) -> Option<&str> {
        self.main().map(|r| r.currency_base_uri.as_str()).filter(|uri| !uri.is_empty())
    }

    /// Tea::getCurrency: the agent's region's own symbol, else the grid's
    /// (`grid_currency`).
    pub fn currency_symbol(&self) -> &str {
        self.main()
            .map(|r| r.currency_symbol.trim())
            .filter(|symbol| !symbol.is_empty())
            .unwrap_or(&self.grid_currency)
    }

    /// The agent's region honours OpenSim's export permission
    /// (LFSimFeatureHandler::simSupportsExport).
    pub fn export_supported(&self) -> bool {
        self.main().is_some_and(|r| r.export_supported)
    }

    /// The region we are in reads GameControlData (gAgent.getRegion()'s
    /// gameControlEnabled).
    pub fn game_control_enabled(&self) -> bool {
        self.main().is_some_and(|r| r.game_control)
    }

    /// The region we are in applies the ability to post links in group
    /// chat (LLViewerRegion::groupChatPostLinksEnabled for gAgent's region).
    pub fn group_chat_post_links(&self) -> bool {
        self.main().is_some_and(|r| r.group_chat_post_links)
    }

    /// The status feed and page the agent's region names for its OpenSim
    /// grid (LFSimFeatureHandler::gridStatusRSS, gridStatusURL).
    pub fn grid_status_extras(&self) -> Option<(&str, &str)> {
        self.main().map(|r| (r.grid_status.0.as_str(), r.grid_status.1.as_str()))
    }

    /// The sizes a prim may take on the agent's region (its OpenSimExtras,
    /// else Second Life's limits).
    /// LLWorld::getMaxLinkedPrims plus the root: 255 children on Second
    /// Life, 10,000 on OpenSim until OpenRegionInfo supplies another limit.
    pub fn link_limit(&self) -> usize {
        let default = if self.home_grid.is_some() { 10000 } else { 255 };
        self.main().and_then(|r| r.max_link_children).unwrap_or(default) as usize + 1
    }

    /// LLWorld::getRegionMaxHeight: how high an object may go, by the grid
    /// logged in to (refreshLimits, isInOpenSim).
    pub fn max_object_height(&self) -> f32 {
        if self.home_grid.is_some() {
            crate::build::OPENSIM_MAX_OBJECT_Z
        } else {
            crate::build::MAX_OBJECT_Z
        }
    }

    pub fn prim_limits(&self) -> crate::build::PrimLimits {
        crate::build::PrimLimits::from_extras(self.opensim_extras())
    }

    /// The agent's region's own word on its OpenSim grid (GridURL, search
    /// and map servers), None before the first region; empty fields until
    /// its SimulatorFeatures came.
    pub fn opensim_extras(&self) -> Option<&aurora_net::OpenSimExtras> {
        self.main().map(|r| &r.opensim)
    }

    /// `id` talked with us now (LLRecentPeople::add), here.
    pub fn met(&mut self, id: Uuid) {
        let region = if self.rlva.has("showloc") {
            String::new()
        } else {
            self.region_name()
        };
        let group = self.groups.is_member(&id);
        self.recent.add(self.agent_id, id, group, &region, std::time::SystemTime::now());
    }

    /// Fraction of the main region's terrain received.
    pub fn terrain_progress(&self) -> f32 {
        self.main().map(|r| r.heightmap.received_fraction()).unwrap_or(0.0)
    }

    /// Our own avatar name (display name once known).
    pub fn own_name(&self) -> String {
        let names = &self.social.avatar_names;
        if let Some(n) = names.get(&self.agent_id) {
            return n.display(&names.options);
        }
        self.login
            .as_ref()
            .map(|l| social::format_name(&l.first_name, &l.last_name))
            .unwrap_or_default()
    }

    /// Record an IM we sent.
    pub fn own_im(&mut self, to: Uuid, text: &str) {
        let text = self.rlva_outgoing_im_text(to, false, text).into_owned();
        let me = self
            .login
            .as_ref()
            .map(|l| social::format_name(&l.first_name, &l.last_name))
            .unwrap_or_default();
        self.social.session_mut(to);
        // the newest service id known before it is sent
        // (History::outgoingContext, LL viewer 26.5)
        let context = self.direct_outgoing_context(to);
        let line = ChatLine {
            time: SystemTime::now(),
            from: me,
            text,
            kind: ChatKind::OWN,
            source: Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let (line_time, line_text) = (line.time, line.text.clone());
        self.conversation_push(to, line, false);
        if let Some(context) = context {
            self.direct_outgoing(to, context, line_time, &line_text);
        }
    }

    /// Add a line said at its own time to a conversation, opening it (the
    /// demo's conversations over several days).
    pub fn conversation_line(&mut self, session: Uuid, line: ChatLine) {
        self.social.session_mut(session);
        self.conversation_push(session, line, false);
    }

    /// Our teleport offer (send_lures, llviewermessage.cpp): the invitation
    /// followed by the SLURL of where we stand, one StartLure for every
    /// invitee, and the TeleportOfferSent notice of each.
    pub fn offer_teleport(&mut self, to: Vec<Uuid>, message: &str) -> aurora_net::NetCommand {
        let message = format!("{message}\r\n{}", crate::slurl::make(&self.region_name(), self.agent.position));
        let message = lure_message(message);
        let offer = aurora_net::NetCommand::OfferTeleport { to, message };
        // the body the service keeps, as it leaves (`App::send` lets RLVa
        // hide it): the copy of each invitee pairs with their notice (#4891)
        let mut sent = offer.clone();
        self.rlva_filter_lure(&mut sent);
        let aurora_net::NetCommand::OfferTeleport { to, message: body } = sent else {
            return offer;
        };
        // (a light to the first ones only: they leave one after the other)
        for id in to.iter().take(3) {
            self.note_given(*id, false);
        }
        for id in to {
            let context = self.direct_outgoing_context(id);
            self.teleport_offer_sent(id);
            self.direct_offer_sent(id, context, &body);
        }
        offer
    }

    /// A teleport offer went out (send_lures, llviewermessage.cpp): the
    /// TeleportOfferSent notice ("Teleport offer sent to <name>") goes to the
    /// conversation with that avatar without counting as unread, or only to
    /// its transcript when none is open. Never to the nearby chat nor a
    /// toast (log_to_im, not log_to_chat, show_toast false in
    /// notifications.xml).
    pub fn teleport_offer_sent(&mut self, to: Uuid) {
        let text = aurora_i18n::tr!(
            "common-teleport-offer-sent",
            name = format!("secondlife:///app/agent/{to}/completename")
        );
        self.note_with(to, text);
    }

    /// Turn the drawn bodies of the standing avatars toward where they face
    /// or travel (LLVOAvatar::updateRootPositionAndRotation). Returns our
    /// own avatar's turn (+1 left, -1 right, 0) for the control flags.
    pub fn update_bodies(
        &mut self,
        now: Instant,
        dt: f32,
        cam_at: Vec3,
        mouselook: bool,
        step_back: bool,
        turn_speed: f32,
        rotate_threshold_slow: f32,
        rotate_threshold_fast: f32,
    ) -> i8 {
        let mut own_turn = 0;
        let mut seen = std::collections::HashSet::new();
        for (_, o) in self.objects.avatars() {
            if o.parent_id != 0 {
                continue;
            }
            let id = o.full_id;
            let is_self = id == self.agent_id && self.agent.has_local_control();
            // the walk the simulator signals (mSignaledAnimations), ours
            // with Aurora's movement
            let walking = step_back && {
                let signals = if id == self.agent_id {
                    self.own_signals()
                } else {
                    self.animations.get(&id).map_or(&[][..], |v| v.as_slice())
                };
                signals.iter().any(|a| a.id == crate::own_motion::ANIM_WALK)
            };
            let input = if is_self {
                let a = &self.agent;
                // (with Aurora's movement, the velocity it is drawn at)
                let velocity = a.drawn_velocity();
                body::Input {
                    prim_dir: a.forward(),
                    velocity,
                    in_air: a.flying || velocity.z.abs() > 1.0,
                    mouselook_at: mouselook.then_some(cam_at),
                    flying: a.flying,
                    step_back: walking,
                    turn_speed,
                    rotate_threshold_slow,
                    rotate_threshold_fast,
                }
            } else {
                body::Input {
                    prim_dir: self.objects.predicted(o, now).1 * Vec3::X,
                    velocity: o.velocity,
                    in_air: o.velocity.z.abs() > 1.0,
                    mouselook_at: None,
                    flying: false,
                    step_back: walking,
                    turn_speed,
                    // every avatar drawn, like the turn speed: the Legacy
                    // Viewer reads both settings for each
                    // (LLVOAvatar::updateRootPositionAndRotation)
                    rotate_threshold_slow,
                    rotate_threshold_fast,
                }
            };
            let no_rotate = self
                .animations
                .get(&id)
                .is_some_and(|l| l.iter().any(|a| body::NO_ROTATE_ANIMS.contains(&a.id)));
            seen.insert(id);
            let b = self.bodies.entry(id).or_insert_with(|| body::Body::new(input.prim_dir));
            if no_rotate {
                continue;
            }
            let turn = b.update(&input, dt);
            if is_self {
                own_turn = turn;
            }
        }
        self.bodies.retain(|id, _| seen.contains(id));
        // a seat snap lasts while the avatar sits on that seat with the
        // rotation it was reported with: standing up, another seat or a new
        // report ends it, so a later sit on the same seat starts afresh
        let objects = &self.objects;
        self.seat_snaps.retain(|id, snap| {
            objects
                .index_of_uuid(id)
                .and_then(|i| objects.get(i))
                .is_some_and(|o| o.parent_id == snap.parent_id && o.rotation == snap.reported)
        });
        own_turn
    }

    /// LLHUDEffectResetSkeleton::unpackData / update: a reset is followed
    /// only when an avatar we see asks it for itself. Our own effect, if the
    /// simulator ever sends it back, was already applied when we sent it
    /// (it would otherwise stop our animations a second time).
    fn skeleton_reset_from(&self, source: Uuid, target: Uuid, animations: bool) -> Option<(Uuid, bool)> {
        let is_avatar = |id: &Uuid| {
            self.objects
                .index_of_uuid(id)
                .and_then(|i| self.objects.get(i))
                .is_some_and(|o| o.is_avatar())
        };
        (source != self.agent_id && source == target && is_avatar(&source)).then_some((target, animations))
    }

    pub fn animations_of(&self, owner: &Uuid) -> &[PlayingAnimation] {
        if let Some(playing) = self.mannequin_animations(owner) {
            return playing;
        }
        if let Some(playing) = self.ao_preview_animations(owner) {
            return playing;
        }
        if *owner == self.agent_id {
            if let Some(pose) = &self.ao_pose {
                return pose;
            }
            return self.own_signals();
        }
        self.animations.get(owner).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// AOEngine::foreignAnimations: only the seat/linkset can cancel smart
    /// sits; attachments and unrelated scripted objects must not cancel them.
    pub fn seat_has_animations(&self) -> bool {
        let Some(avatar) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return false;
        };
        let Some(seat) = avatar.parent_key() else {
            return false;
        };
        self.animation_sources.keys().any(|source| {
            let Some(mut object) = self.objects.index_of_uuid(source).and_then(|i| self.objects.get(i)) else {
                return false;
            };
            let mut visited = HashSet::new();
            while visited.insert(object.key) {
                if object.is_avatar() {
                    return false;
                }
                if object.key == seat {
                    return true;
                }
                let Some(next) = self.objects.parent_of(object).and_then(|i| self.objects.get(i)) else {
                    return false;
                };
                object = next;
            }
            false
        })
    }

    /// When an animation heard of now starts: on the film's clock while the
    /// Director renders. At the real instant it would start late in the film,
    /// or never, with the animations synchronized (`Controller::sync`).
    fn animation_start(&self) -> Instant {
        self.film_now.unwrap_or_else(Instant::now)
    }

    /// LLPreviewAnim::play locally: keep the motion across server signals,
    /// and restore a server-owned motion with the same UUID when stopping.
    /// Several play at once, blended like any other motions; a start of one
    /// already playing starts it over.
    pub fn preview_animation(&mut self, id: Uuid, start: bool) {
        // The importer's timeline drives the whole avatar: it ends, or a
        // preview started over it would wait on a timeline that has stopped.
        if start && let Some((clock, _, _)) = self.animation_preview_clock.filter(|(clock, _, _)| *clock != id) {
            self.preview_animation(clock, false);
        }
        let server = self.end_preview(id);
        let starts = self.animation_start();
        let motions = self.animations.entry(self.agent_id).or_default();
        if start {
            let server = server.or_else(|| motions.iter().find(|a| a.id == id).copied());
            let signal = PlayingAnimation::from_signal(id, 0, starts, None);
            motions.retain(|a| a.id != id);
            motions.push(signal);
            self.local_previews.push(LocalPreview {
                signal,
                server,
                finished: false,
            });
        } else {
            motions.extend(server);
        }
    }

    /// A local preview that played to its end: the simulator's motion of the
    /// same id ends with it (LLVOAvatarSelf::requestStopMotion).
    pub fn preview_finished(&mut self, id: Uuid) {
        let Some(preview) = self.local_previews.iter_mut().find(|p| p.signal.id == id) else {
            return;
        };
        preview.finished = true;
        if preview.server.is_none() {
            self.end_preview(id);
        }
    }

    /// Take a local preview out, returning the simulator's motion it covered.
    fn end_preview(&mut self, id: Uuid) -> Option<PlayingAnimation> {
        let at = self.local_previews.iter().position(|p| p.signal.id == id)?;
        let preview = self.local_previews.remove(at);
        if self.animation_preview_clock.is_some_and(|(clock, _, _)| clock == id) {
            self.animation_preview_clock = None;
        }
        if let Some(motions) = self.animations.get_mut(&self.agent_id) {
            motions.retain(|a| a.id != id);
        }
        preview.server
    }

    /// LLFloaterBvhPreview::onSliderMove/onBtnPlayPause (LGPL 2.1):
    /// keep preview time independent of server motion signals.
    pub fn set_animation_preview_clock(&mut self, id: Uuid, start: Instant, sample: Instant) {
        if self.local_previews.iter().any(|p| p.signal.id == id) {
            self.animation_preview_clock = Some((id, start, sample));
        }
    }

    /// LLVOAvatar::getOffObject and LLVOAvatarSelf::detachObject
    /// (indra/newview/llvoavatar.cpp / llvoavatarself.cpp, LGPL 2.1): release
    /// only the seat/attachment and its linked prims, keeping unrelated
    /// sources (including what the seated avatar wears) intact.
    fn release_linkset_camera(&mut self, root: usize, clear: bool) {
        let Some(object) = self.objects.get(root) else {
            return;
        };
        let children = self.objects.children_of(&object.key).iter().copied();
        for idx in std::iter::once(root).chain(children) {
            if let Some(object) = self.objects.get(idx).filter(|o| !o.is_avatar()) {
                if clear {
                    self.scripted_camera.clear(object.full_id);
                } else {
                    self.scripted_camera.deactivate(object.full_id);
                }
            }
        }
    }

    /// Run before upsert unlinks the old parent. Local release is mandatory
    /// even when no ClearFollowCamProperties arrives from the simulator.
    fn on_camera_parent_change(&mut self, region: RegionHandle, update: &aurora_net::objects::ObjectUpdate) {
        if !self.scripted_camera.has_active() || (update.pcode != aurora_prim::params::LL_PCODE_LEGACY_AVATAR && update.parent_id != 0) {
            return;
        }
        let Some(idx) = self.objects.index_of_uuid(&update.full_id) else {
            return;
        };
        let Some(object) = self.objects.get(idx) else {
            return;
        };
        let new_parent = (update.parent_id != 0).then_some(ObjKey {
            region,
            local_id: update.parent_id,
        });
        if object.parent_key() == new_parent {
            return;
        }
        let Some(parent) = self.objects.parent_of(object) else {
            return;
        };
        if object.is_avatar() {
            // The seat can be rekeyed during a crossing; parent_key follows
            // that rekey above, so a still-seated update releases nothing.
            self.release_linkset_camera(parent, false);
        } else if update.parent_id == 0
            && self
                .objects
                .get(parent)
                .is_some_and(|p| p.is_avatar() && p.full_id == self.agent_id)
        {
            self.release_linkset_camera(idx, false);
        }
    }

    /// LLViewerObject::markDead (indra/newview/llviewerobject.cpp, LGPL 2.1):
    /// the avatars sitting on a linkset that leaves the world (killed,
    /// derendered) do not go with it. They get off (LLVOAvatar::getOffObject)
    /// and stay where they are drawn, with what they wear. Returns true when
    /// one of them is ours.
    pub(super) fn get_off_linkset(&mut self, root: usize) -> bool {
        let now = Instant::now();
        let mut seated = Vec::new();
        let mut stack = vec![root];
        // (bounded by the store's size: it refuses parent loops,
        // `ObjectStore::break_parent_loop`, and this must end whatever came)
        let mut budget = self.objects.len();
        while let Some(i) = stack.pop() {
            let Some(o) = self.objects.get(i) else {
                continue;
            };
            budget = budget.saturating_sub(1);
            if budget == 0 {
                break;
            }
            for &k in self.objects.children_of(&o.key) {
                if self.objects.get(k).is_some_and(|c| c.is_avatar()) {
                    seated.push(k);
                } else {
                    stack.push(k);
                }
            }
        }
        let mut ours = false;
        for i in seated {
            ours |= self.get_off(i, now);
        }
        ours
    }

    /// LLVOAvatar::getOffObject (indra/newview/llvoavatar.cpp, LGPL 2.1) of
    /// the avatar at `i`: unparented where it is drawn, our own seat's
    /// motions stopped while the seat is still known. True when it is ours.
    fn get_off(&mut self, i: usize, now: Instant) -> bool {
        let pose = crate::scene::Scene::object_transform_unshifted(self, i, now);
        let Some(o) = self.objects.get(i) else {
            return false;
        };
        let (ours, region) = (o.full_id == self.agent_id, o.key.region);
        if ours {
            self.on_seat_parent_change(region, 0);
        }
        let origin = self.region_offset(region);
        self.objects.detach(i);
        if let (Some((pos, rot, _)), Some(origin), Some(o)) = (pose, origin, self.objects.get_mut(i)) {
            o.position = pos - origin;
            o.rotation = rot;
        }
        ours
    }

    /// LLViewerObjectList::killObjects of a region we leave
    /// (Second Life viewer, indra/newview/llviewerobjectlist.cpp, originally
    /// LGPL 2.1): the seat we still sit on dies with it, and
    /// LLViewerObject::markDead (indra/newview/llviewerobject.cpp) gets us off
    /// it first (LLVOAvatar::getOffObject, indra/newview/llvoavatar.cpp),
    /// which releases the seat's motions (LLVOAvatarSelf::stopMotionFromSource,
    /// indra/newview/llvoavatarself.cpp) while the seat is known. A teleport
    /// the viewer did not ask for (a script's llTeleportAgent, a teleporter
    /// seat) runs no teleportCore: without this the avatar was carried off the
    /// seat silently, the region we arrive in kept playing the seat's sit, and
    /// with no seat left there was no Stand button to end it (#6796). The
    /// stops go to the agent's region, which holds our animations once the
    /// teleport handed us over. Firestorm and Alchemy have the same markDead.
    /// Parking a region (`park_region`, on the arrival far away) takes our
    /// avatar off it too, earlier: it gets off there.
    fn get_off_seat_in_region(&mut self, handle: RegionHandle) {
        // (the main region dropped is a lost circuit, not a region we
        // leave: no region would receive the stops)
        if self.main_region == Some(handle) {
            return;
        }
        let Some(own) = self.objects.index_of_uuid(&self.agent_id) else {
            return;
        };
        let on_a_seat_there = self
            .objects
            .get(own)
            .and_then(|o| self.objects.parent_of(o))
            .and_then(|seat| self.objects.get(seat))
            .is_some_and(|seat| seat.key.region == handle);
        if !on_a_seat_there {
            return;
        }
        // getOffObject: LLFollowCamMgr::setCameraActive(false) on the seat, or
        // a vehicle's camera would steer the view until its region closes
        self.release_linkset_camera(self.objects.linkset_root(own), false);
        if self.get_off(own, Instant::now()) {
            // sitDown(false): the agent stands, where the arrival (if any)
            // already put it, unlike teleportCore's `AgentState::get_off`
            self.agent.seated = false;
            log::info!(
                "region {handle} parked or removed: our avatar gets off its seat there (markDead), stops {:?}",
                self.animation_stops
            );
        }
    }

    /// The rest of LLViewerObject::markDead for a region dropped
    /// (indra/newview/llviewerobject.cpp, originally LGPL 2.1): every object
    /// of it that animates us stops its motions (`flagAnimSource()` →
    /// stopMotionFromSource), seated on or not (a dance ball the avatar
    /// left by teleport), as a KillObject does in [`Self::kill_objects`].
    /// What we wear is `kept`: it comes along and keeps its motions. The
    /// region's `parked` objects (out of the store, `World::park_region`)
    /// die with it as well. Not for the main region (a lost circuit: no
    /// region would receive the stops).
    fn stop_region_animation_sources(&mut self, handle: RegionHandle, kept: &[usize], parked: &[Uuid]) {
        if self.main_region == Some(handle) {
            return;
        }
        let gone: Vec<Uuid> = self
            .animation_sources
            .keys()
            .filter(|source| match self.objects.index_of_uuid(source) {
                // a live copy decides: an attachment parked here may have
                // come back with us from another region (`unpark_region`)
                Some(i) => !kept.contains(&i) && self.objects.get(i).is_some_and(|o| o.key.region == handle),
                // a later parked copy elsewhere is left out of `parked`
                // (`World::dying_with`)
                None => parked.contains(source),
            })
            .copied()
            .collect();
        for source in gone {
            self.stop_motion_from_source(source);
        }
    }

    /// LLAgent::teleportCore (indra/newview/llagent.cpp, LGPL 2.1): "force
    /// stand up and stop a sitting animation (if any), see MAINT-3969".
    /// Every teleport we ask for gets our avatar off its seat here: the
    /// simulator unseats it, but its later updates may be terse ones, which
    /// carry no parent, and the old seat would hold the avatar seated after
    /// the arrival. The seat's scripted camera lets go
    /// (LLFollowCamMgr::setCameraActive) and the agent stands where it was
    /// drawn. A sit on the ground has no parent and stays to the simulator.
    fn get_off_for_teleport(&mut self) {
        let Some(i) = self.objects.index_of_uuid(&self.agent_id) else {
            return;
        };
        let Some(seat) = self
            .objects
            .get(i)
            .filter(|o| o.is_avatar() && o.parent_id != 0)
            .and_then(|o| self.objects.parent_of(o))
        else {
            return;
        };
        let mut root = seat;
        while let Some(parent) = self.objects.get(root).and_then(|o| self.objects.parent_of(o)) {
            root = parent;
        }
        self.release_linkset_camera(root, false);
        self.in_teleport_core = true;
        self.get_off(i, Instant::now());
        self.in_teleport_core = false;
        let pos = self
            .objects
            .get(i)
            .and_then(|o| Some(o.position + self.region_offset(o.key.region)?));
        if let Some(pos) = pos {
            self.agent.get_off(pos);
        }
        // the arrival's "own animations" line says if a region lists one again
        log::info!(
            "teleport: our avatar gets off its seat (teleportCore), stops {:?}",
            self.animation_stops
        );
    }

    /// The get-off of LLAgent::teleportCore for a teleport request about to be
    /// sent. A teleport the user asks for has done it already
    /// ([`Self::begin_teleport`]); one RLVa forces (`@tpto`,
    /// LLAgent::teleportViaLocation) comes without it, and within the region
    /// nothing else may tell us that we left the seat (#6796). Not for a region
    /// name: that only asks the map, and RLVa may still refuse the teleport it
    /// resolves to (RlvHandler::onTeleportCallback).
    pub fn leave_seat_for_request(&mut self, command: &aurora_net::NetCommand) {
        use aurora_net::NetCommand;
        if matches!(
            command,
            NetCommand::TeleportTo { .. } | NetCommand::TeleportLandmark(_) | NetCommand::TeleportHome | NetCommand::AcceptLure { .. }
        ) {
            self.get_off_for_teleport();
        }
    }

    /// process_avatar_sit_response (indra/newview/llviewermessage.cpp,
    /// originally LGPL 2.1): when the simulator asks for the autopilot walk to
    /// the seat, LLAgent::startAutoPilotGlobal walks there and stopAutoPilot
    /// leaves the agent facing SitRotation (`resetAxes(mAutoPilotTargetFacing)`,
    /// indra/newview/llagent.cpp) before the sit. The seat then keeps that
    /// heading (LLAgentCamera::setupSitCamera), so the rear view is behind the
    /// avatar as it sits, not behind where it faced when it asked to sit (a car
    /// entered from its side). The session sits us without the walk: only the
    /// facing it ends with is kept. No walk for an unknown seat, nor when we
    /// already sit on that linkset, as there.
    /// Whether process_avatar_sit_response starts the sit's autopilot walk:
    /// asked for, to a known seat, not one of the linkset we already sit on.
    /// That walk replaces any other (LLAgent::startAutoPilotGlobal), which the
    /// app stops on the same answer.
    pub fn sit_walk(&self, object: Uuid, auto_pilot: bool) -> bool {
        let Some(target) = self.objects.index_of_uuid(&object).filter(|_| auto_pilot) else {
            return false;
        };
        let root = self.objects.linkset_root(target);
        let me = self.objects.index_of_uuid(&self.agent_id);
        !(self.agent.seated && me.is_some_and(|me| self.objects.linkset_root(me) == root))
    }

    fn face_sit(&mut self, object: Uuid, auto_pilot: bool, sit_rotation: glam::Quat) {
        let facing = (sit_rotation * Vec3::X).truncate();
        log::info!(
            "sit response: autopilot {auto_pilot}, sit facing {:.0}°",
            facing.y.atan2(facing.x).to_degrees()
        );
        if !self.sit_walk(object, auto_pilot) || !facing.is_finite() || facing.length_squared() < 1e-6 {
            return;
        }
        // resetAxes with a level direction: the pitch goes too
        self.agent.yaw = facing.y.atan2(facing.x);
        self.agent.pitch = 0.0;
    }

    /// Port of LLVOAvatar::getOffObject / LLVOAvatarSelf::stopMotionFromSource
    /// (indra/newview/llvoavatar.cpp, llvoavatarself.cpp, LGPL 2.1). Run before
    /// replacing our object's parent, while the old seat/linkset is known.
    fn on_seat_parent_change(&mut self, region: RegionHandle, parent: u32) {
        let Some(avatar) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return;
        };
        // (the same seat under its new key when both crossed a border)
        let Some(seat_key) = avatar.parent_key().filter(|k| *k != ObjKey { region, local_id: parent }) else {
            return;
        };
        let before = self.animation_stops.len();
        for source in self.seat_linkset_sources(seat_key) {
            self.stop_motion_from_source(source);
        }
        if self.teleporting && !self.in_teleport_core {
            let stopped = self.animation_stops[before..].to_vec();
            self.teleport_seat_stops.extend(stopped);
        }
    }

    /// #6796, a deliberate difference from the Second Life viewer and
    /// Firestorm: a seat motion stopped mid-teleport
    /// (`teleport_seat_stops`) that the arrival region's first list of our
    /// animations still has is stopped once more, now in the region that
    /// holds it. The region left can hand us over before it reads the stop,
    /// and the arrival region then plays the seat's sit with no seat to
    /// stand up from; the reference viewers stop it only when the region left
    /// closes (LLViewerObject::markDead, tens of seconds later), or never if
    /// it stays open. One extra AgentAnimation stop, only for such a motion.
    /// The arrival region's first list is the one awaited since the main
    /// region changed (`awaiting_own_animations`, capped at
    /// `OWN_ANIMATIONS_WAIT`), which can come before
    /// AgentMovementComplete ends the teleport. A list of the region left
    /// (before the change) keeps them; one once the teleport has ended
    /// without a change of region (a teleport in the same region, whose
    /// region read the stop) only forgets them.
    fn restop_seat_motions(&mut self, anims: &[(Uuid, i32)]) {
        if self.teleport_seat_stops.is_empty() {
            return;
        }
        if !self.awaiting_own_animations(Instant::now()) {
            if !self.teleporting {
                self.teleport_seat_stops.clear();
            }
            return;
        }
        let stopped = std::mem::take(&mut self.teleport_seat_stops);
        for id in stopped {
            if anims.iter().any(|(a, _)| *a == id) && !self.animation_stops.contains(&id) {
                log::info!("teleport: the arrival region still plays seat motion {id} stopped mid-teleport: stopped again");
                self.animation_stops.push(id);
            }
        }
    }

    /// The seat prim and its children: the sources LLVOAvatarSelf::
    /// stopMotionFromSource releases when we get off it. Never an avatar:
    /// LLViewerObject::removeChild takes ours out of the seat's child list
    /// before setParent(NULL) reaches getOffObject, so the motions we asked
    /// for ourselves (the static eyes, typing, gestures…) keep playing, and
    /// another sitter is no source of the seat.
    fn seat_linkset_sources(&self, seat_key: ObjKey) -> Vec<Uuid> {
        let seat = self.objects.index_of(&seat_key).into_iter();
        let children = self.objects.children_of(&seat_key).iter().copied();
        seat.chain(children)
            .filter_map(|idx| self.objects.get(idx).filter(|o| !o.is_avatar()).map(|o| o.full_id))
            .collect()
    }

    /// LLVOAvatarSelf::detachObject: only the linkset, never an avatar
    /// seated on it or that avatar's attachments.
    fn stop_linkset_motions(&mut self, root: usize) {
        let Some(object) = self.objects.get(root) else {
            return;
        };
        let children = self.objects.children_of(&object.key).iter().copied();
        let sources: Vec<_> = std::iter::once(root)
            .chain(children)
            .filter_map(|idx| self.objects.get(idx).filter(|o| !o.is_avatar()).map(|o| o.full_id))
            .collect();
        for source in sources {
            self.stop_motion_from_source(source);
        }
    }

    /// Whether `source` still plays `animation` on our avatar (the
    /// explorer's "Still playing", AnimationExplorer::updateList).
    pub fn animation_playing_from(&self, source: &Uuid, animation: &Uuid) -> bool {
        self.animation_sources
            .get(source)
            .is_some_and(|motions| motions.contains(animation))
    }

    /// process_avatar_animation's asset blacklist (FSAssetBlacklist,
    /// indra/newview/llviewermessage.cpp): a blacklisted motion is never
    /// played on an avatar, and each signal of it asks the simulator to
    /// stop it on ours, so the people around do not see it either (once
    /// per frame at most). The source blocks stay aligned
    /// with the motions they name. Animesh (ObjectAnimation) is left as is,
    /// like the Legacy Viewer's process_object_animation.
    fn drop_blacklisted_animations(&mut self, avatar: Uuid, anims: &mut Vec<(Uuid, i32)>, sources: &mut Vec<Uuid>) {
        if self.derender.is_empty() || !anims.iter().any(|(id, _)| self.derender.animation_blocked(id)) {
            return;
        }
        let animesh = self
            .objects
            .index_of_uuid(&avatar)
            .and_then(|i| self.objects.get(i))
            .is_some_and(|o| !o.is_avatar());
        if animesh {
            return;
        }
        let mut index = 0;
        let mut kept_sources = Vec::with_capacity(sources.len());
        anims.retain(|(id, _)| {
            let i = index;
            index += 1;
            if self.derender.animation_blocked(id) {
                if !self.animation_stops.contains(id) {
                    self.animation_stops.push(*id);
                }
                return false;
            }
            if let Some(source) = sources.get(i) {
                kept_sources.push(*source);
            }
            true
        });
        *sources = kept_sources;
    }

    /// LLVOAvatarSelf::stopMotionFromSource and LLViewerObject::markDead
    /// (indra/newview/llvoavatarself.cpp / llviewerobject.cpp, LGPL 2.1).
    /// Request the simulator's stop; its animation signal remains authoritative.
    fn stop_motion_from_source(&mut self, source: Uuid) {
        if let Some(motions) = self.animation_sources.remove(&source) {
            for id in motions {
                if !self.animation_stops.contains(&id) {
                    log::info!("animation source released: stop {id} from {source}");
                    self.animation_stops.push(id);
                }
            }
        }
    }
}

/// What becomes of an AvatarAppearance message.
#[derive(Debug, PartialEq, Eq)]
enum AppearanceVerdict {
    Apply,
    /// Our own, for a COF version we already have, or one older than a rebake
    /// stepped to.
    Stale,
    /// One visual parameter or none; `refresh` for our own once one was
    /// received (we may show as a cloud).
    Empty {
        refresh: bool,
    },
}

/// The checks of LLVOAvatar::processAvatarAppearance
/// (indra/newview/llvoavatar.cpp, originally LGPL 2.1): our own appearance
/// never rolls back to a COF version already received (`received` also
/// covers the versions before the one IncrementCOFVersion answered), server
/// bakes
/// only; a message with one parameter or none says nothing reliable and is
/// dropped for everyone, with a forced refresh for ours.
fn appearance_verdict(a: &AvatarAppearance, own: bool, received: i32) -> AppearanceVerdict {
    if own && a.appearance_version > 0 && received >= a.cof_version {
        return AppearanceVerdict::Stale;
    }
    if a.visual_params.len() <= 1 {
        return AppearanceVerdict::Empty {
            refresh: own && received != -1,
        };
    }
    AppearanceVerdict::Apply
}

#[cfg(test)]
mod parcel_voice_tests {
    use super::*;
    use aurora_net::parcel_flags as pf;

    #[test]
    fn parcel_voice_pushes_only_change_current_voice_flags_and_keep_local_media() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.main_region = Some(7);
        let original = Arc::new(aurora_net::ParcelInfo {
            local_id: 42,
            flags: pf::SOUND_LOCAL | pf::CREATE_OBJECTS | pf::ALLOW_VOICE_CHAT | pf::USE_ESTATE_VOICE_CHAN,
            music_url: "https://music.invalid/local".into(),
            media_url: "https://media.invalid/local".into(),
            bitmap: vec![0x42; 512],
            ..Default::default()
        });
        world.parcel = Some(original.clone());
        let event = |handle, local_id, allowed, use_estate| NetEvent::ParcelVoiceInfo {
            handle,
            local_id,
            allowed,
            use_estate,
        };
        for (handle, local_id) in [(8, 42), (7, 43)] {
            world.apply(event(handle, local_id, false, Some(false)));
            assert!(Arc::ptr_eq(world.parcel.as_ref().unwrap(), &original));
        }
        for (allowed, estate) in [(false, None), (true, Some(false)), (true, Some(true))] {
            let before = world.parcel.clone().unwrap();
            world.apply(event(7, 42, allowed, estate));
            let current = world.parcel.clone().unwrap();
            assert_eq!(current.flags & pf::ALLOW_VOICE_CHAT != 0, allowed);
            assert_eq!(
                current.flags & pf::USE_ESTATE_VOICE_CHAN != 0,
                estate.unwrap_or(before.flags & pf::USE_ESTATE_VOICE_CHAN != 0)
            );
            assert_eq!(
                current.flags & (pf::SOUND_LOCAL | pf::CREATE_OBJECTS),
                pf::SOUND_LOCAL | pf::CREATE_OBJECTS
            );
            assert_eq!(current.music_url, original.music_url);
            assert_eq!(current.media_url, original.media_url);
            assert_eq!(current.bitmap, original.bitmap);
            world.apply(event(7, 42, allowed, estate));
            assert!(Arc::ptr_eq(world.parcel.as_ref().unwrap(), &current));
        }
        world.parcel = None;
        world.apply(event(7, 42, true, Some(true)));
        assert!(world.parcel.is_none(), "voice alone cannot locate the agent parcel");
    }
}

#[cfg(test)]
mod experience_environment_tests {
    use super::*;

    /// LLEnvironment::onRegionChange: a pushed environment stays in its
    /// region and goes with a teleport or a crossing.
    #[test]
    fn a_pushed_environment_does_not_survive_a_region_change() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.set_main_region(7);
        world.apply(NetEvent::ExperienceEnvironment {
            experience: Uuid::from_u128(9),
            message: aurora_llsd::llsd_map! {
                "action" => "PushPartialEnvironment",
                "action_data" => aurora_llsd::llsd_map! {
                    "settings" => aurora_llsd::llsd_map! { "sky" => aurora_llsd::llsd_map! { "gamma" => 3.0 } },
                },
            },
        });
        assert_eq!(world.eep.pushing_experiences(), vec![Uuid::from_u128(9)]);
        world.set_main_region(7);
        assert_eq!(world.eep.pushing_experiences().len(), 1, "the same region keeps it");
        world.set_main_region(8);
        assert!(world.eep.pushing_experiences().is_empty());
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::*;

    fn appearance(cof_version: i32, params: usize) -> AvatarAppearance {
        AvatarAppearance {
            avatar_id: Uuid::from_u128(1),
            texture_entry: None,
            visual_params: vec![128; params],
            cof_version,
            appearance_version: 1,
            hover_height: 0.0,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn own_appearance_never_rolls_back() {
        assert_eq!(appearance_verdict(&appearance(7, 253), true, -1), AppearanceVerdict::Apply);
        assert_eq!(appearance_verdict(&appearance(7, 253), true, 6), AppearanceVerdict::Apply);
        assert_eq!(appearance_verdict(&appearance(7, 253), true, 7), AppearanceVerdict::Stale);
        assert_eq!(appearance_verdict(&appearance(5, 253), true, 7), AppearanceVerdict::Stale);
        // others are never compared, nor legacy (client) bakes
        assert_eq!(appearance_verdict(&appearance(5, 253), false, 7), AppearanceVerdict::Apply);
        let legacy = AvatarAppearance {
            appearance_version: 0,
            ..appearance(5, 253)
        };
        assert_eq!(appearance_verdict(&legacy, true, 7), AppearanceVerdict::Apply);
    }

    #[test]
    fn the_bake_of_a_rebaked_version_is_applied() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.apply(NetEvent::Appearance(appearance(8, 253)));
        world.apply(NetEvent::CofVersionIncremented(Some(10)));
        // older than the stepped version: the region sends what it had again
        world.apply(NetEvent::Appearance(appearance(9, 253)));
        assert_eq!(world.appearance_cof_version(&world.agent_id), 8);
        world.apply(NetEvent::Appearance(appearance(10, 253)));
        assert_eq!(world.appearance_cof_version(&world.agent_id), 10);
    }

    /// The step's answer is a number from the network: the lowest one must not
    /// overflow the stale threshold.
    #[test]
    fn the_lowest_stepped_version_leaves_bakes_applied() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.apply(NetEvent::CofVersionIncremented(Some(i32::MIN)));
        world.apply(NetEvent::Appearance(appearance(8, 253)));
        assert_eq!(world.appearance_cof_version(&world.agent_id), 8);
    }

    #[test]
    fn appearance_without_parameters_is_dropped() {
        for params in [0, 1] {
            assert_eq!(
                appearance_verdict(&appearance(3, params), false, -1),
                AppearanceVerdict::Empty { refresh: false }
            );
            // ours forces a refresh once a version was received
            assert_eq!(
                appearance_verdict(&appearance(3, params), true, -1),
                AppearanceVerdict::Empty { refresh: false }
            );
            assert_eq!(
                appearance_verdict(&appearance(3, params), true, 2),
                AppearanceVerdict::Empty { refresh: true }
            );
        }
        assert_eq!(appearance_verdict(&appearance(3, 2), false, -1), AppearanceVerdict::Apply);
    }

    #[test]
    fn world_keeps_the_newer_own_shape() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let own = world.agent_id;
        let send = |world: &mut World, cof_version: i32, value: u8, params: usize| {
            world.apply(NetEvent::Appearance(AvatarAppearance {
                avatar_id: own,
                visual_params: vec![value; params],
                ..appearance(cof_version, params)
            }));
        };
        send(&mut world, 4, 10, 253);
        send(&mut world, 3, 20, 253);
        send(&mut world, 4, 30, 253);
        send(&mut world, 5, 40, 0);
        assert_eq!(world.visual_params(&own).map(|v| v[0]), Some(10));
        assert_eq!(world.appearance_cof_version(&own), 4);
        send(&mut world, 5, 50, 253);
        assert_eq!(world.visual_params(&own).map(|v| v[0]), Some(50));
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    use aurora_net::objects::TerseUpdate;
    use std::time::Duration;

    #[test]
    fn animation_signals_keep_continuous_time_until_an_observed_stop() {
        let id = Uuid::from_u128(17);
        let t0 = Instant::now();
        let t1 = t0 + std::time::Duration::from_secs(1);
        let first = PlayingAnimation::from_signal(id, 1, t0, None);
        assert_eq!(PlayingAnimation::from_signal(id, 1, t1, Some(&first)), first);
        let changed = PlayingAnimation::from_signal(id, 2, t1, Some(&first));
        assert_eq!(changed.sequence_start, t1);
        assert_eq!(changed.continuous_start, t0);
        let restart = PlayingAnimation::from_signal(id, 2, t1, None);
        assert_eq!(restart.sequence_start, t1);
        assert_eq!(restart.continuous_start, t1);
    }

    #[test]
    fn animation_network_updates_preserve_loop_clock_and_record_interframe_stop() {
        let (mut world, _, _) = fixture();
        let avatar = world.agent_id;
        let id = Uuid::from_u128(18);
        world.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: vec![(id, 1)],
        });
        // Deterministic earlier clock: no sleeps or dependence on timer resolution.
        let early = Instant::now() - std::time::Duration::from_secs(1);
        let previous = &mut world.animations.get_mut(&avatar).expect("signal")[0];
        previous.sequence_start = early;
        previous.continuous_start = early;
        world.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: vec![(id, 2)],
        });
        let changed = world.animations_of(&avatar)[0];
        assert_eq!(changed.continuous_start, early);
        assert!(changed.sequence_start > early);
        world.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: Vec::new(),
        });
        world.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: vec![(id, 2)],
        });
        let restarted = world.animations_of(&avatar)[0];
        assert_eq!(restarted.sequence_start, restarted.continuous_start);
        assert!(restarted.continuous_start > early);
    }

    #[test]
    fn an_animation_starts_on_the_film_s_clock_while_the_director_renders() {
        let (mut world, _, _) = fixture();
        let (own, other, id) = (world.agent_id, Uuid::from_u128(19), Uuid::from_u128(20));
        // a slow render: the film is a minute behind
        let film = Instant::now() - std::time::Duration::from_secs(60);
        world.film_now = Some(film);
        for avatar in [own, other] {
            world.apply_received(
                NetEvent::AvatarAnimations {
                    sources: Vec::new(),
                    avatar,
                    anims: vec![(id, 1)],
                },
                Instant::now(),
            );
            let started = world.animations_of(&avatar)[0];
            assert_eq!((started.sequence_start, started.continuous_start), (film, film));
        }
        // the demo plays it here, as the inventory's preview does
        let dance = Uuid::from_u128(21);
        world.preview_animation(dance, true);
        let dance = world
            .animations_of(&own)
            .iter()
            .find(|a| a.id == dance)
            .copied()
            .expect("the preview");
        assert_eq!(dance.sequence_start, film);
        // no render: the real clock
        world.film_now = None;
        world.apply(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: other,
            anims: vec![(id, 2)],
        });
        assert!(world.animations_of(&other)[0].sequence_start > film);
    }

    fn fixture() -> (World, aurora_net::objects::ObjectUpdate, RegionHandle) {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let me = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001);
        world.agent_id = me;
        let (handle, update) = crate::demo::events()
            .into_iter()
            .find_map(|ev| {
                if let NetEvent::ObjectUpdates { handle, objects } = ev {
                    objects.into_iter().find(|o| o.full_id == me).map(|o| (handle, o))
                } else {
                    None
                }
            })
            .expect("demo contains our avatar");
        world.main_region = Some(handle);
        world.ensure_region(handle, (256, 256));
        (world, update, handle)
    }

    /// A teleport the region never confirms: the wait ends after the Legacy
    /// Viewer's delay, with a notice and a usable world, and a late confirmation
    /// is still taken. A crossing ends the same way, without "teleport failed".
    #[test]
    fn an_arrival_never_confirmed_stops_waiting_after_its_delay() {
        let (mut world, handle) = teleport_fixture();
        let start = Instant::now();
        assert!(!world.arrival_overdue(start, 1), "nothing awaited");

        world.begin_teleport(true);
        world.movement_complete = false;
        assert!(!world.arrival_overdue(start, 1));
        assert!(!world.arrival_overdue(start + Duration::from_secs(18), 1));
        assert!(world.arrival_overdue(start + Duration::from_secs(19), 1));
        let told = world.give_up_arrival();
        assert!(matches!(told, Some(NetEvent::TeleportFailed { .. })), "{told:?}");
        assert!(!world.teleporting && world.tp_failed && world.movement_complete);
        assert!(!world.arrival_overdue(start + Duration::from_secs(20), 1), "the wait is over");

        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(220.0, 230.0, 30.0),
            look_at: Vec3::X,
        });
        assert_eq!(
            world.agent.position,
            Vec3::new(220.0, 230.0, 30.0),
            "a late confirmation is still taken"
        );

        world.tp_failed = false;
        world.movement_complete = false;
        world.crossing = true;
        assert!(!world.arrival_overdue(start, 0));
        assert!(world.arrival_overdue(start + Duration::from_secs(16), 0));
        assert!(world.give_up_arrival().is_none());
        assert!(!world.crossing && world.movement_complete);
        assert!(!world.teleporting && !world.tp_failed, "a crossing is no failed teleport");

        // A new teleport starts its own wait, whatever was running.
        world.begin_teleport(true);
        assert!(!world.arrival_overdue(start + Duration::from_secs(100), 0));
        world.begin_teleport(true);
        assert!(!world.arrival_overdue(start + Duration::from_secs(200), 0));
    }

    #[test]
    fn a_crossing_or_a_teleport_is_between_regions_until_its_arrival() {
        let (mut world, handle) = teleport_fixture();
        let arrive = |world: &mut World, handle: RegionHandle| {
            world.apply(NetEvent::AgentMovementComplete {
                handle,
                position: Vec3::new(2.0, 50.0, 30.0),
                look_at: Vec3::X,
            });
        };
        assert!(!world.between_regions(), "arrived");

        let (x, y) = aurora_net::handle_to_origin(handle);
        let next = aurora_net::origin_to_handle(x + 256, y);
        world.apply(NetEvent::MainRegionChanged { handle: next });
        assert!(!world.teleporting && world.between_regions(), "a crossing is no teleport");
        arrive(&mut world, next);
        assert!(!world.between_regions(), "the new region confirmed it");

        world.begin_teleport(true);
        assert!(world.between_regions());
        arrive(&mut world, handle);
        assert!(!world.between_regions());
    }

    fn teleport_fixture() -> (World, RegionHandle) {
        let (mut world, _, handle) = fixture();
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        world.parcel_name = aurora_i18n::tr!("world-mod-demo-parcel").into();
        (world, handle)
    }

    fn seated_fixture() -> (World, aurora_net::objects::ObjectUpdate, RegionHandle, Uuid, Uuid) {
        let (mut world, mut avatar, handle) = fixture();
        let mut seat = avatar.clone();
        seat.full_id = Uuid::from_u128(950);
        seat.local_id = 950;
        seat.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut child = seat.clone();
        child.full_id = Uuid::from_u128(951);
        child.local_id = 951;
        child.parent_id = seat.local_id;
        let (root, linked) = (seat.full_id, child.full_id);
        let mut ao = seat.clone();
        ao.full_id = Uuid::from_u128(999);
        ao.local_id = 999;
        ao.parent_id = avatar.local_id;
        avatar.parent_id = seat.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![seat, child, ao, avatar.clone()],
        });
        (world, avatar, handle, root, linked)
    }

    /// A saved object that would join an avatar, or take the place of an object
    /// the region has sent, is asked for instead.
    #[test]
    fn a_saved_object_gives_way_to_what_the_region_sent() {
        let (mut world, me, handle) = fixture();
        let prim = |local_id: u32, parent_id: u32, state: u8| {
            let mut u = me.clone();
            (u.full_id, u.local_id, u.parent_id, u.state) = (Uuid::from_u128(local_id.into()), local_id, parent_id, state);
            u.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            u
        };
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), prim(7001, me.local_id, 0x32), prim(7002, 0, 0)],
        });
        let mut twin = prim(7003, 0, 0);
        twin.full_id = Uuid::from_u128(7002);
        let saved = vec![
            prim(7010, me.local_id, 0),
            prim(7011, 7001, 0),
            twin,
            prim(7012, 7002, 0),
            prim(7013, 0, 0),
        ];
        world.apply(NetEvent::SavedObjects { handle, objects: saved });
        assert_eq!(world.derender.take_requests(), [(handle, vec![7010, 7011, 7003])]);
        let at = |world: &World, local_id: u32| world.objects.index_of(&ObjKey { region: handle, local_id });
        assert!([7010, 7011, 7003].iter().all(|&id| at(&world, id).is_none()));
        assert!(!world.objects.is_saved(at(&world, 7002).unwrap()));
        assert!(world.objects.is_saved(at(&world, 7012).unwrap()) && world.objects.is_saved(at(&world, 7013).unwrap()));
        // sent by the region: shown
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![prim(7012, 7002, 0), prim(7010, me.local_id, 0x32)],
        });
        assert!(!world.objects.is_saved(at(&world, 7012).unwrap()) && at(&world, 7010).is_some());
    }

    fn camera_source(world: &mut World, handle: RegionHandle, object: Uuid, locked: bool) {
        world.apply(NetEvent::SetFollowCam {
            handle,
            object,
            properties: vec![(12, 1.0), (21, f32::from(u8::from(locked)))],
        });
    }

    /// The simulator kills the root alone: the material changes of its
    /// children go too, or the next object with one of their local ids would
    /// wear them.
    #[test]
    fn a_killed_linkset_takes_its_childrens_material_changes_along() {
        let (mut world, _, handle, _, _) = seated_fixture();
        let key = |local_id| ObjKey { region: handle, local_id };
        for id in [950, 951, 999] {
            let change = (0, aurora_assets::material::PbrOverride::default());
            world.gltf_overrides.insert(key(id), Arc::from([change]));
        }
        world.apply(NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![950],
        });
        let kept = |id| world.gltf_overrides.contains_key(&key(id));
        assert!(!kept(950) && !kept(951));
        assert!(kept(999), "what the avatar wears stays, and so does its material");
    }

    #[test]
    fn the_frozen_world_keeps_what_others_derez_until_the_thaw() {
        let (mut world, me, handle) = fixture();
        let mut prop = me.clone();
        prop.full_id = Uuid::from_u128(970);
        prop.local_id = 970;
        prop.parent_id = 0;
        prop.owner_id = Uuid::from_u128(971);
        prop.update_flags = 0;
        prop.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut reused = prop.clone();
        reused.full_id = Uuid::from_u128(972);
        reused.local_id = 972;
        let mut mine = prop.clone();
        mine.full_id = Uuid::from_u128(973);
        mine.local_id = 973;
        mine.update_flags = crate::ui::context::flags::OBJECT_YOU_OWNER;
        let mut worn = prop.clone();
        worn.full_id = Uuid::from_u128(974);
        worn.local_id = 974;
        worn.parent_id = me.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), prop.clone(), reused.clone(), mine.clone(), worn.clone()],
        });
        let present = |world: &World, id: u128| world.objects.index_of_uuid(&Uuid::from_u128(id)).is_some();
        world.freeze_motion(Some(Instant::now()));
        world.apply(NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![970, 972, 973, 974],
        });
        // what the user does goes at once, the rest is held
        assert!(present(&world, 970) && present(&world, 972));
        assert!(!present(&world, 973) && !present(&world, 974));
        assert!(world.objects.killed.iter().flatten().count() >= 2);
        // a new object at a held key is not the one that left
        let mut newcomer = reused.clone();
        newcomer.full_id = Uuid::from_u128(975);
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![newcomer],
        });
        world.freeze_motion(None);
        assert!(!present(&world, 970));
        assert!(present(&world, 975));
        assert!(world.held_kills.is_empty());
    }

    /// Every step of a teleport tells the photo mode's frozen world to thaw
    /// (LLAgent::setTeleportState past TELEPORT_NONE hides the snapshot
    /// floater): the request, the simulator's start, progress and finish,
    /// a local teleport, and one whose arrival comes in the same frame.
    #[test]
    fn every_teleport_step_ends_the_frozen_world() {
        let (mut world, me, handle) = fixture();
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone()],
        });
        world.freeze_motion(Some(Instant::now()));
        assert!(!world.take_teleport_began(), "no teleport yet");
        world.begin_teleport(true);
        assert!(world.take_teleport_began(), "request");
        assert!(!world.take_teleport_began(), "taken once");
        let elsewhere = handle + (512u64 << 32);
        for (step, ev) in [
            ("start", NetEvent::TeleportStarted { flags: 0 }),
            (
                "progress",
                NetEvent::TeleportProgress {
                    message: "sending_dest".into(),
                    flags: 0,
                },
            ),
            (
                "finish",
                NetEvent::TeleportFinished {
                    handle: elsewhere,
                    flying: false,
                },
            ),
            ("local", NetEvent::TeleportLocal { flying: false }),
        ] {
            world.apply(ev);
            assert!(world.take_teleport_began(), "{step}");
        }
        // a local teleport and its arrival handled before the next frame
        world.teleporting = false;
        let finished = world.teleports_finished;
        world.apply(NetEvent::TeleportLocal { flying: false });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: me.position + Vec3::new(10.0, 6.0, 0.0),
            look_at: Vec3::X,
        });
        assert!(!world.teleporting, "arrived");
        assert!(world.take_teleport_began(), "start and arrival in one frame");
        assert_eq!(world.teleports_finished, finished + 1, "the arrival ends one teleport");
        // an arrival with no teleport (a border crossing) ends none
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: me.position + Vec3::new(12.0, 6.0, 0.0),
            look_at: Vec3::X,
        });
        assert_eq!(world.teleports_finished, finished + 1, "no teleport, nothing finished");
    }

    /// Frozen through a teleport, the new region's report of our avatar
    /// gives it its new key (`ObjectStore::rekey`), and the frozen world
    /// first keeps the place it was drawn at (`hold_before_report`): the
    /// old region's coordinates, now read in the new region. That is the
    /// avatar seen hovering at a stray spot after the arrival. The thaw a
    /// teleport now brings lets it go.
    #[test]
    fn our_avatar_arriving_frozen_keeps_its_old_coordinates_until_the_thaw() {
        let (mut world, me, handle) = fixture();
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone()],
        });
        world.freeze_motion(Some(Instant::now()));
        let there = handle + (512u64 << 32);
        world.apply(NetEvent::TeleportFinished {
            handle: there,
            flying: false,
        });
        world.ensure_region(there, (256, 256));
        let mut arrived = me.clone();
        arrived.local_id = me.local_id + 1000;
        arrived.position = me.position + Vec3::new(40.0, -30.0, -20.0);
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![arrived.clone()],
        });
        let held = |world: &World| {
            let idx = world.objects.index_of_uuid(&me.full_id).expect("our avatar");
            let o = world.objects.get(idx).expect("our avatar");
            assert_eq!(o.key.region, there, "moved to the new region");
            world.objects.held_pose(o).map(|(p, _)| p)
        };
        let at = held(&world).expect("held while frozen");
        assert!(at.distance(me.position) < 0.01, "the old region's place: {at:?}");
        assert!(world.take_teleport_began());
        world.freeze_motion(None);
        assert_eq!(held(&world), None, "drawn where the new region puts it");
    }

    #[test]
    fn the_couple_partner_stays_where_couple_mode_took_them_while_they_walk() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let partner = Uuid::from_u128(983);
        let start = glam::Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0));
        world.avatar_models.insert(partner, start);
        world.set_couple_partner(Some(partner));
        assert!(world.couple_shift(partner, start).is_none(), "drawn where they stand");
        // they walk off and turn in the world: drawn where they were
        let walked = glam::Mat4::from_translation(Vec3::new(14.0, 18.0, 30.0)) * glam::Mat4::from_rotation_z(1.0);
        world.avatar_models.insert(partner, walked);
        world.set_couple_partner(Some(partner));
        let shift = world.couple_shift(partner, walked).expect("held back");
        assert!((shift * walked).abs_diff_eq(start, 1e-4));
        // a move on screen goes from the held place
        world.couple_place = (Vec3::new(0.0, 1.0, 0.0), 0.0);
        let shift = world.couple_shift(partner, walked).expect("moved");
        assert!((shift * walked).abs_diff_eq(glam::Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)) * start, 1e-4));
        assert_eq!(world.couple_base(partner), Some(start));
        // couple mode over: their own place again
        world.set_couple_partner(None);
        world.couple_place = (Vec3::ZERO, 0.0);
        assert!(world.couple_shift(partner, walked).is_none());
        assert_eq!(world.couple_base(partner), Some(walked));
    }

    #[test]
    fn the_studio_hover_lifts_the_couple_partner_but_not_the_placement() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let partner = Uuid::from_u128(981);
        world.couple_partner = Some(partner);
        let model = glam::Mat4::from_translation(Vec3::new(10.0, 20.0, 30.0));
        assert!(world.couple_shift(partner, model).is_none(), "nothing to move");
        world.avatar_studio = true;
        world.avatar_studio_lift = 0.1;
        world.couple_hover = 0.4;
        let shift = world.couple_shift(partner, model).expect("B's hover lifts B");
        assert!((shift.transform_point3(Vec3::ZERO) - Vec3::new(0.0, 0.0, 0.4)).length() < 1e-5);
        assert!(world.couple_move(partner, model).is_none(), "the note leaves the lift out");
        assert!(world.couple_shift(Uuid::from_u128(982), model).is_none(), "only the partner");
        world.avatar_studio = false;
        assert!(world.couple_shift(partner, model).is_none(), "no hover outside the Studio");
    }

    #[test]
    fn the_couple_partner_stays_drawn_after_leaving_until_couple_mode_ends() {
        let (mut world, me, handle) = fixture();
        let mut partner = me.clone();
        partner.full_id = Uuid::from_u128(980);
        partner.local_id = 980;
        partner.velocity = Vec3::new(1.0, 0.0, 0.0);
        let mut other = partner.clone();
        other.full_id = Uuid::from_u128(981);
        other.local_id = 981;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), partner.clone(), other.clone()],
        });
        let present = |world: &World, id: u128| world.objects.index_of_uuid(&Uuid::from_u128(id)).is_some();
        world.set_couple_partner(Some(partner.full_id));
        world.apply(NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![980, 981],
        });
        // Person B is kept, standing still; anyone else goes
        assert!(present(&world, 980));
        assert!(!present(&world, 981));
        let held = world
            .objects
            .index_of_uuid(&partner.full_id)
            .and_then(|i| world.objects.get(i))
            .expect("held");
        assert_eq!(held.velocity, Vec3::ZERO);
        world.set_couple_partner(Some(partner.full_id));
        assert!(present(&world, 980));
        // couple mode ends: they go
        world.set_couple_partner(None);
        assert!(!present(&world, 980));
        assert!(world.held_partner.is_empty());
    }

    #[test]
    fn a_killed_seat_leaves_who_sat_on_it_with_what_they_wear() {
        let (mut world, avatar, handle, root, linked) = seated_fixture();
        // another resident on the same seat, wearing something
        let mut other = avatar.clone();
        other.full_id = Uuid::from_u128(960);
        other.local_id = 960;
        let mut worn = other.clone();
        worn.full_id = Uuid::from_u128(961);
        worn.local_id = 961;
        worn.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        worn.parent_id = other.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![other.clone(), worn.clone()],
        });
        world.objects.killed.clear();
        // the seat dies before the simulator stands them up
        world.apply(NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![950],
        });
        assert!(world.objects.index_of_uuid(&root).is_none());
        assert!(world.objects.index_of_uuid(&linked).is_none());
        for (sitter, attachment) in [(avatar.full_id, Uuid::from_u128(999)), (other.full_id, worn.full_id)] {
            let idx = world.objects.index_of_uuid(&sitter).expect("the avatar stays");
            let o = world.objects.get(idx).expect("avatar");
            assert_eq!(o.parent_id, 0, "it got off");
            let kids = world.objects.children_of(&o.key).to_vec();
            assert_eq!(kids, vec![world.objects.index_of_uuid(&attachment).expect("what it wears stays")]);
        }
        let gone: Vec<Uuid> = world
            .objects
            .killed
            .iter()
            .flatten()
            .filter_map(|&i| world.objects.get(i).map(|o| o.full_id))
            .collect();
        assert!(gone.is_empty(), "only the seat's prims leave the scene: {gone:?}");
    }

    #[test]
    fn standing_deactivates_seat_and_linked_cameras_without_a_clear_packet() {
        let (mut world, mut avatar, handle, root, linked) = seated_fixture();
        camera_source(&mut world, handle, root, true);
        camera_source(&mut world, handle, linked, true);
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar.clone()],
        });
        assert!(!world.scripted_camera.has_active());
        // Stand releases both sources but keeps the parameters of each one.
        for source in [root, linked] {
            world.apply(NetEvent::SetFollowCam {
                handle,
                object: source,
                properties: vec![(0, 20.0)],
            });
            assert!(!world.scripted_camera.has_active());
            world.apply(NetEvent::SetFollowCam {
                handle,
                object: source,
                properties: vec![(12, 1.0)],
            });
            assert!(world.scripted_camera.active().expect("retained camera").position_locked);
            world.scripted_camera.deactivate(source);
        }
        // Repeated standing updates cannot revoke a subsequently active source.
        camera_source(&mut world, handle, root, true);
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(world.scripted_camera.has_active());
    }

    #[test]
    fn standing_preserves_an_active_attachment_camera_and_same_seat_updates() {
        let (mut world, mut avatar, handle, root, linked) = seated_fixture();
        let worn = Uuid::from_u128(999);
        camera_source(&mut world, handle, worn, false);
        camera_source(&mut world, handle, root, true);
        camera_source(&mut world, handle, linked, true);
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar.clone()],
        });
        assert!(world.scripted_camera.active().expect("still seated").position_locked);
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(!world.scripted_camera.active().expect("attachment resumes").position_locked);
    }

    #[test]
    fn changing_seats_releases_the_old_linkset_and_preserves_the_new_source() {
        let (mut world, mut avatar, handle, root, linked) = seated_fixture();
        camera_source(&mut world, handle, root, true);
        camera_source(&mut world, handle, linked, true);
        let other = Uuid::from_u128(952);
        camera_source(&mut world, handle, other, false);
        avatar.parent_id = 952;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(!world.scripted_camera.active().expect("new seat camera").position_locked);
        world.apply(NetEvent::ClearFollowCam { object: other });
        assert!(!world.scripted_camera.has_active(), "neither old seat source can resume");
    }

    #[test]
    fn detaching_an_attachment_releases_its_root_and_linked_cameras() {
        let (mut world, avatar, handle, root, _) = seated_fixture();
        let mut worn = avatar.clone();
        worn.full_id = Uuid::from_u128(999);
        worn.local_id = 999;
        worn.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        worn.parent_id = avatar.local_id;
        let mut child = worn.clone();
        child.full_id = Uuid::from_u128(1000);
        child.local_id = 1000;
        child.parent_id = worn.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![worn.clone(), child.clone()],
        });
        camera_source(&mut world, handle, root, false);
        camera_source(&mut world, handle, worn.full_id, true);
        camera_source(&mut world, handle, child.full_id, true);
        worn.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![worn],
        });
        assert!(!world.scripted_camera.active().expect("seat resumes").position_locked);
        world.apply(NetEvent::ClearFollowCam { object: root });
        assert!(!world.scripted_camera.has_active());
        world.apply(NetEvent::SetFollowCam {
            handle,
            object: child.full_id,
            properties: vec![(12, 1.0)],
        });
        assert!(world.scripted_camera.active().expect("retained detached params").position_locked);
    }

    #[test]
    fn deleting_a_source_clears_its_linked_camera_params_and_preserves_an_unrelated_source() {
        let (mut world, _, handle, root, linked) = seated_fixture();
        let other = Uuid::from_u128(777);
        camera_source(&mut world, handle, other, false);
        camera_source(&mut world, handle, root, true);
        camera_source(&mut world, handle, linked, true);
        world.apply(NetEvent::ObjectsKilled {
            handle,
            local_ids: vec![950],
        });
        assert!(!world.scripted_camera.active().expect("unrelated camera survives").position_locked);
        world.apply(NetEvent::ClearFollowCam { object: other });
        assert!(!world.scripted_camera.has_active());
        for source in [root, linked] {
            world.apply(NetEvent::SetFollowCam {
                handle,
                object: source,
                properties: vec![(12, 1.0)],
            });
            assert!(!world.scripted_camera.active().expect("fresh default params").position_locked);
        }
    }

    #[test]
    fn crossing_with_a_rekeyed_seat_does_not_deactivate_its_camera() {
        let (mut world, mut avatar, handle, root, _) = seated_fixture();
        camera_source(&mut world, handle, root, true);
        let mut seat = avatar.clone();
        seat.full_id = root;
        seat.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        seat.local_id = 1950;
        seat.parent_id = 0;
        let there = handle + (256u64 << 32);
        avatar.local_id = 19000;
        avatar.parent_id = seat.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![seat, avatar],
        });
        assert!(world.scripted_camera.active().expect("vehicle camera preserved").position_locked);
    }

    #[test]
    fn standing_requests_only_seat_and_linked_prim_animation_stops_once() {
        let (mut world, mut avatar, handle, root, linked) = seated_fixture();
        let (sit, hands, ao) = (Uuid::from_u128(71), Uuid::from_u128(72), Uuid::from_u128(73));
        // ours, as FSStaticEyes asks for it: the seated avatar is a child of
        // the seat, yet no source of it
        let static_eyes = crate::world::lookat::STATIC_EYES;
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1), (hands, 1), (ao, 1), (static_eyes, 1)],
            sources: vec![root, linked, Uuid::from_u128(999), world.agent_id],
        });
        // A sequence change/sparse source list must not forget the seat.
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 2), (hands, 2), (ao, 2), (static_eyes, 2)],
            // The same motion can also be associated with a linked prim.
            sources: vec![linked],
        });
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar.clone()],
        });
        assert!(world.animation_stops.is_empty(), "still on the same seat");
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar.clone()],
        });
        assert_eq!(world.animation_stops.len(), 2);
        assert!(world.animation_stops.contains(&sit) && world.animation_stops.contains(&hands));
        assert!(!world.animation_stops.contains(&ao));
        assert!(
            !world.animation_stops.contains(&static_eyes),
            "what we started ourselves keeps playing"
        );
        assert!(world.animation_sources.contains_key(&Uuid::from_u128(999)));
        assert!(world.animation_sources.contains_key(&world.agent_id));
        world.animation_stops.clear();
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(world.animation_stops.is_empty(), "repeated standing packet");
    }

    #[test]
    fn animation_explorer_logs_new_sources_once_and_blacklisted_motions_never_play() {
        let (mut world, _, _, root, linked) = seated_fixture();
        let (sit, hands, blocked) = (Uuid::from_u128(71), Uuid::from_u128(72), Uuid::from_u128(73));
        let signal = |world: &mut World, anims: Vec<(Uuid, i32)>, sources: Vec<Uuid>| {
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims,
                sources,
            });
        };
        signal(&mut world, vec![(sit, 1), (hands, 1)], vec![root, linked]);
        signal(&mut world, vec![(sit, 2), (hands, 2)], vec![root, linked]);
        let logged: Vec<_> = world.animation_log.entries().map(|e| (e.animation, e.source)).collect();
        assert_eq!(logged, [(sit, root), (hands, linked)], "a repeated packet is not a new start");
        assert!(world.animation_playing_from(&root, &sit));
        world.derender.add(
            blocked,
            derender::Entry {
                name: String::new(),
                region: String::new(),
                kind: derender::Kind::Animation,
                date: 0,
                permanent: false,
            },
        );
        // The blocked motion comes first: the sources of the others stay theirs.
        signal(&mut world, vec![(blocked, 3), (sit, 3), (hands, 3)], vec![linked, root, linked]);
        assert!(
            world
                .animations
                .get(&world.agent_id)
                .is_some_and(|list| list.iter().all(|a| a.id != blocked))
        );
        assert_eq!(world.animation_stops, [blocked], "the simulator is asked to stop it");
        assert!(world.animation_playing_from(&root, &sit) && world.animation_playing_from(&linked, &hands));
        assert!(!world.animation_playing_from(&linked, &blocked));
        assert_eq!(world.animation_log.entries().count(), 2);
        signal(&mut world, vec![(hands, 4)], vec![linked]);
        assert!(!world.animation_playing_from(&root, &sit), "a stopped motion is no longer playing");
    }

    #[test]
    fn ao_smart_sit_uses_only_the_seat_and_linkset_sources() {
        let (mut world, mut avatar, handle, root, linked) = seated_fixture();
        for (source, expected) in [(Uuid::from_u128(999), false), (root, true), (linked, true)] {
            world.animation_sources.clear();
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims: vec![(Uuid::from_u128(77), 1)],
                sources: vec![source],
            });
            assert_eq!(world.seat_has_animations(), expected);
        }
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(!world.seat_has_animations());
    }

    #[test]
    fn ao_pose_does_not_replace_network_signals_or_other_avatars() {
        let (mut world, _, _) = fixture();
        let other = Uuid::from_u128(2);
        let stock = crate::ao::State::GroundSit.motion();
        let now = Instant::now();
        world.ao_pose = Some(vec![PlayingAnimation::from_signal(Uuid::from_u128(950), 1, now, None)]);
        for avatar in [world.agent_id, other] {
            world.apply(NetEvent::AvatarAnimations {
                avatar,
                anims: vec![(stock, 1)],
                sources: Vec::new(),
            });
        }
        assert!(world.agent.ground_sit);
        assert_eq!(world.animations[&world.agent_id][0].id, stock);
        assert_eq!(world.animations_of(&world.agent_id)[0].id, Uuid::from_u128(950));
        assert_eq!(world.animations_of(&other)[0].id, stock);
    }

    #[test]
    fn stopped_motion_loses_its_source_before_restart_elsewhere() {
        let (mut world, mut avatar, handle, root, _) = seated_fixture();
        let id = Uuid::from_u128(71);
        for (anims, sources) in [
            (vec![(id, 1)], vec![root]),
            (Vec::new(), Vec::new()),
            (vec![(id, 2)], vec![Uuid::from_u128(999)]),
        ] {
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims,
                sources,
            });
        }
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(world.animation_stops.is_empty());
        assert_eq!(world.animation_sources.len(), 1);
    }

    #[test]
    fn other_avatars_and_excess_source_blocks_do_not_stop_our_motions() {
        let (mut world, mut avatar, handle, root, _) = seated_fixture();
        let id = Uuid::from_u128(71);
        world.apply(NetEvent::AvatarAnimations {
            avatar: Uuid::from_u128(111),
            anims: vec![(id, 1)],
            sources: vec![root],
        });
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(id, 1)],
            sources: vec![Uuid::nil(), root],
        });
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert!(world.animation_stops.is_empty());
    }

    #[test]
    fn switching_seats_stops_the_previous_seat_motion() {
        let (mut world, mut avatar, handle, root, _) = seated_fixture();
        let id = Uuid::from_u128(71);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(id, 1)],
            sources: vec![root],
        });
        avatar.parent_id = 952;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert_eq!(world.animation_stops, vec![id]);
    }

    /// Seated on the fixture's seat with one of its motions playing and its
    /// scripted camera on; the teleport of `remote` kind starts, then the
    /// simulator's next update of us is a terse one (no parent).
    fn teleport_from_seat(remote: bool) -> (World, Uuid) {
        let (mut world, avatar, handle, root, _) = seated_fixture();
        let motion = Uuid::from_u128(73);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(motion, 1)],
            sources: vec![root],
        });
        camera_source(&mut world, handle, root, true);
        assert!(world.agent.seated && world.scripted_camera.has_active());
        world.begin_teleport(remote);
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("avatar exists");
        let o = world.objects.get(idx).expect("avatar exists");
        assert_eq!(o.parent_id, 0, "off the seat before the request leaves (teleportCore)");
        assert!(!world.agent.seated && !world.agent.is_sitting());
        assert!(!world.scripted_camera.has_active(), "the seat's camera lets go");
        assert_eq!(world.animation_stops, vec![motion], "the seat's motion is stopped");
        world.apply(NetEvent::TerseUpdates {
            handle,
            updates: vec![TerseUpdate {
                local_id: avatar.local_id,
                state: 0,
                is_avatar: true,
                foot_plane: None,
                position: Vec3::new(40.0, 50.0, 30.0),
                velocity: Vec3::ZERO,
                acceleration: Vec3::ZERO,
                rotation: glam::Quat::IDENTITY,
                angular_velocity: Vec3::ZERO,
                texture_entry: None,
            }],
        });
        (world, root)
    }

    /// #6796: a teleport the viewer did not ask for (a script's
    /// llTeleportAgent, a teleporter seat) runs no teleportCore. When the
    /// region left is dropped, the seat dies with it and gets us off first
    /// (LLViewerObject::markDead → getOffObject): the seat's motions are
    /// stopped, what we wear comes along, and nothing else is stopped.
    #[test]
    fn a_script_teleport_from_a_seat_stops_the_seat_motions_when_the_region_goes() {
        let (mut world, _, handle, root, linked) = seated_fixture();
        let (sit, hands, own) = (Uuid::from_u128(73), Uuid::from_u128(74), Uuid::from_u128(75));
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1), (hands, 1), (own, 1)],
            sources: vec![root, linked, world.agent_id],
        });
        world.agent.seated = true;
        // the simulator's TeleportStart: no request of ours, no teleportCore
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        assert!(world.animation_stops.is_empty(), "the Second Life viewer stops nothing here");
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::TeleportFinished {
            handle: far,
            flying: false,
        });
        world.apply(NetEvent::MainRegionChanged { handle: far });
        world.apply(NetEvent::RegionRemoved { handle });
        assert_eq!(
            world.animation_stops.len(),
            2,
            "the seat and its linked prim: {:?}",
            world.animation_stops
        );
        assert!(world.animation_stops.contains(&sit) && world.animation_stops.contains(&hands));
        assert!(!world.animation_stops.contains(&own), "what we asked for ourselves keeps playing");
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("our avatar stays");
        let me = world.objects.get(idx).expect("our avatar stays");
        assert_eq!(me.key.region, far, "carried to the agent's region");
        assert!(world.objects.parent_of(me).is_none(), "off the seat");
        let worn = world
            .objects
            .index_of_uuid(&Uuid::from_u128(999))
            .expect("what we wear comes along");
        assert_eq!(world.objects.get(worn).and_then(|o| world.objects.parent_of(o)), Some(idx));
        assert!(world.objects.index_of_uuid(&root).is_none(), "the seat went with its region");
        assert!(!world.agent.seated, "the agent stands");
    }

    /// LLViewerObject::markDead's `flagAnimSource()`: an object of the
    /// region left that animates us without being sat on (a dance ball)
    /// stops its motions when that region goes; what we wear keeps them.
    #[test]
    fn a_region_dropped_stops_the_motions_of_its_objects_but_not_of_what_we_wear() {
        let (mut world, me, handle) = fixture();
        let mut ball = me.clone();
        ball.full_id = Uuid::from_u128(960);
        ball.local_id = 960;
        ball.parent_id = 0;
        ball.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut worn = ball.clone();
        worn.full_id = Uuid::from_u128(961);
        worn.local_id = 961;
        worn.parent_id = me.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), ball.clone(), worn.clone()],
        });
        let (dance, ao) = (Uuid::from_u128(76), Uuid::from_u128(77));
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(dance, 1), (ao, 1)],
            sources: vec![ball.full_id, worn.full_id],
        });
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: far });
        world.apply(NetEvent::RegionRemoved { handle });
        assert_eq!(world.animation_stops, vec![dance]);
        assert!(
            world.animation_playing_from(&worn.full_id, &ao),
            "what we wear comes along with its motion"
        );
    }

    /// The arrival in a far region parks the region left (`park_region`)
    /// long before the simulator drops it: parking gets us off a seat
    /// there with its stops, and the parked objects' motions stop when the
    /// region goes (#6796).
    #[test]
    fn a_script_teleport_from_a_seat_stops_the_seat_motions_when_the_region_left_is_parked() {
        let (mut world, _, handle, root, linked) = seated_fixture();
        let (sit, hands, own) = (Uuid::from_u128(73), Uuid::from_u128(74), Uuid::from_u128(75));
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1), (hands, 1), (own, 1)],
            sources: vec![root, linked, world.agent_id],
        });
        camera_source(&mut world, handle, root, true);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::TeleportFinished {
            handle: far,
            flying: false,
        });
        world.apply(NetEvent::MainRegionChanged { handle: far });
        assert!(world.scripted_camera.has_active(), "still the seat's camera");
        world.apply(NetEvent::AgentMovementComplete {
            handle: far,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.parked.contains_key(&handle), "the region left is parked");
        assert!(!world.scripted_camera.has_active(), "the seat's camera lets go");
        let mut stops = world.animation_stops.clone();
        stops.sort();
        assert_eq!(stops, vec![sit, hands], "the seat and its linked prim");
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("our avatar stays");
        let me = world.objects.get(idx).expect("our avatar stays");
        assert_eq!(me.key.region, far);
        assert!(world.objects.parent_of(me).is_none(), "off the seat");
        world.animation_stops.clear();
        world.apply(NetEvent::RegionRemoved { handle });
        assert!(world.animation_stops.is_empty(), "stopped once: {:?}", world.animation_stops);
    }

    /// #6796, the grid's order for llTeleportAgent from a seat: the
    /// simulator sends TeleportStart, then unseats us. That stop reaches a
    /// region that may already have handed us over: when the arrival
    /// region's first list still has the seat's motion, it is stopped once
    /// more, there, and only once.
    #[test]
    fn a_seat_motion_stopped_mid_teleport_is_stopped_again_where_we_arrive() {
        // the arrival's list may come before AgentMovementComplete ends the teleport
        for list_before_movement_complete in [false, true] {
            let (mut world, mut avatar, handle, root, linked) = seated_fixture();
            let (sit, hands, own) = (Uuid::from_u128(73), Uuid::from_u128(74), Uuid::from_u128(75));
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims: vec![(sit, 1), (hands, 1), (own, 1)],
                sources: vec![root, linked, world.agent_id],
            });
            world.apply(NetEvent::TeleportStarted { flags: 0 });
            avatar.parent_id = 0;
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![avatar],
            });
            let mut stops = std::mem::take(&mut world.animation_stops);
            stops.sort();
            assert_eq!(stops, vec![sit, hands], "the unseat stops the seat's motions");
            let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
            world.apply(NetEvent::TeleportFinished {
                handle: far,
                flying: false,
            });
            world.apply(NetEvent::MainRegionChanged { handle: far });
            let arrival_list = |world: &mut World, seq: i32| {
                world.apply(NetEvent::AvatarAnimations {
                    avatar: world.agent_id,
                    anims: vec![(sit, seq), (own, 1)],
                    sources: vec![root, world.agent_id],
                });
            };
            world.animation_stops.clear();
            if list_before_movement_complete {
                arrival_list(&mut world, 1);
            }
            world.apply(NetEvent::AgentMovementComplete {
                handle: far,
                position: Vec3::new(128.0, 128.0, 30.0),
                look_at: Vec3::X,
            });
            if !list_before_movement_complete {
                arrival_list(&mut world, 1);
            }
            assert_eq!(world.animation_stops, vec![sit], "stopped again in the arrival region");
            world.animation_stops.clear();
            arrival_list(&mut world, 2);
            assert!(world.animation_stops.is_empty(), "once only: {:?}", world.animation_stops);
            assert!(!world.agent.is_sitting());
        }
    }

    /// teleportCore's stops leave before the request: no second stop for
    /// them, and a teleport inside the region (whose region read the stop)
    /// sends none either.
    #[test]
    fn a_seat_motion_stopped_mid_teleport_in_the_same_region_is_not_stopped_again() {
        let (mut world, mut avatar, handle, root, _) = seated_fixture();
        let sit = Uuid::from_u128(73);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1)],
            sources: vec![root],
        });
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        avatar.parent_id = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        assert_eq!(std::mem::take(&mut world.animation_stops), vec![sit]);
        world.apply(NetEvent::TeleportLocal { flying: false });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1)],
            sources: vec![root],
        });
        assert!(world.animation_stops.is_empty(), "{:?}", world.animation_stops);
    }

    /// A motion the arrival region lists from an object of the region left,
    /// parked by the arrival, is that object's: it stops when the region
    /// goes, as the Second Life viewer's markDead stops it (#6796).
    #[test]
    fn a_motion_listed_from_a_parked_object_stops_when_its_region_goes() {
        let (mut world, me, handle) = fixture();
        let mut ball = me.clone();
        ball.full_id = Uuid::from_u128(962);
        ball.local_id = 962;
        ball.parent_id = 0;
        ball.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), ball.clone()],
        });
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: far });
        world.apply(NetEvent::AgentMovementComplete {
            handle: far,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.parked.contains_key(&handle), "the region left is parked");
        let dance = Uuid::from_u128(78);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(dance, 1)],
            sources: vec![ball.full_id],
        });
        assert!(
            world.animation_playing_from(&ball.full_id, &dance),
            "a parked object is still known"
        );
        world.apply(NetEvent::RegionRemoved { handle });
        assert_eq!(world.animation_stops, vec![dance]);
    }

    /// A dance ball of a region parked by the arrival stops its motions
    /// when that region goes; what we wear keeps them.
    #[test]
    fn a_parked_region_dropped_stops_the_motions_of_its_objects() {
        let (mut world, me, handle) = fixture();
        let mut ball = me.clone();
        ball.full_id = Uuid::from_u128(960);
        ball.local_id = 960;
        ball.parent_id = 0;
        ball.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let mut worn = ball.clone();
        worn.full_id = Uuid::from_u128(961);
        worn.local_id = 961;
        worn.parent_id = me.local_id;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), ball.clone(), worn.clone()],
        });
        let (dance, ao) = (Uuid::from_u128(76), Uuid::from_u128(77));
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(dance, 1), (ao, 1)],
            sources: vec![ball.full_id, worn.full_id],
        });
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: far });
        world.apply(NetEvent::AgentMovementComplete {
            handle: far,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.parked.contains_key(&handle), "the region left is parked");
        assert!(world.animation_stops.is_empty(), "parking alone stops nothing");
        world.apply(NetEvent::RegionRemoved { handle });
        assert_eq!(world.animation_stops, vec![dance]);
        assert!(world.animation_playing_from(&worn.full_id, &ao));
    }

    /// An object parked with the region left that came back live elsewhere
    /// (the same UUID in the region we arrived in) keeps its motions when
    /// the old region goes: the live copy decides.
    #[test]
    fn a_parked_object_alive_elsewhere_keeps_its_motions() {
        let (mut world, me, handle) = fixture();
        let mut ball = me.clone();
        ball.full_id = Uuid::from_u128(960);
        ball.local_id = 960;
        ball.parent_id = 0;
        ball.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), ball.clone()],
        });
        let dance = Uuid::from_u128(76);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(dance, 1)],
            sources: vec![ball.full_id],
        });
        let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: far });
        world.apply(NetEvent::AgentMovementComplete {
            handle: far,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.parked.contains_key(&handle), "the region left is parked");
        let mut there = ball.clone();
        there.local_id = 4960;
        world.apply(NetEvent::ObjectUpdates {
            handle: far,
            objects: vec![there],
        });
        assert!(
            world.objects.index_of_uuid(&ball.full_id).is_some(),
            "alive in the region we arrived in"
        );
        world.apply(NetEvent::RegionRemoved { handle });
        assert!(world.animation_stops.is_empty(), "{:?}", world.animation_stops);
    }

    /// An object parked, then live in the next region and parked there
    /// again: the later copy is the object, whichever region closes first.
    #[test]
    fn an_object_parked_twice_stops_with_its_later_region() {
        for older_closes_first in [true, false] {
            let (mut world, me, handle) = fixture();
            let mut ball = me.clone();
            ball.full_id = Uuid::from_u128(961);
            ball.local_id = 961;
            ball.parent_id = 0;
            ball.pcode = aurora_prim::params::LL_PCODE_VOLUME;
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![me.clone(), ball.clone()],
            });
            let dance = Uuid::from_u128(77);
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims: vec![(dance, 1)],
                sources: vec![ball.full_id],
            });
            let arrive = |world: &mut World, there: RegionHandle| {
                world.apply(NetEvent::MainRegionChanged { handle: there });
                world.apply(NetEvent::AgentMovementComplete {
                    handle: there,
                    position: Vec3::new(128.0, 128.0, 30.0),
                    look_at: Vec3::X,
                });
            };
            let far = aurora_net::origin_to_handle(2000 * 256, 2000 * 256);
            arrive(&mut world, far);
            let mut there = ball.clone();
            there.local_id = 4961;
            world.apply(NetEvent::ObjectUpdates {
                handle: far,
                objects: vec![there],
            });
            std::thread::sleep(Duration::from_millis(2));
            let further = aurora_net::origin_to_handle(4000 * 256, 4000 * 256);
            arrive(&mut world, further);
            assert!(world.parked.contains_key(&handle) && world.parked.contains_key(&far));
            world.animation_stops.clear();
            if older_closes_first {
                world.apply(NetEvent::RegionRemoved { handle });
                assert!(
                    world.animation_stops.is_empty(),
                    "the later copy keeps it: {:?}",
                    world.animation_stops
                );
                world.apply(NetEvent::RegionRemoved { handle: far });
            } else {
                world.apply(NetEvent::RegionRemoved { handle: far });
            }
            assert_eq!(world.animation_stops, vec![dance], "stopped with the later copy's region");
        }
    }

    /// The main region dropped (a lost circuit) asks no one to stop anything.
    #[test]
    fn the_main_region_dropped_sends_no_stops() {
        let (mut world, _, handle, root, _) = seated_fixture();
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(Uuid::from_u128(73), 1)],
            sources: vec![root],
        });
        world.apply(NetEvent::RegionRemoved { handle });
        assert!(world.animation_stops.is_empty());
    }

    /// A neighbour that goes away while we sit in the main region leaves
    /// the seat and its motions alone.
    #[test]
    fn a_neighbour_removed_keeps_us_on_our_seat() {
        let (mut world, _, handle, root, _) = seated_fixture();
        let sit = Uuid::from_u128(73);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(sit, 1)],
            sources: vec![root],
        });
        world.apply(NetEvent::RegionRemoved {
            handle: handle + (256_u64 << 32),
        });
        assert!(world.animation_stops.is_empty());
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        let me = world.objects.get(idx).expect("our avatar");
        assert_eq!(world.objects.parent_of(me), world.objects.index_of_uuid(&root), "still seated");
    }

    #[test]
    fn a_local_teleport_from_a_seat_arrives_standing() {
        let (mut world, _) = teleport_from_seat(false);
        let handle = world.main_region.expect("region");
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("avatar exists");
        let o = world.objects.get(idx).expect("avatar exists");
        assert_eq!((o.parent_id, o.position), (0, Vec3::new(40.0, 50.0, 30.0)));
        assert!(!world.agent.is_sitting());
        assert_eq!(world.agent.position, Vec3::new(40.0, 50.0, 30.0));
    }

    #[test]
    fn a_teleport_to_another_region_from_a_seat_leaves_it_too() {
        let (world, root) = teleport_from_seat(true);
        // the seat stays behind with nothing on it
        let seat = world.objects.index_of_uuid(&root).expect("seat stays");
        let key = world.objects.get(seat).expect("seat").key;
        assert!(
            world
                .objects
                .children_of(&key)
                .iter()
                .all(|&c| world.objects.get(c).is_some_and(|o| !o.is_avatar()))
        );
        assert!(!world.agent.is_sitting());
    }

    /// #2700: after a teleport to another region the AO waits for that
    /// region's first list of our animations. A seat motion teleportCore
    /// stopped in the region left is not stopped a second time: the Legacy
    /// Viewer sends no such stop.
    #[test]
    fn a_teleport_to_another_region_waits_for_its_animations() {
        let (mut world, _) = teleport_from_seat(true);
        let motion = world.animation_stops[0];
        world.animation_stops.clear();
        let start = Instant::now();
        assert!(!world.awaiting_own_animations(start), "nothing awaited before the region changes");
        let destination = aurora_net::origin_to_handle(512 * 256, 512 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: destination });
        world.apply(NetEvent::AgentMovementComplete {
            handle: destination,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        let now = Instant::now();
        assert!(world.awaiting_own_animations(now), "the list held is the region left's");
        assert!(!world.awaiting_own_animations(now + OWN_ANIMATIONS_WAIT), "never waits for good");
        let other = Uuid::from_u128(74);
        world.apply(NetEvent::AvatarAnimations {
            avatar: world.agent_id,
            anims: vec![(motion, 1), (other, 1)],
            sources: Vec::new(),
        });
        assert!(!world.awaiting_own_animations(Instant::now()), "the first list ends the wait");
        assert!(world.animation_stops.is_empty(), "no second stop");
    }

    /// Neither a teleport within the region nor a walk into the next one
    /// waits for a new list of our animations.
    #[test]
    fn only_a_teleport_to_another_region_waits_for_our_animations() {
        let (mut world, _) = teleport_fixture();
        let next = aurora_net::origin_to_handle(512 * 256, 512 * 256);
        world.apply(NetEvent::MainRegionChanged { handle: next });
        assert!(!world.awaiting_own_animations(Instant::now()), "a crossing");
        world.begin_teleport(false);
        world.apply(NetEvent::TeleportLocal { flying: false });
        world.apply(NetEvent::AgentMovementComplete {
            handle: next,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(!world.awaiting_own_animations(Instant::now()), "a teleport in the region");
    }

    /// Between a teleport's change of region and its arrival the agent's
    /// position is still the one in the region left: not a place in the
    /// main region. A walk into the next region moves the position with the
    /// region, and a teleport inside the region changes no region.
    #[test]
    fn the_agent_is_not_placed_between_a_region_change_and_the_arrival_of_a_teleport() {
        let (mut world, handle) = teleport_fixture();
        let east = handle + (256_u64 << 32);
        world.agent.position = Vec3::new(250.0, 128.0, 25.0);
        assert!(world.agent_placed());
        world.begin_teleport(true);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        world.apply(NetEvent::TeleportFinished {
            handle: east,
            flying: false,
        });
        assert!(world.agent_placed(), "the region left is still the main one");
        world.apply(NetEvent::MainRegionChanged { handle: east });
        assert_eq!(world.main_region, Some(east));
        assert_eq!(world.agent.position, Vec3::new(250.0, 128.0, 25.0), "the place in the region left");
        assert!(!world.agent_placed());
        world.apply(NetEvent::AgentMovementComplete {
            handle: east,
            position: Vec3::new(6.0, 128.0, 25.0),
            look_at: Vec3::X,
        });
        assert_eq!(world.agent.position, Vec3::new(6.0, 128.0, 25.0));
        assert!(world.agent_placed());

        // walking back west: the position follows the region at once
        world.agent.position = Vec3::new(-0.5, 128.0, 25.0);
        world.apply(NetEvent::MainRegionChanged { handle });
        assert!(!world.movement_complete);
        assert_eq!(world.agent.position, Vec3::new(255.5, 128.0, 25.0));
        assert!(world.agent_placed());
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(255.4, 128.0, 25.0),
            look_at: Vec3::X,
        });
        assert!(world.agent_placed());

        // a teleport inside the region
        world.begin_teleport(false);
        world.apply(NetEvent::TeleportLocal { flying: false });
        assert!(world.agent_placed());
    }

    #[test]
    fn a_teleport_while_standing_changes_nothing_of_the_seat_state() {
        let (mut world, _) = teleport_fixture();
        let before = world.agent.position;
        world.begin_teleport(false);
        assert!(world.animation_stops.is_empty() && !world.agent.is_sitting());
        assert_eq!(world.agent.position, before);
    }

    #[test]
    fn demo_seat_motion_stops_after_the_simulator_receives_our_request() {
        let (mut world, _, _) = fixture();
        for frame in [250, 300, 700] {
            for event in crate::demo::sit_events(frame) {
                world.apply(event);
            }
        }
        assert_eq!(world.animation_stops, vec![crate::demo::SEAT_ANIM]);
        for anim in std::mem::take(&mut world.animation_stops) {
            for event in crate::demo::demo_reply(&aurora_net::NetCommand::AgentAnimation { anim, start: false }) {
                world.apply(event);
            }
        }
        assert!(!world.animations_of(&world.agent_id).iter().any(|a| a.id == crate::demo::SEAT_ANIM));
    }

    #[test]
    fn local_teleport_is_silent_without_progress_and_preserves_arrival_state() {
        let (mut world, handle) = teleport_fixture();
        let previous = world.agent.position;
        world.begin_teleport(false);
        assert!(world.teleporting && !world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        world.apply(NetEvent::TeleportProgress {
            message: "requesting".into(),
            flags: 0,
        });
        assert!(world.teleporting && !world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
        world.apply(NetEvent::TeleportLocal { flying: true });
        let position = Vec3::new(128.0, 128.0, 1010.0);
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position,
            look_at: Vec3::Y,
        });
        assert!(!world.teleporting && !world.tp_show_progress);
        assert_eq!(world.agent.position, position);
        assert!(world.agent.flying);
        assert_eq!(world.parcel_name, aurora_i18n::tr!("world-mod-demo-parcel"));
        assert_eq!(world.tp_history.previous().expect("previous arrival").position, previous);
        // Late progress packets must never bring back a local loading screen.
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        world.apply(NetEvent::TeleportProgress {
            message: "arriving".into(),
            flags: 0,
        });
        assert!(!world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
    }

    #[test]
    fn auto_land_clears_only_fly_after_a_grounded_descending_report() {
        use aurora_net::control;
        let (mut world, mut avatar, handle) = arrived_fixture();
        let ground = world.ground_height(avatar.position).unwrap();
        avatar.position.z = ground + avatar.scale.z * 0.5 + 0.1;
        avatar.velocity = Vec3::new(2.0, 1.0, -4.0);
        let input = crate::agent::MoveInput {
            down: true,
            forward: true,
            ..Default::default()
        };
        for predicting in [false, true] {
            world.agent.set_predicting(predicting);
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![avatar.clone()],
            });
            world.agent.flying = true;
            let position = world.agent.server_pos;
            let velocity = world.agent.velocity;
            // Rendering and prediction cannot decide whether physics has landed.
            world.agent.position.z += 10.0;
            let before = world.agent.control_flags(&input, false);
            world.auto_land(&input);
            assert!(!world.agent.flying, "prediction {predicting}");
            assert_eq!(world.agent.control_flags(&input, false), before & !control::FLY);
            assert_eq!(before & control::STOP, 0);
            assert_ne!(before & control::UP_NEG, 0);
            assert_eq!(world.agent.server_pos, position);
            assert_eq!(world.agent.velocity, velocity);
        }
    }

    #[test]
    fn auto_land_resolves_platform_and_sloped_contact_from_terse_reports() {
        let (mut world, avatar, handle) = arrived_fixture();
        let ground = world.ground_height(avatar.position).unwrap();
        let input = crate::agent::MoveInput {
            down: true,
            ..Default::default()
        };
        for (floor, normal, lands) in [
            (ground + 100.0, Vec3::Z, true),
            (ground + 100.0, Vec3::new(0.0, 0.6, 0.8), true),
            (ground + 100.0, Vec3::ZERO, false),
            (ground + 100.0, Vec3::X, false),
            (ground + 100.0, -Vec3::Z, false),
            (ground + 100.0, Vec3::splat(f32::NAN), false),
            // An old platform far below us cannot end a later flight.
            (ground, Vec3::Z, false),
        ] {
            let position = avatar.position.with_z(ground + 100.0 + avatar.scale.z * 0.5 + 0.1);
            let point = position.with_z(floor);
            world.apply(NetEvent::TerseUpdates {
                handle,
                updates: vec![TerseUpdate {
                    local_id: avatar.local_id,
                    state: 0,
                    is_avatar: true,
                    foot_plane: Some(normal.extend(normal.dot(point))),
                    position,
                    velocity: Vec3::NEG_Z * 3.0,
                    acceleration: Vec3::ZERO,
                    rotation: glam::Quat::IDENTITY,
                    angular_velocity: Vec3::ZERO,
                    texture_entry: None,
                }],
            });
            world.agent.flying = true;
            world.auto_land(&input);
            assert_eq!(!world.agent.flying, lands, "normal {normal:?}, floor {floor}");
        }
        // A cleared contact plane still permits landing on terrain.
        let idx = world.objects.index_of_uuid(&world.agent_id).unwrap();
        world.objects.get_mut(idx).unwrap().foot_plane = Some(glam::Vec4::ZERO);
        world.agent.server_pos.z = ground + avatar.scale.z * 0.5;
        world.auto_land(&input);
        assert!(!world.agent.flying);
    }

    #[test]
    fn auto_land_requires_descend_ground_contact_and_slow_horizontal_motion() {
        let (mut world, mut avatar, handle) = arrived_fixture();
        let ground = world.ground_height(avatar.position).unwrap();
        for (clearance, velocity, down, up, seated, teleporting, crossing, arrived) in [
            (0.3, Vec3::ZERO, true, false, false, false, false, true),
            (0.0, Vec3::X * 4.0, true, false, false, false, false, true),
            (0.0, Vec3::new(3.0, 3.0, 0.0), true, false, false, false, false, true),
            (0.0, Vec3::splat(f32::NAN), true, false, false, false, false, true),
            (0.0, Vec3::ZERO, false, false, false, false, false, true),
            (0.0, Vec3::ZERO, true, true, false, false, false, true),
            (0.0, Vec3::ZERO, true, false, true, false, false, true),
            (0.0, Vec3::ZERO, true, false, false, true, false, true),
            (0.0, Vec3::ZERO, true, false, false, false, true, true),
            (0.0, Vec3::ZERO, true, false, false, false, false, false),
        ] {
            avatar.position.z = ground + avatar.scale.z * 0.5 + clearance;
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![avatar.clone()],
            });
            world.agent.flying = true;
            world.agent.velocity = velocity;
            world.agent.seated = seated;
            world.teleporting = teleporting;
            world.crossing = crossing;
            world.movement_complete = arrived;
            // A drawn avatar already at floor level cannot land an airborne report.
            world.agent.position.z = ground;
            world.auto_land(&crate::agent::MoveInput {
                down,
                up,
                ..Default::default()
            });
            assert!(
                world.agent.flying,
                "clearance {clearance}, velocity {velocity:?}, input {down}/{up}"
            );
        }
    }

    #[test]
    fn a_region_that_blocks_flying_lands_a_restored_flight() {
        let (mut world, handle) = teleport_fixture();
        let arrive = |world: &mut World| {
            world.apply(NetEvent::AgentMovementComplete {
                handle,
                position: Vec3::new(128.0, 128.0, 40.0),
                look_at: Vec3::X,
            });
        };
        // the region as its handshake describes it, flying allowed
        let mut info = crate::demo::events()
            .into_iter()
            .find_map(|e| match e {
                NetEvent::RegionHandshake(info) => Some((*info).clone()),
                _ => None,
            })
            .expect("demo handshake");
        info.handle = handle;
        world.apply(NetEvent::RegionHandshake(Arc::new(info.clone())));
        // the flight of the last session, restored at login
        world.agent.flying = true;
        arrive(&mut world);
        assert!(world.agent.flying, "flying allowed: the flight goes on");
        let flags = info.region_flags | aurora_net::region_flags::BLOCK_FLY;
        world.apply(NetEvent::RegionFlags {
            handle,
            flags,
            max_tasks: 15_000,
        });
        assert!(!world.agent.flying, "the region now blocks flying: landed");
        world.agent.flying = true;
        arrive(&mut world);
        assert!(!world.agent.flying, "an arrival in a no-fly region lands");
    }

    #[test]
    fn unsolicited_local_teleport_hides_previous_progress_and_records_history() {
        let (mut world, handle) = teleport_fixture();
        let previous = world.agent.position;
        // A preceding remote arrival may still have its screen fading out.
        world.tp_show_progress = true;
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        assert!(!world.tp_show_progress);
        world.apply(NetEvent::TeleportLocal { flying: false });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(60.0, 70.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(!world.teleporting && !world.tp_show_progress);
        assert_eq!(world.tp_history.previous().expect("previous arrival").position, previous);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
        // the camera may stay where it is (issue #2828), for this arrival only
        assert!(world.arrived_by_local_teleport);
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(61.0, 70.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(!world.arrived_by_local_teleport);
    }

    /// LLTeleportHistory::updateCurrentLocation under @showloc, from the
    /// restriction to its release.
    #[test]
    fn rlva_showloc_arrivals_leave_one_hidden_place_without_a_destination() {
        let (mut world, handle) = teleport_fixture();
        let restrict = |world: &mut World, command: &str| {
            world.apply(NetEvent::Chat(aurora_net::ChatMessage {
                from_name: "Fixture".into(),
                source_id: Uuid::from_u128(1),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: command.into(),
            }));
        };
        let teleport = |world: &mut World, position: Vec3| {
            world.begin_teleport(false);
            world.apply(NetEvent::TeleportStarted { flags: 0 });
            world.apply(NetEvent::TeleportLocal { flying: false });
            world.apply(NetEvent::AgentMovementComplete {
                handle,
                position,
                look_at: Vec3::X,
            });
        };
        teleport(&mut world, Vec3::new(60.0, 70.0, 30.0));
        let places = world.tp_history.session().items.len();
        assert!(places >= 2 && world.tp_history.back_name().is_some());
        world.rlva.configure(true);
        restrict(&mut world, "@showloc=n");
        assert!(world.rlva.has("showloc"));
        for height in [500.0, 900.0, 1300.0] {
            teleport(&mut world, Vec3::new(128.0, 128.0, height));
        }
        let session = world.tp_history.session();
        assert_eq!((session.items.len(), session.current), (places, places - 1));
        let hidden = &session.items[session.current];
        assert!(hidden.is_hidden(), "the place keeps a destination: {hidden:?}");
        assert!(hidden.parcel.is_empty() && hidden.grid.is_none());
        assert!(world.tp_history.back_name().is_some(), "the places before the restriction stay");
        world.flush_arrival(Instant::now() + std::time::Duration::from_secs(10));
        assert!(
            world.tp_history.session().items[places - 1].is_hidden(),
            "a late parcel names nothing"
        );
        // released: the place is where the agent stands, and the next one is new
        restrict(&mut world, "@showloc=y");
        let session = world.tp_history.session();
        let here = &session.items[session.current];
        assert_eq!(
            (session.items.len(), here.handle, here.position),
            (places, handle, world.agent.position)
        );
        teleport(&mut world, Vec3::new(10.0, 10.0, 30.0));
        assert_eq!(world.tp_history.session().items.len(), places + 1);
    }

    #[test]
    fn unknown_destination_only_shows_progress_when_another_region_is_confirmed() {
        let (mut world, handle) = teleport_fixture();
        world.begin_teleport(false);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        assert!(!world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
        let destination = handle + (256_u64 << 32);
        world.apply(NetEvent::TeleportFinished {
            handle: destination,
            flying: false,
        });
        assert!(world.teleporting && world.tp_show_progress);
        world.apply(NetEvent::TeleportFinished {
            handle: destination,
            flying: false,
        });
        assert_eq!(world.ui_sounds.iter().filter(|s| **s == UiSound::TeleportOut).count(), 1);
        world.apply(NetEvent::AgentMovementComplete {
            handle: destination,
            position: Vec3::new(60.0, 70.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(!world.teleporting && world.tp_show_progress);
        assert_eq!(world.main_region, Some(destination));
        assert!(world.parcel_name.is_empty());
        assert!(!world.arrived_by_local_teleport, "another region: the camera comes back");
    }

    /// CouldNotTeleportReason: a simulator's refusal keeps its popup, worded
    /// as the Legacy Viewer words its code; the viewer's own failures stay a
    /// notice.
    #[test]
    fn a_simulator_teleport_failure_gets_the_popup() {
        let (mut world, _) = teleport_fixture();
        world.begin_teleport(true);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        let told = world.apply(NetEvent::TeleportFailed {
            reason: "You cannot go there".into(),
            code: Some("noaccess_tport".into()),
            region: String::new(),
        });
        // the application lets go of the textures loaded ahead for that place
        assert!(matches!(told, Some(NetEvent::TeleportFailed { .. })), "{told:?}");
        let failure = world.tp_failure.clone().expect("popup kept");
        assert_eq!(failure.text, aurora_i18n::tr!("teleport-error-noaccess-tport"));
        assert_eq!(failure.reason, "You cannot go there");
        let said = aurora_i18n::tr!(
            "world-mod-teleport-failed",
            reason = aurora_i18n::tr!("teleport-error-noaccess-tport").to_owned()
        );
        assert!(world.chat.iter().any(|line| line.text == said), "the notice uses the same wording");

        world.tp_failure = None;
        world.begin_teleport(true);
        world.apply(NetEvent::viewer_teleport_failed(aurora_i18n::tr!("rlva-blocked")));
        assert!(world.tp_failure.is_none());

        // OpenSim's EntityTransferModule: an empty reason and no AlertInfo is
        // still the simulator's failure (the Legacy Viewer's popup, empty)
        world.begin_teleport(true);
        world.apply(NetEvent::TeleportFailed {
            reason: String::new(),
            code: Some(String::new()),
            region: String::new(),
        });
        let failure = world.tp_failure.clone().expect("popup kept for an empty reason");
        assert!(failure.text.is_empty() && failure.reason.is_empty());
    }

    #[test]
    fn known_remote_destination_shows_progress_and_failure_ends_the_teleport() {
        let (mut world, handle) = teleport_fixture();
        world.begin_teleport(true);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        assert!(world.teleporting && world.tp_show_progress);
        world.apply(NetEvent::TeleportFinished {
            handle: handle + (256_u64 << 32),
            flying: false,
        });
        assert_eq!(world.ui_sounds.iter().filter(|s| **s == UiSound::TeleportOut).count(), 1);
        world.apply(NetEvent::viewer_teleport_failed(aurora_i18n::tr!(
            "world-mod-destination-unavailable"
        )));
        assert!(!world.teleporting && world.tp_failed);
        // The screen remains eligible for its failure fade-out.
        assert!(world.tp_show_progress);
        world.ui_sounds.clear();
        world.begin_teleport(false);
        assert!(!world.tp_failed && !world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
    }

    #[test]
    fn finish_in_the_current_region_does_not_show_progress() {
        let (mut world, handle) = teleport_fixture();
        world.begin_teleport(false);
        world.apply(NetEvent::TeleportFinished { handle, flying: false });
        assert!(world.teleporting && !world.tp_show_progress);
        assert!(!world.ui_sounds.contains(&UiSound::TeleportOut));
    }

    /// FSShowBackSLURL: a teleport through TeleportFinish says, on its
    /// arrival, the SLURL of the place left; a local teleport, a failed one
    /// or the setting off say nothing. Under RLVa `@showloc` the place left,
    /// still connected, is "(Hidden region)" (LLSLURL::getSLURLString in
    /// process_agent_movement_complete, llviewermessage.cpp).
    #[test]
    fn a_teleport_to_another_region_says_where_it_came_from() {
        fn back_lines(world: &World) -> Vec<String> {
            world
                .chat
                .iter()
                .filter(|l| l.text.contains("/Demo%20Start/40/50/30"))
                .map(|l| l.text.clone())
                .collect()
        }
        fn hop(world: &mut World, from: RegionHandle, fail: bool) -> RegionHandle {
            let to = from + (256_u64 << 32);
            world.begin_teleport(true);
            world.apply(NetEvent::TeleportStarted { flags: 0 });
            world.apply(NetEvent::TeleportFinished { handle: to, flying: false });
            if fail {
                world.apply(NetEvent::viewer_teleport_failed("no"));
                return from;
            }
            world.apply(NetEvent::MainRegionChanged { handle: to });
            world.apply(NetEvent::AgentMovementComplete {
                handle: to,
                position: Vec3::new(10.0, 10.0, 20.0),
                look_at: Vec3::X,
            });
            to
        }
        let (mut world, handle) = teleport_fixture();
        world.regions.get_mut(&handle).expect("region").name = "Demo Start".into();
        hop(&mut world, handle, false);
        let lines = back_lines(&world);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("http://maps.secondlife.com/secondlife/Demo%20Start/40/50/30"),
            "{lines:?}"
        );

        let (mut world, handle) = teleport_fixture();
        world.regions.get_mut(&handle).expect("region").name = "Demo Start".into();
        // the failed teleport's SLURL is not said by the next arrival
        hop(&mut world, handle, true);
        world.begin_teleport(false);
        world.apply(NetEvent::TeleportLocal { flying: false });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(40.0, 50.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(back_lines(&world).is_empty(), "local or failed teleport");

        world.show_back_slurl = false;
        hop(&mut world, handle, false);
        assert!(back_lines(&world).is_empty(), "setting off");

        let (mut world, handle) = teleport_fixture();
        world.regions.get_mut(&handle).expect("region").name = "Demo Start".into();
        world.rlva.configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Controller".to_owned(),
            source_id: Uuid::from_u128(2),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: "@showloc=n".to_owned(),
        }));
        assert!(world.rlva.has("showloc"));
        hop(&mut world, handle, false);
        assert!(back_lines(&world).is_empty(), "@showloc");
        let hidden = format!("http://maps.secondlife.com/secondlife/{}", aurora_i18n::tr!("rlva-hidden-region"));
        let said: Vec<&str> = world.chat.iter().map(|l| l.text.as_str()).filter(|t| t.contains(&hidden)).collect();
        assert_eq!(said.len(), 1, "the place left, hidden: {said:?}");
    }

    #[test]
    fn remote_teleport_applies_both_flight_states_and_the_explicit_arrival_preference() {
        for previous in [false, true] {
            for flying in [false, true] {
                for preference in [false, true] {
                    let (mut world, handle) = teleport_fixture();
                    world.agent.flying = previous;
                    world.fly_after_teleport = preference;
                    world.begin_teleport(true);
                    world.apply(NetEvent::TeleportFinished { handle, flying });
                    world.apply(NetEvent::AgentMovementComplete {
                        handle,
                        position: Vec3::new(60.0, 70.0, 30.0),
                        look_at: Vec3::X,
                    });
                    assert_eq!(world.agent.flying, flying || preference);
                    let flags = world.agent.control_flags(&crate::agent::MoveInput::default(), false);
                    assert_eq!(flags & aurora_net::control::FLY != 0, flying || preference);
                }
            }
        }
    }

    #[test]
    fn full_and_terse_updates_keep_server_velocity_and_acceleration() {
        let (mut world, mut update, handle) = fixture();
        update.position = Vec3::new(40.0, 50.0, 1000.0);
        update.velocity = Vec3::new(3.2, 0.0, -1.0);
        update.acceleration = Vec3::new(0.0, 0.0, -9.8);
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![update.clone()],
        });
        assert_eq!(world.agent.velocity, update.velocity);
        assert_eq!(world.agent.predicted_position(), update.position);
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("avatar exists");
        assert_eq!(world.objects.get(idx).expect("avatar exists").acceleration, update.acceleration);
        let terse = TerseUpdate {
            local_id: update.local_id,
            state: 0,
            is_avatar: true,
            foot_plane: None,
            position: update.position + Vec3::X,
            velocity: Vec3::Y * 5.0,
            acceleration: Vec3::Z,
            rotation: glam::Quat::IDENTITY,
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        };
        world.apply(NetEvent::TerseUpdates {
            handle,
            updates: vec![terse.clone()],
        });
        assert_eq!(world.agent.velocity, terse.velocity);
        assert_eq!(world.agent.predicted_position(), terse.position);
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::splat(100.0),
            look_at: Vec3::X,
        });
        assert_eq!(world.agent.velocity, Vec3::ZERO);
        assert_eq!(world.agent.predicted_position(), Vec3::splat(100.0));
    }

    #[test]
    fn arrival_draws_in_main_region_coordinates_even_with_an_old_avatar_object() {
        let (mut world, update, handle) = fixture();
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![update],
        });
        let neighbor = handle + (256_u64 << 32);
        let arrival = Vec3::new(4.0, 100.0, 30.0);
        world.apply(NetEvent::AgentMovementComplete {
            handle: neighbor,
            position: arrival,
            look_at: Vec3::X,
        });
        let idx = world.objects.index_of_uuid(&world.agent_id).expect("avatar exists");
        let (position, _, _) = crate::scene::Scene::object_transform(&world, idx, Instant::now(), 0).expect("avatar transform");
        assert_eq!(position, arrival);
    }

    #[test]
    fn prediction_clamps_to_terrain_plus_half_avatar_height() {
        let (mut world, mut update, handle) = fixture();
        update.scale.z = 2.0;
        update.position = Vec3::new(40.0, 50.0, 10.0);
        update.velocity = -Vec3::Z;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![update],
        });
        world.movement_complete = true;
        world.regions.get_mut(&handle).expect("main region").heightmap.heights.fill(20.0);
        world.predict_agent(1.0, 0.0);
        assert_eq!(world.agent.predicted_position().z, 21.0);
    }

    #[test]
    fn prediction_stops_at_unknown_region_but_can_enter_known_neighbor() {
        let (mut world, _, handle) = fixture();
        let start = Vec3::new(255.0, 100.0, 30.0);
        let end = Vec3::new(258.0, 100.0, 30.0);
        let clipped = world.clip_to_visible_regions(start, end);
        assert!(clipped.x < 256.0 && clipped.x > 255.9);
        assert_eq!(clipped.y, end.y);
        assert_eq!(clipped.z, end.z);
        let neighbor = handle + (256_u64 << 32);
        world.ensure_region(neighbor, (256, 256));
        assert_eq!(world.clip_to_visible_regions(start, end), end);
    }

    /// Past the last region, the height stops at the grid's own limit.
    #[test]
    fn the_clip_at_the_last_region_keeps_the_height_the_grid_allows() {
        let (mut world, _, _) = fixture();
        let start = Vec3::new(255.0, 100.0, 6000.0);
        let end = Vec3::new(258.0, 100.0, 6000.0);
        assert!((world.clip_to_visible_regions(start, end).z - 4096.0).abs() < 0.01);
        world.home_grid = Some("example.invalid:8002".into());
        assert_eq!(world.clip_to_visible_regions(start, end).z, 6000.0);
        let (from, above) = (Vec3::new(255.0, 100.0, 12_000.0), Vec3::new(258.0, 100.0, 12_000.0));
        assert!((world.clip_to_visible_regions(from, above).z - 10_000.0).abs() < 0.01);
    }

    /// LLHUDEffectResetSkeleton::update: only an avatar resetting itself.
    #[test]
    fn a_skeleton_reset_is_followed_only_for_an_avatar_resetting_itself() {
        let (mut world, _, _) = fixture();
        for ev in crate::demo::events() {
            if matches!(ev, NetEvent::ObjectUpdates { .. }) {
                world.apply(ev);
            }
        }
        let (me, loup, nova) = (world.agent_id, crate::demo::DEMO_LOUP, crate::demo::DEMO_NOVA);
        assert!(world.objects.index_of_uuid(&loup).is_some(), "the demo avatar is there");
        let reset = |source, target| NetEvent::ResetSkeleton {
            source,
            target,
            animations: true,
        };
        world.apply(reset(loup, loup));
        assert_eq!(world.skeleton_resets, vec![(loup, true)]);
        world.skeleton_resets.clear();
        // someone else's skeleton, our own echo, an unknown sender: ignored
        world.apply(reset(loup, nova));
        world.apply(reset(me, me));
        world.apply(reset(Uuid::from_u128(99), Uuid::from_u128(99)));
        assert!(world.skeleton_resets.is_empty());
    }

    #[test]
    fn own_ground_sit_animation_means_sitting() {
        let (mut world, _, _) = fixture();
        let me = world.agent_id;
        let sit = |avatar, anim| NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: vec![(anim, 1)],
        };
        world.apply(sit(crate::demo::DEMO_LOUP, body::ANIM_SIT_GROUND_CONSTRAINED));
        assert!(!world.agent.is_sitting());
        world.apply(sit(me, body::ANIM_SIT_GROUND_CONSTRAINED));
        assert!(world.agent.is_sitting() && !world.agent.seated);
        world.apply(sit(me, crate::demo::IDLE_ANIM));
        assert!(!world.agent.is_sitting());
    }

    /// IM_TYPING_START / STOP from a resident: "is typing" in their
    /// conversation, neither a line nor a conversation opened.
    #[test]
    fn typing_notices_mark_the_resident_typing_without_a_line() {
        let (mut world, _, _) = fixture();
        let from = Uuid::from_u128(77);
        let notice = |world: &World, dialog| {
            NetEvent::InstantMessage(aurora_net::InstantMessage {
                from_agent_id: from,
                from_name: "Typer Resident".into(),
                to_agent_id: world.agent_id,
                dialog,
                session_id: Uuid::from_u128(world.agent_id.as_u128() ^ from.as_u128()),
                message: "typing".into(),
                offline: false,
                from_group: false,
                binary_bucket: vec![0],
                timestamp: 0,
            })
        };
        world.apply(notice(&world, IM_TYPING_START));
        assert!(world.social.is_typing(&from));
        assert!(!world.social.has_session(&from), "no conversation opened");
        assert!(world.im_messages.is_empty(), "no message");
        world.apply(notice(&world, IM_TYPING_STOP));
        assert!(!world.social.is_typing(&from));
    }

    /// UISndChatMention: a private message that mentions us is marked for
    /// the mention's sound, one that mentions someone else is not; a health
    /// change is handed to the app for UISndHealthReduction*.
    #[test]
    fn mentions_and_health_reach_the_interface_sounds() {
        let (mut world, _, _) = fixture();
        let from = Uuid::from_u128(78);
        let other = Uuid::from_u128(79);
        let im = |world: &World, message: String| {
            NetEvent::InstantMessage(aurora_net::InstantMessage {
                from_agent_id: from,
                from_name: "Mentioner Resident".into(),
                to_agent_id: world.agent_id,
                dialog: 0,
                session_id: Uuid::from_u128(world.agent_id.as_u128() ^ from.as_u128()),
                message,
                offline: false,
                from_group: false,
                binary_bucket: vec![0],
                timestamp: 0,
            })
        };
        let me = world.agent_id;
        world.apply(im(&world, format!("hi secondlife:///app/agent/{me}/mention !")));
        world.apply(im(&world, format!("ask secondlife:///app/agent/{other}/mention")));
        let mentions: Vec<bool> = std::mem::take(&mut world.im_messages).iter().map(|m| m.mention).collect();
        assert_eq!(mentions, [true, false]);
        world.apply(NetEvent::Health(80.0));
        assert_eq!(std::mem::take(&mut world.health_changes), [(100.0, 80.0)]);
    }

    /// FSOpenIMContainerOnOfflineMessage: a message kept while we were
    /// offline, a resident's or a group's, raises the flag the app opens
    /// the Conversations window on; a live one does not.
    #[test]
    fn offline_messages_raise_the_open_conversations_flag() {
        let (mut world, _, _) = fixture();
        let from = Uuid::from_u128(78);
        let im = |world: &World, offline| {
            NetEvent::InstantMessage(aurora_net::InstantMessage {
                from_agent_id: from,
                from_name: "Writer Resident".into(),
                to_agent_id: world.agent_id,
                dialog: 0,
                session_id: Uuid::from_u128(world.agent_id.as_u128() ^ from.as_u128()),
                message: "hello".into(),
                offline,
                from_group: false,
                binary_bucket: vec![0],
                timestamp: 0,
            })
        };
        world.apply(im(&world, false));
        assert!(!world.social.offline_ims, "a live message");
        world.apply(im(&world, true));
        assert!(world.social.offline_ims, "kept while we were offline");
        world.social.offline_ims = false;
        world.apply(NetEvent::SessionInvite(aurora_net::SessionInvite {
            session: Uuid::from_u128(0x6E00_0077),
            from,
            from_name: "Writer Resident".into(),
            message: "for the group".into(),
            session_name: "A Group".into(),
            offline: true,
            timestamp: 0,
        }));
        assert!(world.social.offline_ims, "a group's offline message");
    }

    fn inventory_offer(world: &World, dialog: u8, bucket: Vec<u8>) -> NetEvent {
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: Uuid::from_u128(77),
            from_name: "Giver Resident".into(),
            to_agent_id: world.agent_id,
            dialog,
            session_id: Uuid::new_v4(),
            message: "Alpha".into(),
            offline: false,
            from_group: false,
            binary_bucket: bucket,
            timestamp: 0,
        })
    }

    fn agent_bucket(asset_type: u8, object: Uuid) -> Vec<u8> {
        let mut bucket = vec![asset_type];
        bucket.extend_from_slice(object.as_bytes());
        bucket
    }

    #[test]
    fn resident_offer_is_fetched_on_arrival_and_trashed_when_refused() {
        use aurora_net::NetCommand;
        use aurora_net::inventory::operations::Operation;
        use notifications::{Response, im};
        let (mut world, _, _) = fixture();
        let me = world.agent_id;
        inventory::demo::seed(&mut world.inventory, me);
        let trash = inventory::actions::system(&world.inventory, 14).expect("Trash");
        let item = Uuid::from_u128(0xFEED);

        world.apply(inventory_offer(&world, im::INVENTORY_OFFERED, agent_bucket(5, item)));
        assert!(
            world
                .take_social_commands()
                .iter()
                .any(|c| matches!(c, NetCommand::FetchItems { items, owner } if items[..] == [item] && *owner == me))
        );
        let id = world.notifications.list.last().expect("offer").id;
        let (cmds, _) = world.respond_notification(id, Response::Accept);
        assert!(matches!(
            &cmds[..],
            [NetCommand::SendImDialog {
                dialog: im::INVENTORY_ACCEPTED,
                ..
            }]
        ));
        assert!(world.take_inventory_edits().is_empty());

        // refused before the fetch answered: the move does not need the item
        world.apply(inventory_offer(&world, im::INVENTORY_OFFERED, agent_bucket(5, item)));
        let id = world.notifications.list.last().expect("offer").id;
        let (cmds, _) = world.respond_notification(id, Response::Decline);
        assert!(matches!(
            &cmds[..],
            [NetCommand::SendImDialog {
                dialog: im::INVENTORY_DECLINED,
                ..
            }]
        ));
        let edits = world.take_inventory_edits();
        let [edit] = &edits[..] else {
            panic!("one move to the Trash, got {}", edits.len());
        };
        assert!(matches!(&edit.operations[..],
            [Operation::Patch { id, folder: false, body }] if *id == item && body["parent_id"].as_uuid() == trash));
        assert!(edit.refresh.contains(&trash));
    }

    #[test]
    fn folder_offer_reloads_the_root_and_object_offers_wait_for_the_server() {
        use aurora_net::NetCommand;
        use notifications::{Response, im};
        let (mut world, _, _) = fixture();
        let me = world.agent_id;
        inventory::demo::seed(&mut world.inventory, me);
        let root = world.inventory.root;
        let folder = Uuid::from_u128(0xF01D);

        world.apply(inventory_offer(
            &world,
            im::INVENTORY_OFFERED,
            agent_bucket(notifications::AT_CATEGORY as u8, folder),
        ));
        assert!(
            world
                .take_social_commands()
                .iter()
                .any(|c| matches!(c, NetCommand::FetchInventory { folders, library: false, .. } if folders[..] == [root]))
        );
        // closing the notification keeps the folder: accepted, nothing moved
        let id = world.notifications.list.last().expect("offer").id;
        let (cmds, _) = world.respond_notification(id, Response::Dismiss);
        assert!(
            matches!(&cmds[..], [NetCommand::SendImDialog { dialog: im::INVENTORY_ACCEPTED, bucket, .. }] if bucket[..] == root.as_bytes()[..])
        );
        assert!(world.take_inventory_edits().is_empty());
        world.apply(inventory_offer(
            &world,
            im::INVENTORY_OFFERED,
            agent_bucket(notifications::AT_CATEGORY as u8, folder),
        ));
        let id = world.notifications.list.last().expect("offer").id;
        world.respond_notification(id, Response::Decline);
        assert!(matches!(&world.take_inventory_edits()[..],
            [edit] if matches!(&edit.operations[..], [aurora_net::inventory::operations::Operation::Patch { id, folder: true, .. }] if *id == folder)));

        // an object's offer only names the type: nothing exists before it is accepted
        world.take_social_commands();
        world.apply(inventory_offer(&world, im::TASK_INVENTORY_OFFERED, vec![6]));
        assert!(
            !world
                .take_social_commands()
                .iter()
                .any(|c| matches!(c, NetCommand::FetchItems { .. } | NetCommand::FetchInventory { .. }))
        );
        let id = world.notifications.list.last().expect("offer").id;
        assert!(world.notifications.list.last().is_some_and(|n| n.close_declines()));
        let (cmds, _) = world.respond_notification(id, Response::Dismiss);
        assert!(matches!(
            &cmds[..],
            [NetCommand::SendImDialog {
                dialog: im::TASK_INVENTORY_DECLINED,
                ..
            }]
        ));
        assert!(world.take_inventory_edits().is_empty());
    }

    /// An experience's question: from region 77, for teleport.
    fn experience_question(experience: Uuid, questions: i32) -> NetEvent {
        NetEvent::ScriptQuestion {
            task_id: Uuid::from_u128(0x7A5C),
            item_id: Uuid::from_u128(0x17E),
            object_name: "Club door".into(),
            owner_name: "Door Maker Resident".into(),
            questions,
            experience,
            region: 77,
        }
    }

    /// DayInjection::onParcelChange: entering a parcel asks about the
    /// experiences that pushed an environment, and those it refuses lose it.
    #[test]
    fn a_parcel_that_refuses_an_experience_ends_its_environment() {
        let (mut world, _, handle) = fixture();
        let (kept, refused) = (Uuid::from_u128(0xE1), Uuid::from_u128(0xE2));
        let enter = |world: &mut World, handle, local_id| {
            world.apply(NetEvent::AgentParcel(Arc::new(aurora_net::ParcelInfo {
                local_id,
                ..Default::default()
            })));
            world.apply(NetEvent::AgentParcelChanged { handle, local_id });
            world.experiences.take_commands()
        };
        world.experiences.take_commands();
        assert!(enter(&mut world, handle, 1).is_empty(), "nothing pushed, nothing to ask");
        let push = |world: &mut World, experience, key: &str| {
            let mut sky = aurora_llsd::Llsd::new_map();
            sky.insert(key, 2.0);
            world.apply(NetEvent::ExperienceEnvironment {
                experience,
                message: aurora_llsd::llsd_map! {
                    "action" => "PushPartialEnvironment",
                    "action_data" => aurora_llsd::llsd_map! { "settings" => aurora_llsd::llsd_map! { "sky" => sky } },
                },
            });
        };
        push(&mut world, kept, "gamma");
        push(&mut world, refused, "star_brightness");
        // a full environment still waiting for its asset is asked about too
        let waiting = Uuid::from_u128(0xE3);
        world.apply(NetEvent::ExperienceEnvironment {
            experience: waiting,
            message: aurora_llsd::llsd_map! {
                "action" => "PushFullEnvironment",
                "action_data" => aurora_llsd::llsd_map! { "asset_id" => Uuid::from_u128(0xA5) },
            },
        });
        assert!(enter(&mut world, handle + 1, 2).is_empty(), "another region's parcel");
        assert!(matches!(
            &enter(&mut world, handle, 2)[..],
            [aurora_net::NetCommand::ExperienceQuery { handle: h, parcel: 2, experiences }]
                if *h == handle && experiences == &[kept, refused, waiting]
        ));
        // the same parcel sent again (its settings changed) asks again
        assert_eq!(enter(&mut world, handle, 2).len(), 1);
        let answer = |world: &mut World, handle, parcel| {
            world.apply(NetEvent::ExperiencesRefused {
                handle,
                parcel,
                experiences: vec![refused, waiting],
            });
        };
        // late answers: the parcel left, or the same local id elsewhere
        answer(&mut world, handle, 1);
        answer(&mut world, handle + 1, 2);
        assert_eq!(world.eep.pushing_experiences(), vec![kept, refused, waiting]);
        answer(&mut world, handle, 2);
        assert_eq!(world.eep.pushing_experiences(), vec![kept]);
    }

    #[test]
    fn an_experience_question_waits_for_its_details_and_is_answered_to_its_region() {
        let (mut world, _, _) = fixture();
        let xp = Uuid::from_u128(0xE0E0);
        let count = world.notifications.list.len();
        world.apply(experience_question(xp, 1 << 12));
        // nothing shown before the details: LLExperienceCache::get first
        assert_eq!(world.notifications.list.len(), count);
        assert!(matches!(&world.experiences.take_commands()[..], [aurora_net::NetCommand::ExperienceInfo(ids)] if ids == &vec![xp]));
        world.apply(NetEvent::ExperienceInfo(vec![aurora_net::experience::ExperienceDetails {
            id: xp,
            name: "Club Teleport".into(),
            properties: aurora_net::experience::PROPERTY_GRID,
            ..Default::default()
        }]));
        let n = world.notifications.list.last().expect("question shown");
        assert!(n.body.contains("Club Teleport") && n.body.contains("Club door"));
        assert!(n.body.contains("Door Maker") && !n.body.contains("Resident"));
        assert!(n.body.contains(aurora_i18n::tr!("world-experiences-grid-scope")));
        assert!(matches!(&n.data, notifications::Data::Permissions { experience: Some(p), .. } if p.id == xp));
        let id = n.id;
        // the profile link keeps the question
        assert!(
            world
                .respond_notification(id, notifications::Response::OpenExperience(xp))
                .0
                .is_empty()
        );
        assert_eq!(world.experiences.profile, Some(xp));
        assert!(world.notifications.list.iter().any(|n| n.id == id));
        let (cmds, _) = world.respond_notification(id, notifications::Response::Accept);
        assert!(matches!(
            &cmds[..],
            [aurora_net::NetCommand::ScriptAnswer {
                questions: 4096,
                region: 77,
                ..
            }]
        ));
        assert_eq!(
            world.experiences.permissions.get(&xp),
            Some(&aurora_net::experience::ExperiencePermission::Allowed)
        );
    }

    #[test]
    fn closing_an_experience_question_keeps_its_permission_unchanged() {
        let (mut world, _, _) = fixture();
        let xp = Uuid::from_u128(0xE2E2);
        world.apply(NetEvent::ExperienceInfo(vec![aurora_net::experience::ExperienceDetails::unknown(
            xp,
        )]));
        world.apply(experience_question(xp, 1 << 12));
        let id = world.notifications.list.last().expect("experience question").id;
        world.experiences.take_commands();
        let lines = world.chat.len();
        let (cmds, url) = world.respond_notification(id, notifications::Response::Dismiss);
        assert!(cmds.is_empty() && url.is_none());
        assert_eq!(world.chat.len(), lines);
        assert!(!world.notifications.list.iter().any(|n| n.id == id));
        assert!(!world.experiences.permissions.contains_key(&xp));
        assert!(world.experiences.take_commands().is_empty() && world.experiences.profile.is_none());
    }

    #[test]
    fn blocking_an_experience_or_its_object_refuses_the_question() {
        let (mut world, _, _) = fixture();
        let xp = Uuid::from_u128(0xE1E1);
        world.apply(NetEvent::ExperienceInfo(vec![aurora_net::experience::ExperienceDetails::unknown(
            xp,
        )]));
        world.experiences.take_commands();
        world.apply(experience_question(xp, 1 << 12));
        let n = world.notifications.list.last().expect("question");
        // unknown details: still asked, land-scope, named by its id
        assert!(n.body.contains(&xp.to_string()) && n.body.contains(aurora_i18n::tr!("world-experiences-land-scope")));
        let (cmds, _) = world.respond_notification(n.id, notifications::Response::BlockExperience);
        assert!(matches!(
            &cmds[..],
            [aurora_net::NetCommand::ScriptAnswer {
                questions: 0,
                region: 77,
                ..
            }]
        ));
        assert!(world.experiences.take_commands().iter().any(|c| matches!(
            c,
            aurora_net::NetCommand::ExperiencePermission {
                experience,
                change: aurora_net::experience::ExperiencePermissionChange::Block
            } if *experience == xp
        )));
        // Block object: refused, the object blocked, its next question dropped
        world.apply(experience_question(xp, 1 << 12));
        let id = world.notifications.list.last().unwrap().id;
        let (cmds, _) = world.respond_notification(id, notifications::Response::Block);
        assert!(matches!(&cmds[..], [aurora_net::NetCommand::ScriptAnswer { questions: 0, .. }]));
        assert!(world.mutes.is_muted_id(&Uuid::from_u128(0x7A5C)));
        let count = world.notifications.list.len();
        world.apply(experience_question(xp, 1 << 12));
        assert_eq!(world.notifications.list.len(), count);
    }

    #[test]
    fn a_question_shows_without_a_click_from_an_unknown_object_of_another_region() {
        let (mut world, _, _) = fixture();
        let xp = Uuid::from_u128(0xE3E3);
        // nothing selected, the object never seen, a neighbouring region:
        // a collision, a sensor or the parcel's arrival script asks
        world.apply(NetEvent::ScriptQuestion {
            task_id: Uuid::from_u128(0x5EE),
            item_id: Uuid::from_u128(0x5EF),
            object_name: "Greeter".into(),
            owner_name: "Land Owner".into(),
            questions: 1 << 18,
            experience: xp,
            region: 0xABCD,
        });
        world.apply(NetEvent::ExperienceInfo(vec![aurora_net::experience::ExperienceDetails::unknown(
            xp,
        )]));
        let n = world.notifications.list.last().expect("shown");
        assert!(matches!(
            &n.data,
            notifications::Data::Permissions {
                region: 0xABCD,
                experience: Some(_),
                ..
            }
        ));
        let (cmds, _) = world.respond_notification(n.id, notifications::Response::Accept);
        assert!(matches!(&cmds[..], [aurora_net::NetCommand::ScriptAnswer { region: 0xABCD, .. }]));
    }

    #[test]
    fn a_caution_permission_keeps_the_ordinary_question_and_a_plain_one_has_no_experience() {
        let (mut world, _, _) = fixture();
        world.apply(experience_question(Uuid::from_u128(0xE2E2), 1 << 1 | 1 << 12));
        assert!(matches!(
            world.notifications.list.last().map(|n| &n.data),
            Some(notifications::Data::Permissions {
                experience: None,
                region: 77,
                ..
            })
        ));
        assert!(world.experiences.take_commands().is_empty());
        world.apply(experience_question(Uuid::nil(), 1 << 4));
        assert!(matches!(
            world.notifications.list.last().map(|n| &n.data),
            Some(notifications::Data::Permissions {
                experience: None,
                questions: 16,
                ..
            })
        ));
    }

    #[test]
    fn script_dialog_replies_keep_the_sender_without_resolving_the_hud_in_the_scene() {
        let (mut world, _, here) = fixture();
        let sender = ([127, 0, 0, 1], 13001).into();
        let object_id = Uuid::from_u128(0x4321);
        assert!(world.objects.index_of_uuid(&object_id).is_none());
        let labels = vec!["  Keep spaces  ".to_owned(), "❤️ Sélection".to_owned(), " ".to_owned()];
        for channel in [i32::MIN, -42, 0, 42, i32::MAX] {
            for index in 0..labels.len() {
                world.apply(NetEvent::ScriptDialog {
                    sender,
                    object_id,
                    object_name: "HUD".into(),
                    owner_name: "Example Resident".into(),
                    owner_id: Uuid::nil(),
                    message: "Choose".into(),
                    channel,
                    buttons: labels.clone(),
                });
                // The menu can outlive a region crossing. Object lookup,
                // parent/root transforms and HUD rendering never route it.
                world.main_region = Some(here + (256u64 << 32));
                let id = world.notifications.list.last().expect("dialog").id;
                let (commands, url) = world.respond_notification(id, notifications::Response::Button(index));
                assert!(url.is_none());
                assert!(matches!(commands.as_slice(), [aurora_net::NetCommand::ScriptDialogReply {
                    sender: Some(to), object_id: object, channel: ch, index: button, label,
                }] if *to == sender && *object == object_id && *ch == channel && *button == index as i32 && label == &labels[index]));
            }
        }
        world.apply(NetEvent::ScriptDialog {
            sender,
            object_id,
            object_name: "HUD".into(),
            owner_name: "Example Resident".into(),
            owner_id: Uuid::nil(),
            message: "Enter text".into(),
            channel: -42,
            buttons: vec!["!!llTextBox!!".into()],
        });
        let n = world.notifications.list.last_mut().expect("text box");
        n.text = "  ✓ Original text  ".into();
        let id = n.id;
        let (commands, _) = world.respond_notification(id, notifications::Response::SendText);
        assert!(matches!(commands.as_slice(), [aurora_net::NetCommand::ScriptDialogReply {
            sender: Some(to), object_id: object, channel: -42, index: 0, label,
        }] if *to == sender && *object == object_id && label == "  ✓ Original text  "));
    }

    #[test]
    fn dialog_reply_after_crossing_uses_the_current_sim_for_worn_and_sat_on_objects() {
        let sender = ([127, 0, 0, 1], 13001).into();
        let open = |world: &mut World, object_id: Uuid, text_box: bool| {
            world.apply(NetEvent::ScriptDialog {
                sender,
                object_id,
                object_name: "Scripted".into(),
                owner_name: "Example Resident".into(),
                owner_id: Uuid::nil(),
                message: if text_box { "Enter text" } else { "Choose" }.into(),
                channel: -77,
                buttons: if text_box {
                    vec!["!!llTextBox!!".into()]
                } else {
                    vec!["Yes".into(), "No".into()]
                },
            });
            // Menu can outlive a region crossing: main moves, object may travel.
            world.main_region = world.main_region.map(|h| h + (256u64 << 32));
            let id = world.notifications.list.last().expect("dialog").id;
            if text_box {
                world.notifications.list.last_mut().expect("text box").text = "typed".into();
                world.respond_notification(id, notifications::Response::SendText).0
            } else {
                world.respond_notification(id, notifications::Response::Button(1)).0
            }
        };
        let assert_cleared = |commands: &[aurora_net::NetCommand], object_id: Uuid, text_box: bool| {
            assert!(
                matches!(
                    commands,
                    [aurora_net::NetCommand::ScriptDialogReply {
                        sender: None,
                        object_id: id,
                        channel: -77,
                        index,
                        label,
                    }] if *id == object_id
                        && *index == if text_box { 0 } else { 1 }
                        && label == if text_box { "typed" } else { "No" }
                ),
                "travelling object {object_id} must clear sender: {commands:?}"
            );
        };
        let assert_kept = |commands: &[aurora_net::NetCommand], object_id: Uuid| {
            assert!(
                matches!(
                    commands,
                    [aurora_net::NetCommand::ScriptDialogReply {
                        sender: Some(to),
                        object_id: id,
                        ..
                    }] if *to == sender && *id == object_id
                ),
                "stationary object {object_id} must keep sender: {commands:?}"
            );
        };

        // Worn attachment: reply goes to the current simulator.
        let (mut world, me, handle) = fixture();
        let mut worn = me.clone();
        worn.full_id = Uuid::from_u128(0xA771);
        worn.local_id = 0xA771;
        worn.parent_id = me.local_id;
        worn.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me.clone(), worn.clone()],
        });
        assert_eq!(
            crate::ui::context::wearer(&world, world.objects.index_of_uuid(&worn.full_id).unwrap()),
            Some(world.agent_id)
        );
        assert_cleared(&open(&mut world, worn.full_id, false), worn.full_id, false);
        assert_cleared(&open(&mut world, worn.full_id, true), worn.full_id, true);

        // Sat-on vehicle: root and child prim both clear sender.
        let (mut world, _avatar, _handle, root, linked) = seated_fixture();
        assert_cleared(&open(&mut world, root, false), root, false);
        assert_cleared(&open(&mut world, linked, false), linked, false);
        assert_cleared(&open(&mut world, root, true), root, true);
        assert_cleared(&open(&mut world, linked, true), linked, true);

        // Stationary neighbour-region object: keep the original circuit.
        let (mut world, me, handle) = fixture();
        let mut prop = me.clone();
        prop.full_id = Uuid::from_u128(0x5701);
        prop.local_id = 0x5701;
        prop.parent_id = 0;
        prop.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![me, prop.clone()],
        });
        assert!(crate::ui::context::wearer(&world, world.objects.index_of_uuid(&prop.full_id).unwrap()).is_none());
        assert_kept(&open(&mut world, prop.full_id, false), prop.full_id);
        assert_kept(&open(&mut world, prop.full_id, true), prop.full_id);

        // Unknown object (not in the scene): keep sender, as before.
        let (mut world, _, _) = fixture();
        let missing = Uuid::from_u128(0x4321);
        assert!(world.objects.index_of_uuid(&missing).is_none());
        assert_kept(&open(&mut world, missing, false), missing);
        assert_kept(&open(&mut world, missing, true), missing);
    }

    #[test]
    fn script_menu_ignore_sends_no_reply_and_block_suppresses_future_menus() {
        let (mut world, _, _) = fixture();
        let object_id = Uuid::from_u128(0x4321);
        let menu = || NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id,
            object_name: aurora_i18n::tr!("world-mod-test-menu").into(),
            owner_name: aurora_i18n::tr!("world-mod-test-seller").into(),
            owner_id: Uuid::nil(),
            message: aurora_i18n::tr!("world-mod-choose").into(),
            channel: -42,
            buttons: vec![aurora_i18n::tr!("common-yes").into(), aurora_i18n::tr!("common-no").into()],
        };
        world.apply(menu());
        let id = world.notifications.list.last().unwrap().id;
        assert!(world.respond_notification(id, notifications::Response::Dismiss).0.is_empty());
        assert!(world.notifications.list.iter().all(|n| n.id != id));
        assert!(!world.mutes.is_muted_id(&object_id));
        world.apply(menu());
        let id = world.notifications.list.last().unwrap().id;
        assert!(world.respond_notification(id, notifications::Response::Block).0.is_empty());
        assert!(world.mutes.is_muted_id(&object_id));
        assert!(world.notifications.list.iter().all(|n| n.id != id));
        let count = world.notifications.list.len();
        world.apply(menu());
        assert_eq!(world.notifications.list.len(), count);
    }

    /// Our avatar wearing a prim in the demo region, and a second region.
    fn worn_fixture() -> (
        World,
        aurora_net::objects::ObjectUpdate,
        aurora_net::objects::ObjectUpdate,
        RegionHandle,
        RegionHandle,
    ) {
        let (mut world, avatar, here) = fixture();
        let mut worn = avatar.clone();
        worn.local_id = avatar.local_id + 1;
        worn.full_id = Uuid::from_u128(0xBEEF);
        worn.parent_id = avatar.local_id;
        worn.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        worn.state = 0x20;
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![avatar.clone(), worn.clone()],
        });
        let there = here + (256u64 << 32);
        world.ensure_region(there, (256, 256));
        (world, avatar, worn, here, there)
    }

    /// ScriptDialogLimitations by where the object is
    /// (LLScriptFloaterManager::onAddNotification): a worn prim keeps one
    /// dialog per channel under "for attachments", an object in world one
    /// in all; "for HUDs" limits a body attachment per object, a HUD per
    /// channel; a change of the limit closes every prompt.
    #[test]
    fn script_dialog_limit_tells_worn_objects_and_closes_on_change() {
        use script_dialog_limit::Limit;
        let (mut world, _, worn, here, _) = worn_fixture();
        let mut hud = worn.clone();
        hud.local_id = worn.local_id + 1;
        hud.full_id = Uuid::from_u128(0xBEEF1);
        // attachment point 31, nibbles swapped (LLViewerObject's state)
        hud.state = 0xF1;
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![hud.clone()],
        });
        let in_world = Uuid::from_u128(0x4321);
        let dialog = |object_id, channel| NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id,
            object_name: "Menu".into(),
            owner_name: "Owner".into(),
            owner_id: Uuid::nil(),
            message: "Choose".into(),
            channel,
            buttons: vec!["OK".into()],
        };
        let open = |world: &World, of: Uuid| {
            world
                .notifications
                .list
                .iter()
                .filter(|n| matches!(n.data, notifications::Data::Dialog { object, .. } if object == of))
                .count()
        };
        world.set_script_dialog_limit(Limit::PerChannelForAttachments);
        for object in [worn.full_id, hud.full_id, in_world] {
            world.apply(dialog(object, 1));
            world.apply(dialog(object, 2));
            world.apply(dialog(object, 2));
        }
        assert_eq!(open(&world, worn.full_id), 2);
        assert_eq!(open(&world, hud.full_id), 2);
        assert_eq!(open(&world, in_world), 1);
        world.set_script_dialog_limit(Limit::PerChannelForHuds);
        assert!(
            world
                .notifications
                .list
                .iter()
                .all(|n| !matches!(n.data, notifications::Data::Dialog { .. }))
        );
        for object in [worn.full_id, hud.full_id] {
            world.apply(dialog(object, 1));
            world.apply(dialog(object, 2));
        }
        assert_eq!(open(&world, worn.full_id), 1);
        assert_eq!(open(&world, hud.full_id), 2);
        // the same value again closes nothing
        world.set_script_dialog_limit(Limit::PerChannelForHuds);
        assert_eq!(open(&world, hud.full_id), 2);
        world.set_script_dialog_limit(Limit::UnlimitedForHuds);
        for _ in 0..3 {
            world.apply(dialog(hud.full_id, 1));
            world.apply(dialog(worn.full_id, 1));
        }
        assert_eq!(open(&world, hud.full_id), 3);
        assert_eq!(open(&world, worn.full_id), 1);
        // an llTextBox is a script dialog too: one per channel replaces it
        world.set_script_dialog_limit(Limit::PerChannel);
        let mut text_box = dialog(in_world, 7);
        if let NetEvent::ScriptDialog { buttons, .. } = &mut text_box {
            *buttons = vec!["!!llTextBox!!".into()];
        }
        world.apply(text_box);
        world.apply(dialog(in_world, 8));
        world.apply(dialog(in_world, 7));
        assert!(
            world
                .notifications
                .list
                .iter()
                .all(|n| !matches!(n.data, notifications::Data::TextBox { .. }))
        );
        assert_eq!(open(&world, in_world), 2);
    }

    /// Another viewer's typing notices make the avatar type, without its
    /// typing animation (PlayTypingAnim off), until its stop, its line or
    /// its leaving (process_chat_from_simulator); ours echoed back and an
    /// avatar not built yet are skipped.
    #[test]
    fn typing_notices_make_an_avatar_type_without_its_animation() {
        let (mut world, avatar, here) = fixture();
        let mut other = avatar.clone();
        other.local_id = 950;
        other.full_id = Uuid::from_u128(0xD00D);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![avatar.clone(), other.clone()],
        });
        let notice = |avatar, typing| NetEvent::NearbyTyping { avatar, typing };
        let id = other.full_id;
        world.apply(notice(Uuid::from_u128(0xFEED), true));
        assert!(!world.is_typing_nearby(&Uuid::from_u128(0xFEED)), "not built yet");
        world.apply(notice(world.agent_id, true));
        assert!(!world.is_typing_nearby(&world.agent_id), "our own echo");
        world.apply(notice(id, true));
        assert!(world.is_typing_nearby(&id));
        world.apply(notice(id, false));
        assert!(!world.is_typing_nearby(&id));
        // the line said ends it
        world.apply(notice(id, true));
        world.apply(NetEvent::Chat(ChatMessage {
            from_name: "Other".into(),
            source_id: id,
            owner_id: id,
            source_type: ChatSourceType::Agent,
            chat_type: ChatType::Normal,
            region: None,
            position: Vec3::new(10.0, 10.0, 20.0),
            message: "hello".into(),
        }));
        assert!(!world.is_typing_nearby(&id));
        // gone with the avatar, not back with it
        world.apply(notice(id, true));
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![other.local_id],
        });
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![other],
        });
        assert!(!world.is_typing_nearby(&id));
    }

    /// An object heard while its owner wears it (a renamer, a gag) is
    /// remembered with that owner, for their picture; a rezzed one, or one
    /// worn by someone else than its owner, is not.
    #[test]
    fn only_objects_worn_by_their_owner_speak_with_the_owners_picture() {
        let (mut world, avatar, worn, here, _) = worn_fixture();
        let me = world.agent_id;
        let mut rezzed = worn.clone();
        rezzed.local_id = worn.local_id + 1;
        rezzed.full_id = Uuid::from_u128(0xF00D);
        rezzed.parent_id = 0;
        rezzed.state = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![avatar, worn.clone(), rezzed.clone()],
        });
        let said = |source, owner| {
            NetEvent::Chat(ChatMessage {
                from_name: "Jane Doe".into(),
                source_id: source,
                owner_id: owner,
                source_type: ChatSourceType::Object,
                chat_type: ChatType::Normal,
                region: Some(here),
                position: Vec3::new(10.0, 10.0, 20.0),
                message: "hello".into(),
            })
        };
        world.apply(said(rezzed.full_id, me));
        world.apply(said(worn.full_id, Uuid::from_u128(0xD00D)));
        assert!(world.worn_speakers.is_empty(), "rezzed, or worn by another than its owner");
        world.apply(said(worn.full_id, me));
        assert_eq!(world.worn_speakers.get(&worn.full_id), Some(&me));
        assert_eq!(world.chat.len(), 3, "every line still shown");
    }

    /// A HUD is worn too (points 31 to 38): its root and the prims linked
    /// under it speak with our picture, by llSay as by llOwnerSay.
    #[test]
    fn a_hud_speaks_with_its_wearers_picture() {
        let (mut world, avatar, mut hud, here, _) = worn_fixture();
        let me = world.agent_id;
        hud.state = 0xF1; // attachment point 31 (HUD center 2), nibbles swapped
        let mut button = hud.clone();
        button.local_id = hud.local_id + 1;
        button.full_id = Uuid::from_u128(0xB077);
        button.parent_id = hud.local_id;
        button.state = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![avatar, hud.clone(), button.clone()],
        });
        let hud_index = world.objects.index_of_uuid(&hud.full_id).expect("hud");
        assert!(world.objects.worn_on_hud(hud_index), "the fixture is a HUD");
        let said = |source, chat_type| {
            NetEvent::Chat(ChatMessage {
                from_name: "My HUD".into(),
                source_id: source,
                owner_id: me,
                source_type: ChatSourceType::Object,
                chat_type,
                region: Some(here),
                position: Vec3::new(10.0, 10.0, 20.0),
                message: "ready".into(),
            })
        };
        world.apply(said(hud.full_id, ChatType::OwnerSay));
        world.apply(said(button.full_id, ChatType::Normal));
        assert_eq!(world.worn_speakers.get(&hud.full_id), Some(&me));
        assert_eq!(world.worn_speakers.get(&button.full_id), Some(&me));
    }

    /// Another avatar's HUD is never sent to us, so its owner's picture is a
    /// guess: a line said within 2 m of the owner's loaded avatar by an
    /// object we cannot see counts as worn. Farther away it stays a cube, and
    /// once the object loads rezzed in world its next line drops the guess.
    #[test]
    fn an_unseen_object_by_its_owner_speaks_with_the_owners_picture() {
        let (mut world, avatar, _, here, _) = worn_fixture();
        let mut other = avatar.clone();
        other.local_id = avatar.local_id + 100;
        other.full_id = Uuid::from_u128(0x0743);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![other.clone()],
        });
        let hud = Uuid::from_u128(0x40D);
        let far = Uuid::from_u128(0xFA2);
        let said = |source, offset: Vec3| {
            NetEvent::Chat(ChatMessage {
                from_name: "Their HUD".into(),
                source_id: source,
                owner_id: other.full_id,
                source_type: ChatSourceType::Object,
                chat_type: ChatType::Normal,
                region: Some(here),
                position: other.position + offset,
                message: "hi".into(),
            })
        };
        world.apply(said(hud, Vec3::new(0.0, 0.0, 1.5)));
        world.apply(said(far, Vec3::new(3.0, 0.0, 0.0)));
        assert_eq!(world.worn_speakers.get(&hud), Some(&other.full_id), "said at its owner");
        assert_eq!(world.worn_speakers.get(&far), None, "said 3 m away");

        // the guess was wrong: it loads as an object rezzed in world
        let mut rezzed = avatar.clone();
        rezzed.local_id = avatar.local_id + 101;
        rezzed.full_id = hud;
        rezzed.parent_id = 0;
        rezzed.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        rezzed.state = 0;
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![rezzed],
        });
        world.apply(said(hud, Vec3::new(0.0, 0.0, 1.5)));
        assert_eq!(world.worn_speakers.get(&hud), None, "rezzed, not worn");
    }

    #[test]
    fn our_avatar_and_what_it_wears_survive_a_teleport_to_another_region() {
        let (mut world, avatar, worn, here, there) = worn_fixture();
        let me = world.agent_id;
        let own = world.objects.index_of_uuid(&me).expect("avatar");
        let worn_idx = world.objects.index_of_uuid(&worn.full_id).expect("worn");
        world.apply(NetEvent::MainRegionChanged { handle: there });
        // the region left asks to remove both, then goes away
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![worn.local_id, avatar.local_id],
        });
        assert_eq!(world.objects.index_of_uuid(&me), Some(own));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
        world.apply(NetEvent::RegionRemoved { handle: here });
        assert_eq!(world.objects.index_of_uuid(&me), Some(own));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
        let key = world.objects.get(own).expect("avatar").key;
        assert_eq!((key.region, key.local_id), (there, objects::CARRIED_LOCAL_ID));
        // the destination sends them under its own ids: the same objects
        let mut avatar2 = avatar.clone();
        avatar2.local_id = 7001;
        let mut worn2 = worn.clone();
        worn2.local_id = 7002;
        worn2.parent_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![avatar2, worn2],
        });
        assert_eq!(world.objects.index_of_uuid(&me), Some(own));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
        let w = world.objects.get(worn_idx).expect("worn");
        assert_eq!(w.key.region, there);
        assert_eq!(world.objects.parent_of(w), Some(own));
        // nothing is left behind to remove
        let t = Instant::now();
        world.flush_arrival(t);
        world.flush_arrival(t + std::time::Duration::from_secs(60));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
    }

    /// TELEPORT_EXPIRY_PER_ATTACHMENT counts attached objects
    /// (getAttachmentCount), HUDs included, not their prims: two worn
    /// linksets of 50 prims and a HUD give up a stuck arrival after
    /// 15 + 3 x 3 s, not after minutes.
    #[test]
    fn the_arrival_waits_per_worn_object_not_per_prim() {
        let (mut world, _, worn, here, _) = worn_fixture();
        let mut objects = Vec::new();
        for n in 0..49 {
            objects.push(prim(&worn, worn.local_id + 100 + n, worn.local_id));
        }
        let mut second = worn.clone();
        second.local_id = worn.local_id + 1000;
        second.full_id = Uuid::from_u128(0xBEEF2);
        for n in 0..49 {
            objects.push(prim(&second, second.local_id + 1 + n, second.local_id));
        }
        let mut hud = worn.clone();
        hud.local_id = worn.local_id + 2000;
        hud.full_id = Uuid::from_u128(0xBEEF3);
        hud.state = 0xF1;
        objects.push(second);
        objects.push(hud);
        world.apply(NetEvent::ObjectUpdates { handle: here, objects });
        assert_eq!(world.own_attachment_count(), 3);
        world.arrived_once = true;
        world.begin_teleport(true);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        let t = Instant::now();
        let count = world.own_attachment_count();
        assert!(!world.arrival_overdue(t, count));
        assert!(!world.arrival_overdue(t + Duration::from_secs(24), count));
        assert!(world.arrival_overdue(t + Duration::from_secs(25), count));
    }

    /// A worn object with no item of ours (no AttachItemID): nothing can ask
    /// for it again, it goes once the region has had the time to send it.
    #[test]
    fn worn_object_the_destination_never_sends_is_removed() {
        let (mut world, avatar, worn, here, there) = worn_fixture();
        world.apply(NetEvent::MainRegionChanged { handle: there });
        world.apply(NetEvent::RegionRemoved { handle: here });
        let t = Instant::now();
        // not counted while our avatar itself has not come
        world.flush_arrival(t);
        world.flush_arrival(t + std::time::Duration::from_secs(30));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
        let mut avatar2 = avatar.clone();
        avatar2.local_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![avatar2],
        });
        world.flush_arrival(t + std::time::Duration::from_secs(31));
        world.flush_arrival(t + std::time::Duration::from_secs(44));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
        world.flush_arrival(t + std::time::Duration::from_secs(46));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_none());
        assert!(world.objects.index_of_uuid(&world.agent_id).is_some());
    }

    /// The item `linked_worn_fixture` wears from, linked in the Current Outfit.
    const LINKED_ITEM: u128 = 0x1771;

    /// `worn_fixture` with the worn object's item (AttachItemID) linked in
    /// a fetched Current Outfit folder.
    fn linked_worn_fixture() -> (
        World,
        aurora_net::objects::ObjectUpdate,
        aurora_net::objects::ObjectUpdate,
        RegionHandle,
        RegionHandle,
    ) {
        let (mut world, avatar, mut worn, here, there) = worn_fixture();
        let item = Uuid::from_u128(LINKED_ITEM);
        worn.name_values = format!("AttachItemID STRING RW SV {item}");
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![worn.clone()],
        });
        let (cof, link) = (Uuid::from_u128(0x11), Uuid::from_u128(0x1772));
        world.inventory.folders.insert(
            cof,
            inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: cof,
                    name: "Current Outfit".into(),
                    type_default: outfit::FT_CURRENT_OUTFIT,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: vec![link],
                state: inventory::FetchState::Fetched,
                library: false,
            },
        );
        world.inventory.items.insert(
            link,
            aurora_net::inventory::InvItem {
                id: link,
                parent: cof,
                asset_type: 24,
                inv_type: 17,
                asset_id: item,
                ..Default::default()
            },
        );
        world.inventory.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                asset_type: 6,
                inv_type: 17,
                name: "Mesh body".into(),
                ..Default::default()
            },
        );
        (world, avatar, worn, here, there)
    }

    /// A teleport from `here` to `there` whose region has sent our avatar
    /// (local id 7001) but not yet what it wears.
    fn arrive_without_attachments(world: &mut World, avatar: &aurora_net::objects::ObjectUpdate, here: RegionHandle, there: RegionHandle) {
        world.apply(NetEvent::MainRegionChanged { handle: there });
        world.apply(NetEvent::RegionRemoved { handle: here });
        let mut arrived = avatar.clone();
        arrived.local_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![arrived],
        });
    }

    /// The items `world` asked the region to wear again.
    fn asked_again(world: &World) -> Vec<(Uuid, u8, bool)> {
        world
            .outfit
            .commands
            .iter()
            .filter_map(|c| match c {
                aurora_net::NetCommand::RezAttachments(items) => Some(items),
                _ => None,
            })
            .flatten()
            .map(|a| (a.item_id, a.point, a.add))
            .collect()
    }

    /// Issue #3071: a busy region sends what we wear long after our avatar.
    /// LLViewerObject::setRegion takes it along and nothing drops it on a
    /// timer: it stays on, is asked again once on its point
    /// (LLAttachmentsMgr::refreshAttachments) and is the same object when
    /// the region sends it at last.
    #[test]
    fn worn_object_the_destination_sends_late_stays_worn_and_is_asked_again() {
        let (mut world, avatar, worn, here, there) = linked_worn_fixture();
        let worn_idx = world.objects.index_of_uuid(&worn.full_id).expect("worn");
        arrive_without_attachments(&mut world, &avatar, here, there);
        let t = Instant::now();
        world.flush_arrival(t);
        world.flush_arrival(t + Duration::from_secs(14));
        assert!(asked_again(&world).is_empty(), "asked before the region had the time");
        world.flush_arrival(t + Duration::from_secs(16));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx), "the outfit came off");
        assert_eq!(asked_again(&world), [(Uuid::from_u128(LINKED_ITEM), 2, true)]);
        world.outfit.commands.clear();
        world.flush_arrival(t + Duration::from_secs(60));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
        assert!(asked_again(&world).is_empty(), "asked twice");
        let mut sent = worn.clone();
        sent.local_id = 7002;
        sent.parent_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![sent],
        });
        let w = world.objects.get(worn_idx).expect("worn");
        assert_eq!((w.key.region, w.key.local_id), (there, 7002));
        world.flush_arrival(t + Duration::from_secs(61));
        assert_eq!(world.objects.index_of_uuid(&worn.full_id), Some(worn_idx));
    }

    #[test]
    fn worn_object_survives_incomplete_inventory_during_teleport() {
        let item = Uuid::from_u128(LINKED_ITEM);
        let cof = Uuid::from_u128(0x11);
        for waiting_for_folder in [true, false] {
            let (mut world, avatar, worn, here, there) = linked_worn_fixture();
            let original = world.inventory.items.remove(&item).expect("original");
            if waiting_for_folder {
                world.inventory.folders.get_mut(&cof).expect("COF").state = inventory::FetchState::Fetching;
                world.inventory.items.insert(item, original.clone());
            }
            arrive_without_attachments(&mut world, &avatar, here, there);
            let t = Instant::now();
            world.flush_arrival(t);
            world.flush_arrival(t + Duration::from_secs(16));
            assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
            assert!(asked_again(&world).is_empty());

            world.inventory.folders.get_mut(&cof).expect("COF").state = inventory::FetchState::Fetched;
            world.inventory.items.insert(item, original);
            world.flush_arrival(t + Duration::from_secs(18));
            assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
            assert_eq!(asked_again(&world), [(item, 2, true)]);
            world.flush_arrival(t + Duration::from_secs(20));
            assert_eq!(asked_again(&world), [(item, 2, true)]);
        }
    }

    /// The region rezzes the item again under a new object id (it had lost
    /// it): the copy left behind goes, the new one stays.
    #[test]
    fn worn_object_rezzed_again_replaces_the_copy_left_behind() {
        let (mut world, avatar, worn, here, there) = linked_worn_fixture();
        arrive_without_attachments(&mut world, &avatar, here, there);
        let t = Instant::now();
        world.flush_arrival(t);
        world.flush_arrival(t + Duration::from_secs(16));
        assert_eq!(asked_again(&world).len(), 1);
        let mut rezzed = worn.clone();
        rezzed.full_id = Uuid::from_u128(0xBEEF9);
        rezzed.local_id = 7003;
        rezzed.parent_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![rezzed],
        });
        world.flush_arrival(t + Duration::from_secs(18));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_none(), "two copies worn");
        assert!(world.objects.index_of_uuid(&Uuid::from_u128(0xBEEF9)).is_some());
        assert_eq!(world.worn_attachment_items().len(), 1);
    }

    /// Taken off on purpose during the trip, or no longer in the Current
    /// Outfit: nothing will send it again, it goes after the delay and is
    /// not worn again.
    #[test]
    fn worn_object_taken_off_on_the_way_is_removed_not_asked_again() {
        let item = Uuid::from_u128(LINKED_ITEM);
        let (mut world, avatar, worn, here, there) = linked_worn_fixture();
        world.note_outfit_command(&aurora_net::NetCommand::DetachAttachments(vec![item]));
        arrive_without_attachments(&mut world, &avatar, here, there);
        let t = Instant::now();
        world.flush_arrival(t);
        world.flush_arrival(t + Duration::from_secs(16));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_none());
        assert!(asked_again(&world).is_empty());

        let (mut world, avatar, worn, here, there) = linked_worn_fixture();
        world.inventory.items.remove(&Uuid::from_u128(0x1772));
        if let Some(cof) = world.inventory.folders.get_mut(&Uuid::from_u128(0x11)) {
            cof.items.clear();
        }
        arrive_without_attachments(&mut world, &avatar, here, there);
        world.flush_arrival(t);
        world.flush_arrival(t + Duration::from_secs(16));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_none());
        assert!(asked_again(&world).is_empty());

        // worn again since the detach: kept and asked again
        let (mut world, avatar, worn, here, there) = linked_worn_fixture();
        world.note_outfit_command(&aurora_net::NetCommand::DetachAttachments(vec![item]));
        let rez = outfit::attach_request(world.inventory.items.get(&item).expect("item"), world.agent_id);
        world.note_outfit_command(&aurora_net::NetCommand::RezAttachments(vec![rez]));
        arrive_without_attachments(&mut world, &avatar, here, there);
        world.flush_arrival(t);
        world.flush_arrival(t + Duration::from_secs(16));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
        assert_eq!(asked_again(&world).len(), 1);
    }

    #[test]
    fn blender_live_preview_survives_arrival_cleanup_while_stale_grid_attachments_are_removed() {
        let (mut world, avatar, worn, here, there) = worn_fixture();
        let parent = world
            .objects
            .get(world.objects.index_of_uuid(&world.agent_id).expect("our avatar"))
            .expect("avatar")
            .key;
        let mut preview = prim(&worn, 42, parent.local_id);
        preview.state = 1u8.rotate_left(4);
        let id = preview.full_id;
        world.objects.insert_preview_attachment(parent, preview);
        let now = Instant::now();
        world.flush_arrival(now);
        world.flush_arrival(now + std::time::Duration::from_secs(30));
        assert!(
            world.objects.index_of_uuid(&id).is_some(),
            "a preview is not a missing simulator attachment"
        );
        world.apply(NetEvent::MainRegionChanged { handle: there });
        world.apply(NetEvent::RegionRemoved { handle: here });
        let mut destination = avatar;
        destination.local_id = 7001;
        world.apply(NetEvent::ObjectUpdates {
            handle: there,
            objects: vec![destination],
        });
        world.flush_arrival(now + std::time::Duration::from_secs(31));
        world.flush_arrival(now + std::time::Duration::from_secs(47));
        assert!(
            world.objects.index_of_uuid(&worn.full_id).is_none(),
            "normal stale attachment cleanup remains active"
        );
        world.flush_arrival(now + std::time::Duration::from_secs(120));
        let preview = world
            .objects
            .get(world.objects.index_of_uuid(&id).expect("preview retained"))
            .expect("preview");
        assert_eq!(preview.parent_region, there);
        assert!(preview.is_client_preview());
    }

    /// A region a teleport away from `here`.
    fn far_from(here: RegionHandle) -> RegionHandle {
        here + ((100 * 256u64) << 32)
    }

    /// A teleport to `handle`, from TeleportFinish to the arrival.
    fn teleport_to(world: &mut World, handle: RegionHandle) {
        world.apply(NetEvent::TeleportFinished { handle, flying: false });
        world.apply(NetEvent::MainRegionChanged { handle });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
    }

    /// A prim of `template`'s kind, alone or linked under `parent`.
    fn prim(template: &aurora_net::objects::ObjectUpdate, local_id: u32, parent: u32) -> aurora_net::objects::ObjectUpdate {
        let mut p = template.clone();
        p.local_id = local_id;
        p.full_id = Uuid::from_u128(0xCAFE_0000 + u128::from(local_id));
        p.parent_id = parent;
        p.state = 0;
        p
    }

    #[test]
    fn objects_of_a_region_out_of_reach_are_parked_and_come_back_as_they_were() {
        use aurora_net::objects::ParticleUpdate;
        let (mut world, _, worn, here, _) = worn_fixture();
        let mut root = prim(&worn, 900, 0);
        root.particles = ParticleUpdate::Set(vec![1, 2, 3]);
        let kids = [prim(&worn, 901, 900), prim(&worn, 902, 900), prim(&worn, 903, 900)];
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: std::iter::once(root.clone()).chain(kids.iter().cloned()).collect(),
        });
        // the scene has seen them all
        let root_idx = world.objects.index_of_uuid(&root.full_id).expect("root");
        world.objects.get_mut_untracked(root_idx).expect("root").particle_update = None;
        world.objects.settle(root_idx);
        world.objects.take_touched(&mut Vec::new());
        let me = world.agent_id;
        let own = world.objects.index_of_uuid(&me).expect("avatar");
        let count = world.objects.len();

        let far = far_from(here);
        teleport_to(&mut world, far);
        // nothing of the region left is in the store; our avatar and what
        // it wears came along; the region is still known
        for u in std::iter::once(&root).chain(&kids) {
            assert!(world.objects.index_of_uuid(&u.full_id).is_none());
        }
        assert_eq!(world.objects.len(), count - 4);
        assert_eq!(world.objects.index_of_uuid(&me), Some(own));
        assert!(world.objects.index_of_uuid(&worn.full_id).is_some());
        assert_eq!(world.objects.get(own).expect("avatar").key.region, far);
        assert!(world.regions.contains_key(&here));
        assert!(world.parked.contains_key(&here));

        // what its simulator still sends waits: the root moves, a child goes
        let mut moved = root.clone();
        moved.particles = ParticleUpdate::Keep;
        moved.position = Vec3::new(10.0, 20.0, 30.0);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![moved],
        });
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![902],
        });
        assert!(world.objects.index_of_uuid(&root.full_id).is_none());

        // back before the simulator closed the region: it sends nothing
        // again, the objects come from here
        world.objects.take_touched(&mut Vec::new());
        teleport_to(&mut world, here);
        assert!(!world.parked.contains_key(&here));
        let root_idx = world.objects.index_of_uuid(&root.full_id).expect("root is back");
        let r = world.objects.get(root_idx).expect("root");
        assert_eq!(r.key.local_id, 900);
        assert_eq!(r.position, Vec3::new(10.0, 20.0, 30.0));
        // new for the scene, with the particle system it was sent once
        assert!(world.objects.is_arrival(root_idx));
        assert!(world.objects.touched().contains(&root_idx));
        assert_eq!(r.particle_update, Some(ParticleUpdate::Set(vec![1, 2, 3])));
        assert!(r.shape_dirty && r.material_dirty && r.sound_update);
        // its children hang from it again, in their order, without the one removed
        let linked: Vec<Uuid> = world
            .objects
            .children_of(&r.key)
            .iter()
            .filter_map(|&k| world.objects.get(k).map(|o| o.full_id))
            .collect();
        assert_eq!(linked, [kids[0].full_id, kids[2].full_id]);
        assert!(world.objects.index_of_uuid(&kids[1].full_id).is_none());
        assert_eq!(world.objects.index_of_uuid(&me), Some(own));
        assert_eq!(world.objects.len(), count - 1);
        // the region just left is the one parked now
        assert!(world.parked.contains_key(&far));
    }

    #[test]
    fn a_neighbour_keeps_its_objects_when_the_border_is_crossed() {
        let (mut world, _, worn, here, there) = worn_fixture();
        let p = prim(&worn, 900, 0);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![p.clone()],
        });
        world.apply(NetEvent::MainRegionChanged { handle: there });
        world.apply(NetEvent::AgentMovementComplete {
            handle: there,
            position: Vec3::new(1.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.objects.index_of_uuid(&p.full_id).is_some());
        assert!(world.parked.is_empty());
        // and a teleport next door, or two regions further, parks nothing
        teleport_to(&mut world, there + (2 * (256u64 << 32)));
        assert!(world.objects.index_of_uuid(&p.full_id).is_some());
        assert!(world.parked.is_empty());
    }

    #[test]
    fn a_parked_region_goes_for_good_when_its_simulator_closes_it() {
        let (mut world, _, worn, here, _) = worn_fixture();
        let p = prim(&worn, 900, 0);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![p.clone()],
        });
        teleport_to(&mut world, far_from(here));
        assert!(world.parked.contains_key(&here));
        world.apply(NetEvent::RegionRemoved { handle: here });
        assert!(!world.parked.contains_key(&here));
        assert!(!world.regions.contains_key(&here));
        // a later visit starts from what the simulator sends
        teleport_to(&mut world, here);
        assert!(world.objects.index_of_uuid(&p.full_id).is_none());
        assert!(world.objects.index_of_uuid(&world.agent_id).is_some());
    }

    #[test]
    fn a_teleport_elsewhere_forgets_the_coarse_locations_of_the_regions_left() {
        let (mut world, _, _, here, there) = worn_fixture();
        let friend = Uuid::from_u128(0xF00D);
        let stranger = Uuid::from_u128(0xF00E);
        let seen = |world: &mut World, handle, id| {
            world.apply(NetEvent::CoarseLocations {
                handle,
                positions: vec![(id, Vec3::new(40.0, 50.0, 20.0))],
            });
        };
        world.arrived_once = true;
        seen(&mut world, here, friend);
        seen(&mut world, there, stranger);
        // walking into the neighbour: both simulators still send their lists
        let position = world.agent.position - Vec3::new(256.0, 0.0, 0.0);
        world.apply(NetEvent::AgentMovementComplete {
            handle: there,
            position,
            look_at: Vec3::X,
        });
        assert!(world.arrived_by_crossing);
        assert!(world.avatar_map_position(friend).is_some());
        assert!(world.avatar_map_position(stranger).is_some());

        // a teleport far away: the list of the arrival region stays, the
        // friend left behind is no longer around (issue #1000)
        let far = far_from(there);
        world.begin_teleport(false);
        seen(&mut world, far, stranger);
        teleport_to(&mut world, far);
        assert_eq!(world.coarse.keys().copied().collect::<Vec<_>>(), vec![far]);
        assert!(world.avatar_map_position(friend).is_none());
        assert!(!world.can_locate_avatar(friend));
        assert!(world.avatar_map_position(stranger).is_some());
        // the simulator left still sends its list while we are its child:
        // it waits with the region's objects
        assert!(world.parked.contains_key(&there));
        seen(&mut world, there, friend);
        assert!(world.avatar_map_position(friend).is_none());
        assert!(!world.can_locate_avatar(friend));
        // back there before it closed, its last list is the current one
        world.begin_teleport(false);
        teleport_to(&mut world, there);
        assert!(!world.parked.contains_key(&there));
        assert_eq!(world.coarse.keys().copied().collect::<Vec<_>>(), vec![there]);
        assert!(world.avatar_map_position(friend).is_some());
    }

    #[test]
    fn an_avatar_met_elsewhere_in_the_meantime_is_not_restored_over_itself() {
        let (mut world, avatar, worn, here, _) = worn_fixture();
        let mut other = avatar.clone();
        other.local_id = 950;
        other.full_id = Uuid::from_u128(0xD00D);
        let mut hat = prim(&worn, 951, 950);
        hat.state = worn.state;
        let stays = prim(&worn, 900, 0);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![other.clone(), hat.clone(), stays.clone()],
        });
        let far = far_from(here);
        teleport_to(&mut world, far);
        // the other avatar followed us: the far region sends it
        let mut followed = other.clone();
        followed.local_id = 7100;
        world.apply(NetEvent::ObjectUpdates {
            handle: far,
            objects: vec![followed],
        });
        let live = world.objects.index_of_uuid(&other.full_id).expect("avatar in the far region");
        // back: the newer one stays where it is, its parked self and what
        // hung from it are dropped
        world.apply(NetEvent::TeleportFinished {
            handle: here,
            flying: false,
        });
        world.apply(NetEvent::MainRegionChanged { handle: here });
        assert_eq!(world.objects.index_of_uuid(&other.full_id), Some(live));
        assert_eq!(world.objects.get(live).expect("avatar").key.region, far);
        assert!(world.objects.index_of_uuid(&hat.full_id).is_none());
        assert!(world.objects.index_of_uuid(&stays.full_id).is_some());
        // once arrived, it is parked with the far region it is in
        world.apply(NetEvent::AgentMovementComplete {
            handle: here,
            position: Vec3::new(128.0, 128.0, 30.0),
            look_at: Vec3::X,
        });
        assert!(world.objects.index_of_uuid(&other.full_id).is_none());
        assert!(world.objects.index_of_uuid(&stays.full_id).is_some());
    }

    #[test]
    fn the_agent_region_still_detaches_what_we_wear() {
        let (mut world, avatar, worn, here, _) = worn_fixture();
        // our avatar is never removed, even by its own region
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![avatar.local_id, worn.local_id],
        });
        assert!(world.objects.index_of_uuid(&world.agent_id).is_some());
        assert!(world.objects.index_of_uuid(&worn.full_id).is_none());
    }

    fn scripted_detach_fixture(point: u8) -> (World, aurora_net::objects::ObjectUpdate, RegionHandle) {
        let (mut world, _, mut worn, here, _) = worn_fixture();
        // later in the session: the login restore is over
        world.outfit = outfit::OutfitRestore::finished();
        appearance::seed_demo(&mut world.inventory, world.agent_id);
        worn.state = point.rotate_left(4);
        worn.name_values = format!("AttachItemID STRING RW SV {}", Uuid::from_u128(717));
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![worn.clone()],
        });
        (world, worn, here)
    }

    #[test]
    fn a_scripted_detach_is_not_undone_by_the_next_inventory_attach_or_detach() {
        use aurora_net::{NetCommand, inventory::operations::Operation};
        for point in [2, 35] {
            for killed in [true, false] {
                for attach in [true, false] {
                    let (mut world, mut worn, handle) = scripted_detach_fixture(point);
                    let item = Uuid::from_u128(717);
                    let cof = appearance::cof(&world.inventory).expect("COF");
                    let saved = Uuid::from_u128(704);
                    let saved_links = appearance::folder_links(&world.inventory, saved);
                    let before = appearance::folder_links(&world.inventory, cof);
                    let link_ids: HashSet<_> = world.inventory.folders[&cof]
                        .items
                        .iter()
                        .copied()
                        .filter(|id| world.inventory.items[id].asset_id == item)
                        .collect();
                    if killed {
                        world.apply(NetEvent::ObjectsKilled {
                            handle,
                            local_ids: vec![worn.local_id],
                        });
                    } else {
                        worn.parent_id = 0;
                        world.apply(NetEvent::ObjectUpdates {
                            handle,
                            objects: vec![worn.clone()],
                        });
                    }
                    assert!(!world.worn_attachment_items().contains(&item));
                    let mut expected = before;
                    expected.retain(|link| link.target != item);
                    assert_eq!(appearance::folder_links(&world.inventory, cof), expected);
                    assert_eq!(appearance::folder_links(&world.inventory, saved), saved_links);
                    assert!(world.inventory.items.contains_key(&item), "keep the inventory original");
                    let edits = world.take_inventory_edits();
                    assert_eq!(edits.len(), 1, "persist the detach without a user inventory action");
                    assert_eq!(edits[0].refresh, [cof]);
                    assert_eq!(edits[0].removed.iter().copied().collect::<HashSet<_>>(), link_ids);
                    assert!(
                        edits[0]
                            .operations
                            .iter()
                            .all(|op| matches!(op, Operation::Delete { id, folder: false } if link_ids.contains(id)))
                    );
                    // The unrelated action can occur before AIS answers the unlink.
                    let action = if attach {
                        appearance::Action::Add(Uuid::from_u128(723))
                    } else {
                        appearance::Action::Remove(Uuid::from_u128(718))
                    };
                    let (change, sync) =
                        appearance::plan(&world.inventory, action, &world.worn_attachment_points()).expect("inventory action");
                    assert!(sync);
                    appearance::demo_mutate(&mut world.inventory, world.agent_id, &change).expect("COF reply");
                    assert!(
                        !appearance::sync_commands(&world.inventory, world.agent_id, &world.worn_attachment_items())
                            .iter()
                            .any(|cmd| matches!(cmd, NetCommand::RezAttachments(items) if items.iter().any(|a| a.item_id == item)))
                    );
                    // Repeated packets must not enqueue another deletion.
                    world.apply(NetEvent::ObjectsKilled {
                        handle,
                        local_ids: vec![worn.local_id],
                    });
                    assert!(world.take_inventory_edits().is_empty());
                    let (change, _) = appearance::plan(&world.inventory, appearance::Action::Add(item), &world.worn_attachment_points())
                        .expect("explicitly wearing the detached original still works");
                    assert!(change.links.iter().any(|link| link.target == item));
                }
            }
        }
    }

    #[test]
    fn local_previews_play_together_and_stop_one_by_one() {
        let (mut world, _, _) = fixture();
        let me = world.agent_id;
        let [server, first, second] = [1, 2, 3].map(Uuid::from_u128);
        let signal = |world: &mut World| {
            world.apply(NetEvent::AvatarAnimations {
                avatar: me,
                anims: vec![(server, 1), (second, 7)],
                sources: Vec::new(),
            });
        };
        let ids = |world: &World| {
            let mut ids: Vec<_> = world.animations_of(&me).iter().map(|a| a.id).collect();
            ids.sort();
            ids
        };
        signal(&mut world);
        world.preview_animation(first, true);
        world.preview_animation(second, true);
        assert_eq!(ids(&world), [server, first, second]);
        // they outlive the simulator's lists, once each
        signal(&mut world);
        assert_eq!(ids(&world), [server, first, second]);
        // started over: still once
        world.preview_animation(first, true);
        assert_eq!(ids(&world), [server, first, second]);
        world.preview_animation(first, false);
        assert_eq!(ids(&world), [server, second]);
        // the simulator's own motion of that id comes back
        world.preview_animation(second, false);
        assert_eq!(ids(&world), [server, second]);
        assert!(world.animations_of(&me).iter().any(|a| a.id == second && a.sequence == 7));
        // played to its end, it does not: a list on its way changes nothing,
        // the one without it ends it
        world.preview_animation(second, true);
        let played = world.animations_of(&me).iter().find(|a| a.id == second).copied();
        world.preview_finished(second);
        signal(&mut world);
        assert_eq!(world.animations_of(&me).iter().find(|a| a.id == second).copied(), played);
        world.apply(NetEvent::AvatarAnimations {
            avatar: me,
            anims: vec![(server, 1)],
            sources: Vec::new(),
        });
        assert_eq!(ids(&world), [server]);
        world.preview_animation(first, true);
        world.preview_finished(first);
        assert_eq!(ids(&world), [server], "local alone, it ends at once");
        world.preview_animation(first, false);
        assert_eq!(ids(&world), [server], "a stop of one not playing");
    }

    #[test]
    fn a_preview_ends_the_importers_timeline() {
        let (mut world, _, _) = fixture();
        let [imported, other] = [1, 2].map(Uuid::from_u128);
        let now = Instant::now();
        let plays = |world: &World, id| world.animations_of(&world.agent_id).iter().any(|a| a.id == id);
        world.preview_animation(imported, true);
        world.set_animation_preview_clock(imported, now, now);
        world.preview_animation(other, true);
        assert!(world.animation_preview_clock.is_none());
        assert!(!plays(&world, imported) && plays(&world, other));
        world.set_animation_preview_clock(imported, now, now);
        assert!(world.animation_preview_clock.is_none(), "no longer previewed");
        // and the timeline started after it leaves it playing
        world.preview_animation(imported, true);
        world.set_animation_preview_clock(imported, now, now);
        assert!(plays(&world, imported) && plays(&world, other));
        world.preview_animation(imported, false);
        assert!(world.animation_preview_clock.is_none() && plays(&world, other));
    }

    #[test]
    fn detaching_an_attachment_stops_its_root_and_linked_animations_once() {
        for point in [2, 35] {
            for temporary in [false, true] {
                for killed in [false, true] {
                    let (mut world, mut worn, handle) = scripted_detach_fixture(point);
                    if temporary {
                        worn.name_values = format!("AttachItemID STRING RW SV {}", Uuid::nil());
                    }
                    let child = prim(&worn, 950, worn.local_id);
                    let other = prim(&worn, 951, worn.parent_id);
                    world.apply(NetEvent::ObjectUpdates {
                        handle,
                        objects: vec![worn.clone(), child.clone(), other.clone()],
                    });
                    let (root_motion, child_motion, ao) = (Uuid::from_u128(71), Uuid::from_u128(72), Uuid::from_u128(73));
                    let anims = vec![(root_motion, 1), (child_motion, 1), (ao, 1)];
                    world.apply(NetEvent::AvatarAnimations {
                        avatar: world.agent_id,
                        anims: anims.clone(),
                        sources: vec![worn.full_id, child.full_id, other.full_id],
                    });
                    // A motion may have several sources; later sparse packets
                    // retain the earlier associations until it stops.
                    world.apply(NetEvent::AvatarAnimations {
                        avatar: world.agent_id,
                        anims,
                        sources: vec![child.full_id],
                    });
                    assert!(world.animation_stops.is_empty());
                    let cof = appearance::cof(&world.inventory).expect("COF");
                    let before = appearance::folder_links(&world.inventory, cof);
                    let detach = if killed {
                        NetEvent::ObjectsKilled {
                            handle,
                            local_ids: vec![worn.local_id, child.local_id],
                        }
                    } else {
                        worn.parent_id = 0;
                        NetEvent::ObjectUpdates {
                            handle,
                            objects: vec![worn.clone()],
                        }
                    };
                    world.apply(detach.clone());
                    assert_eq!(
                        world.animation_stops.iter().copied().collect::<HashSet<_>>(),
                        HashSet::from([root_motion, child_motion])
                    );
                    assert_eq!(world.animation_stops.len(), 2, "one stop per motion");
                    assert!(!world.animation_sources.contains_key(&worn.full_id));
                    assert!(!world.animation_sources.contains_key(&child.full_id));
                    assert_eq!(world.animation_sources.get(&other.full_id), Some(&HashSet::from([ao])));
                    if temporary {
                        assert_eq!(appearance::folder_links(&world.inventory, cof), before);
                        assert!(world.take_inventory_edits().is_empty());
                    }
                    world.animation_stops.clear();
                    world.apply(detach);
                    assert!(world.animation_stops.is_empty(), "a repeated detach has no sources left");
                }
            }
        }
    }

    #[test]
    fn killing_an_animation_source_stops_only_its_motions() {
        for attached in [false, true] {
            let (mut world, worn, handle) = scripted_detach_fixture(35);
            let mut source = prim(&worn, 950, if attached { worn.local_id } else { 0 });
            source.name_values.clear();
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![source.clone()],
            });
            let (motion, ao) = (Uuid::from_u128(71), Uuid::from_u128(72));
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims: vec![(motion, 1), (ao, 1)],
                sources: vec![source.full_id, worn.full_id],
            });
            // Updating a world root without changing its parent is no detach.
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![source.clone()],
            });
            assert!(world.animation_stops.is_empty());
            world.apply(NetEvent::ObjectsKilled {
                handle,
                local_ids: vec![source.local_id],
            });
            assert_eq!(world.animation_stops, vec![motion]);
            assert!(!world.animation_sources.contains_key(&source.full_id));
            assert_eq!(world.animation_sources.get(&worn.full_id), Some(&HashSet::from([ao])));
            assert!(world.take_inventory_edits().is_empty());
        }
    }

    #[test]
    fn teleport_and_border_crossing_kills_do_not_unlink_our_attachments() {
        for teleport in [true, false] {
            let (mut world, worn, here) = scripted_detach_fixture(35);
            let cof = appearance::cof(&world.inventory).expect("COF");
            let links = appearance::folder_links(&world.inventory, cof);
            let motion = Uuid::from_u128(71);
            world.apply(NetEvent::AvatarAnimations {
                avatar: world.agent_id,
                anims: vec![(motion, 1)],
                sources: vec![worn.full_id],
            });
            if teleport {
                world.teleporting = true;
            } else {
                world.apply(NetEvent::MainRegionChanged {
                    handle: here + (256u64 << 32),
                });
            }
            world.apply(NetEvent::ObjectsKilled {
                handle: here,
                local_ids: vec![worn.local_id],
            });
            assert!(world.worn_attachment_items().contains(&Uuid::from_u128(717)));
            assert_eq!(appearance::folder_links(&world.inventory, cof), links);
            assert!(world.take_inventory_edits().is_empty());
            assert!(
                world.animation_stops.is_empty(),
                "crossing kills do not detach the animation source"
            );
            assert_eq!(world.animation_sources.get(&worn.full_id), Some(&HashSet::from([motion])));
        }
    }

    #[test]
    fn child_other_avatar_and_temporary_attachment_detaches_do_not_unlink_our_outfit() {
        for kind in 0..3 {
            let (mut world, worn, handle) = scripted_detach_fixture(35);
            let mut other = prim(&worn, 950, worn.local_id);
            other.name_values.clone_from(&worn.name_values);
            if kind == 1 {
                let mut avatar = crate::demo::action_avatar(false);
                avatar.local_id = 951;
                avatar.full_id = Uuid::from_u128(951);
                other.parent_id = avatar.local_id;
                world.apply(NetEvent::ObjectUpdates {
                    handle,
                    objects: vec![avatar],
                });
            } else if kind == 2 {
                other.parent_id = world
                    .objects
                    .get(world.objects.index_of_uuid(&world.agent_id).expect("our avatar"))
                    .expect("avatar")
                    .key
                    .local_id;
                other.name_values = format!("AttachItemID STRING RW SV {}", Uuid::nil());
            }
            let cof = appearance::cof(&world.inventory).expect("COF");
            let links = appearance::folder_links(&world.inventory, cof);
            world.apply(NetEvent::ObjectUpdates {
                handle,
                objects: vec![other.clone()],
            });
            world.apply(NetEvent::ObjectsKilled {
                handle,
                local_ids: vec![other.local_id],
            });
            assert_eq!(appearance::folder_links(&world.inventory, cof), links);
            assert!(world.take_inventory_edits().is_empty());
        }
    }

    /// Another avatar in `handle`, made from ours.
    fn other_avatar(world: &mut World, avatar: &aurora_net::objects::ObjectUpdate, handle: RegionHandle, local_id: u32) -> Uuid {
        let mut other = avatar.clone();
        other.local_id = local_id;
        other.full_id = Uuid::from_u128(0xD00D_0000 + u128::from(local_id));
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![other.clone()],
        });
        other.full_id
    }

    /// `source` looks at `target` (its eyes when it is an avatar).
    fn look_at(world: &mut World, source: Uuid, target: Uuid) {
        world.apply(NetEvent::LookAt {
            effect: Uuid::from_u128(0xEFFE_C700 + source.as_u128()),
            source,
            target,
            offset: [0.0; 3],
            kind: lookat::CONVERSATION,
            duration: lookat::MAX_TIMEOUT,
        });
    }

    #[test]
    fn pointat_accepts_known_remote_avatars_and_cleans_up_on_kill() {
        let (mut world, avatar, _, here, _) = worn_fixture();
        let source = other_avatar(&mut world, &avatar, here, 950);
        let event = NetEvent::PointAt {
            effect: Uuid::from_u128(999),
            source,
            target: world.agent_id,
            offset: [0.0; 3],
            kind: pointat::SELECT,
            duration: f32::MAX / 4.0,
        };
        world.apply(event.clone());
        assert_eq!(world.point_at.remote.len(), 1);
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![950],
        });
        assert!(world.point_at.remote.is_empty());
        world.apply(event);
        assert!(world.point_at.remote.is_empty(), "an absent source cannot create a motion");
    }

    #[test]
    fn a_look_at_goes_with_its_avatar() {
        // issue #482: the mark of an avatar that logged off stayed on our head
        let (mut world, avatar, _, here, _) = worn_fixture();
        let me = world.agent_id;
        let other = other_avatar(&mut world, &avatar, here, 950);
        let stays = other_avatar(&mut world, &avatar, here, 951);
        look_at(&mut world, other, me);
        look_at(&mut world, stays, me);
        assert_eq!(world.look_at.remote.len(), 2);
        // the simulator kills it (logged off, gone out of view)
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![950],
        });
        assert!(!world.look_at.remote.contains_key(&other));
        assert_eq!(world.look_at.remote.get(&stays).map(|t| t.object), Some(Some(me)));
        // an effect from an avatar that is not in the world is dropped
        look_at(&mut world, other, me);
        assert!(!world.look_at.remote.contains_key(&other));
    }

    #[test]
    fn a_look_at_toward_an_object_that_goes_is_cleared() {
        let (mut world, avatar, worn, here, _) = worn_fixture();
        let other = other_avatar(&mut world, &avatar, here, 950);
        let p = prim(&worn, 900, 0);
        world.apply(NetEvent::ObjectUpdates {
            handle: here,
            objects: vec![p.clone()],
        });
        look_at(&mut world, other, p.full_id);
        world
            .look_at
            .own
            .set(lookat::FOCUS, Some(p.full_id), glam::DVec3::ZERO, Instant::now());
        world.apply(NetEvent::ObjectsKilled {
            handle: here,
            local_ids: vec![900],
        });
        // clearLookAtTarget: the avatar stays, its look-at is "none"
        assert_eq!(world.look_at.remote.get(&other), Some(&lookat::Target::NONE));
        assert_eq!(world.look_at.own.target, lookat::Target::NONE);
    }

    #[test]
    fn look_ats_go_with_the_region_left_or_closed() {
        let (mut world, avatar, _, here, there) = worn_fixture();
        let me = world.agent_id;
        let near = other_avatar(&mut world, &avatar, there, 960);
        let far_one = other_avatar(&mut world, &avatar, here, 950);
        look_at(&mut world, near, me);
        look_at(&mut world, far_one, me);
        // a neighbour's simulator closes its circuit
        world.apply(NetEvent::RegionRemoved { handle: there });
        assert!(!world.look_at.remote.contains_key(&near));
        assert!(world.look_at.remote.contains_key(&far_one));
        // a teleport far away: the region left is parked, out of view, and
        // the mark of an avatar there does not follow us
        teleport_to(&mut world, far_from(here));
        assert!(world.parked.contains_key(&here));
        assert!(world.look_at.remote.is_empty());
    }

    /// The region west of `here`.
    fn west_of(here: RegionHandle) -> RegionHandle {
        here - (256u64 << 32)
    }

    #[test]
    fn flying_into_a_neighbour_keeps_the_agent_where_it_is() {
        let (mut world, here) = teleport_fixture();
        let there = west_of(here);
        world.agent.position = Vec3::new(0.5, 50.0, 30.0);
        world.agent.velocity = Vec3::new(-15.0, 0.0, 0.0);
        let yaw = world.agent.yaw;
        world.apply(NetEvent::MainRegionChanged { handle: there });
        // the same place, in the coordinates of the region entered
        assert_eq!(world.agent.position, Vec3::new(256.5, 50.0, 30.0));
        assert_eq!(world.take_origin_shift(), Vec3::new(256.0, 0.0, 0.0));
        assert_eq!(world.take_origin_shift(), Vec3::ZERO);
        assert!(!world.movement_complete);
        // the region entered completes the move: nothing is placed again
        world.apply(NetEvent::AgentMovementComplete {
            handle: there,
            position: Vec3::new(254.0, 50.0, 30.0),
            look_at: Vec3::Y,
        });
        assert!(world.arrived_by_crossing && world.movement_complete);
        assert_eq!(world.agent.position, Vec3::new(256.5, 50.0, 30.0));
        assert_eq!(world.agent.velocity, Vec3::new(-15.0, 0.0, 0.0));
        assert_eq!(world.agent.yaw, yaw);
        assert_eq!(world.take_origin_shift(), Vec3::ZERO);
    }

    /// The session remembers that a region gave a GridURL, even one that
    /// does not read as an address (`grids::names_grid` refuses it), so that
    /// a later region whose GridURL is blank is not taken for the login grid
    /// (`far_terrain::grid_sure`). A blank one, spaces included, gives none.
    #[test]
    fn any_grid_url_that_is_not_blank_marks_the_session_as_named() {
        for (url, named) in [
            ("", false),
            ("  ", false),
            ("http://", true),
            ("ftp://other.example/", true),
            ("http://other.example:8002/", true),
        ] {
            let (mut world, here) = teleport_fixture();
            assert!(!world.grid_named);
            let features = |grid_url: &str| NetEvent::SimulatorFeatures {
                handle: here,
                animated_object_max_tris: 0,
                voice_server_type: String::new(),
                avatar_hover_height: false,
                materials_rate: None,
                materials_max: None,
                lsl_syntax_id: Uuid::nil(),
                lua_scripts: false,
                grid_status_feed: String::new(),
                grid_status_page: String::new(),
                currency_base_uri: String::new(),
                // read as the region sends it: the scheme is stripped there
                opensim: aurora_net::types::OpenSimExtras::from_llsd(&aurora_llsd::Llsd::Map(
                    [("GridURL".to_owned(), aurora_llsd::Llsd::String(grid_url.to_owned()))]
                        .into_iter()
                        .collect(),
                )),
                currency_symbol: String::new(),
                export_supported: false,
                group_chat_post_links: false,
                game_control: false,
                max_agent_attachments: None,
            };
            world.apply(features(url));
            assert_eq!(world.grid_named, named, "{url:?}");
            // a later region with a blank GridURL does not clear it
            world.apply(features(""));
            assert_eq!(world.grid_named, named, "{url:?} then blank");
        }
    }

    /// The features of a circuit that is gone go back to a region's before
    /// any answer, so its Lua or hover flags are not lent to the circuit
    /// still holding the handle.
    #[test]
    fn unknown_simulator_features_reset_the_region() {
        let (mut world, here) = teleport_fixture();
        world.apply(NetEvent::SimulatorFeatures {
            handle: here,
            animated_object_max_tris: 100_000,
            voice_server_type: "webrtc".into(),
            avatar_hover_height: true,
            materials_rate: Some(1.0),
            materials_max: Some(50),
            lsl_syntax_id: Uuid::from_u128(5),
            lua_scripts: true,
            grid_status_feed: String::new(),
            grid_status_page: String::new(),
            currency_base_uri: String::new(),
            opensim: Default::default(),
            currency_symbol: String::new(),
            export_supported: true,
            group_chat_post_links: true,
            game_control: true,
            max_agent_attachments: Some(50),
        });
        assert!(world.regions[&here].lua_scripts && world.regions[&here].features_known);
        assert_eq!(world.regions[&here].max_agent_attachments, Some(50));

        world.apply(NetEvent::SimulatorFeaturesUnknown { handle: here });

        let r = &world.regions[&here];
        assert!(!r.features_known && !r.lua_scripts && !r.avatar_hover_height);
        assert!(!r.export_supported && !r.group_chat_post_links && !r.game_control);
        assert_eq!(r.lsl_syntax_id, None);
        assert_eq!(r.animated_object_max_tris, 0);
        assert_eq!(r.max_agent_attachments, None);
        assert!(r.voice_server.is_empty());
    }

    #[test]
    fn hover_editing_and_sending_recover_in_either_order_after_an_account_switch() {
        use aurora_net::NetCommand;
        let (mut world, here) = teleport_fixture();
        for account in [1, 2] {
            world.reset();
            world.agent_id = Uuid::from_u128(account);
            world.apply(NetEvent::MainRegionChanged { handle: here });
            assert!(!world.hover_height_available());
            assert_eq!(world.hover_height_target(), None);
            let caps = Arc::new(HashMap::from([("AgentPreferences".into(), "http://127.0.0.1/preferences".into())]));
            if account == 1 {
                world.apply(NetEvent::Capabilities {
                    handle: here,
                    caps: caps.clone(),
                });
                assert!(!world.hover_height_available());
                assert_eq!(world.hover_height_target(), None);
            }
            let features = |enabled| NetEvent::SimulatorFeatures {
                handle: here,
                animated_object_max_tris: 0,
                voice_server_type: String::new(),
                avatar_hover_height: enabled,
                materials_rate: None,
                materials_max: None,
                lsl_syntax_id: Uuid::nil(),
                lua_scripts: false,
                grid_status_feed: String::new(),
                grid_status_page: String::new(),
                currency_base_uri: String::new(),
                opensim: Default::default(),
                currency_symbol: String::new(),
                export_supported: false,
                group_chat_post_links: false,
                game_control: false,
                max_agent_attachments: None,
            };
            world.apply(features(true));
            assert!(world.hover_height_available());
            let value = if account == 1 { 0.2 } else { -0.1 };
            world.hover_height.preview(value);
            world.hover_height.commit();
            assert_eq!(world.appearance_hover(&world.agent_id), value);
            if account == 2 {
                // Local editing works before the new session's write cap.
                assert_eq!(world.hover_height_target(), None);
                assert!(world.hover_height.next_update(None).is_none());
                world.apply(NetEvent::Capabilities { handle: here, caps });
            }
            // nothing is written before the region has confirmed the arrival
            assert_eq!(world.hover_height_target(), None);
            assert!(world.hover_height.next_update(None).is_none());
            world.apply(NetEvent::AgentMovementComplete {
                handle: here,
                position: Vec3::new(40.0, 50.0, 30.0),
                look_at: Vec3::X,
            });
            assert_eq!(world.hover_height_target(), Some(here));
            let target = world.hover_height_target();
            assert!(
                matches!(world.hover_height.next_update(target), Some(NetCommand::SetHoverHeight { value: sent, .. }) if sent == value)
            );
            world.apply(features(false));
            assert!(!world.hover_height_available());
            assert_eq!(world.hover_height_target(), None);
            assert_eq!(world.appearance_hover(&world.agent_id), 0.0);
        }
    }

    /// A region change writes no hover height the region left had accepted
    /// (LLVOAvatarSelf::setHoverOffset, mLastHoverOffsetSent), and a new one
    /// only once the region entered has confirmed the arrival.
    #[test]
    fn a_region_change_writes_the_hover_height_only_when_it_changed_and_after_the_arrival() {
        use aurora_net::NetCommand;
        let (mut world, here) = teleport_fixture();
        let there = west_of(here);
        world.ensure_region(there, (256, 256));
        for handle in [here, there] {
            let region = world.regions.get_mut(&handle).expect("region");
            region.avatar_hover_height = true;
            Arc::make_mut(&mut region.caps).insert("AgentPreferences".into(), String::new());
        }
        let arrival = |handle| NetEvent::AgentMovementComplete {
            handle,
            position: Vec3::new(128.0, 128.0, 25.0),
            look_at: Vec3::X,
        };
        world.hover_height.preview(0.2);
        world.hover_height.commit();
        let target = world.hover_height_target();
        assert_eq!(target, Some(here));
        let Some(NetCommand::SetHoverHeight { region, request, value }) = world.hover_height.next_update(target) else {
            panic!("the height of the login")
        };
        assert_eq!((region, value), (here, 0.2));
        world.apply(NetEvent::HoverHeightUpdated {
            region,
            request,
            success: true,
        });

        // CrossedRegion: the neighbour's capabilities and features are known
        world.apply(NetEvent::MainRegionChanged { handle: there });
        assert_eq!(world.hover_height_target(), None, "not before AgentMovementComplete");
        assert!(world.hover_height.next_update(None).is_none());
        world.apply(arrival(there));
        let target = world.hover_height_target();
        assert_eq!(target, Some(there));
        assert!(
            world.hover_height.next_update(target).is_none(),
            "the simulator handed the height on"
        );

        // a height changed while crossing back waits for the arrival
        world.apply(NetEvent::MainRegionChanged { handle: here });
        world.hover_height.preview(-0.1);
        world.hover_height.commit();
        let target = world.hover_height_target();
        assert!(world.hover_height.next_update(target).is_none());
        world.apply(arrival(here));
        let target = world.hover_height_target();
        assert!(matches!(
            world.hover_height.next_update(target),
            Some(NetCommand::SetHoverHeight { region, value, .. }) if region == here && value == -0.1
        ));
    }

    #[test]
    fn inventory_fetches_lost_in_a_crossing_are_asked_again() {
        use inventory::{FetchState, Folder};
        let (mut world, here) = teleport_fixture();
        let there = west_of(here);
        let cof = Uuid::from_u128(46);
        world.inventory.folders.insert(
            cof,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: cof,
                    type_default: 46,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Unknown,
                library: false,
            },
        );
        world.inventory.request(cof);
        world.inventory.queue.clear();
        world.apply(NetEvent::MainRegionChanged { handle: there });
        // sent on the capabilities of the region left: asked again once
        world.apply(NetEvent::InventoryFetchFailed {
            folders: vec![cof],
            too_big: false,
            status: None,
            read_scope: None,
        });
        assert_eq!(world.inventory.queue, vec![(cof, false)]);
        world.inventory.queue.clear();
        // the region entered has no capabilities yet: it waits for them
        world.apply(NetEvent::InventoryFetchFailed {
            folders: vec![cof],
            too_big: false,
            status: None,
            read_scope: None,
        });
        assert!(world.inventory.queue.is_empty());
        assert_eq!(world.inventory.folders[&cof].state, FetchState::Failed);
        // a neighbour's capabilities change nothing
        let caps = std::sync::Arc::new(HashMap::from([("FetchInventoryDescendents2".to_owned(), "x".to_owned())]));
        world.apply(NetEvent::Capabilities {
            handle: here,
            caps: caps.clone(),
        });
        assert!(world.inventory.queue.is_empty());
        world.apply(NetEvent::Capabilities { handle: there, caps });
        assert_eq!(world.inventory.queue, vec![(cof, false)]);
        assert_eq!(world.inventory.folders[&cof].state, FetchState::Fetching);
    }

    #[test]
    fn late_crossing_403_is_retried_but_a_current_403_stops_folder_reads() {
        use inventory::{FetchState, Folder};
        let (mut world, here) = teleport_fixture();
        let folder = Uuid::from_u128(46);
        world.inventory.folders.insert(
            folder,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Unknown,
                library: false,
            },
        );
        world.inventory.request(folder);
        world.inventory.queue.clear();
        let old = std::sync::Arc::new(());
        let old_ref = std::sync::Arc::downgrade(&old);
        world.apply(NetEvent::MainRegionChanged { handle: west_of(here) });
        drop(old);
        let refusal = |scope| NetEvent::InventoryFetchFailed {
            folders: vec![folder],
            too_big: true,
            status: Some(403),
            read_scope: Some(scope),
        };
        world.apply(refusal(old_ref));
        assert!(!world.inventory.too_big.contains(&folder));
        assert_eq!(world.inventory.queue, [(folder, false)]);
        world.inventory.queue.clear();

        let current = std::sync::Arc::new(());
        world.apply(refusal(std::sync::Arc::downgrade(&current)));
        assert!(world.inventory.too_big.contains(&folder));
        world.inventory.retry_failed();
        assert!(world.inventory.queue.is_empty());
    }

    #[test]
    fn crossing_announced_by_the_arrival_alone_shifts_the_agent_too() {
        let (mut world, here) = teleport_fixture();
        world.agent.position = Vec3::new(0.5, 50.0, 30.0);
        world.apply(NetEvent::AgentMovementComplete {
            handle: west_of(here),
            position: Vec3::new(255.0, 50.0, 30.0),
            look_at: Vec3::Y,
        });
        assert!(world.arrived_by_crossing && world.arrived_in_another_region);
        assert_eq!(world.agent.position, Vec3::new(256.5, 50.0, 30.0));
        assert_eq!(world.take_origin_shift(), Vec3::new(256.0, 0.0, 0.0));
    }

    #[test]
    fn teleport_to_a_neighbour_still_places_the_agent() {
        let (mut world, here) = teleport_fixture();
        let there = west_of(here);
        world.agent.position = Vec3::new(0.5, 50.0, 30.0);
        world.apply(NetEvent::TeleportStarted { flags: 0 });
        world.apply(NetEvent::MainRegionChanged { handle: there });
        assert_eq!(world.take_origin_shift(), Vec3::ZERO);
        world.apply(NetEvent::AgentMovementComplete {
            handle: there,
            position: Vec3::new(200.0, 20.0, 40.0),
            look_at: Vec3::Y,
        });
        assert!(!world.arrived_by_crossing && world.arrived_in_another_region);
        assert_eq!(world.agent.position, Vec3::new(200.0, 20.0, 40.0));
        assert_eq!(world.agent.velocity, Vec3::ZERO);
    }

    #[test]
    fn arrival_far_from_the_agent_places_it_even_without_a_teleport() {
        let (mut world, here) = teleport_fixture();
        world.agent.position = Vec3::new(10.0, 50.0, 30.0);
        world.apply(NetEvent::AgentMovementComplete {
            handle: here,
            position: Vec3::new(200.0, 50.0, 30.0),
            look_at: Vec3::Y,
        });
        assert!(!world.arrived_by_crossing && !world.arrived_in_another_region);
        assert_eq!(world.agent.position, Vec3::new(200.0, 50.0, 30.0));
    }

    fn arrived_fixture() -> (World, aurora_net::objects::ObjectUpdate, RegionHandle) {
        let (mut world, update, handle) = fixture();
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![update.clone()],
        });
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position: update.position,
            look_at: Vec3::X,
        });
        (world, update, handle)
    }

    /// Item 6 of the network audit: with Aurora's movement our avatar's
    /// report moves from when the network read it, not from when a frame
    /// got to it; with Firestorm's, from the frame, as on Firestorm.
    #[test]
    fn our_avatars_report_moves_from_when_it_was_received() {
        let (mut world, update, handle) = arrived_fixture();
        world.agent.set_predicting(true);
        let received = Instant::now() - std::time::Duration::from_millis(100);
        let terse = TerseUpdate {
            local_id: update.local_id,
            state: 0,
            is_avatar: true,
            foot_plane: None,
            position: update.position,
            velocity: Vec3::X * 4.0,
            acceleration: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            angular_velocity: Vec3::ZERO,
            texture_entry: None,
        };
        world.apply_received(
            NetEvent::TerseUpdates {
                handle,
                updates: vec![terse.clone()],
            },
            received,
        );
        world.predict_agent(1.0, 0.0);
        let moved = world.agent.predicted_position().x - update.position.x;
        assert!(moved >= 0.4 - 1e-3, "{moved}");
        // Firestorm's movement: the frame's time
        let (mut world, update, handle) = arrived_fixture();
        world.apply_received(
            NetEvent::TerseUpdates {
                handle,
                updates: vec![terse],
            },
            received,
        );
        world.predict_agent(1.0, 0.0);
        let moved = world.agent.predicted_position().x - update.position.x;
        assert!(moved < 0.1, "{moved}");
    }

    /// Aurora's movement starts our walk with the key, over the
    /// simulator's signals, which stay as they came; off, or seated, the
    /// simulator's list alone.
    #[test]
    fn with_aurora_movement_our_walk_follows_the_keys_but_never_seated() {
        use crate::own_motion::{ANIM_STAND, ANIM_WALK, Intent};
        let (mut world, _, _) = arrived_fixture();
        let me = world.agent_id;
        world.apply(NetEvent::AvatarAnimations {
            avatar: me,
            anims: vec![(ANIM_STAND, 1)],
            sources: Vec::new(),
        });
        let walk = Intent::from_flags(aurora_net::control::AT_POS, 0.0, false);
        let ids = |w: &World| w.animations_of(&me).iter().map(|a| a.id).collect::<Vec<_>>();
        let now = Instant::now();
        world.agent.set_predicting(true);
        world.update_own_locomotion(walk, 0.8, now, None);
        assert_eq!(ids(&world), [ANIM_WALK]);
        assert_eq!(world.animations[&me].iter().map(|a| a.id).collect::<Vec<_>>(), [ANIM_STAND]);
        world.agent.set_predicting(false);
        world.update_own_locomotion(walk, 0.8, now, None);
        assert_eq!(ids(&world), [ANIM_STAND]);
        world.agent.set_predicting(true);
        world.agent.seated = true;
        world.update_own_locomotion(walk, 0.8, now, None);
        assert_eq!(ids(&world), [ANIM_STAND]);
    }

    #[test]
    fn native_movelock_motion_includes_server_travel_and_visual_settling() {
        let (mut world, _, _) = arrived_fixture();
        world.agent.reset_motion();
        for speed in [3.2, 5.13, 15.0] {
            world.agent.velocity = Vec3::X * speed;
            assert!(world.own_motion_moving(), "walk/run/boost deceleration is still movement");
        }
        world.agent.velocity = Vec3::ZERO;
        world.agent.position -= Vec3::X * 0.2;
        assert!(world.own_motion_moving(), "a zero-velocity report does not finish visual smoothing");
        for _ in 0..60 {
            world.agent.update(&Default::default(), false, 1.0 / 60.0, 3.0);
        }
        assert!(!world.own_motion_moving());
        world.agent.velocity = Vec3::Z * 2.0;
        assert!(!world.own_motion_moving(), "ground vertical corrections are not walking");
        world.agent.flying = true;
        assert!(world.own_motion_moving(), "vertical flight must settle before airborne anchoring");
        world.agent.velocity = Vec3::ZERO;
        assert!(!world.own_motion_moving());

        world.agent.set_predicting(true);
        world.agent.position -= Vec3::X * 0.2;
        world.agent.update(&Default::default(), false, 1.0 / 60.0, 3.0);
        assert!(world.own_motion_moving(), "Aurora's drawn glide must settle too");
        for _ in 0..180 {
            world.agent.update(&Default::default(), false, 1.0 / 60.0, 3.0);
        }
        assert!(!world.own_motion_moving());
    }

    #[test]
    fn an_ao_suppressed_walk_still_predicts_key_release_without_replacing_new_server_states() {
        use crate::own_motion::{ANIM_STAND, ANIM_WALK, Intent};
        use std::time::Duration;
        let (mut world, _, _) = arrived_fixture();
        let me = world.agent_id;
        let now = Instant::now();
        world.agent.set_predicting(true);
        world.apply(NetEvent::AvatarAnimations {
            avatar: me,
            anims: vec![(ANIM_STAND, 1)],
            sources: Vec::new(),
        });
        let walk = Intent::from_flags(aurora_net::control::AT_POS, 0.0, false);
        world.update_own_locomotion(walk, 0.8, now, None);
        let basis = world
            .own_signals()
            .iter()
            .find(|a| a.id == ANIM_WALK)
            .copied()
            .expect("predicted walk");
        let custom = Uuid::from_u128(29001);
        world.apply(NetEvent::AvatarAnimations {
            avatar: me,
            anims: vec![(custom, 1)],
            sources: Vec::new(),
        });
        world.update_own_locomotion(None, 0.8, now + Duration::from_millis(100), Some(basis));
        assert!(world.own_signals().iter().any(|a| a.id == ANIM_STAND));
        assert!(!world.own_signals().iter().any(|a| a.id == ANIM_WALK));
        assert_eq!(world.animations[&me].iter().map(|a| a.id).collect::<Vec<_>>(), vec![custom]);
        let fall = crate::ao::State::Falling.motion();
        world.apply(NetEvent::AvatarAnimations {
            avatar: me,
            anims: vec![(fall, 1), (custom, 1)],
            sources: Vec::new(),
        });
        world.update_own_locomotion(None, 0.8, now + Duration::from_millis(120), Some(basis));
        assert!(world.own_signals().iter().any(|a| a.id == fall));
        assert!(!world.own_signals().iter().any(|a| a.id == ANIM_WALK));
    }

    /// Offline, any prim can be sat on and stood up from (`demo::sit_on_prim`):
    /// seated, our avatar is its child; standing, it is beside it, and the
    /// first frame standing starts from that report, with no lead.
    #[test]
    fn the_demo_seats_our_avatar_on_any_prim_and_stands_it_up() {
        let (mut world, _, handle) = arrived_fixture();
        let cube = crate::demo::events()
            .into_iter()
            .find_map(|ev| match ev {
                NetEvent::ObjectUpdates { objects, .. } => objects
                    .into_iter()
                    .find(|o| o.parent_id == 0 && o.pcode == aurora_prim::params::LL_PCODE_VOLUME),
                _ => None,
            })
            .expect("a prim of the demo");
        world.apply(NetEvent::ObjectUpdates {
            handle,
            objects: vec![cube.clone()],
        });
        world.agent.set_predicting(true);
        for ev in crate::demo::sit_on_prim(cube.local_id, cube.full_id, cube.scale) {
            world.apply(ev);
        }
        assert!(world.agent.seated);
        let me = world
            .objects
            .index_of_uuid(&world.agent_id)
            .and_then(|i| world.objects.get(i))
            .expect("our avatar");
        assert_eq!(me.parent_id, cube.local_id);
        for ev in crate::demo::stand_from_prim(cube.position, cube.scale) {
            world.apply(ev);
        }
        assert!(!world.agent.seated);
        let stood = world.agent.position;
        assert!(
            stood.truncate().distance(cube.position.truncate()) < cube.scale.length() + 1.0,
            "{stood:?}"
        );
        assert_eq!(world.agent.wanted_lead(), Vec3::ZERO);
        assert_eq!(world.agent.predicted_position(), stood);
    }
}

#[cfg(test)]
mod group_insignia_tests {
    use super::*;

    fn membership(id: Uuid, insignia: Uuid) -> aurora_net::GroupMembership {
        aurora_net::GroupMembership {
            id,
            name: "Group".into(),
            insignia,
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        }
    }

    /// A new insignia saved from the group window shows at once in our
    /// group lists, conversations and profile, not after a relog.
    #[test]
    fn a_saved_insignia_is_shown_at_once() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let (group, old, new) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        world.agent_id = Uuid::from_u128(9);
        world.groups.groups.push(membership(group, old));
        world.profiles.insert(aurora_net::AvatarProfile {
            id: world.agent_id,
            groups: vec![aurora_net::profile::ProfileGroup {
                id: group,
                name: "Group".into(),
                insignia: old,
            }],
            ..Default::default()
        });
        world.apply(NetEvent::GroupProfile(Box::new(aurora_net::search::GroupProfile {
            id: group,
            insignia: old,
            charter: "Old".into(),
            ..Default::default()
        })));
        world.save_group_info(
            group,
            aurora_net::groups::GroupInfo {
                charter: "New".into(),
                insignia: new,
                ..Default::default()
            },
        );
        assert_eq!(world.groups.group(&group).map(|g| g.insignia), Some(new));
        assert_eq!(
            world.search.groups.get(&group).map(|g| (g.insignia, g.charter.as_str())),
            Some((new, "New"))
        );
        assert_eq!(world.profiles.get(&world.agent_id).map(|p| p.groups[0].insignia), Some(new));
        assert!(
            world
                .group_data
                .out
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::UpdateGroupInfo { group: g, info } if *g == group && info.insignia == new))
        );
    }

    /// Changed by another officer: the group's profile, read again, brings
    /// it to our membership.
    #[test]
    fn a_group_profile_reply_brings_the_new_insignia() {
        let mut world = World::new(Arc::new(AvatarLibrary::load()));
        let (group, old, new) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        world.groups.groups.push(membership(group, old));
        world.apply(NetEvent::GroupProfile(Box::new(aurora_net::search::GroupProfile {
            id: group,
            insignia: new,
            ..Default::default()
        })));
        assert_eq!(world.groups.group(&group).map(|g| g.insignia), Some(new));
        // removed: the group glyph
        world.apply(NetEvent::GroupProfile(Box::new(aurora_net::search::GroupProfile {
            id: group,
            insignia: Uuid::nil(),
            ..Default::default()
        })));
        assert_eq!(world.groups.group(&group).map(|g| g.insignia), Some(Uuid::nil()));
    }
}

#[cfg(test)]
mod region_size_order_tests {
    use super::*;
    use aurora_net::terrain::TerrainPatch;

    fn world() -> World {
        World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()))
    }

    fn patch(x: u32, y: u32) -> TerrainPatch {
        TerrainPatch {
            x,
            y,
            size: 16,
            heights: vec![5.0; 256],
        }
    }

    #[test]
    fn a_region_made_before_its_size_is_known_grows_to_it() {
        let mut world = world();
        world.set_main_region(1);
        assert_eq!(world.regions[&1].heightmap.size_x, 256);
        let region = world.ensure_region(1, (1024, 768));
        assert_eq!((region.heightmap.size_x, region.heightmap.size_y), (1024, 768));
        assert_eq!(region.dirty_chunks.len() as u32, region.heightmap.chunk_count());
    }

    #[test]
    fn land_before_the_handshake_keeps_its_place_on_a_large_region() {
        let mut world = world();
        world.set_main_region(1);
        world.apply(NetEvent::Terrain {
            handle: 1,
            patches: vec![patch(53, 41)],
        });
        let map = &world.regions[&1].heightmap;
        assert_eq!((map.size_x, map.size_y), (1024, 768));
        assert_eq!(map.heights[(41 * 16 * 1024 + 53 * 16) as usize], 5.0);
    }

    #[test]
    fn a_corrupt_patch_number_stays_within_the_largest_region() {
        let mut world = world();
        world.apply(NetEvent::Terrain {
            handle: 1,
            patches: vec![patch(0xFFFF, 0xFFFF)],
        });
        let map = &world.regions[&1].heightmap;
        assert_eq!((map.size_x, map.size_y), (MAX_REGION_SIZE, MAX_REGION_SIZE));
    }

    #[test]
    fn east_neighbour_edge_uses_received_samples_and_falls_back_when_missing() {
        let mut world = world();
        let west = aurora_net::origin_to_handle(0, 0);
        let east = aurora_net::origin_to_handle(256, 0);
        world.ensure_region(west, (256, 256));
        world.ensure_region(east, (256, 256));
        let edges = world.terrain_edge_heights(west);
        assert!(edges.east.iter().all(Option::is_none));
        // inserting the regions already dirtied edges: only the patch counts below
        world.regions.get_mut(&west).expect("west").dirty_chunks.clear();

        let heights: Vec<_> = (0..256).map(|i| 40.0 + (i / 16) as f32).collect();
        world.apply(NetEvent::Terrain {
            handle: east,
            patches: vec![TerrainPatch {
                x: 0,
                y: 0,
                size: 16,
                heights,
            }],
        });
        let edges = world.terrain_edge_heights(west);
        assert_eq!(edges.east[0], Some(40.0));
        assert_eq!(edges.east[15], Some(55.0));
        assert_eq!(edges.east[16], None);
        assert!(world.regions[&west].dirty_chunks.contains(&7));
    }

    #[test]
    fn a_patch_on_a_chunk_boundary_dirties_both_chunks_that_share_the_vertex() {
        let mut world = world();
        let west = aurora_net::origin_to_handle(0, 0);
        let east = aurora_net::origin_to_handle(256, 0);
        world.ensure_region(west, (256, 256));
        world.ensure_region(east, (256, 256));
        world.regions.get_mut(&west).expect("west").dirty_chunks.clear();
        // east patch (0, 2): y 32..48, whose first row is the top vertex of
        // west chunk 7 and the bottom one of chunk 15
        world.apply(NetEvent::Terrain {
            handle: east,
            patches: vec![TerrainPatch {
                x: 0,
                y: 2,
                size: 16,
                heights: vec![9.0; 256],
            }],
        });
        let dirty = &world.regions[&west].dirty_chunks;
        assert!(dirty.contains(&7) && dirty.contains(&15), "{dirty:?}");
    }

    #[test]
    fn terrain_edge_sampling_supports_a_512_metre_neighbour() {
        let mut world = world();
        let west = aurora_net::origin_to_handle(0, 0);
        let large_east = aurora_net::origin_to_handle(256, 0);
        world.ensure_region(west, (256, 256));
        world.ensure_region(large_east, (512, 256));
        world.apply(NetEvent::Terrain {
            handle: large_east,
            patches: vec![patch(0, 0), patch(0, 1)],
        });
        let edges = world.terrain_edge_heights(west);
        assert_eq!(edges.east[0], Some(5.0));
        assert_eq!(edges.east[31], Some(5.0));
        assert_eq!(edges.east[32], None);
    }

    #[test]
    fn north_and_diagonal_neighbours_supply_their_shared_edges() {
        let mut world = world();
        let here = aurora_net::origin_to_handle(0, 0);
        let north = aurora_net::origin_to_handle(0, 256);
        let northeast = aurora_net::origin_to_handle(256, 256);
        world.ensure_region(here, (256, 256));
        world.ensure_region(north, (256, 256));
        world.ensure_region(northeast, (256, 256));
        world.regions.get_mut(&here).expect("here").dirty_chunks.clear();
        world.apply(NetEvent::Terrain {
            handle: north,
            patches: vec![patch(0, 0)],
        });
        world.apply(NetEvent::Terrain {
            handle: northeast,
            patches: vec![patch(0, 0)],
        });
        let edges = world.terrain_edge_heights(here);
        assert_eq!(edges.north[0], Some(5.0));
        assert_eq!(edges.east[256], Some(5.0));
        assert!(world.regions[&here].dirty_chunks.contains(&56));
        assert!(world.regions[&here].dirty_chunks.contains(&63));
    }
}

#[cfg(test)]
mod direct_teleport_tests {
    use super::*;

    /// REGION_FLAGS_ALLOW_DIRECT_TELEPORT of the destination, with the
    /// estate manager's override of LLViewerRegion::canManageEstate.
    #[test]
    fn direct_teleport_needs_the_region_flag_unless_we_manage_its_estate() {
        let allow = aurora_net::region_flags::ALLOW_DIRECT_TELEPORT;
        assert!(World::direct_teleport_allowed(Some(allow), false));
        assert!(!World::direct_teleport_allowed(Some(0), false));
        assert!(World::direct_teleport_allowed(Some(0), true));
        assert!(
            World::direct_teleport_allowed(None, false),
            "no handshake yet: the simulator decides"
        );
    }

    #[test]
    fn an_interior_slot_of_a_large_region_resolves_to_that_region() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let region = aurora_net::origin_to_handle(1000, 1000);
        world.ensure_region(region, (512, 512));
        let interior = aurora_net::origin_to_handle(1256, 1256);
        assert_eq!(world.containing_region(interior, Vec3::new(10.0, 10.0, 20.0)), region);
        let outside = aurora_net::origin_to_handle(2000, 2000);
        assert_eq!(world.containing_region(outside, Vec3::new(10.0, 10.0, 20.0)), outside);
    }

    /// OpenSim's statistics message carries flags built by
    /// EstateManagementModule.GetRegionFlags, which leaves
    /// AllowDirectTeleport out: it replaces the handshake's true value, and
    /// must not hold our recovery there.
    #[test]
    fn opensims_stats_flags_do_not_hold_direct_teleport() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut info = crate::demo::events()
            .into_iter()
            .find_map(|e| match e {
                NetEvent::RegionHandshake(info) => Some((*info).clone()),
                _ => None,
            })
            .expect("demo handshake");
        let handle = info.handle;
        info.region_flags |= aurora_net::region_flags::ALLOW_DIRECT_TELEPORT;
        world.main_region = Some(handle);
        world.ensure_region(handle, (256, 256));
        world.apply(NetEvent::RegionHandshake(Arc::new(info)));
        assert!(world.allows_direct_teleport(handle, true));
        world.apply(NetEvent::RegionFlags {
            handle,
            flags: 0,
            max_tasks: 15_000,
        });
        assert!(
            !world.allows_direct_teleport(handle, true),
            "Second Life reads the statistics flags"
        );
        assert!(
            world.allows_direct_teleport(handle, false),
            "OpenSim's statistics message leaves the flag out: the simulator decides"
        );
    }
}
