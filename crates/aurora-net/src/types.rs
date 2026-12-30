// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llcommon/indra_constants.h, newview/llagent.cpp,
//   newview/llagent.h,
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   newview/llappviewer.cpp, llmessage/llavatarname.cpp,
//   llmessage/llavatarname.h, llmessage/llavatarnamecache.cpp,
//   llmessage/llavatarnamecache.h, newview/llavatarpropertiesprocessor.cpp,
//   newview/llavatarpropertiesprocessor.h, newview/llcallingcard.cpp,
//   newview/llcallingcard.h, newview/llchatservicehistory.cpp,
//   newview/llchatservicehistory.h, llmessage/llcorehttputil.cpp,
//   llmessage/llcorehttputil.h, llcharacter/lleditingmotion.cpp,
//   llcharacter/lleditingmotion.h, newview/llfloaterbuycurrency.cpp,
//   newview/llfloaterbuycurrency.h, newview/llfloatergodtools.cpp,
//   newview/llfloatergodtools.h, newview/llfloaterlandholdings.cpp,
//   newview/llfloaterlandholdings.h, newview/llfloaterregioninfo.cpp,
//   newview/llfloaterregioninfo.h, newview/llfloaterreporter.cpp,
//   newview/llfloaterreporter.h, llmessage/llfollowcamparams.h,
//   llwindow/llgamecontrol.cpp, llwindow/llgamecontrol.h,
//   newview/llgltfmateriallist.cpp, newview/llgltfmateriallist.h,
//   newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   newview/llhudeffectlookat.cpp, newview/llhudeffectlookat.h,
//   newview/llhudeffectpointat.cpp, newview/llhudeffectpointat.h,
//   newview/llhudeffectresetskeleton.cpp, newview/llhudeffectresetskeleton.h,
//   newview/llhudeffecttrail.cpp, newview/llhudeffecttrail.h,
//   newview/llimprocessing.cpp, newview/llimprocessing.h,
//   newview/llinventorymodelbackgroundfetch.cpp,
//   newview/llinventorymodelbackgroundfetch.h,
//   llinventory/llinventorysettings.cpp, llinventory/llinventorysettings.h,
//   llinventory/lllandmark.cpp, llinventory/lllandmark.h,
//   newview/llmarketplacefunctions.cpp, newview/llmarketplacefunctions.h,
//   newview/llmutelist.cpp, newview/llmutelist.h, newview/llpanelavatar.cpp,
//   newview/llpanelavatar.h, newview/llpanelplaceinfo.cpp,
//   newview/llpanelplaceinfo.h, newview/llpanelprofileclassifieds.cpp,
//   newview/llpanelprofileclassifieds.h, llinventory/llparcel.cpp,
//   llinventory/llparcel.h, llinventory/llparcelflags.h,
//   newview/llparcelselection.cpp, newview/llparcelselection.h,
//   llmessage/llregionflags.h, newview/llspeakers.cpp, newview/llspeakers.h,
//   newview/llstatusbar.cpp, newview/llstatusbar.h, newview/lltoolcomp.cpp,
//   newview/lltoolcomp.h, newview/lltoolgrab.cpp, newview/lltoolgrab.h,
//   newview/llviewercamera.cpp, newview/llviewercamera.h,
//   newview/llviewerinput.cpp, newview/llviewerinput.h,
//   newview/llviewerinventory.cpp, newview/llviewerinventory.h,
//   newview/llviewermenu.cpp, newview/llviewermenu.h,
//   newview/llviewermessage.cpp, newview/llviewermessage.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerparcelmgr.cpp, newview/llviewerparcelmgr.h,
//   newview/llviewerregion.cpp, newview/llviewerregion.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h, newview/llvoavatarself.cpp,
//   newview/llvoavatarself.h, newview/llworld.cpp, newview/llworld.h,
//   newview/llworldmap.cpp, newview/llworldmap.h,
//   llmessage/mean_collision_data.h, llmath/xform.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloateravataralign.cpp,
//   newview/fsfloateravataralign.h
//     Copyright (C) 2026, Ayane Lyla
//     Authors: chanayane@firestorm
//     originally LGPL 2.1 only
//   [Firestorm] newview/llagentbenefits.cpp
//     Copyright (C) 2019, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, the attachment limit of an
//     OpenSim region)
//   [Firestorm] newview/lfsimfeaturehandler.cpp, newview/lfsimfeaturehandler.h
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//     with changes by Ansariel Hiller (OpenSim service addresses), Beq Janus
//     (hypergrid address) and Christopher Colosi (COLOSI, OpenSim currency)
//   [Firestorm] newview/llfloaterscriptrecover.cpp,
//   newview/llfloaterscriptrecover.h
//     Copyright (c) 2011-2012, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] llcommon/indra_constants.cpp,
//   newview/llvlcomposition.cpp, newview/llvlcomposition.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Events emitted by the network layer and commands it accepts.

use crate::login::{LoginRequest, LoginResponse};
use crate::objects::{ObjectUpdate, TerseUpdate};
use crate::terrain::TerrainPatch;
use aurora_prim::TextureEntry;
use glam::{Quat, Vec3};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// Options of llMapDestination's ScriptTeleportRequest (indra_constants.h).
pub mod beacon {
    pub const SHOW_MAP: u32 = 0x1;
    pub const FOCUS_MAP: u32 = 0x2;
}

/// Region identifier: global origin in meters packed as `(x << 32) | y`.
pub type RegionHandle = u64;

/// Keep the source of each PreloadSound block through the viewer's filters.
#[derive(Debug, Clone, Copy)]
pub struct SoundPreload {
    pub sound: Uuid,
    pub object: Uuid,
    pub owner: Uuid,
}

pub fn handle_to_origin(h: RegionHandle) -> (u32, u32) {
    ((h >> 32) as u32, (h & 0xFFFF_FFFF) as u32)
}

pub fn origin_to_handle(x: u32, y: u32) -> RegionHandle {
    ((x as u64) << 32) | y as u64
}

/// TERRAIN_DIRT_DETAIL, TERRAIN_GRASS_DETAIL, TERRAIN_MOUNTAIN_DETAIL,
/// TERRAIN_ROCK_DETAIL (Second Life viewer, indra/llcommon/indra_constants.cpp,
/// originally LGPL 2.1): a region's ground layers until its handshake names
/// others (LLVLComposition::getDefaultTextures).
pub const DEFAULT_TERRAIN_DETAIL: [Uuid; 4] = [
    Uuid::from_u128(0x0bc58228_74a0_7e83_89bc_5c23464bcec5),
    Uuid::from_u128(0x63338ede_0037_c4fd_855b_015d77112fc8),
    Uuid::from_u128(0x303cd381_8560_7579_23f1_f0a880799740),
    Uuid::from_u128(0x53a2f406_4895_1d13_d541_d2e3b86bc19c),
];

/// The ground layers of a region handshake: a null id leaves its layer's
/// default texture. Port of LLVLComposition::setDetailAssetID (Second Life
/// viewer, indra/newview/llvlcomposition.cpp, originally LGPL 2.1), which
/// returns on a null id, so the defaults its constructor set stay. Some
/// mainland regions send four null ids and have the default ground in the
/// Second Life viewer; kept null, they had the flat palette.
pub fn terrain_detail_or_default(ids: [Uuid; 4]) -> [Uuid; 4] {
    std::array::from_fn(|i| if ids[i].is_nil() { DEFAULT_TERRAIN_DETAIL[i] } else { ids[i] })
}

#[derive(Debug, Clone)]
pub struct RegionInfo {
    pub handle: RegionHandle,
    pub name: String,
    pub region_id: Uuid,
    pub water_height: f32,
    pub sim_access: u8,
    pub region_flags: u32,
    pub terrain_base: [Uuid; 4],
    pub terrain_detail: [Uuid; 4],
    pub terrain_start_height: [f32; 4],
    pub terrain_height_range: [f32; 4],
    pub size_x: u32,
    pub size_y: u32,
    pub is_main: bool,
    /// RegionHandshake SimOwner / IsEstateManager (LLViewerRegion::getOwner,
    /// canManageEstate).
    pub owner: Uuid,
    pub is_estate_manager: bool,
    /// RegionInfo3 ProductName ("Mainland / Full Region"...).
    pub product_name: String,
    /// RegionHandshake BillableFactor: land here is charged as its area
    /// times this (LLViewerRegion::getBillableFactor).
    pub billable_factor: f32,
}

/// Parcel description from ParcelProperties (About Land).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParcelInfo {
    pub local_id: i32,
    /// SequenceID of the message (0+ agent parcel, -10000 selection...).
    pub sequence_id: i32,
    /// PARCEL_RESULT_* (land::PARCEL_RESULT_MULTIPLE: several parcels).
    pub request_result: i32,
    pub name: String,
    pub desc: String,
    pub owner_id: Uuid,
    pub group_id: Uuid,
    pub is_group_owned: bool,
    pub auction_id: u32,
    /// LLParcel::EOwnershipStatus (land::OS_LEASED...).
    pub status: u8,
    pub area: i32,
    pub claim_price: i32,
    pub rent_price: i32,
    /// Bounding box in region coordinates (z unused).
    pub aabb_min: Vec3,
    pub aabb_max: Vec3,
    /// The parcel's cells: one bit per 4 m cell of the region, x + y * cells
    /// (Bitmap; LLViewerParcelMgr keeps the agent parcel's as
    /// mAgentParcelOverlay for inAgentParcel).
    pub bitmap: Vec<u8>,
    /// Parcel prim capacity (with bonus) and usage.
    pub max_prims: i32,
    pub total_prims: i32,
    /// Region object bonus factor (ParcelPrimBonus).
    pub prim_bonus: f32,
    pub owner_prims: i32,
    pub group_prims: i32,
    pub other_prims: i32,
    pub selected_prims: i32,
    pub sim_max_prims: i32,
    pub sim_total_prims: i32,
    /// Parcel grid units of the requested rectangle owned by the agent, by
    /// others, and public (SelfCount / OtherCount / PublicCount:
    /// LLParcelSelection's mSelected*Count).
    pub self_count: i32,
    pub other_count: i32,
    pub public_count: i32,
    /// Auto-return of other residents' objects, minutes (0 = off).
    pub other_clean_time: i32,
    /// `PF_*` flags (llparcelflags.h).
    pub flags: u32,
    pub sale_price: i32,
    pub auth_buyer: Uuid,
    pub category: i32,
    pub claim_date: i32,
    pub pass_price: i32,
    pub pass_hours: f32,
    pub music_url: String,
    pub media_url: String,
    pub snapshot_id: Uuid,
    /// Landing point (zero = none) and its look-at direction.
    pub user_location: Vec3,
    pub user_look_at: Vec3,
    /// LLParcel::ELandingType: 0 blocked, 1 landing point, 2 anywhere.
    pub landing_type: i32,
    pub see_avatars: bool,
    pub any_av_sounds: bool,
    pub group_av_sounds: bool,
    /// The server sent SeeAVs / AnyAVSounds / GroupAVSounds.
    pub have_new_parcel_limit_data: bool,
    /// Estate overrides (RegionPushOverride, RegionDenyAnonymous,
    /// RegionDenyAgeUnverified, RegionAllowAccessOverride).
    pub region_push_override: bool,
    pub region_deny_anonymous: bool,
    pub region_deny_age_unverified: bool,
    pub region_allow_access_override: bool,
    pub region_allow_env_override: bool,
    pub env_version: i32,
    /// Parcel media (MediaData / MediaLinkSharing blocks).
    pub media: ParcelMedia,
}

/// Parcel media settings (LLParcel::unpackMessage).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParcelMedia {
    /// Placeholder texture replaced by the media on every face using it.
    pub media_id: Uuid,
    pub auto_scale: bool,
    /// MIME type; `video/vnd.secondlife.qt.legacy` when the block is missing.
    pub mime: String,
    pub desc: String,
    pub width: i32,
    pub height: i32,
    pub looping: bool,
    /// MediaLinkSharing: current URL of shared HTML media.
    pub current_url: String,
    pub allow_navigate: bool,
    pub prevent_camera_zoom: bool,
    pub url_timeout: f32,
    /// ParcelExtendedFlags: hide media on a prim outside this parcel.
    pub obscure_moap: bool,
}

/// One region of the world map (MapBlockReply Data + Size).
#[derive(Debug, Clone)]
pub struct MapBlock {
    /// Grid position in region units (global meters / 256).
    pub x: u16,
    pub y: u16,
    /// Empty for a non-existent slot (access 255).
    pub name: String,
    /// SIM_ACCESS_*: 13 PG, 21 mature, 42 adult, 254 down, 255 non-existent.
    pub access: u8,
    pub region_flags: u32,
    pub water_height: u8,
    pub agents: u8,
    pub map_image_id: Uuid,
    pub size_x: u16,
    pub size_y: u16,
}

/// One world map item (MapItemReply Data).
#[derive(Debug, Clone)]
pub struct MapItem {
    /// Global position in meters.
    pub x: u32,
    pub y: u32,
    pub id: Uuid,
    pub extra: i32,
    pub extra2: i32,
    pub name: String,
}

/// MapItemRequest item types (llmapitemtypes / LLWorldMap).
pub mod map_item {
    pub const TELEHUB: u32 = 1;
    pub const PG_EVENT: u32 = 2;
    pub const MATURE_EVENT: u32 = 3;
    pub const AGENT_LOCATIONS: u32 = 6;
    pub const LAND_FOR_SALE: u32 = 7;
    pub const CLASSIFIED: u32 = 8;
    pub const ADULT_EVENT: u32 = 9;
    pub const LAND_FOR_SALE_ADULT: u32 = 10;
}

pub mod parcel_flags {
    pub const ALLOW_FLY: u32 = 1 << 0;
    pub const ALLOW_OTHER_SCRIPTS: u32 = 1 << 1;
    pub const FOR_SALE: u32 = 1 << 2;
    pub const ALLOW_LANDMARK: u32 = 1 << 3;
    pub const ALLOW_TERRAFORM: u32 = 1 << 4;
    pub const ALLOW_DAMAGE: u32 = 1 << 5;
    pub const CREATE_OBJECTS: u32 = 1 << 6;
    pub const USE_ACCESS_GROUP: u32 = 1 << 8;
    pub const USE_ACCESS_LIST: u32 = 1 << 9;
    pub const USE_BAN_LIST: u32 = 1 << 10;
    pub const USE_PASS_LIST: u32 = 1 << 11;
    pub const SHOW_DIRECTORY: u32 = 1 << 12;
    pub const ALLOW_DEED_TO_GROUP: u32 = 1 << 13;
    pub const CONTRIBUTE_WITH_DEED: u32 = 1 << 14;
    pub const SOUND_LOCAL: u32 = 1 << 15;
    pub const SELL_PARCEL_OBJECTS: u32 = 1 << 16;
    pub const ALLOW_PUBLISH: u32 = 1 << 17;
    pub const MATURE_PUBLISH: u32 = 1 << 18;
    pub const RESTRICT_PUSHOBJECT: u32 = 1 << 21;
    pub const DENY_ANONYMOUS: u32 = 1 << 22;
    pub const ALLOW_GROUP_SCRIPTS: u32 = 1 << 25;
    pub const CREATE_GROUP_OBJECTS: u32 = 1 << 26;
    pub const ALLOW_ALL_OBJECT_ENTRY: u32 = 1 << 27;
    pub const ALLOW_GROUP_OBJECT_ENTRY: u32 = 1 << 28;
    pub const ALLOW_VOICE_CHAT: u32 = 1 << 29;
    /// Voice uses the estate channel (else the parcel has its own).
    pub const USE_ESTATE_VOICE_CHAN: u32 = 1 << 30;
    pub const DENY_AGEUNVERIFIED: u32 = 1 << 31;
}

/// `REGION_FLAGS_*` (llregionflags.h) of RegionHandshake / SimStats.
pub mod region_flags {
    pub const ALLOW_DAMAGE: u32 = 1 << 0;
    pub const BLOCK_TERRAFORM: u32 = 1 << 6;
    pub const BLOCK_LAND_RESELL: u32 = 1 << 7;
    pub const SKIP_SCRIPTS: u32 = 1 << 13;
    pub const BLOCK_FLY: u32 = 1 << 19;
    pub const ALLOW_DIRECT_TELEPORT: u32 = 1 << 20;
    pub const ESTATE_SKIP_SCRIPTS: u32 = 1 << 21;
    pub const RESTRICT_PUSHOBJECT: u32 = 1 << 22;
    pub const ALLOW_PARCEL_CHANGES: u32 = 1 << 26;
    pub const BLOCK_FLYOVER: u32 = 1 << 27;
    pub const ALLOW_VOICE: u32 = 1 << 28;
    pub const BLOCK_PARCEL_SEARCH: u32 = 1 << 29;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatType {
    Whisper,
    Normal,
    Shout,
    /// CHAT_TYPE_START / STOP: an empty line telling those in range that we
    /// type in the nearby chat, or stopped (LLAgent::startTyping).
    StartTyping,
    StopTyping,
    OwnerSay,
    Debug,
    Region,
    Other(u8),
}

impl ChatType {
    pub fn from_u8(v: u8) -> ChatType {
        match v {
            0 => ChatType::Whisper,
            1 => ChatType::Normal,
            2 => ChatType::Shout,
            4 => ChatType::StartTyping,
            5 => ChatType::StopTyping,
            6 => ChatType::Debug,
            7 => ChatType::Region,
            8 => ChatType::OwnerSay,
            o => ChatType::Other(o),
        }
    }
    pub fn to_u8(self) -> u8 {
        match self {
            ChatType::Whisper => 0,
            ChatType::Normal => 1,
            ChatType::Shout => 2,
            ChatType::StartTyping => 4,
            ChatType::StopTyping => 5,
            ChatType::Debug => 6,
            ChatType::Region => 7,
            ChatType::OwnerSay => 8,
            ChatType::Other(o) => o,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatSourceType {
    System,
    Agent,
    Object,
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub from_name: String,
    pub source_id: Uuid,
    pub owner_id: Uuid,
    pub source_type: ChatSourceType,
    pub chat_type: ChatType,
    /// The simulator circuit's region when the message arrived; None for
    /// synthetic messages without a known origin. Never inferred from the
    /// agent's current region, which may change before the event is consumed.
    pub region: Option<RegionHandle>,
    /// Region-local, as specified by ChatFromSimulator in message_template.msg.
    pub position: Vec3,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstantMessage {
    pub from_agent_id: Uuid,
    pub from_name: String,
    pub to_agent_id: Uuid,
    pub dialog: u8,
    pub session_id: Uuid,
    pub message: String,
    pub offline: bool,
    pub from_group: bool,
    /// Extra data (inventory offers: asset type + item id; group invites: fee...).
    pub binary_bucket: Vec<u8>,
    /// When it was sent (Unix time); 0 when the simulator gave none.
    pub timestamp: u32,
}

#[derive(Debug, Clone)]
pub struct AvatarAppearance {
    pub avatar_id: Uuid,
    pub texture_entry: Option<Arc<TextureEntry>>,
    pub visual_params: Vec<u8>,
    pub cof_version: i32,
    /// AppearanceData.AppearanceVersion: 1 for server bakes, 0 without
    /// the block.
    pub appearance_version: u8,
    pub hover_height: f32,
    /// Worn objects the simulator lists: object id and attachment point of
    /// the AttachmentBlock entries with an id, each id once
    /// (LLVOAvatar::mSimAttachments). The Dev Toolbox's J2 compares them
    /// with the objects that came (issue #2747).
    pub attachments: Vec<(Uuid, u8)>,
}

#[derive(Debug, Clone, Copy)]
pub struct SunInfo {
    pub sun_direction: Vec3,
    pub sun_phase: f32,
    pub sec_per_day: u32,
    pub usec_since_start: u64,
}

/// One block of MeanCollisionAlert: who bumped, pushed or hit us.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeanCollision {
    pub perp: Uuid,
    /// Unix time of the collision, from the simulator.
    pub time: u32,
    pub magnitude: f32,
    /// EMeanCollisionType (mean_collision_data.h): 1 bump, 2 llPushObject,
    /// 3 selected object, 4 scripted object, 5 physical object.
    pub kind: u8,
}

/// What an OpenSim region says about its own grid in SimulatorFeatures'
/// "OpenSimExtras" (LFSimFeatureHandler::setSupportedFeatures). Each is empty
/// when the region does not give it, always on Second Life. After a
/// Hypergrid teleport they name the grid the agent is on now, not the one
/// it logged in to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenSimExtras {
    /// "GridURL": the grid's Hypergrid address (`host:port`, any scheme
    /// stripped), LFSimFeatureHandler::hyperGridURL.
    pub grid_url: String,
    /// The region gives a GridURL that is not blank, whatever `grid_url`
    /// keeps of it: a scheme alone ("http://") leaves that one empty.
    pub grid_url_given: bool,
    /// "search-server-url": the grid's web search page.
    pub search_url: String,
    /// "map-server-url": the grid's map tile server.
    pub map_url: String,
    /// "avatar-picker-url": the grid's Avatar Welcome Pack page
    /// (LFSimFeatureHandler::avatarPickerURL). `None` when the region does
    /// not name the key: only then does the login response's page count; a
    /// key given empty means "no welcome pack" and wins over it
    /// (LFSimFeatureHandler::setSupportedFeatures tests `extras.has`).
    pub avatar_picker_url: Option<String>,
    /// "destination-guide-url": the grid's Destination Guide page
    /// (LFSimFeatureHandler::destinationGuideURL). `None` when the region
    /// does not name the key: only then does the login response's page
    /// count; a key given empty means "no guide" and wins over it
    /// (LFSimFeatureHandler::setSupportedFeatures tests `extras.has`).
    pub destination_guide_url: Option<String>,
    /// "whisper-range", "say-range", "shout-range": how far the region's
    /// chat carries, in meters (None: the usual 10, 20 and 100 m).
    pub whisper_range: Option<f32>,
    pub say_range: Option<f32>,
    pub shout_range: Option<f32>,
    /// "MinPrimScale", "MaxPrimScale": the sizes a prim may take on this
    /// region (None: the usual 0.01 and 64 m).
    pub min_prim_scale: Option<f32>,
    pub max_prim_scale: Option<f32>,
}

/// The largest chat range or prim size a region may give: the Legacy
/// Viewer's OS_MAX_PRIM_SCALE (indra/llmath/xform.h).
const MAX_REGION_FIGURE: f32 = 65536.0;

/// MaxAgentAttachments at the top of SimulatorFeatures (not in
/// OpenSimExtras): None when absent or not a positive count, a negative one
/// or one no count can be included, and the ordinary 38 is then an OpenSim
/// region's limit.
pub fn max_agent_attachments(v: &aurora_llsd::Llsd) -> Option<u32> {
    // (as_i32 would wrap a text such as "4294967297" to 1)
    let n = v["MaxAgentAttachments"].as_f64();
    (1.0..=f64::from(i32::MAX)).contains(&n).then_some(n as u32)
}

impl OpenSimExtras {
    /// Read from SimulatorFeatures' "OpenSimExtras" map.
    pub fn from_llsd(extras: &aurora_llsd::Llsd) -> Self {
        let grid_url = extras["GridURL"].to_string_value();
        let grid_url_given = !grid_url.trim().is_empty();
        // Only the scheme is stripped, the port and any path stay, as
        // LFSimFeatureHandler does.
        let grid_url = match grid_url.split_once("://") {
            Some((_, rest)) => rest.to_owned(),
            None => grid_url,
        };
        // a positive, finite figure, or nothing (a region's own word on
        // these is trusted no further), capped like OS_MAX_PRIM_SCALE so a
        // ring or a size stays drawable
        let figure = |key: &str| {
            let v = &extras[key];
            match v {
                aurora_llsd::Llsd::Integer(_) | aurora_llsd::Llsd::Real(_) | aurora_llsd::Llsd::String(_) => {
                    let n = v.as_f64() as f32;
                    (n.is_finite() && n > 0.0).then_some(n.min(MAX_REGION_FIGURE))
                }
                _ => None,
            }
        };
        Self {
            grid_url: grid_url.trim().to_owned(),
            grid_url_given,
            search_url: extras["search-server-url"].to_string_value().trim().to_owned(),
            map_url: extras["map-server-url"].to_string_value().trim().to_owned(),
            avatar_picker_url: extras
                .has("avatar-picker-url")
                .then(|| extras["avatar-picker-url"].to_string_value().trim().to_owned()),
            destination_guide_url: extras
                .has("destination-guide-url")
                .then(|| extras["destination-guide-url"].to_string_value().trim().to_owned()),
            whisper_range: figure("whisper-range"),
            say_range: figure("say-range"),
            shout_range: figure("shout-range"),
            min_prim_scale: figure("MinPrimScale"),
            max_prim_scale: figure("MaxPrimScale"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum NetEvent {
    /// GrantGodlikePowers: the god level the region gives us (0: none,
    /// 200 and more: an administrator of the grid or of the region).
    GodLevel(u8),
    /// OpenRegionInfo's MaxLinkCount, in children (LLWorld::setMaxLinkedPrims).
    RegionLinkLimit {
        handle: RegionHandle,
        max_children: Option<u32>,
    },
    /// OpenRegionInfo, whole: the Region / Estate window's "Region
    /// settings" tab (Aurora-Sim based grids).
    OpenRegionSettings {
        handle: RegionHandle,
        settings: Box<crate::open_region::OpenRegionSettings>,
    },
    /// The mute list (LLMuteList): downloaded file, keep the cached copy, or
    /// empty on the server.
    MuteList(crate::social::MuteListSource),
    /// Groups the agent belongs to (AgentGroupDataUpdate; added or updated).
    Groups(Vec<crate::social::GroupMembership>),
    /// The agent left / was removed from a group (AgentDropGroup).
    GroupDropped(Uuid),
    /// Our active group and its title (AgentDataUpdate; nil = none).
    ActiveGroup {
        id: Uuid,
        name: String,
        title: String,
    },
    /// A friend ended the friendship (TerminateFriendship from the simulator).
    FriendshipTerminated(Uuid),
    /// A resident offers their calling card (process_offer_callingcard):
    /// who, the transaction, and the region whose simulator gets the answer.
    CallingCardOffered {
        from: Uuid,
        transaction: Uuid,
        handle: RegionHandle,
    },
    /// Our calling card was accepted or declined (AcceptCallingCard /
    /// DeclineCallingCard from the simulator).
    CallingCardAnswered {
        accepted: bool,
    },
    /// First message of a group / conference chat session (ChatterBoxInvitation).
    SessionInvite(crate::social::SessionInvite),
    /// Reply to a session we started (ChatterBoxSessionStartReply).
    SessionStarted {
        temp_session: Uuid,
        session: Uuid,
        success: bool,
        error: String,
        agents: Vec<crate::social::SessionAgent>,
    },
    /// Participants joined / left a session (ChatterBoxSessionAgentListUpdates).
    SessionAgents {
        session: Uuid,
        agents: Vec<crate::social::SessionAgent>,
    },
    /// A session event failed (ChatterBoxSessionEventReply, e.g. muted by a moderator).
    SessionError {
        session: Uuid,
        event: String,
        error: String,
    },
    /// The server closed a session (ForceCloseChatterBoxSession).
    SessionClosed {
        session: Uuid,
        reason: String,
    },
    /// The ReadOfflineMsgs capability failed: Firestorm then asks by
    /// message (`NetCommand::RequestOfflineMessagesLegacy`).
    OfflineMessagesFailed,
    /// Answer of a `NetCommand::ChatServiceRequest`. `status` is the HTTP
    /// status, 0 for a transport failure (timeout, connection) and 499 for
    /// an LLSD body that does not parse, as LLCoreHttpUtil reports them.
    /// `body` is the LLSD of a success only; an array root (the list) is
    /// given as it is.
    ChatServiceResponse {
        id: u64,
        status: u16,
        body: Option<aurora_llsd::Llsd>,
    },
    /// An offline group invitation was accepted by capability: the group
    /// list is to ask again.
    OfflineGroupInviteAccepted(Uuid),
    /// Answer of the ChatSessionRequest capability (None = failed;
    /// `not_found`: the server answered 404, the session is gone).
    ChatSessionReply {
        method: crate::social::SessionMethod,
        session: Uuid,
        result: Option<aurora_llsd::Llsd>,
        not_found: bool,
    },
    /// A "mute update" of `NetCommand::ModerateText` failed
    /// (LLIMSpeakerMgr::moderationActionCoro); `forbidden` when the server
    /// answered 403, we are not a moderator of the session.
    SessionModerationFailed {
        session: Uuid,
        forbidden: bool,
    },
    /// Someone calls us (ChatterBoxInvitation with "voice").
    VoiceInvite(crate::social::VoiceInvite),
    /// Answer of a voice call request: the body, or the HTTP status of the
    /// failure (0 = no capability / no reply).
    CallReply {
        method: crate::social::CallMethod,
        session: Uuid,
        result: Result<aurora_llsd::Llsd, u16>,
    },
    /// New voice channel of a session (ChatterBoxSessionUpdate with
    /// "voice_channel_info"): a call in progress moves to it.
    SessionVoiceChannel {
        session: Uuid,
        info: aurora_llsd::Llsd,
    },
    LoginProgress {
        message: String,
        fraction: f32,
    },
    /// `bad_credentials`: refused for the user name / password (reason "key").
    /// `previous_session`: the grid is still logging out a previous session
    /// of this account (reason "presence", LoginError::previous_session).
    /// `tos_required` / `critical_required`: the Terms of Service to accept
    /// (reason "tos") or a message to read (reason "critical"), each with
    /// its own flag in the next request; `error` is then the server's text.
    /// `next_server`: the login server sends the login on to this other
    /// server (`LoginError::NextServer`), which the user agrees to first.
    /// `unencrypted_server`: the login would go to this server over plain
    /// `http` (`LoginError::Unencrypted`), which the user agrees to first.
    LoginFailed {
        error: String,
        mfa_required: bool,
        tos_required: bool,
        critical_required: bool,
        bad_credentials: bool,
        previous_session: bool,
        next_server: Option<String>,
        unencrypted_server: Option<String>,
    },
    /// The login was cancelled by hand before the login server answered
    /// (`NetClient::cancel_login`): nothing was sent, the session is over.
    LoginCanceled,
    LoggedIn(Arc<LoginResponse>),
    /// A simulator circuit was established (main or neighbor).
    RegionHandshake(Arc<RegionInfo>),
    /// The agent's main region changed (login, teleport, crossing).
    MainRegionChanged {
        handle: RegionHandle,
    },
    AgentMovementComplete {
        handle: RegionHandle,
        position: Vec3,
        look_at: Vec3,
    },
    /// SoundTrigger: a sound played once at a place (llTriggerSound,
    /// collisions, gestures).
    SoundTrigger {
        sound: Uuid,
        owner: Uuid,
        object: Uuid,
        parent: Uuid,
        handle: RegionHandle,
        /// Region-local position.
        position: Vec3,
        gain: f32,
    },
    /// AttachedSound: llPlaySound / llLoopSound on an object.
    AttachedSound {
        object: Uuid,
        sound: Uuid,
        owner: Uuid,
        gain: f32,
        flags: u8,
    },
    /// AttachedSoundGainChange (llAdjustSoundVolume).
    AttachedSoundGain {
        object: Uuid,
        gain: f32,
    },
    /// PreloadSound: sounds an object is about to play.
    PreloadSounds(Vec<SoundPreload>),
    /// An avatar's look-at target (ViewerEffect, LLHUDEffectLookAt): the
    /// target object and the offset from it, or a global position when the
    /// object is nil.
    LookAt {
        effect: Uuid,
        source: Uuid,
        target: Uuid,
        offset: [f64; 3],
        kind: u8,
        duration: f32,
    },
    /// Selection/grab target driving LLEditingMotion (LLHUDEffectPointAt).
    PointAt {
        effect: Uuid,
        source: Uuid,
        target: Uuid,
        offset: [f64; 3],
        kind: u8,
        duration: f32,
    },
    /// An avatar asks the others to reset its skeleton (ViewerEffect,
    /// LLHUDEffectResetSkeleton::unpackData): `source` is the sender, `target`
    /// the object to reset (the sender itself when the packet names none).
    ResetSkeleton {
        source: Uuid,
        target: Uuid,
        animations: bool,
    },
    /// A selection or give beam (ViewerEffect, LLHUDEffectSpiral of type
    /// LL_HUD_EFFECT_BEAM): from `source` to the `target` object, or to the
    /// global `position` when the target is nil; the sender's RGBA colour,
    /// shown for `duration` seconds unless sent again.
    Beam {
        effect: Uuid,
        source: Uuid,
        target: Uuid,
        position: [f64; 3],
        color: [u8; 4],
        duration: f32,
    },
    /// TeleportLocal (a teleport inside the current region), sent just before
    /// its AgentMovementComplete: whether the simulator says we are flying.
    TeleportLocal {
        flying: bool,
    },
    Capabilities {
        handle: RegionHandle,
        caps: Arc<HashMap<String, String>>,
    },
    /// A region's answer to the GET of `AvatarRenderInfo` with both counts
    /// (render_info.rs): of the viewers around that report on us,
    /// `over_limit` draw our avatar as a silhouette.
    AvatarRenderInfo {
        handle: RegionHandle,
        visibility: crate::render_info::Visibility,
    },
    /// The SimulatorFeatures World holds for a region came from a circuit
    /// that is gone, and the one still holding the handle cannot ask its
    /// own yet: they go back to a region's before any answer.
    SimulatorFeaturesUnknown {
        handle: RegionHandle,
    },
    /// SimulatorFeatures of a region (voice server type: "webrtc" / "vivox",
    /// RenderMaterials limits read by LLViewerRegion::resetMaterialsCapThrottle
    /// and getMaxMaterialsPerTransaction; `None` = not given by the region).
    SimulatorFeatures {
        handle: RegionHandle,
        /// AnimatedObjects / AnimatedObjectMaxTris (LLViewerObject::getAnimatedObjectMaxTris).
        animated_object_max_tris: u32,
        voice_server_type: String,
        avatar_hover_height: bool,
        /// "RenderMaterialsCapability": requests per second.
        materials_rate: Option<f32>,
        /// "MaxMaterialsPerTransaction": material ids per request.
        materials_max: Option<u32>,
        /// "LSLSyntaxId": the LSL keywords in use (lsl_syntax.rs); nil
        /// when the region names none.
        lsl_syntax_id: Uuid,
        /// "LuaScriptsEnabled": the region runs SLua scripts.
        lua_scripts: bool,
        /// "OpenSimExtras" "GridStatusRSS" and "GridStatus": an OpenSim
        /// grid's status feed and page (Help › Grid status); empty when
        /// not given, always on Second Life.
        grid_status_feed: String,
        grid_status_page: String,
        /// "OpenSimExtras" "currency-base-uri": the region's own currency
        /// helper, ahead of the grid's (LFSimFeatureHandler's
        /// mHelperUriOverride); empty when not given.
        currency_base_uri: String,
        /// The rest of an OpenSim region's "OpenSimExtras" this viewer uses.
        opensim: OpenSimExtras,
        /// "OpenSimExtras" "currency": the region's own money symbol
        /// (mCurrencySymbolOverride); empty when not given.
        currency_symbol: String,
        /// "OpenSimExtras" "ExportSupported": the region honours the export
        /// permission (LFSimFeatureHandler::simSupportsExport).
        export_supported: bool,
        /// "GroupChatPostLinksEnabled": the region applies the group ability
        /// to post links in chat (LLViewerRegion::groupChatPostLinksEnabled).
        group_chat_post_links: bool,
        /// "GameControlEnabled": the region reads GameControlData
        /// (LLViewerRegion::gameControlEnabled).
        game_control: bool,
        /// "MaxAgentAttachments": an OpenSim region's attachment limit
        /// (LLAgentBenefits::getAttachmentLimit), None when it names none: 38.
        /// Not read on Second Life, whose limit is the login's benefit.
        max_agent_attachments: Option<u32>,
    },
    /// SimStats' LL_SIM_STAT_FPS of any region (process_sim_stats): the
    /// simulator's frame rate, which paces GameControlData
    /// (LLGameControl::setServerFrameRate).
    SimFrameRate(f32),
    /// The default object permissions' post ended (updateCapCoro): sent, or
    /// given up after its retries with the reason of the last failure.
    DefaultObjectPermsSent {
        result: Result<(), String>,
    },
    HoverHeightUpdated {
        region: RegionHandle,
        request: u64,
        success: bool,
    },
    ObjectUpdates {
        handle: RegionHandle,
        objects: Vec<ObjectUpdate>,
    },
    /// Objects the region has only named by local id and CRC, read from the
    /// object cache: `ObjectUpdates` follows for one the region sends itself.
    SavedObjects {
        handle: RegionHandle,
        objects: Vec<ObjectUpdate>,
    },
    /// Objects the region had sent and has only named again, by local id and
    /// CRC: nothing of them has changed. Just before the `ObjectUpdates` that
    /// repeats them from the object cache.
    ObjectsUnchanged {
        handle: RegionHandle,
        local_ids: Vec<u32>,
    },
    /// What the region has at local ids of the `NetCommand::CheckObjects` of
    /// this number, just before the `ObjectUpdates` of the same message.
    ObjectsAnswered {
        handle: RegionHandle,
        check: u64,
        objects: Vec<ObjectUpdate>,
    },
    TerseUpdates {
        handle: RegionHandle,
        updates: Vec<TerseUpdate>,
    },
    ObjectsKilled {
        handle: RegionHandle,
        local_ids: Vec<u32>,
    },
    /// GLTF material overrides of one object (GenericStreamingMessage
    /// 0x4175, LLGLTFMaterialList::applyOverrideMessage): every message
    /// replaces all the object's overrides; `sides` = (face, `od` entry),
    /// empty clears them. Also replayed from the object cache on a hit.
    GltfOverrides {
        handle: RegionHandle,
        local_id: u32,
        sides: Vec<(u8, aurora_llsd::Llsd)>,
    },
    Terrain {
        handle: RegionHandle,
        patches: Vec<TerrainPatch>,
    },
    Wind {
        handle: RegionHandle,
        grid: Box<crate::terrain::WindGrid>,
    },
    Chat(ChatMessage),
    /// An avatar in earshot starts or stops typing in the nearby chat: the
    /// empty START_TYPING / STOP_TYPING lines its viewer sends
    /// (process_chat_from_simulator → LLVOAvatar::startTyping / stopTyping),
    /// whether or not it plays the typing animation.
    NearbyTyping {
        avatar: Uuid,
        typing: bool,
    },
    InstantMessage(InstantMessage),
    Appearance(AvatarAppearance),
    Sun(SunInfo),
    CoarseLocations {
        handle: RegionHandle,
        positions: Vec<(Uuid, Vec3)>,
    },
    RegionRemoved {
        handle: RegionHandle,
    },
    /// TeleportStart, with its TeleportFlags (TELEPORT_FLAGS_DISABLE_CANCEL:
    /// the teleport screen offers no Cancel).
    TeleportStarted {
        flags: u32,
    },
    /// TeleportProgress from the simulator (LL message key, e.g. "sending_dest"),
    /// with its TeleportFlags.
    TeleportProgress {
        message: String,
        flags: u32,
    },
    /// TeleportFinish: the destination region is known, connecting to it.
    TeleportFinished {
        handle: RegionHandle,
        flying: bool,
    },
    /// A named destination lookup completed. The viewer rechecks the pending
    /// action before issuing TeleportTo; resolving a name never teleports.
    TeleportRegionResolved {
        request: Uuid,
        result: Result<RegionHandle, String>,
    },
    /// The answer to `SetMaturityPreference`: the preference the server
    /// kept, or None when the request failed.
    MaturityPreference(Option<u8>),
    /// The HomeLocation capability's answer to `SetHomeLocation`.
    HomeLocation(crate::home::Reply),
    /// A simulator alert about the home location (home.rs), shown in the
    /// viewer's words.
    HomeAlert(crate::home::Alert),
    /// The account's directory settings (UserInfo capability or
    /// UserInfoReply), or why they could not be read.
    UserInfo(Result<crate::user_info::UserInfo, crate::user_info::Error>),
    /// `UpdateUserInfo` did not go through.
    UserInfoUpdateFailed(crate::user_info::Error),
    /// Help › Server release notes: the page to open, or why there is none
    /// (`NetCommand::ServerReleaseNotes`, release_notes.rs).
    ServerReleaseNotes(Result<String, String>),
    Pathfinding {
        request: Uuid,
        region: RegionHandle,
        kind: crate::pathfinding::Kind,
        result: Result<Vec<crate::pathfinding::Row>, crate::pathfinding::Error>,
    },
    /// The region console's output (`SimConsoleResponse`), or Err when the
    /// command did not reach the simulator (sim_console.rs).
    SimConsoleReply(Result<String, String>),
    /// The LSL keywords of a syntax id (`NetCommand::FetchLslSyntax`).
    LslSyntax {
        id: Uuid,
        keywords: Result<Vec<crate::lsl_syntax::Keyword>, String>,
        /// The region's SLua keywords (ScriptDefinitions); None keeps the
        /// bundled ones.
        lua: Option<Vec<crate::lsl_syntax::Keyword>>,
    },
    /// A nearby voice moderation request failed (voice_moderation.rs);
    /// `everyone` for mute / unmute all.
    VoiceModerationFailed {
        everyone: bool,
    },
    /// A teleport refused or failed (`teleport_failed.rs`): `reason` is the
    /// simulator's text, `code` the id the viewer looks up for its own
    /// wording (AlertInfo's Message, else the reason, which may be empty),
    /// `region` its REGION_NAME. `code` is None for the viewer's own
    /// failures: they get no CouldNotTeleportReason popup.
    TeleportFailed {
        reason: String,
        code: Option<String>,
        region: String,
    },
    /// The TeleportFailed that follows is a refusal for the destination's
    /// content rating (teleport_access.rs): the viewer may offer to change
    /// the preference instead of reporting the reason.
    TeleportAccessBlocked(crate::teleport_access::AccessBlocked),
    Alert {
        message: String,
    },
    /// The agent's region will restart (AlertInfo RegionRestartMinutes /
    /// RegionRestartSeconds, or OpenSim's `/RESTART_X_…`; region_restart.rs).
    RegionRestart(crate::region_restart::Notice),
    /// "Region restart cancelled." (region_restart.rs).
    RegionRestartCancelled,
    /// ScriptControlChange: controls scripts take or release, each block
    /// (take, controls, pass on to the avatar), for
    /// `script_controls::ScriptControls::apply`.
    ScriptControlChange(Vec<(bool, u32, bool)>),
    Disconnected {
        reason: String,
        /// The link was lost (silence, event queue, region gone) rather
        /// than ended by the grid (kicked): offering to reconnect makes sense.
        lost: bool,
    },
    LoggedOut,
    /// Agent names resolved (id, first, last).
    Names(Vec<(Uuid, String, String)>),
    /// GetDisplayNames answer (People API): resolved names, ids it could not
    /// resolve, and the Cache-Control max-age of the reply (seconds).
    DisplayNames {
        names: Vec<AvatarNameData>,
        bad_ids: Vec<Uuid>,
        max_age: Option<u64>,
    },
    /// GetDisplayNames request failed (HTTP error): fall back to legacy names.
    DisplayNamesFailed(Vec<Uuid>),
    /// DisplayNameUpdate (event queue): an avatar changed its display name.
    DisplayNameUpdate {
        name: AvatarNameData,
        old_display_name: String,
    },
    /// Answer to our display name change (SetDisplayNameReply on the event
    /// queue, or the POST failing): HTTP-like status, reason, and `content`
    /// (display_name, error_tag, error_description).
    SetDisplayNameReply {
        status: i32,
        reason: String,
        content: aurora_llsd::Llsd,
    },
    FriendsOnline {
        ids: Vec<Uuid>,
        online: bool,
    },
    Balance(i32),
    /// The outcome of a transaction, from a MoneyBalanceReply whose
    /// TransactionInfo names one (TransactionType 0 is a plain balance
    /// update). Sent before the new balance.
    MoneyTransaction {
        /// MoneyData TransactionID: the simulator may send a reply twice.
        id: Uuid,
        success: bool,
        kind: i32,
        source: Uuid,
        source_group: bool,
        dest: Uuid,
        dest_group: bool,
        amount: i32,
        /// TransactionInfo ItemDescription: the item sold, or the message
        /// of a gift ("Payment" when none).
        item: String,
        description: String,
    },
    /// MoneyBalanceReply's land: m² the account may hold (tier) and m² it
    /// holds (LLStatusBar::setLandCredit / setLandCommitted).
    LandHoldings {
        credit: i32,
        committed: i32,
    },
    /// Answer of the land helper to `LandToolPreflight`, for the billable
    /// area and the L$ asked (so a stale answer can be told apart).
    LandToolPreflight {
        billable_area: i32,
        currency_buy: i32,
        result: Result<crate::land_tool::LandToolInfo, crate::currency::CurrencyError>,
    },
    /// Outcome of `LandToolBuy`: the website side of a land purchase is done
    /// (membership, land use, L$); the ParcelBuy is sent next.
    LandToolPrepared(Result<(), crate::currency::CurrencyError>),
    /// Answer of the currency helper to `CurrencyQuote`; `amount` is the one
    /// asked, so an estimate for a figure typed over can be dropped.
    CurrencyQuote {
        amount: i32,
        result: Result<crate::currency::CurrencyQuote, crate::currency::CurrencyError>,
    },
    /// Outcome of `BuyCurrency`. The new balance follows later, pushed by
    /// the simulator once the purchase is processed.
    CurrencyBought(Result<(), crate::currency::CurrencyError>),
    /// `result["environment"]` from the ExtEnvironment capability (region
    /// or parcel; `environment["parcel_id"]` tells which). `handle` and
    /// `parcel_id` are what was requested (-1: the region), so the viewer
    /// can drop answers for a region or parcel the agent has left.
    Environment {
        handle: RegionHandle,
        parcel_id: i32,
        environment: aurora_llsd::Llsd,
    },
    /// llDialog / llTextBox menu from a script.
    ScriptDialog {
        /// Exact simulator endpoint retained by process_script_dialog.
        sender: std::net::SocketAddr,
        object_id: Uuid,
        object_name: String,
        owner_name: String,
        /// The owner's id (the OwnerData block; nil from simulators that
        /// do not send it).
        owner_id: Uuid,
        message: String,
        channel: i32,
        buttons: Vec<String>,
    },
    /// A script asks for permissions (llRequestPermissions), possibly on
    /// behalf of an experience (llRequestExperiencePermissions; nil if not).
    /// `region`: the simulator that asked, which gets the answer
    /// (process_script_question keeps the sender).
    ScriptQuestion {
        task_id: Uuid,
        item_id: Uuid,
        object_name: String,
        owner_name: String,
        questions: i32,
        experience: Uuid,
        region: RegionHandle,
    },
    /// GetExperienceInfo: the details of the experiences asked for (unknown
    /// ones when they could not be read).
    ExperienceInfo(Vec<crate::experience::ExperienceDetails>),
    /// ExperienceEvent's permission-4 event, with the experience in its invoice.
    ExperienceAttachment {
        experience: Uuid,
        object_name: String,
    },
    /// PushExpEnvironment: an experience script pushes or clears an
    /// environment (`action`, `action_data`), the experience in the invoice.
    ExperienceEnvironment {
        experience: Uuid,
        message: aurora_llsd::Llsd,
    },
    /// ExperienceQuery: the experiences asked for that the parcel does not
    /// allow.
    ExperiencesRefused {
        handle: RegionHandle,
        parcel: i32,
        experiences: Vec<Uuid>,
    },
    /// Any ExperienceEvent (LLExperienceLogDispatchHandler), for the log.
    ExperienceLog(ExperienceLogEvent),
    /// GroupExperiences: the experiences a group owns (empty on a failure).
    GroupExperiences {
        group: Uuid,
        ids: Vec<Uuid>,
    },
    /// One list of the "My Experiences" window (None when it could not be read).
    ExperienceList {
        kind: crate::experience::ExperienceListKind,
        ids: Option<Vec<Uuid>>,
    },
    /// ExperiencePreferences: the agent's permission for an experience after
    /// reading or changing it.
    ExperiencePermission {
        experience: Uuid,
        change: crate::experience::ExperiencePermissionChange,
        result: Result<crate::experience::ExperiencePermission, String>,
    },
    /// IsExperienceAdmin, with the region's UpdateExperience capability:
    /// the agent may edit the experience.
    ExperienceAdmin {
        experience: Uuid,
        admin: bool,
    },
    /// UpdateExperience's answer.
    ExperienceUpdated {
        experience: Uuid,
        result: Result<crate::experience::ExperienceUpdate, String>,
    },
    /// AvatarSitResponse: the seat's camera (llSetCameraEyeOffset /
    /// llSetCameraAtOffset, seat-relative) and llForceMouselook.
    SitResponse {
        object: Uuid,
        camera_eye: Vec3,
        camera_at: Vec3,
        force_mouselook: bool,
        /// The simulator asks for the autopilot walk to the seat; the
        /// session sits us at once instead (AgentSit).
        auto_pilot: bool,
        /// SitRotation: where the walk would leave the avatar facing.
        sit_rotation: glam::Quat,
    },
    /// CameraConstraint: plane (normal, distance) between our head and
    /// the camera, region coordinates.
    CameraConstraint(glam::Vec4),
    /// llSetCameraParams: wire property IDs (llfollowcamparams.h) and values.
    /// Position / focus components are relative to the sending region.
    SetFollowCam {
        handle: RegionHandle,
        object: Uuid,
        properties: Vec<(i32, f32)>,
    },
    /// llClearCameraParams: remove this source, exposing the previous one.
    ClearFollowCam {
        object: Uuid,
    },
    /// llLoadURL.
    LoadUrl {
        object_name: String,
        object_id: Uuid,
        /// The object's owner, a resident or a group (OwnerIsGroup).
        owner_id: Uuid,
        owner_is_group: bool,
        message: String,
        url: String,
    },
    /// The simulator asks for a web window on this URL (llOpenFloater, the
    /// "URLFloater" GenericMessage; `url_floater.rs`).
    UrlFloater {
        url: String,
    },
    /// llMapDestination (ScriptTeleportRequest): a place to show on the
    /// world map. Despite its name it never teleports by itself.
    ScriptTeleportRequest {
        object_name: String,
        region: String,
        position: Vec3,
        /// `beacon::SHOW_MAP` / `beacon::FOCUS_MAP`.
        flags: u32,
    },
    /// MeanCollisionAlert: residents who bumped us, pushed us or hit us
    /// with an object (process_mean_collision_alert_message).
    MeanCollisions(Vec<MeanCollision>),
    /// Avatar profile data (AgentProfile / AvatarPropertiesReply).
    AvatarProfile(Box<crate::profile::AvatarProfile>),
    /// A profile's picks, where `AgentProfile` is missing (AvatarPicksReply,
    /// to the generic "avatarpicksrequest").
    AvatarPicks {
        target: Uuid,
        picks: Vec<(Uuid, String)>,
    },
    /// Our notes about an avatar (AvatarNotesReply, to "avatarnotesrequest").
    AvatarNotes {
        target: Uuid,
        notes: String,
    },
    /// An avatar's groups (AvatarGroupsReply, sent with AvatarPropertiesReply).
    AvatarGroups {
        avatar: Uuid,
        groups: Vec<crate::profile::ProfileGroup>,
    },
    /// PickInfoReply.
    PickInfo(Box<crate::PickInfo>),
    /// AvatarClassifiedReply: an avatar's classifieds (id, name).
    AvatarClassifieds {
        target: Uuid,
        list: Vec<(Uuid, String)>,
    },
    /// ClassifiedInfoReply.
    ClassifiedInfo(Box<crate::ClassifiedInfo>),
    /// The answer of SearchStatRequest for one of our classifieds.
    ClassifiedStats {
        id: Uuid,
        stats: crate::profile::ClassifiedStats,
    },
    /// ParcelInfoReply (LLRemoteParcelInfoProcessor).
    ParcelInfo(Box<crate::ParcelSummary>),
    /// One reply packet of a directory search (Dir*Reply).
    DirReply(Box<crate::search::DirReply>),
    /// EventInfoReply (LLEventInfo).
    EventInfo(Box<crate::search::EventInfo>),
    /// GroupProfileReply (LLGroupMgr::processGroupPropertiesReply).
    GroupProfile(Box<crate::search::GroupProfile>),
    /// Members of a group: one GroupMembersReply packet, or the whole list
    /// of the GroupMemberData capability.
    GroupMembers(Box<crate::groups::MembersPage>),
    /// A GroupMemberData request that failed or came back empty
    /// (groupMembersRequestCoro clears `mMemberRequestInFlight` whatever the
    /// outcome), so that the next queued request can go out.
    GroupMembersFailed {
        request: uuid::Uuid,
    },
    /// Roles of a group (GroupRoleDataReply, one packet).
    GroupRoles(Box<crate::groups::RolesPage>),
    /// Role / member pairs of a group (GroupRoleMembersReply, one packet).
    GroupRoleMembers(Box<crate::groups::RoleMembersPage>),
    /// The titles we can wear in a group (GroupTitlesReply).
    GroupTitles {
        group: Uuid,
        request: Uuid,
        titles: Vec<crate::groups::GroupTitle>,
    },
    /// The notice list of a group (GroupNoticesListReply, one packet).
    GroupNotices {
        group: Uuid,
        notices: Vec<crate::groups::NoticeSummary>,
    },
    /// JoinGroupReply / LeaveGroupReply.
    GroupJoined {
        group: Uuid,
        success: bool,
    },
    GroupLeft {
        group: Uuid,
        success: bool,
    },
    /// CreateGroupReply: the new group, or the server's reason for refusing
    /// it (LLGroupMgr::processCreateGroupReply).
    GroupCreated {
        group: Uuid,
        success: bool,
        message: String,
    },
    /// EjectGroupMemberReply.
    GroupEjected {
        group: Uuid,
        success: bool,
    },
    /// The ban list of a group (GroupAPIv1): residents and ban dates.
    GroupBanList {
        group: Uuid,
        bans: Vec<(Uuid, f64)>,
    },
    /// One group of a `BanInGroups`: whether the server took the ban (or
    /// its lifting).
    GroupBanInGroup {
        group: Uuid,
        agent: Uuid,
        ban: bool,
        ok: bool,
    },
    /// The group's parcels and land totals (PlacesReply), one packet.
    GroupLand(Box<crate::group_money::GroupLandReply>),
    /// A page of the group's accounts (GroupAccount…Reply), one packet.
    GroupAccount(Box<crate::group_money::AccountReply>),
    /// Land types of the grid, (ProductSKU, description) (ProductInfoRequest).
    ProductInfo(Vec<(String, String)>),
    /// RegionIDAndHandleReply (LLLandmark::processRegionIDAndHandle).
    RegionIdHandle {
        region_id: Uuid,
        handle: RegionHandle,
    },
    /// Answer to NetCommand::RemoteParcelRequest (same handle and position).
    RemoteParcel {
        handle: RegionHandle,
        position: Vec3,
        result: Result<Uuid, crate::land::RemoteParcelError>,
    },
    /// ChangeUserRights: `agent` changed the rights it grants to each
    /// (related avatar, rights); `agent` = us when we changed ours.
    UserRights {
        agent: Uuid,
        rights: Vec<(Uuid, i32)>,
    },
    /// Saving a profile field failed (AgentProfile PUT).
    ProfileSaveFailed {
        target: Uuid,
        reason: String,
    },
    /// A region's water height changed (RegionInfo).
    WaterHeight {
        handle: RegionHandle,
        height: f32,
    },
    /// A region's `REGION_FLAGS_*` and object capacity (SimStats, about
    /// once a second; LLViewerRegion::setRegionFlags / setMaxTasks).
    RegionFlags {
        handle: RegionHandle,
        flags: u32,
        max_tasks: u32,
    },
    /// Agent health in percent (HealthMessage, damage-enabled land).
    Health(f32),
    /// A parcel owner or an estate manager froze the agent, or released it
    /// (ViewerFrozenMessage).
    Frozen(bool),
    /// Who froze or released the agent (AvatarFrozen… alerts, freeze.rs).
    FreezeAlert(crate::freeze::Alert),
    /// The parcel the agent stands on (main region).
    AgentParcel(Arc<ParcelInfo>),
    /// An agent parcel notification was accepted, after its AgentParcel: the
    /// agent entered `local_id`, or the simulator sent it again because its
    /// settings changed (LLAgent::changeParcels). Not a selection or a hover
    /// reply that refreshes the agent's parcel.
    AgentParcelChanged {
        handle: RegionHandle,
        local_id: i32,
    },
    /// A pushed spatial voice change; other local parcel state stays intact.
    ParcelVoiceInfo {
        handle: RegionHandle,
        local_id: i32,
        allowed: bool,
        use_estate: Option<bool>,
    },
    /// About Land: selected parcel, its lists, covenant... (land.rs).
    Land(crate::land::LandEvent),
    /// Region / Estate window (estate.rs).
    Estate(crate::estate::EstateEvent),
    /// ParcelMediaCommandMessage: llParcelMediaCommandList (flags of the
    /// PARCEL_MEDIA_COMMAND_* bits, command, time).
    ParcelMediaCommand {
        flags: u32,
        command: u32,
        time: f32,
    },
    /// ParcelMediaUpdate: new media of the agent parcel (sent to one agent).
    ParcelMediaUpdate {
        url: String,
        media_id: Uuid,
        auto_scale: bool,
        mime: String,
        desc: String,
        width: i32,
        height: i32,
        looping: bool,
    },
    /// MapBlockReply: regions of the world map (`null_sims` when the reply
    /// answered a "return non-existent" request).
    MapBlocks {
        blocks: Vec<MapBlock>,
        null_sims: bool,
    },
    /// ParcelOverlay: quarter `sequence` (0..3) of a region's 4 m parcel
    /// grid, one byte per cell (ownership & 0x07, 0x40 west line, 0x80 south line).
    ParcelOverlay {
        handle: RegionHandle,
        /// The region's size in metres, which says how many chunks it has.
        size: (u32, u32),
        sequence: i32,
        data: Vec<u8>,
    },
    /// ParcelProperties with a collision sequence id: the agent nears a
    /// parcel it may not enter (LLViewerParcelMgr::processParcelProperties).
    /// `kind`: 1 banned, 2 not in the group, 3 not on the access list;
    /// `bitmap`: one bit per 4 m cell of the region (x + y * cells).
    ParcelCollision {
        handle: RegionHandle,
        kind: u8,
        use_pass: bool,
        bitmap: Vec<u8>,
    },
    /// MapItemReply: telehubs, agent counts, land for sale, events...
    MapItems {
        item_type: u32,
        items: Vec<MapItem>,
    },
    /// FindAgent answered: where a friend who lets us see them on the map
    /// is (global metres, no height; LLAvatarTracker::processAgentFound).
    AgentFound {
        prey: Uuid,
        x: f64,
        y: f64,
    },
    /// Animations currently playing on an avatar (id, sequence).
    AvatarAnimations {
        avatar: Uuid,
        anims: Vec<(Uuid, i32)>,
        /// AnimationSourceList, aligned with the first entries of `anims`.
        /// Empty for ObjectAnimation (animesh), which has no source blocks.
        sources: Vec<Uuid>,
    },
    InventoryContents(Vec<crate::inventory::FolderContents>),
    /// Complete UDP InventoryDescendents snapshot. Distinct from
    /// [`Self::InventoryContents`] so stale rejection applies while a folder
    /// refetch is in flight, without gating HTTP refetches.
    InventoryUdpContents(Vec<crate::inventory::FolderContents>),
    /// Unsolicited server changes, distinct from snapshots fetched by the client.
    InventoryUpdated {
        folders: Vec<crate::inventory::InvFolder>,
        items: Vec<crate::inventory::InvItem>,
        /// From BulkUpdateInventory (UDP or event queue): a delivery or an
        /// unpack, whose folders the viewer reads at once so they sort by
        /// their contents (#3025). Every other server change leaves it false.
        bulk: bool,
    },
    /// OpenSim InventoryDescendents listing (bought contents and similar).
    /// Carries the listed folder and version so a delayed older listing is
    /// rejected before any folder or item records are applied.
    InventoryDescendents {
        folder_id: Uuid,
        version: i32,
        folders: Vec<crate::inventory::InvFolder>,
        items: Vec<crate::inventory::InvItem>,
    },
    /// Delivery identity follows InventoryUpdated, so observers see its headers.
    InventoryDelivery {
        transaction: Uuid,
        folders: Vec<Uuid>,
    },
    InventoryMoved {
        id: Uuid,
        parent: Uuid,
        folder: bool,
        /// The name the server's MoveInventoryItem gives it, if any.
        name: Option<String>,
    },
    /// The simulator took these out of the inventory (RemoveInventoryItem,
    /// RemoveInventoryFolder, RemoveInventoryObjects).
    InventoryRemoved {
        folders: Vec<Uuid>,
        items: Vec<Uuid>,
    },
    InventoryProgress {
        request: Uuid,
        progress: crate::inventory::operations::Progress,
    },
    InventoryEdited {
        request: Uuid,
        result: Result<crate::inventory::operations::Reply, String>,
    },
    AssetUploaded {
        request: Uuid,
        result: Result<crate::inventory::upload::Receipt, crate::inventory::upload::Error>,
    },
    UploadCost(i32),
    MeshQuoted {
        request: Uuid,
        result: Result<crate::inventory::mesh_upload::Quote, crate::inventory::upload::Error>,
    },
    WearableSaved {
        request: Uuid,
        result: Result<crate::inventory::InvItem, String>,
    },
    InventoryPreview {
        item: Uuid,
        asset: Uuid,
        result: Result<Vec<u8>, String>,
    },
    GestureLoaded {
        item: Uuid,
        asset: Uuid,
        result: Result<aurora_assets::gesture::Gesture, String>,
    },
    TaskNotecardPreview {
        object: Uuid,
        item: Uuid,
        asset: Uuid,
        result: Result<Vec<u8>, String>,
    },
    TaskNotecardSaved {
        request: Uuid,
        object: Uuid,
        item: Uuid,
        result: Result<Uuid, String>,
    },
    ScriptLoaded {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        result: Result<String, String>,
    },
    ScriptExperiences {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        result: crate::scripts::experiences::ScriptExperiences,
    },
    ScriptSaved {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        result: Result<crate::scripts::ScriptSaved, String>,
    },
    BridgeReply {
        request: Uuid,
        result: Result<crate::bridge::Ack, String>,
    },
    BridgeQueryReply {
        request: Uuid,
        result: Result<crate::bridge::query::Reply, String>,
    },
    InventoryThumbnailSource {
        request: Uuid,
        asset: Uuid,
        resize: bool,
        result: Result<Vec<u8>, String>,
    },
    InventoryOperationFailed(String),
    NotecardCopySubmitted {
        editor: Uuid,
        notecard: Uuid,
        result: Result<(), String>,
    },
    NotecardInventoryCopied {
        editor: Uuid,
        notecard: Uuid,
        open: bool,
        result: Result<crate::inventory::InvItem, String>,
    },
    /// The new item of a `NetCommand::CopyInventoryItem`, as the server
    /// created it, or why it never arrived.
    InventoryItemCopied {
        request: Uuid,
        result: Result<crate::inventory::InvItem, String>,
    },
    InventoryMerchant(Result<bool, String>),
    /// The merchant status of the "Marketplace listings" window
    /// (getMerchantStatusCoro).
    MerchantStatus(crate::slm::MerchantStatus),
    /// The answer of an SLM API request.
    Slm {
        request: crate::slm::SlmRequest,
        reply: crate::slm::SlmReply,
    },
    InventoryContentSaved {
        request: Uuid,
        item: Uuid,
        result: Result<crate::inventory::InvItem, String>,
    },
    /// SaveAssetIntoInventory confirms that a detached object's asset is saved.
    AttachmentAssetSaved(Uuid),
    /// An inventory server confirmed creation of this outfit folder.
    OutfitFolderCreated(crate::inventory::InvFolder),
    OutfitUpdated {
        request: Uuid,
        result: Result<Vec<crate::inventory::FolderContents>, String>,
    },
    InventoryFavoriteUpdated {
        item: Uuid,
        result: Result<crate::inventory::InvItem, String>,
    },
    /// Reply to `NetCommand::FetchInventoryTree`: the folder snapshots it
    /// brought, parents first, or why the read failed.
    InventoryTreeFetched {
        request: u64,
        result: Result<Vec<crate::inventory::FolderContents>, crate::inventory::ais::FetchError>,
        /// Session-owned lifetime of the inventory capability used by this read.
        read_scope: Option<std::sync::Weak<()>>,
    },
    InventoryFetchFailed {
        folders: Vec<Uuid>,
        /// The server refuses these folders even alone: over its reply limit.
        too_big: bool,
        /// The HTTP status the refusal carried, when one was read.
        status: Option<u16>,
        read_scope: Option<std::sync::Weak<()>>,
    },
    /// Items fetched by id (FetchInventory2).
    InventoryItems(Vec<crate::inventory::InvItem>),
    /// Original records requested to recover simulator-arrived attachments.
    /// Keep the creation context even if the object detaches before readback.
    AttachmentInventoryItems {
        items: Vec<crate::inventory::InvItem>,
        /// The same read also satisfied ordinary inventory demand.
        coalesced: bool,
    },
    InventoryOrphansFetched {
        request: u64,
        owner: Uuid,
        result: Result<crate::inventory::orphans::Contents, String>,
    },
    /// A locally requested creation, confirmed by its UDP callback.
    InventoryCreated(crate::inventory::InvItem),
    InventoryItemsFailed {
        items: Vec<Uuid>,
        /// Read for a worn attachment (`FetchAttachmentItems`).
        attachment: bool,
        /// The same AIS read also satisfied the other delivery kind.
        coalesced: bool,
    },
    /// Items the server answered do not exist: broken links' originals.
    InventoryItemsMissing {
        items: Vec<Uuid>,
        attachment: bool,
        coalesced: bool,
    },
    /// The main circuit, including changes that reuse a region handle.
    BakeDestination {
        destination: crate::local_bakes::Destination,
        caps: Arc<HashMap<String, String>>,
    },
    /// Answer to `UploadBake`: the new texture.
    BakeUploaded {
        request: Uuid,
        result: Result<Uuid, String>,
    },
    /// Answer to `QueryCachedBakes` (AgentCachedTextureResponse): the
    /// texture the region keeps for each face asked, nil when it has none.
    CachedBakes {
        serial: i32,
        faces: Vec<(u8, Uuid)>,
    },
    /// The simulator lacks one of our bakes (RebakeAvatarTextures): the
    /// texture it named, or all of them when it named none.
    RebakeRequested {
        source: crate::local_bakes::Destination,
        texture: Uuid,
    },
    /// Answer to a server appearance (bake) request: success, or the COF
    /// version the server expected.
    AppearanceRequestResult {
        cof_version: i32,
        success: bool,
        expected: Option<i32>,
    },
    /// Answer to `IncrementCofVersion`: the folder's new version, None when
    /// the region has no such capability or every attempt failed.
    CofVersionIncremented(Option<i32>),
    /// ObjectProperties / ObjectPropertiesFamily (build tools: selection).
    ObjectProperties(Vec<crate::build::ObjectProps>),
    /// The region's abuse categories: (value, localized label).
    AbuseCategories(Vec<(i32, String)>),
    /// Outcome of `SendAbuseReport` (`Err`: the text to show).
    AbuseReportSent(Result<(), String>),
    /// llSetPayPrice values for the clicked object.
    PayPrice {
        object: Uuid,
        default: i32,
        buttons: Vec<i32>,
    },
    /// Reply to BuildCmd::Cap (`Err` holds the HTTP / LLSD error).
    CapReply {
        tag: u64,
        result: Result<aurora_llsd::Llsd, String>,
    },
    /// An object's inventory: capability RequestTaskInventory, or
    /// RequestTaskInventory → ReplyTaskInventory → Xfer of the listing file
    /// (LLViewerObject::loadTaskInvLLSD / loadTaskInvFile). `serial`: the
    /// simulator's inventory serial when given. Items include the
    /// "Contents" root folder (`is_folder`).
    TaskInventory {
        object: Uuid,
        serial: Option<i16>,
        result: Result<Vec<crate::build::TaskItem>, String>,
    },
    /// ScriptRunningReply (and the event queue's VM flags when given).
    ScriptRunning {
        object_id: Uuid,
        item_id: Uuid,
        running: bool,
        compile: Option<crate::scripts::CompileTarget>,
    },
    /// ObjectPhysicsProperties (event queue): physics shape and material
    /// values of selected prims, by their local ids in region `handle`.
    PhysicsProperties {
        handle: RegionHandle,
        prims: Vec<(u32, crate::build::PhysicsParams)>,
    },
    /// ParcelProperties answering a ParcelPropertiesRequest of the build
    /// tools (sequence ≥ 1, LLViewerParcelMgr's selection), any region.
    SelectedParcel {
        handle: RegionHandle,
        sequence: i32,
        parcel: std::sync::Arc<ParcelInfo>,
    },
    /// ParcelProperties of the parcel under the pointer
    /// (HOVERED_PARCEL_SEQ_ID: the world's hover tips), any region.
    HoverParcel {
        handle: RegionHandle,
        parcel: std::sync::Arc<ParcelInfo>,
    },
    /// A bake reassembled from the simulator's UDP image packets
    /// (`ImageData` / `ImagePacket`). `None`: `ImageNotInDatabase`, or
    /// packets that never added up to the size announced, given up after a
    /// few tries.
    HostImage {
        id: Uuid,
        region: u64,
        generation: u64,
        bytes: Option<Vec<u8>>,
    },
    /// A bake answered `None` above whose region is on another circuit now:
    /// that one may have it.
    HostImageReopened {
        id: Uuid,
        region: u64,
        generation: u64,
    },
}

/// One avatar record of the People API (GetDisplayNames "agents" entries,
/// DisplayNameUpdate "agent"), as read by LLAvatarName::fromLLSD.
#[derive(Debug, Clone, Default)]
pub struct AvatarNameData {
    pub id: Uuid,
    /// Account name ("jane.doe", or "janedoe" for Resident names).
    pub username: String,
    pub display_name: String,
    pub legacy_first: String,
    pub legacy_last: String,
    /// No display name chosen: the display name is built from the username.
    pub is_default: bool,
    /// Unix time before which the display name cannot be changed again.
    pub next_update: f64,
}

impl AvatarNameData {
    pub fn from_llsd(v: &aurora_llsd::Llsd) -> AvatarNameData {
        let mut d = AvatarNameData {
            id: v["id"].as_uuid(),
            username: v["username"].to_string_value(),
            display_name: v["display_name"].to_string_value(),
            legacy_first: v["legacy_first_name"].to_string_value(),
            legacy_last: v["legacy_last_name"].to_string_value(),
            is_default: v["is_display_name_default"].as_bool(),
            next_update: v["display_name_next_update"].as_f64(),
        };
        // older People API replies name it "sl_id"
        if d.username.is_empty() {
            d.username = v["sl_id"].to_string_value();
        }
        // some avatars have no explicit display name: force a legible one
        if d.display_name.is_empty() {
            d.display_name = d.username.clone();
            d.is_default = true;
        }
        d
    }
}

/// One object to attach from the inventory (point 0 = where it was last worn).
#[derive(Debug, Clone)]
pub struct AttachRequest {
    pub item_id: Uuid,
    pub owner_id: Uuid,
    pub point: u8,
    /// Keep what is already on the point (ATTACHMENT_ADD).
    pub add: bool,
    pub flags: u32,
    pub group_mask: u32,
    pub everyone_mask: u32,
    pub next_owner_mask: u32,
    pub name: String,
    pub desc: String,
}

/// What the simulator sends of its region (LLViewerRegion::setInterestListMode,
/// indra/newview/llviewerregion.cpp, originally LGPL 2.1): the camera's
/// view by default, everything while the 360° photo or Area Search is open,
/// or while avatars left without what they wear are completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InterestListMode {
    #[default]
    Default,
    Capture360,
}

impl InterestListMode {
    /// The capability's `mode` (IL_MODE_DEFAULT, IL_MODE_360).
    pub fn as_str(self) -> &'static str {
        match self {
            InterestListMode::Default => "default",
            InterestListMode::Capture360 => "360",
        }
    }
}

/// LLToolGrab SurfaceInfo: llDetectedTouch* values in region coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchSurface {
    pub uv: Vec3,
    pub st: Vec3,
    pub face: i32,
    pub position: Vec3,
    pub normal: Vec3,
    pub binormal: Vec3,
}
impl Default for TouchSurface {
    fn default() -> Self {
        Self {
            uv: Vec3::new(-1.0, -1.0, 0.0),
            st: Vec3::new(-1.0, -1.0, 0.0),
            face: -1,
            position: Vec3::ZERO,
            normal: Vec3::ZERO,
            binormal: Vec3::ZERO,
        }
    }
}
/// Progress of an outgoing inventory offer on its original reliable circuit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryOfferStatus {
    /// The datagram was handed to the socket, possibly on a retry.
    Transmitted,
    /// The simulator acknowledged that datagram. Acceptance by the resident is separate.
    Acknowledged,
}

#[derive(Debug, Clone)]
pub enum NetCommand {
    /// Send the current language and visibility through its capability.
    UpdateAgentLanguage,
    /// LLVOAvatarSelf::sendHoverHeight: final value, scoped to its region.
    SetHoverHeight {
        region: RegionHandle,
        request: u64,
        value: f32,
    },
    /// The permissions new objects take (LLFloaterPermsDefault): `initial`
    /// at login posts them once per session, when no post succeeded yet
    /// (sendInitialPerms); otherwise they changed and are posted again
    /// (LLFloaterPermsDefault::ok, updateCap).
    SetDefaultObjectPerms {
        masks: crate::caps::ObjectPermMasks,
        initial: bool,
    },
    /// Ask for the mute list (MuteListRequest; CRC of our cached copy, 0 if none).
    RequestMuteList {
        crc: u32,
    },
    /// Add / change a mute list entry (UpdateMuteListEntry; kind = LLMute::EType).
    UpdateMute {
        id: Uuid,
        name: String,
        kind: i32,
        flags: u32,
    },
    /// Remove a mute list entry (RemoveMuteListEntry).
    RemoveMute {
        id: Uuid,
        name: String,
    },
    /// Ask for our groups (AgentDataUpdateRequest).
    RequestGroups,
    /// Ask for the instant messages kept while we were offline, once after
    /// login (LLIMProcessing::requestOfflineMessages: the ReadOfflineMsgs
    /// capability, else RetrieveInstantMessages).
    RequestOfflineMessages,
    /// The same by the RetrieveInstantMessages message only (after
    /// `NetEvent::OfflineMessagesFailed`).
    RequestOfflineMessagesLegacy,
    /// One request of the grid's direct IM history
    /// (LLChatServiceHistory::request, LL viewer 26.5): a GET of the
    /// conversation list when `body` is None, else a POST of one history
    /// page. `url` is the capability of the context the viewer sampled, so
    /// that a region change in between does not send it elsewhere. Answered
    /// by `NetEvent::ChatServiceResponse` with the same `id`.
    ChatServiceRequest {
        id: u64,
        url: String,
        body: Option<aurora_llsd::Llsd>,
    },
    /// Answer a friendship offer received while offline: by the
    /// AcceptFriendship / DeclineFriendship capability, else by message when
    /// it came with a transaction id.
    AnswerOfflineFriendship {
        from: Uuid,
        transaction: Uuid,
        /// Calling cards folder (the message's FolderData).
        folder: Uuid,
        accept: bool,
        /// Our legacy full name, sent with the acceptance.
        agent_name: String,
    },
    /// Answer a group invitation received while offline without a session
    /// id (AcceptGroupInvite / DeclineGroupInvite capability).
    AnswerOfflineGroupInvite {
        group: Uuid,
        accept: bool,
    },
    /// Make a group active, nil for none (ActivateGroup).
    ActivateGroup(Uuid),
    /// Leave a group (LeaveGroupRequest; AgentDropGroup follows).
    LeaveGroup(Uuid),
    /// Receive the notices of a group or not, and list it in our profile or
    /// not (SetGroupAcceptNotices, LLAgent::setUserGroupFlags): both flags
    /// travel together.
    SetGroupFlags {
        group: Uuid,
        accept_notices: bool,
        list_in_profile: bool,
    },
    /// End a friendship (TerminateFriendship).
    TerminateFriendship(Uuid),
    /// Start / stop an animation on our avatar (AgentAnimation: away, busy...).
    AgentAnimation {
        anim: Uuid,
        start: bool,
    },
    /// Start / stop several animations in one AgentAnimation
    /// (LLAgent::sendAnimationRequests); nothing is sent without any.
    AgentAnimations {
        anims: Vec<Uuid>,
        start: bool,
    },
    /// One AO transition, with old stops and new starts in the same message.
    AgentAnimationChanges {
        changes: Vec<(Uuid, bool)>,
    },
    /// Clear the region's animation state overrides of our avatar
    /// (LLAgent::sendAnimationStateReset: a nil animation, stopped).
    AnimationStateReset,
    /// Revoke script permissions in the scripts of an object, or of the whole
    /// region when `target` is its id (LLAgent::sendRevokePermissions).
    RevokePermissions {
        target: Uuid,
        permissions: u32,
    },
    /// Make the region release every control the scripts took
    /// (llTakeControls): Advanced › Release Keys
    /// (LLAgent::forceReleaseControls). The region answers with
    /// ScriptControlChange releases.
    ForceScriptControlRelease,
    /// Accept / decline a session invitation or fetch its history (ChatSessionRequest).
    ChatSession {
        method: crate::social::SessionMethod,
        session: Uuid,
    },
    /// A moderator allows or forbids someone's text in a group chat: the
    /// "mute update" of ChatSessionRequest (LLIMSpeakerMgr::allowTextChat).
    ModerateText {
        session: Uuid,
        agent: Uuid,
        allow: bool,
    },
    /// Voice call request on ChatSessionRequest (credentials, P2P start /
    /// decline); `server_type` is the region's VoiceServerType.
    Call {
        method: crate::social::CallMethod,
        session: Uuid,
        server_type: String,
    },
    Login(Box<LoginRequest>),
    Logout,
    /// The viewer stopped waiting for a teleport or crossing to be confirmed:
    /// agent updates resume, as LLAgent's teleport state back at
    /// TELEPORT_NONE lets send_agent_update through.
    ArrivalGivenUp,
    Chat {
        message: String,
        channel: i32,
        chat_type: ChatType,
    },
    /// One bounded script-protocol answer, including an empty answer.
    /// Unlike user chat this must never be split or redirected.
    ChatReply {
        message: String,
        channel: i32,
    },
    /// A protocol IM response, after query/consent checks rather than user IM policy.
    ImReply {
        to: Uuid,
        message: String,
        busy: bool,
        offline: bool,
    },
    RequestObjects {
        handle: RegionHandle,
        local_ids: Vec<u32>,
    },
    /// Which objects the region has at these local ids, asked before one is
    /// paid or bought (RequestMultipleObjects). `NetEvent::ObjectsAnswered`
    /// has what the region sends for them. The last question alone waits for
    /// an answer, by its number (`check`), and each local id is answered once.
    CheckObjects {
        handle: RegionHandle,
        check: u64,
        local_ids: Vec<u32>,
    },
    TeleportHome,
    /// The teleport screen's Cancel (LLAgent::teleportCancel): TeleportCancel
    /// to the region we are leaving. The simulator may ignore it or get it
    /// too late; a TeleportFinish then still comes.
    TeleportCancel,
    /// The content rating the agent wants (UpdateAgentInformation,
    /// LLAgent::sendMaturityPreferenceToServer); answered by
    /// `NetEvent::MaturityPreference`.
    SetMaturityPreference(u8),
    /// World › Set Home to Here (LLAgent::setStartPosition): the agent's
    /// feet in its region and where it faces, through the HomeLocation
    /// capability (answered by `NetEvent::HomeLocation`) or
    /// SetStartLocationRequest without it.
    SetHomeLocation {
        position: Vec3,
        look_at: Vec3,
    },
    /// The account's directory settings (LLAgent::sendAgentUserInfoRequest),
    /// answered by `NetEvent::UserInfo`.
    RequestUserInfo,
    /// LLAgent::sendAgentUpdateUserInfo: "hidden" or "default", and the
    /// e-mail flag off Second Life only; a failure answers
    /// `NetEvent::UserInfoUpdateFailed`.
    UpdateUserInfo {
        directory_visibility: String,
        im_via_email: Option<bool>,
    },
    /// Fetch the page of the region's ServerReleaseNotes capability,
    /// answered by `NetEvent::ServerReleaseNotes`.
    ServerReleaseNotes,
    FetchPathfinding {
        request: Uuid,
        region: RegionHandle,
        kind: crate::pathfinding::Kind,
    },
    /// One command line for the region console (SimConsoleAsync); the
    /// output comes as `NetEvent::SimConsoleReply`.
    SimConsole(String),
    /// The LSL keywords of the syntax `id`, from the cache folder or the
    /// region's LSLSyntax capability; answered by `NetEvent::LslSyntax`.
    FetchLslSyntax {
        id: Uuid,
        cache_dir: std::path::PathBuf,
    },
    /// Mute or unmute in the region's spatial voice
    /// (SpatialVoiceModerationRequest).
    ModerateVoice {
        target: crate::voice_moderation::Target,
        mute: bool,
    },
    TeleportTo {
        handle: RegionHandle,
        position: Vec3,
        look_at: Vec3,
    },
    /// No connection to the neighbouring regions while true
    /// (FSDisableNeighbourRegionConnections): the viewer sends false while
    /// the agent is outside its region, so that a crossing still connects.
    RefuseNeighbourRegions(bool),
    /// The camera's vertical viewing angle (radians) changed: AgentFOV to the
    /// agent's region now, and only then (LLViewerCamera::setView).
    SetFov(f32),
    /// The interest list mode (LLAgent::changeInterestListMode): posted to
    /// the InterestList capability of every region that has it, and again
    /// to the agent's region when its capabilities arrive while the mode is
    /// not the default (the 360° photo, Area Search).
    SetInterestListMode(InterestListMode),
    /// The regions in the 360 mode whatever `SetInterestListMode` says, the
    /// previous ones put back: those with avatars left without what they
    /// wear. One whose capabilities have not come is told when they do.
    SetInterestListRegions(Vec<RegionHandle>),
    /// Controls that changed enough to be sent now (`NetClient::set_controls`).
    /// Every change of the control flags comes through here, in order: a
    /// key tapped between two ticks of the session is not lost.
    AgentControls(AgentControls),
    /// Send the controls of this frame now, even if nothing moved past the
    /// thresholds (`send_agent_update(true, …)`, force_send): a turn the
    /// viewer made on purpose, such as the Compass's 1° (LLAgent::resetAxes
    /// then send_agent_update in FSAvatarAlignBase::applyRotation).
    ForceAgentUpdate,
    /// GameControlData to the agent's region, unreliable (sendGameControlData,
    /// llappviewer.cpp): the viewer decides when it is due.
    GameControlData(GameControlPacket),
    /// Walk / run toggle (SetAlwaysRun), used for double-tap running.
    SetAlwaysRun(bool),
    /// Our look-at target (ViewerEffect, LLHUDEffectLookAt::packData).
    LookAt {
        effect: Uuid,
        target: Uuid,
        offset: [f64; 3],
        kind: u8,
        duration: f32,
    },
    /// Our selection/grab target (LLHUDEffectPointAt::packData).
    PointAt {
        effect: Uuid,
        target: Uuid,
        offset: [f64; 3],
        kind: u8,
        duration: f32,
    },
    /// Ask the other viewers to reset our skeleton (ViewerEffect,
    /// LLHUDEffectResetSkeleton::packData), and our animations with it.
    ResetSkeleton {
        effect: Uuid,
        target: Uuid,
        animations: bool,
    },
    /// Our selection or give beam (LLHUDEffectSpiral::packData, type
    /// LL_HUD_EFFECT_BEAM): to the `target` object, or to the global
    /// `position` when it is nil.
    Beam {
        effect: Uuid,
        target: Uuid,
        position: [f64; 3],
        color: [u8; 4],
        duration: f32,
    },
    /// An inventory offer (IM_INVENTORY_OFFERED) scoped to this login. The
    /// unbounded receipt channel closes on circuit loss or exhausted retries.
    OfferInventory {
        session: Uuid,
        to: Uuid,
        id: Uuid,
        message: String,
        bucket: Vec<u8>,
        receipt: crossbeam_channel::Sender<InventoryOfferStatus>,
    },
    /// Check reserved originals in this login's inventory after an uncertain offer.
    CheckInventoryOffer {
        session: Uuid,
        items: Vec<Uuid>,
        reply: crossbeam_channel::Sender<crate::inventory::ais::ItemReads>,
    },
    /// Raw IM with a given dialog (offer answers: accepted / declined...).
    SendImDialog {
        to: Uuid,
        dialog: u8,
        id: Uuid,
        message: String,
        bucket: Vec<u8>,
    },
    /// Accept a teleport offer (TeleportLureRequest, LLAgent::doTeleportViaLure):
    /// a god's lure cannot be cancelled.
    AcceptLure {
        lure_id: Uuid,
        godlike: bool,
    },
    AcceptFriendship {
        transaction: Uuid,
        folder: Uuid,
    },
    DeclineFriendship {
        transaction: Uuid,
    },
    /// Give our calling card to an avatar, through the simulator of the
    /// region they are in (LLAvatarGiveCard: OfferCallingCard).
    OfferCallingCard {
        handle: RegionHandle,
        dest: Uuid,
        transaction: Uuid,
    },
    /// Answer a calling card offer, to the simulator that brought it
    /// (callingcard_offer_callback): accepted into `folder` (the Calling
    /// Cards folder), or declined (`None`).
    AnswerCallingCard {
        handle: RegionHandle,
        transaction: Uuid,
        folder: Option<Uuid>,
    },
    ScriptDialogReply {
        /// Reply to the menu's sender (callback_script_dialog). None is
        /// reserved for viewer-originated avatar chat, e.g. bridge discovery.
        sender: Option<std::net::SocketAddr>,
        object_id: Uuid,
        channel: i32,
        index: i32,
        label: String,
    },
    /// Grant script permissions (ScriptAnswerYes; questions = granted bits),
    /// sent to the simulator that asked (`region`).
    ScriptAnswer {
        task_id: Uuid,
        item_id: Uuid,
        questions: i32,
        region: RegionHandle,
    },
    /// GetExperienceInfo for these experiences.
    ExperienceInfo(Vec<Uuid>),
    /// The experiences a group owns (GroupExperiences capability), answered
    /// by NetEvent::GroupExperiences.
    GroupExperiences(Uuid),
    /// The lists of the "My Experiences" window, each answered by
    /// NetEvent::ExperienceList.
    MyExperiences,
    /// ExperiencePreferences: read, allow, block or forget an experience.
    ExperiencePermission {
        experience: Uuid,
        change: crate::experience::ExperiencePermissionChange,
    },
    /// IsExperienceAdmin, answered by NetEvent::ExperienceAdmin.
    ExperienceAdmin(Uuid),
    /// ExperienceQuery: whether these experiences may act on a parcel of
    /// the agent's region, answered by NetEvent::ExperiencesRefused (nothing
    /// comes back when none is refused or the query failed).
    ExperienceQuery {
        handle: RegionHandle,
        parcel: i32,
        experiences: Vec<Uuid>,
    },
    /// UpdateExperience: the package `update_body` built, answered by
    /// NetEvent::ExperienceUpdated.
    UpdateExperience {
        experience: Uuid,
        body: aurora_llsd::Llsd,
    },
    /// Touch an object of a region (ObjectGrab + ObjectDeGrab), like a left
    /// click in SL.
    Touch {
        handle: RegionHandle,
        local_id: u32,
    },
    ObjectGrab {
        handle: RegionHandle,
        local_id: u32,
        offset: Vec3,
        surface: TouchSurface,
    },
    ObjectGrabUpdate {
        handle: RegionHandle,
        object: Uuid,
        offset: Vec3,
        position: Vec3,
        elapsed_ms: u32,
        surface: TouchSurface,
    },
    ObjectRelease {
        handle: RegionHandle,
        local_id: u32,
        surface: TouchSurface,
    },
    RequestTaskInventory {
        handle: RegionHandle,
        local_id: u32,
        object: Uuid,
    },
    /// Sit on an object (AgentRequestSit; `offset` from the clicked object's
    /// render position, along world axes: handle_object_sit / LLPickInfo).
    RequestSit {
        handle: RegionHandle,
        target: Uuid,
        offset: Vec3,
    },
    RequestObjectProperties {
        handle: RegionHandle,
        object: Uuid,
    },
    /// RequestObjectPropertiesFamily with COMPLAINT_REPORT_REQUEST, for the
    /// object an abuse report is about (LLFloaterReporter::getObjectInfo).
    RequestReportObjectProperties {
        handle: RegionHandle,
        object: Uuid,
    },
    /// The abuse categories in this language (AbuseCategories); answered by
    /// `AbuseCategories`, nothing when the region has no such capability.
    RequestAbuseCategories {
        language: String,
    },
    /// Send an abuse report (sendReportViaCaps, else UserReport after the
    /// screenshot's upload); answered by `AbuseReportSent`.
    SendAbuseReport(Box<crate::abuse_report::AbuseReport>),
    RequestPayPrice {
        handle: RegionHandle,
        object: Uuid,
    },
    /// Sent only after the user confirms the displayed price (ObjectBuy).
    /// `group_id` is the agent's active group at that moment (nil for
    /// none): the simulator sets it as the bought object's group.
    BuyObject {
        handle: RegionHandle,
        local_id: u32,
        folder: Uuid,
        sale_type: u8,
        price: i32,
        group_id: Uuid,
    },
    /// Payment to the clicked prim, not directly to its owner.
    PayObject {
        handle: RegionHandle,
        object: Uuid,
        amount: i32,
        description: String,
    },
    /// L$ given to a resident or a group (give_money with TRANS_GIFT):
    /// `message` is the optional payment message, empty for none.
    PayResident {
        to: Uuid,
        group: bool,
        amount: i32,
        message: String,
    },
    /// Profile of an avatar (picture, about text): AgentProfile cap or AvatarPropertiesRequest.
    RequestProfile(Uuid),
    /// Details of a pick (generic "pickinforequest": creator, pick).
    PickInfoRequest {
        creator: Uuid,
        pick: Uuid,
    },
    /// Create or save one of our picks (PickInfoUpdate; the simulator sets
    /// the parcel).
    PickUpdate(Box<crate::PickInfo>),
    PickDelete(Uuid),
    /// An avatar's classifieds (generic "avatarclassifiedsrequest").
    ClassifiedsRequest(Uuid),
    ClassifiedInfoRequest(Uuid),
    ClassifiedDelete(Uuid),
    /// Create or save one of our classifieds (ClassifiedInfoUpdate,
    /// LLPanelProfileClassified::sendUpdate): a new one is paid
    /// `price` L$ by the simulator.
    ClassifiedUpdate(Box<crate::ClassifiedInfo>),
    /// The clicks on one of our classifieds (SearchStatRequest capability).
    ClassifiedStatsRequest(Uuid),
    /// A click to report (SearchStatTracking capability).
    ClassifiedClick {
        kind: crate::profile::ClassifiedClick,
        classified: Box<crate::ClassifiedInfo>,
    },
    /// ParcelInfoRequest (name and region of a pick's parcel, place details).
    ParcelInfoRequest(Uuid),
    /// A directory search (search.rs): `id` names the query in its replies,
    /// `start` is the first row of the page asked.
    DirQuery {
        id: Uuid,
        start: i32,
        query: crate::search::DirQuery,
    },
    /// EventInfoRequest: the details of an event found.
    EventInfoRequest(u32),
    /// GroupProfileRequest: the details of a group found.
    GroupProfileRequest(Uuid),
    /// The members of a group (LLGroupMgr::sendCapGroupMembersRequest: the
    /// GroupMemberData capability, GroupMembersRequest without it).
    GroupMembersRequest {
        group: Uuid,
        request: Uuid,
    },
    /// GroupRoleDataRequest / GroupRoleMembersRequest / GroupTitlesRequest.
    GroupRoleDataRequest {
        group: Uuid,
        request: Uuid,
    },
    GroupRoleMembersRequest {
        group: Uuid,
        request: Uuid,
    },
    GroupTitlesRequest {
        group: Uuid,
        request: Uuid,
    },
    /// Wear the title of one of our roles (GroupTitleUpdate).
    GroupTitleUpdate {
        group: Uuid,
        role: Uuid,
    },
    /// GroupNoticesListRequest.
    GroupNoticesListRequest(Uuid),
    /// EjectGroupMemberRequest (LLGroupMgr::sendGroupMemberEjects).
    EjectGroupMembers {
        group: Uuid,
        members: Vec<Uuid>,
    },
    /// GroupRoleChanges (sendGroupRoleMemberChanges).
    GroupRoleChanges {
        group: Uuid,
        changes: Vec<crate::groups::RoleChange>,
    },
    /// The GroupAPIv1 capability: a POST of a ban action (create, delete),
    /// or the ban list asked (`action` None, a GET).
    GroupBans {
        group: Uuid,
        action: Option<i32>,
        ids: Vec<Uuid>,
        /// BAN_UPDATE: the list asked again after the action.
        refresh: bool,
    },
    /// The GroupAPIv1 capability, one group after the other, half a second
    /// apart: `agent` banned (or unbanned) in each of `groups`; each answer
    /// is a `GroupBanInGroup` (LLGroupActions::banFromAllGroupsCoro).
    BanInGroups {
        agent: Uuid,
        groups: Vec<Uuid>,
        ban: bool,
    },
    /// GroupRoleUpdate (LLGroupMgrGroupData::sendRoleChanges).
    GroupRoleUpdate {
        group: Uuid,
        updates: Vec<crate::groups::RoleUpdate>,
    },
    /// UpdateGroupInfo (LLGroupMgr::sendUpdateGroupInfo).
    UpdateGroupInfo {
        group: Uuid,
        info: crate::groups::GroupInfo,
    },
    /// CreateGroupRequest (LLGroupMgr::sendCreateGroupRequest), answered by
    /// NetEvent::GroupCreated. The simulator charges the creation fee.
    CreateGroup {
        name: String,
        info: crate::groups::GroupInfo,
    },
    /// GroupNoticeRequest: one notice, answered by an IM_GROUP_NOTICE_REQUESTED
    /// instant message.
    GroupNoticeRequest(Uuid),
    /// The parcels the group owns (PlacesQuery, DFQ_GROUP_OWNED), answered
    /// by NetEvent::GroupLand. A nil group requests the agent's personal
    /// holdings with DFQ_AGENT_OWNED (LLFloaterLandHoldings).
    GroupLandQuery {
        group: Uuid,
        transaction: Uuid,
    },
    /// SetGroupContribution: our land given to the group, in m².
    SetGroupContribution {
        group: Uuid,
        contribution: i32,
    },
    /// A page of the group's accounts (GroupAccountSummaryRequest,
    /// GroupAccountDetailsRequest, GroupAccountTransactionsRequest),
    /// answered by NetEvent::GroupAccount.
    GroupAccount(crate::group_money::AccountRequest),
    /// Join a group (JoinGroupRequest).
    JoinGroup(Uuid),
    /// Invite residents into a group, each into a role (InviteGroupRequest,
    /// (invitee, role) pairs).
    InviteToGroup {
        group: Uuid,
        invites: Vec<(Uuid, Uuid)>,
    },
    /// The land types of the grid (ProductInfoRequest capability).
    ProductInfoRequest,
    /// The parcel at a point of any region, by the RemoteParcelRequest
    /// capability of the agent's region (LLPanelPlaceInfo::displayParcelInfo
    /// for a place link): `handle` of the 256 m slot holding the point,
    /// `position` in region coordinates, `region_id` when known (a
    /// landmark's). Answered by NetEvent::RemoteParcel.
    RemoteParcelRequest {
        handle: RegionHandle,
        position: Vec3,
        region_id: Uuid,
    },
    /// RegionHandleRequest: the handle of a region known by its id
    /// (LLLandmark::requestRegionHandle). Answered by NetEvent::RegionIdHandle.
    RegionHandleRequest(Uuid),
    /// About Land requests (land.rs).
    Land(crate::land::LandCommand),
    /// Region / Estate window (estate.rs).
    Estate(crate::estate::EstateCommand),
    /// Request / Leave Admin Status (RequestGodlikePowers): `godlike` asks
    /// the region for its god level, false gives it back.
    RequestGodlikePowers {
        godlike: bool,
    },
    /// Advanced › Admin (god.rs), with the god level the region granted.
    God(crate::god::GodCommand),
    /// GrantUserRights: rights we give a friend (1 online, 2 map, 4 modify).
    GrantUserRights {
        friend: Uuid,
        rights: i32,
    },
    /// Save profile fields (saveAgentUserInfoCoro): PUT <AgentProfile>/<target>
    /// with a map of keys (`sl_about_text`, `fl_about_text`, `allow_publish`,
    /// `hide_age`: target = us; `notes`: target = the avatar noted).
    UpdateProfile {
        target: Uuid,
        data: aurora_llsd::Llsd,
    },
    /// Stand up, sit on ground, etc. are expressed as one-shot control flags.
    OneShotControl(u32),
    RequestNames(Vec<Uuid>),
    /// Display names through the GetDisplayNames capability of the main
    /// region (LLAvatarNameCache::requestNamesViaCapability).
    RequestDisplayNames(Vec<Uuid>),
    /// Change our display name (SetDisplayName capability; the People API
    /// wants the old and new values; "" resets to the username).
    SetDisplayName {
        old: String,
        new: String,
    },
    SendIm {
        to: Uuid,
        message: String,
    },
    /// StartLure: one message for every invitee (send_lures).
    OfferTeleport {
        to: Vec<Uuid>,
        message: String,
    },
    TeleportLandmark(Uuid),
    /// Cancel the restart of the agent's region (estate managers):
    /// EstateOwnerMessage `restart` with -1, as Region / Estate › Debug ›
    /// "Cancel restart" (LLPanelRegionDebugInfo::onClickCancelRestart).
    CancelRegionRestart,
    /// Teleport to a region by name (map lookup), position in the region.
    TeleportToRegion {
        request: Uuid,
        name: String,
        position: Vec3,
        look_at: Vec3,
    },
    /// World map regions in a block of grid coordinates (region units,
    /// inclusive); `null_sims` asks for empty slots too (MAP_SIM_RETURN_NULL_SIMS).
    MapBlockRequest {
        min_x: u16,
        min_y: u16,
        max_x: u16,
        max_y: u16,
        null_sims: bool,
    },
    /// World map region search by name (MapNameRequest, LAYER_FLAG).
    MapNameRequest {
        name: String,
    },
    /// World map items of one type (MapItemRequest; handle 0 = whole grid).
    MapItemRequest {
        item_type: u32,
        handle: RegionHandle,
    },
    /// The avatar the map follows, nil to stop (TrackAgent,
    /// LLAvatarTracker::track / untrack).
    TrackAgent(Uuid),
    /// Ask where a friend is (FindAgent, LLAvatarTracker::findAgent);
    /// answered with `NetEvent::AgentFound` when they let us map them.
    FindAgent(Uuid),
    /// The background inventory fetch (LLInventoryModelBackgroundFetch):
    /// `parent` with its whole subtree, or with `children` only those of its
    /// folders, `depth` levels down (AIS). Without AIS, the folders alone.
    FetchInventoryTree {
        request: u64,
        parent: Uuid,
        children: Vec<Uuid>,
        depth: i32,
        owner: Uuid,
        library: bool,
    },
    FetchInventory {
        folders: Vec<Uuid>,
        owner: Uuid,
        library: bool,
    },
    /// Internal acknowledgement after model validation of inventory records.
    InventoryItemsKnown {
        items: Vec<Uuid>,
        owner: Uuid,
    },
    /// Fetch items by id (FetchInventory2).
    FetchItems {
        items: Vec<Uuid>,
        owner: Uuid,
    },
    /// Recover our non-temporary attachment originals, retaining their
    /// normal creation destination rather than classifying them as lost.
    FetchAttachmentItems {
        items: Vec<Uuid>,
    },
    /// findLostItems: agent inventory only, AIS /orphans or legacy null folder.
    FetchInventoryOrphans {
        request: u64,
    },
    /// Wear objects from the inventory (RezMultipleAttachmentsFromInv).
    RezAttachments(Vec<AttachRequest>),
    EditInventory {
        request: Uuid,
        change: crate::inventory::operations::Mutation,
    },
    CopyInventoryItems(Vec<crate::inventory::operations::CopyItem>),
    /// One item copy whose new item is reported by `InventoryItemCopied`
    /// (copy_inventory_item with an LLInventoryCallback). A nil `parent`
    /// lets the server choose the default folder of the item's type.
    CopyInventoryItem {
        request: Uuid,
        copy: crate::inventory::operations::CopyItem,
    },
    /// Track a mutation's deferred item copies while its folders remain visible.
    FinishInventoryCopies {
        request: Uuid,
        reply: crate::inventory::operations::Reply,
    },
    CreateInventoryItem {
        parent: Uuid,
        kind: crate::inventory::operations::NewItem,
        name: String,
        permissions: Option<crate::inventory::upload::Permissions>,
    },
    PreviewInventoryItem(crate::inventory::InvItem),
    PreviewTaskNotecard {
        handle: RegionHandle,
        object: Uuid,
        item: Box<crate::inventory::InvItem>,
    },
    SaveTaskNotecard {
        request: Uuid,
        handle: RegionHandle,
        object: Uuid,
        item: Uuid,
        data: Vec<u8>,
    },
    LoadScript {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        handle: RegionHandle,
        owner: Uuid,
        asset: Uuid,
    },
    LoadScriptExperiences {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        handle: RegionHandle,
    },
    SaveScript {
        request: Uuid,
        target: crate::scripts::ScriptTarget,
        handle: RegionHandle,
        options: crate::scripts::ScriptOptions,
        source: String,
    },
    Bridge {
        request: Uuid,
        command: crate::bridge::Command,
    },
    BridgeQuery {
        request: Uuid,
        endpoint: crate::bridge::Endpoint,
        query: crate::bridge::query::Query,
    },
    FetchInventoryThumbnail {
        request: Uuid,
        asset: Uuid,
        resize: bool,
    },
    UploadInventoryThumbnail {
        request: Uuid,
        item: Uuid,
        folder: bool,
        parent: Uuid,
        data: Vec<u8>,
    },
    UploadAsset {
        request: Uuid,
        upload: crate::inventory::upload::Request,
    },
    QuoteMesh {
        request: Uuid,
        upload: crate::inventory::mesh_upload::Request,
    },
    UploadMesh {
        request: Uuid,
        token: Uuid,
    },
    /// Release a fee offer, or the fee request of that id still waiting for
    /// its turn, after its draft changes or is removed.
    DiscardMeshQuote(Uuid),
    RequestBalance,
    /// Estimate for buying `amount` L$ (XML-RPC getCurrencyQuote on the
    /// grid's helper page, `currency::helper_uri`).
    CurrencyQuote {
        helper: String,
        amount: i32,
    },
    /// Buy the L$ of an estimate (XML-RPC buyCurrency); `password` is empty
    /// unless the helper asked for a "password" confirmation.
    BuyCurrency {
        helper: String,
        quote: crate::currency::CurrencyQuote,
        password: crate::currency::Password,
    },
    /// What buying land needs on the website side (XML-RPC
    /// preflightBuyLandPrep on `<helper>landtool.php`).
    LandToolPreflight {
        helper: String,
        billable_area: i32,
        currency_buy: i32,
    },
    /// Do that website side (XML-RPC buyLandPrep), before the ParcelBuy.
    LandToolBuy {
        helper: String,
        request: crate::land_tool::LandToolBuy,
    },
    RequestInventoryMerchant,
    /// GET /merchant for the "Marketplace listings" window
    /// (LLMarketplaceData::initializeSLM).
    RequestMerchantStatus,
    /// One SLM API request (LLMarketplaceData's coroutines).
    Slm(crate::slm::SlmRequest),
    SaveWearable {
        request: Uuid,
        item: Box<crate::inventory::InvItem>,
        data: Vec<u8>,
        copy_name: Option<String>,
    },
    CreateInventoryWearable {
        parent: Uuid,
        kind: u8,
        name: String,
        data: Vec<u8>,
        permissions: Option<crate::inventory::upload::Permissions>,
    },
    RestoreInventoryObject(crate::inventory::InvItem),
    SaveInventoryContent {
        request: Uuid,
        item: Uuid,
        asset_type: i32,
        /// A script (asset type 10) written in Lua ([`crate::scripts::is_slua_item`]):
        /// compiled for "luau", never "mono".
        lua: bool,
        data: Vec<u8>,
    },
    /// Create a named notecard, then upload its text after the matching
    /// inventory callback. Uses UpdateNotecardAgentInventory, without a fee.
    CreateNotecardItem {
        request: Uuid,
        parent: Uuid,
        name: String,
        data: Vec<u8>,
        permissions: Option<crate::inventory::upload::Permissions>,
    },
    /// A recovered script (LLScriptRecoverQueue::recoverNext /
    /// onCreateScript): CreateInventoryItem, then its text through
    /// UpdateScriptAgent, compiled for Mono. Answered by
    /// `InventoryContentSaved`, with the new item's id when it was created
    /// but its text could not be saved.
    CreateScriptItem {
        request: Uuid,
        parent: Uuid,
        name: String,
        description: String,
        source: String,
    },
    /// A new environment settings item holding `data` (LLSettingsVOBase::
    /// createInventoryItem): CreateInventoryItem, then the asset through
    /// UpdateSettingsAgentInventory. Answered by `InventoryContentSaved`.
    CreateSettingsItem {
        request: Uuid,
        parent: Uuid,
        name: String,
        /// LLSettingsType: 0 sky, 1 water, 2 day cycle.
        subtype: u8,
        /// The edited item's next owner permissions (Save As); None: the
        /// defaults for new settings.
        next_owner_mask: Option<u32>,
        data: Vec<u8>,
    },
    LoadGesture {
        item: Uuid,
        asset: Uuid,
    },
    SetGestureActive {
        item: Uuid,
        asset: Uuid,
        active: bool,
    },
    /// SoundTrigger at our position in the main region (send_sound_trigger):
    /// gesture sounds and a sound item double-clicked in the inventory.
    GestureSound {
        asset: Uuid,
        position: Vec3,
    },
    CopyNotecardInventory {
        editor: Uuid,
        open: bool,
        handle: Option<RegionHandle>,
        object: Uuid,
        notecard: Uuid,
        item: Box<crate::inventory::InvItem>,
    },
    /// AIS link changes, acknowledged and re-fetched before updating appearance.
    UpdateOutfit {
        request: Uuid,
        change: crate::outfits::OutfitMutation,
    },
    UpdateOutfitCategory {
        request: Uuid,
        change: crate::outfits::categories::Mutation,
    },
    /// Take worn items off, each by its item (`DetachAttachmentIntoInv`). The
    /// viewer replaces what it can with one `DetachObjects` as it sends this
    /// (`World::detach_commands`).
    DetachAttachments(Vec<Uuid>),
    /// Take our worn objects off with one `ObjectDetach`. Made from an already
    /// checked `DetachAttachments`, at the end of the send: not for a feature
    /// to send itself, the RLVa locks do not read it.
    DetachObjects {
        handle: RegionHandle,
        local_ids: Vec<u32>,
    },
    /// Detach an attachment without an inventory item, in its simulator.
    DetachObject {
        handle: RegionHandle,
        local_id: u32,
    },
    SetInventoryFavorite {
        item: Uuid,
        favorite: bool,
    },
    /// Upload one of our own bakes, on a grid that does not bake
    /// (`UploadBakedTexture`): answered by `BakeUploaded`.
    UploadBake {
        permit: Arc<crate::local_bakes::Permit>,
        request: Uuid,
        j2c: Vec<u8>,
    },
    /// Send our appearance with our own bakes (AgentSetAppearance). Report
    /// the first successful socket write or the reason it never went out.
    SetAppearance {
        permit: Arc<crate::local_bakes::Permit>,
        appearance: Box<crate::local_bakes::Appearance>,
        dispatched: crossbeam_channel::Sender<crate::local_bakes::Dispatch>,
    },
    /// Ask the region for the bakes it keeps, by (cache key, face):
    /// answered by `CachedBakes`.
    QueryCachedBakes {
        permit: Arc<crate::local_bakes::Permit>,
        serial: i32,
        keys: Vec<(Uuid, u8)>,
    },
    /// Ask the server to rebuild our appearance from the Current Outfit
    /// folder (UpdateAvatarAppearance capability).
    RequestServerAppearance {
        cof_version: i32,
    },
    /// Rebake: ask the server to step our Current Outfit folder's version
    /// (IncrementCOFVersion capability, LLAppearanceMgr::
    /// syncCofVersionAndRefresh), answered by `CofVersionIncremented`.
    IncrementCofVersion,
    /// Have the simulator send an avatar's appearance again (generic
    /// "avatartexturesrequest", LLAvatarPropertiesProcessor::
    /// sendAvatarTexturesRequest).
    AvatarTexturesRequest(Uuid),
    /// Legacy wearables message the SL servers expect after login
    /// (LLAgentWearables::sendDummyAgentWearablesUpdate).
    DummyWearablesUpdate,
    /// Forget the in-memory object caches (the files are deleted by the viewer).
    ClearObjectCache,
    /// Bakes to fetch from the simulator that holds them (`image_udp`).
    /// The set replaces the previous one; an empty set cancels what was in flight.
    SyncHostImages(Vec<crate::image_udp::Want>),
    /// Build tools: selection, moves, new prims, links, terraforming.
    Build(crate::build::BuildCmd),
}

pub mod control {
    pub const AT_POS: u32 = 0x0000_0001;
    pub const AT_NEG: u32 = 0x0000_0002;
    pub const LEFT_POS: u32 = 0x0000_0004;
    pub const LEFT_NEG: u32 = 0x0000_0008;
    pub const UP_POS: u32 = 0x0000_0010;
    pub const UP_NEG: u32 = 0x0000_0020;
    pub const PITCH_POS: u32 = 0x0000_0040;
    pub const PITCH_NEG: u32 = 0x0000_0080;
    pub const YAW_POS: u32 = 0x0000_0100;
    pub const YAW_NEG: u32 = 0x0000_0200;
    pub const FAST_AT: u32 = 0x0000_0400;
    pub const FAST_LEFT: u32 = 0x0000_0800;
    pub const FAST_UP: u32 = 0x0000_1000;
    pub const FLY: u32 = 0x0000_2000;
    pub const STOP: u32 = 0x0000_4000;
    pub const FINISH_ANIM: u32 = 0x0000_8000;
    pub const STAND_UP: u32 = 0x0001_0000;
    pub const SIT_ON_GROUND: u32 = 0x0002_0000;
    pub const MOUSELOOK: u32 = 0x0004_0000;
    pub const NUDGE_AT_POS: u32 = 0x0008_0000;
    pub const NUDGE_AT_NEG: u32 = 0x0010_0000;
    pub const NUDGE_LEFT_POS: u32 = 0x0020_0000;
    pub const NUDGE_LEFT_NEG: u32 = 0x0040_0000;
    pub const NUDGE_UP_POS: u32 = 0x0080_0000;
    pub const NUDGE_UP_NEG: u32 = 0x0100_0000;
    pub const TURN_LEFT: u32 = 0x0200_0000;
    pub const TURN_RIGHT: u32 = 0x0400_0000;
    pub const AWAY: u32 = 0x0800_0000;
    /// Left button outside mouselook, and in mouselook when no script took
    /// its mouselook bit (LLViewerInput::scanMouse, LLToolGrabBase).
    pub const LBUTTON_DOWN: u32 = 0x1000_0000;
    pub const LBUTTON_UP: u32 = 0x2000_0000;
    /// Left button in mouselook, taken by a script (LLToolCompGun).
    pub const ML_LBUTTON_DOWN: u32 = 0x4000_0000;
    pub const ML_LBUTTON_UP: u32 = 0x8000_0000;
}

/// The typing bit of AgentUpdate's State (AGENT_STATE_TYPING, llagent.cpp).
pub const AGENT_STATE_TYPING: u8 = 0x04;

/// One GameControlData message, packed as sendGameControlData does: the
/// trailing zero axes are already cut, and a button mask of zero is `None`
/// (the server reads anything left out as zero).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameControlPacket {
    /// Wraps at 255, never reset (LLGameControl::getNextPacketNum).
    pub packet: u8,
    /// AgentControlMode: 0 avatar, 1 mouselook, 2 flycam, 3 captive, 4 cursor.
    pub action_mode: u8,
    pub axes: Vec<i16>,
    pub buttons: Option<u32>,
    pub mode_axes: Vec<i16>,
    pub mode_buttons: Option<u32>,
}

/// Agent state the viewer writes each frame and the network layer sends by
/// the rule of `agent_update.rs`.
#[derive(Debug, Clone, Copy)]
pub struct AgentControls {
    pub control_flags: u32,
    pub body_rotation: Quat,
    pub head_rotation: Quat,
    pub camera_center: Vec3,
    pub camera_at: Vec3,
    pub camera_left: Vec3,
    pub camera_up: Vec3,
    /// The draw distance (RenderFarClip): AgentUpdate's `Far` follows it by
    /// the steps of `agent_update::FarStep`.
    pub far: f32,
    /// The render state (LLAgent::getRenderState): `AGENT_STATE_TYPING`
    /// while we type in the nearby chat.
    pub state: u8,
    pub flags: u8,
    /// Alt or Ctrl held: the left-button bits go out as releases
    /// (script_controls::mask_left_button).
    pub alt_or_ctrl: bool,
}

impl Default for AgentControls {
    fn default() -> Self {
        Self {
            control_flags: 0,
            body_rotation: Quat::IDENTITY,
            head_rotation: Quat::IDENTITY,
            camera_center: Vec3::ZERO,
            camera_at: Vec3::X,
            camera_left: Vec3::Y,
            camera_up: Vec3::Z,
            far: 128.0,
            state: 0,
            flags: 0,
            alt_or_ctrl: false,
        }
    }
}

/// One ExperienceEvent: an object used a permission the agent gave an
/// experience.
#[derive(Debug, Clone, PartialEq)]
pub struct ExperienceLogEvent {
    pub experience: Uuid,
    pub permission: i32,
    pub owner: Uuid,
    pub object_name: String,
    pub parcel_name: String,
    pub attachment: bool,
}

impl NetEvent {
    /// A teleport failure of the viewer's own (blocked, offline, given up):
    /// no simulator code, so no Legacy popup, only the notice.
    pub fn viewer_teleport_failed(reason: impl Into<String>) -> Self {
        NetEvent::TeleportFailed {
            reason: reason.into(),
            code: None,
            region: String::new(),
        }
    }
}

#[cfg(test)]
mod opensim_extras_tests {
    use super::{MAX_REGION_FIGURE, OpenSimExtras};
    use aurora_llsd::Llsd;

    #[test]
    fn opensim_extras_strip_only_the_scheme_of_the_grid_url() {
        let extras = Llsd::Map(
            [
                ("GridURL", "http://hg.osgrid.org:80/"),
                ("search-server-url", " https://search.example/?q=[QUERY] "),
                ("map-server-url", "https://maps.example/"),
                ("avatar-picker-url", " https://avatars.example/[GRID_LOWERCASE]/ "),
                ("destination-guide-url", " https://guide.example/[GRID_LOWERCASE]/ "),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), Llsd::String(v.to_owned())))
            .collect(),
        );
        let read = OpenSimExtras::from_llsd(&extras);
        assert_eq!(read.grid_url, "hg.osgrid.org:80/");
        assert_eq!(read.search_url, "https://search.example/?q=[QUERY]");
        assert_eq!(read.map_url, "https://maps.example/");
        assert_eq!(read.avatar_picker_url.as_deref(), Some("https://avatars.example/[GRID_LOWERCASE]/"));
        // a key present but empty is not an absent one
        let empty = Llsd::Map(
            [("avatar-picker-url".to_owned(), Llsd::String(String::new()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(OpenSimExtras::from_llsd(&empty).avatar_picker_url.as_deref(), Some(""));
        assert_eq!(OpenSimExtras::from_llsd(&Llsd::new_map()).avatar_picker_url, None);
        assert_eq!(
            read.destination_guide_url.as_deref(),
            Some("https://guide.example/[GRID_LOWERCASE]/")
        );
        // a key present but empty is not an absent one
        let empty = Llsd::Map(
            [("destination-guide-url".to_owned(), Llsd::String(String::new()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(OpenSimExtras::from_llsd(&empty).destination_guide_url.as_deref(), Some(""));
        assert_eq!(OpenSimExtras::from_llsd(&Llsd::new_map()).destination_guide_url, None);
        // a GridURL given without a scheme, as most grids do
        let bare = Llsd::Map(
            [("GridURL".to_owned(), Llsd::String("grid.example:8002".to_owned()))]
                .into_iter()
                .collect(),
        );
        assert_eq!(OpenSimExtras::from_llsd(&bare).grid_url, "grid.example:8002");
        // chat ranges and prim sizes, as integers or reals; nonsense ignored
        let limits = Llsd::Map(
            [
                ("say-range", Llsd::Integer(30)),
                ("shout-range", Llsd::Real(256.0)),
                ("whisper-range", Llsd::Integer(-5)),
                ("MinPrimScale", Llsd::Real(0.001)),
                ("MaxPrimScale", Llsd::String("256".into())),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
        );
        let read = OpenSimExtras::from_llsd(&limits);
        assert_eq!(
            (read.whisper_range, read.say_range, read.shout_range),
            (None, Some(30.0), Some(256.0))
        );
        assert_eq!((read.min_prim_scale, read.max_prim_scale), (Some(0.001), Some(256.0)));
        // a huge but finite figure is capped, so a ring or a size stays drawable
        let huge = Llsd::Map([("say-range".to_owned(), Llsd::Real(1e38))].into_iter().collect());
        assert_eq!(OpenSimExtras::from_llsd(&huge).say_range, Some(MAX_REGION_FIGURE));
        // Second Life: no OpenSimExtras at all
        assert_eq!(OpenSimExtras::from_llsd(&Llsd::Undef), OpenSimExtras::default());
    }

    #[test]
    fn max_agent_attachments_is_a_positive_count_or_absent() {
        let given = Llsd::Map([("MaxAgentAttachments".to_owned(), Llsd::Integer(80))].into_iter().collect());
        assert_eq!(super::max_agent_attachments(&given), Some(80));
        assert_eq!(super::max_agent_attachments(&Llsd::new_map()), None);
        let zero = Llsd::Map([("MaxAgentAttachments".to_owned(), Llsd::Integer(0))].into_iter().collect());
        assert_eq!(super::max_agent_attachments(&zero), None);
        let negative = Llsd::Map([("MaxAgentAttachments".to_owned(), Llsd::Integer(-1))].into_iter().collect());
        assert_eq!(super::max_agent_attachments(&negative), None);
        for (text, count) in [("50", Some(50)), ("4294967297", None), ("-4294967295", None), ("many", None)] {
            let given = Llsd::Map(
                [("MaxAgentAttachments".to_owned(), Llsd::String(text.to_owned()))]
                    .into_iter()
                    .collect(),
            );
            assert_eq!(super::max_agent_attachments(&given), count, "{text}");
        }
    }
}
