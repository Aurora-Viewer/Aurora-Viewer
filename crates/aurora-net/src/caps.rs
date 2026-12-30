// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llagentlanguage.cpp,
//   newview/llagentlanguage.h, newview/llappearancemgr.cpp,
//   newview/llappearancemgr.h, newview/llchatservicehistory.cpp,
//   newview/llchatservicehistory.h, llmessage/llcorehttputil.cpp,
//   llmessage/llcorehttputil.h, newview/llenvironment.cpp,
//   newview/llenvironment.h, newview/lleventpoll.cpp,
//   llmessage/llexperiencecache.cpp, llmessage/llexperiencecache.h,
//   newview/llfloaterabout.cpp, newview/llfloaterabout.h,
//   newview/llfloaterexperienceprofile.cpp,
//   newview/llfloaterexperienceprofile.h, newview/llfloaterexperiences.cpp,
//   newview/llfloaterexperiences.h, newview/llfloaterregiondebugconsole.cpp,
//   newview/llfloaterregiondebugconsole.h, newview/llfloaterreporter.cpp,
//   newview/llfloaterreporter.h, newview/llfloaterscriptlimits.cpp,
//   newview/llfloaterscriptlimits.h, newview/llgroupmgr.cpp,
//   newview/llgroupmgr.h, newview/llimprocessing.cpp,
//   newview/llimprocessing.h, newview/llinventorymodel.cpp,
//   newview/llinventorymodel.h, newview/llmaterialmgr.cpp,
//   newview/llmaterialmgr.h, newview/llnearbyvoicemoderation.cpp,
//   newview/llnearbyvoicemoderation.h, newview/llpanelcontents.cpp,
//   newview/llpanelcontents.h, newview/llpanelprofileclassifieds.cpp,
//   newview/llpanelprofileclassifieds.h, newview/llpanelsnapshotpostcard.cpp,
//   newview/llviewerregion.cpp, newview/llviewerregion.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, COF version synced before a
//     rebake) and Ansariel Hiller (FS:Ansariel, as a coroutine)
//   [Second Life viewer] newview/llviewerregion.cpp
//     Copyright (C) 2010-2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llaisapi.cpp
//     Copyright (C) 2013, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llfloaterperms.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llcorehttp/_httpinternal.h,
//   llcorehttp/_httppolicy.cpp, llcorehttp/httpcommon.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llpbrterrainfeatures.cpp
//     Copyright (C) 2024, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Capabilities: seed resolution and the `EventQueueGet` long-poll.

use crate::http_body;
use crate::probe::{self, HttpKind};
use aurora_llsd::detect::Format;
use aurora_llsd::{Llsd, from_xml, llsd_map, to_xml};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;

pub const REQUESTED_CAPS: &[&str] = &[
    // the categories of an abuse report, in the viewer's language (LLFloaterReporter)
    "AbuseCategories",
    // offline friendship offers and group invitations are answered through
    // these (session_offline.rs)
    "AcceptFriendship",
    "AcceptGroupInvite",
    "AgentExperiences",
    "AgentPreferences",
    "AgentProfile",
    "AgentState", // asked like the Second Life viewer, unused yet
    // the scripts of my attachments (Script info)
    "AttachmentResources",
    "AvatarPickerSearch",
    "AvatarRenderInfo",
    "ChatSessionRequest",
    "CharacterProperties",
    "CopyInventoryFromNotecard",
    // a new folder on a grid without AIS (LLInventoryModel::createNewCategory)
    "CreateInventoryCategory",
    // a new script or notecard made in an object's contents
    // (LLPanelContents::createTaskInventoryItemHelper)
    "CreateTaskInventoryItem",
    "DeclineFriendship",
    "DeclineGroupInvite",
    // the Region / Estate window (llviewerregion.cpp buildCapabilityNames):
    // the General panel's "Apply", the estate lists, the Estate panel's
    // "Apply", the region's experiences and its restart schedule
    "DispatchRegionInfo",
    // the "Region settings" tab of Aurora-Sim based grids
    // (LLPanelRegionOpenSettingsInfo, buildCapabilityNames)
    "DispatchOpenRegionSettings",
    "EnvironmentSettings",
    "EstateAccess",
    "EstateChangeInfo",
    "EventQueueGet",
    // allow, block and forget an experience (LLExperienceCache::setExperiencePermission)
    "ExperiencePreferences",
    // the pushed environments a parcel refuses
    // (DayInjection::testExperiencesOnParcelCoro)
    "ExperienceQuery",
    "ExtEnvironment",
    "FetchInventory2",
    "FetchInventoryDescendents2",
    "FetchLib2",
    "FetchLibDescendents2",
    // the experience picker of About Land (LLExperienceCache::findExperienceByName)
    "FindExperienceByName",
    // the Experiences window's lists (LLFloaterExperiences::refreshContents)
    "GetAdminExperiences",
    "GetCreatorExperiences",
    "GetExperiences",
    "GetDisplayNames",
    "GetExperienceInfo",
    // the experience profile's Edit (LLFloaterExperienceProfile::
    // experienceIsAdmin, LLExperienceCache::updateExperience)
    "IsExperienceAdmin",
    "IsExperienceContributor", // asked like the Second Life viewer, unused yet
    "UpdateExperience",
    "GetMesh",
    "GetMesh2",
    "GetMetadata",
    // build floater: land impact, object weights, physics shape costs
    "GetObjectCost",
    "GetObjectPhysicsData",
    "GetTexture",
    // the group profile (llviewerregion.cpp buildCapabilityNames): the ban
    // list (LLGroupMgr::sendGroupBanRequest), the experiences a group owns
    // (LLExperienceCache::getGroupExperiences), the member list
    // (LLGroupMgr::sendCapGroupMembersRequest)
    "GroupAPIv1",
    "GroupExperiences",
    "GroupMemberData",
    "GroupProposalBallot", // asked like the Second Life viewer, unused yet
    // World › Set Home to Here (LLAgent::setStartPosition)
    "HomeLocation",
    // rebake (LLAppearanceMgr::syncCofVersionAndRefresh, Firestorm's
    // buildCapabilityNames)
    "IncrementCOFVersion",
    // the 360° snapshot's "send everything" mode
    // (LLViewerRegion::setInterestListMode)
    "InterestList",
    "InventoryAPIv3",
    "InventoryThumbnailUpload",
    // the scripts of a parcel (LLFloaterScriptLimits)
    "LandResources",
    // the library's background fetch (AISAPI::LIBRARY_CAP_NAME)
    "LibraryAPIv3",
    // the server's LSL keywords, fetched when SimulatorFeatures' LSLSyntaxId
    // changes (LLSyntaxIdLSL)
    "LSLSyntax",
    "MapLayer",    // asked like the Second Life viewer, unused yet
    "MapLayerGod", // asked like the Second Life viewer, unused yet
    "NewFileAgentInventory",
    "MeshUploadFlag",
    "DirectDelivery",
    "ModifyMaterialParams",
    // the PBR terrain transforms, read on every RegionHandshake: the terrain
    // in the world draws with them, and Region / Estate › Terrain edits them
    // (LLPBRTerrainFeatures::queueQuery, session/estate.rs)
    "ModifyRegion",
    "NavMeshGenerationStatus", // asked like the Second Life viewer, unused yet
    // LLViewerRegionImpl::buildCapabilityNames (indra/newview/llviewerregion.cpp,
    // originally LGPL 2.1): advertise support so the simulator sends the
    // ObjectAnimation UDP messages. This capability needs no HTTP request.
    "ObjectAnimation",
    "ObjectMedia",
    "ObjectMediaNavigate",
    "ObjectNavMeshProperties", // asked like the Second Life viewer, unused yet
    // Legacy Viewer: LLViewerRegionImpl::buildCapabilityNames (llviewerregion.cpp).
    "ParcelPropertiesUpdate",
    "ParcelVoiceInfoRequest",
    // the grid's one-to-one IM history, listed then paged
    // (LLChatServiceHistory, Second Life viewer 26.5)
    "PersistentChatConversationsRequest",
    "PersistentChatHistoryRequest",
    // the land types (product names) of search's land results, Land holdings
    // and the group profile's land tab (session_search.rs)
    "ProductInfoRequest",
    "ProvisionVoiceAccountRequest",
    // instant messages kept while offline (LLIMProcessing::requestOfflineMessages)
    "ReadOfflineMsgs",
    "RegionExperiences",
    "RegionObjects",
    "RegionSchedule",
    // LLViewerRegionImpl::buildCapabilityNames: parcel UUID lookup before
    // About Land's script resources, and remote place profiles.
    "RemoteParcelRequest",
    "RenderMaterials",
    "RequestTextureDownload", // asked like the Second Life viewer, unused yet
    "RequestTaskInventory",
    "ResourceCostSelected",
    "RetrieveNavMeshSrc", // asked like the Second Life viewer, unused yet
    // the LSL and SLua keywords together, ahead of LSLSyntax (LLSyntaxDefCache)
    "ScriptDefinitions",
    // the clicks of a classified (LLPanelProfileClassified)
    "SearchStatRequest",
    "SearchStatTracking",
    // a photo sent by e-mail (LLPanelSnapshotPostcard::sendPostcard)
    "SendPostcard",
    // abuse reports, with or without their screenshot (sendReportViaCaps)
    "SendUserReport",
    "SendUserReportWithScreenshot",
    // Help › Server release notes (LLFloaterAbout::startFetchServerReleaseNotes)
    "ServerReleaseNotes",
    "SetDisplayName",
    // the region console of estate managers (LLFloaterRegionDebugConsole)
    "SimConsoleAsync",
    "SimulatorFeatures",
    // nearby voice moderation by estate managers and parcel owners
    // (LLNearbyVoiceModeration)
    "SpatialVoiceModerationRequest",
    "StartGroupProposal",        // asked like the Second Life viewer, unused yet
    "TerrainNavMeshProperties",  // asked like the Second Life viewer, unused yet
    "TextureStats",              // asked like the Second Life viewer, unused yet
    "UntrustedSimulatorMessage", // asked like the Second Life viewer, unused yet
    "UpdateAvatarAppearance",
    // our own bakes, where the region does not bake (OpenSim)
    "UploadBakedTexture",
    "UploadAgentProfileImage", // asked like the Second Life viewer, unused yet
    // the maturity preference (LLAgent::sendMaturityPreferenceToServer)
    "UpdateAgentInformation",
    "UpdateAgentLanguage",
    "UpdateMaterialAgentInventory",
    "UpdateMaterialTaskInventory",
    "UpdateNotecardTaskInventory",
    "UpdateNotecardAgentInventory",
    "UpdateGestureAgentInventory",
    "UpdateGestureTaskInventory", // asked like the Second Life viewer, unused yet
    "UpdateScriptAgent",
    "UpdateScriptTask",
    // environment settings items (LLEnvironment::isInventoryEnabled needs both)
    "UpdateSettingsAgentInventory",
    "UpdateSettingsTaskInventory",
    // Preferences › Privacy: online visibility, offline IMs by e-mail
    // (LLAgent::sendAgentUserInfoRequest / sendAgentUpdateUserInfo)
    "UserInfo",
    // OpenSim's flag for PBR terrain, not a capability: only a viewer that
    // asks for it gets the region's terrain materials (TerrainPBR1-4) in
    // RegionHandshake's TerrainDetail0-3, the others get the legacy terrain
    // textures. Firestorm asks for it on every grid; Aurora only off Second
    // Life (OFF_SECOND_LIFE_CAPS).
    "VETPBR",
    "ViewerAsset",
    "ViewerBenefits",     // asked like the Second Life viewer, unused yet
    "ViewerMetrics",      // asked like the Second Life viewer, unused yet
    "ViewerStartAuction", // asked like the Second Life viewer, unused yet
    "ViewerStats",
    "VoiceSignalingRequest",
];

/// Names of `REQUESTED_CAPS` the Second Life viewer does not ask for, asked
/// only on other grids (#5969): `GetTexture`, `GetMesh` and `GetMesh2`,
/// which Second Life retired for `ViewerAsset`; `VETPBR` (OpenSim's PBR
/// terrain flag) and `DispatchOpenRegionSettings` (Aurora-Sim's region
/// settings). All five come from Firestorm's list, which asks for them on
/// every grid. On Second Life the seed request
/// carries the Second Life viewer's list exactly
/// (LLViewerRegionImpl::buildCapabilityNames).
pub const OFF_SECOND_LIFE_CAPS: &[&str] = &["DispatchOpenRegionSettings", "GetMesh", "GetMesh2", "GetTexture", "VETPBR"];

/// The capability names posted to a region's seed: `REQUESTED_CAPS`, less
/// `OFF_SECOND_LIFE_CAPS` on Second Life.
pub fn requested_caps(second_life: bool) -> impl Iterator<Item = &'static str> {
    REQUESTED_CAPS
        .iter()
        .copied()
        .filter(move |cap| !second_life || !OFF_SECOND_LIFE_CAPS.contains(cap))
}

/// LLAgentLanguage::update: exact LLSD fields and boolean visibility.
pub fn agent_language_body(language: &str, public: bool) -> Llsd {
    llsd_map! { "language" => language, "language_is_public" => public }
}

/// LLAgent::sendMaturityPreferenceToServer: `{"access_prefs": {"max": "M"}}`
/// (LLViewerRegion::accessToShortString).
pub fn maturity_preference_body(maturity: u8) -> Llsd {
    llsd_map! { "access_prefs" => llsd_map! { "max" => crate::search::access_short_string(maturity) } }
}

/// LLViewerRegion::setInterestListMode: the InterestList capability's body.
pub fn interest_list_body(mode: crate::InterestListMode) -> Llsd {
    llsd_map! { "mode" => mode.as_str() }
}

/// LLAgent::processMaturityPreferenceFromServer: the preference the server
/// kept, `access_prefs.max` ("PG", "M", "A"); SIM_ACCESS_MIN when missing.
pub fn maturity_preference_reply(reply: &Llsd) -> u8 {
    crate::search::short_string_to_access(reply["access_prefs"]["max"].as_str().trim())
}

/// LLVOAvatarSelf::sendHoverHeight, including MIN/MAX_HOVER_Z (-3..3 m).
pub fn hover_height_body(value: f32) -> Option<Llsd> {
    value.is_finite().then(|| llsd_map! { "hover_height" => value.clamp(-3.0, 3.0) })
}

/// The permissions new objects take, as LLFloaterPermsDefault::updateCapCoro
/// (indra/newview/llfloaterperms.cpp) posts them to AgentPreferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectPermMasks {
    pub group: u32,
    pub everyone: u32,
    pub next_owner: u32,
}

/// `default_object_perm_masks` {Group, Everyone, NextOwner}, as integers.
pub fn default_object_perms_body(masks: ObjectPermMasks) -> Llsd {
    llsd_map! {
        "default_object_perm_masks" => llsd_map! {
            "Group" => masks.group,
            "Everyone" => masks.everyone,
            "NextOwner" => masks.next_owner,
        }
    }
}

#[cfg(test)]
mod language_tests {
    use super::*;

    #[test]
    fn parcel_rename_requests_the_properties_update_capability() {
        assert!(REQUESTED_CAPS.contains(&"ParcelPropertiesUpdate"));
    }

    #[test]
    fn maturity_preference_is_sent_and_read_as_short_strings() {
        assert!(REQUESTED_CAPS.contains(&"UpdateAgentInformation"));
        let body = maturity_preference_body(crate::search::SIM_ACCESS_MATURE);
        let decoded = aurora_llsd::from_xml(&aurora_llsd::to_xml(&body)).unwrap();
        assert_eq!(decoded["access_prefs"]["max"].as_str(), "M");
        assert_eq!(maturity_preference_reply(&decoded), crate::search::SIM_ACCESS_MATURE);
        let adult = llsd_map! { "access_prefs" => llsd_map! { "max" => " A " } };
        assert_eq!(maturity_preference_reply(&adult), crate::search::SIM_ACCESS_ADULT);
        assert_eq!(maturity_preference_reply(&Llsd::Undef), 0);
    }

    #[test]
    fn hover_height_payload_is_one_finite_bounded_real() {
        assert!(REQUESTED_CAPS.contains(&"AgentPreferences"));
        for value in [-4.0_f32, -0.125, 0.0, 0.75, 4.0] {
            let body = hover_height_body(value).unwrap();
            let decoded = aurora_llsd::from_xml(&aurora_llsd::to_xml(&body)).unwrap();
            assert_eq!(decoded["hover_height"].as_f32(), value.clamp(-3.0, 3.0));
            assert_eq!(decoded.as_map().unwrap().len(), 1);
        }
        assert!(hover_height_body(f32::NAN).is_none());
        assert!(hover_height_body(f32::INFINITY).is_none());
    }

    #[test]
    fn default_object_permissions_are_posted_as_legacy_masks() {
        let masks = ObjectPermMasks {
            group: 0x0008_e000,
            everyone: 0x0000_8000,
            next_owner: 0x0008_2000,
        };
        let decoded = aurora_llsd::from_xml(&aurora_llsd::to_xml(&default_object_perms_body(masks))).unwrap();
        let sent = &decoded["default_object_perm_masks"];
        assert_eq!(sent["Group"].as_i32(), 0x0008_e000);
        assert_eq!(sent["Everyone"].as_i32(), 0x0000_8000);
        assert_eq!(sent["NextOwner"].as_i32(), 0x0008_2000);
        assert_eq!(decoded.as_map().unwrap().len(), 1);
    }

    /// The Region / Estate window's capabilities: without them the lists,
    /// the schedule and the experiences are never read.
    #[test]
    fn the_region_estate_capabilities_are_requested() {
        for cap in [
            "DispatchRegionInfo",
            "DispatchOpenRegionSettings",
            "EstateAccess",
            "EstateChangeInfo",
            "RegionExperiences",
            "RegionSchedule",
        ] {
            assert!(REQUESTED_CAPS.contains(&cap), "{cap}");
        }
    }

    #[test]
    fn the_home_and_user_info_capabilities_are_requested() {
        for cap in ["HomeLocation", "UserInfo"] {
            assert!(REQUESTED_CAPS.contains(&cap), "{cap}");
        }
    }

    /// The minor capabilities of llviewerregion.cpp buildCapabilityNames
    /// (#660): without them the console, the postcard, the voice moderation,
    /// the server keywords and the release notes have no URL.
    #[test]
    fn the_minor_simulator_capabilities_are_requested() {
        for cap in [
            "LSLSyntax",
            "ScriptDefinitions",
            "SendPostcard",
            "ServerReleaseNotes",
            "SimConsoleAsync",
            "SpatialVoiceModerationRequest",
        ] {
            assert!(REQUESTED_CAPS.contains(&cap), "{cap}");
        }
    }

    /// LLViewerRegionImpl::buildCapabilityNames and AISAPI::getCapNames of the
    /// Second Life viewer 26.5.0.
    const SECOND_LIFE_VIEWER: &[&str] = &[
        "AbuseCategories",
        "AcceptFriendship",
        "AcceptGroupInvite",
        "AgentExperiences",
        "AgentPreferences",
        "AgentProfile",
        "AgentState",
        "AttachmentResources",
        "AvatarPickerSearch",
        "AvatarRenderInfo",
        "CharacterProperties",
        "ChatSessionRequest",
        "CopyInventoryFromNotecard",
        "CreateInventoryCategory",
        "CreateTaskInventoryItem",
        "DeclineFriendship",
        "DeclineGroupInvite",
        "DirectDelivery",
        "DispatchRegionInfo",
        "EnvironmentSettings",
        "EstateAccess",
        "EstateChangeInfo",
        "EventQueueGet",
        "ExperiencePreferences",
        "ExperienceQuery",
        "ExtEnvironment",
        "FetchInventory2",
        "FetchInventoryDescendents2",
        "FetchLib2",
        "FetchLibDescendents2",
        "FindExperienceByName",
        "GetAdminExperiences",
        "GetCreatorExperiences",
        "GetDisplayNames",
        "GetExperienceInfo",
        "GetExperiences",
        "GetMetadata",
        "GetObjectCost",
        "GetObjectPhysicsData",
        "GroupAPIv1",
        "GroupExperiences",
        "GroupMemberData",
        "GroupProposalBallot",
        "HomeLocation",
        "IncrementCOFVersion",
        "InterestList",
        "InventoryAPIv3",
        "InventoryThumbnailUpload",
        "IsExperienceAdmin",
        "IsExperienceContributor",
        "LandResources",
        "LibraryAPIv3",
        "LSLSyntax",
        "MapLayer",
        "MapLayerGod",
        "MeshUploadFlag",
        "ModifyMaterialParams",
        "ModifyRegion",
        "NavMeshGenerationStatus",
        "NewFileAgentInventory",
        "ObjectAnimation",
        "ObjectMedia",
        "ObjectMediaNavigate",
        "ObjectNavMeshProperties",
        "ParcelPropertiesUpdate",
        "ParcelVoiceInfoRequest",
        "PersistentChatConversationsRequest",
        "PersistentChatHistoryRequest",
        "ProductInfoRequest",
        "ProvisionVoiceAccountRequest",
        "ReadOfflineMsgs",
        "RegionExperiences",
        "RegionObjects",
        "RegionSchedule",
        "RemoteParcelRequest",
        "RenderMaterials",
        "RequestTaskInventory",
        "RequestTextureDownload",
        "ResourceCostSelected",
        "RetrieveNavMeshSrc",
        "ScriptDefinitions",
        "SearchStatRequest",
        "SearchStatTracking",
        "SendPostcard",
        "SendUserReport",
        "SendUserReportWithScreenshot",
        "ServerReleaseNotes",
        "SetDisplayName",
        "SimConsoleAsync",
        "SimulatorFeatures",
        "SpatialVoiceModerationRequest",
        "StartGroupProposal",
        "TerrainNavMeshProperties",
        "TextureStats",
        "UntrustedSimulatorMessage",
        "UpdateAgentInformation",
        "UpdateAgentLanguage",
        "UpdateAvatarAppearance",
        "UpdateExperience",
        "UpdateGestureAgentInventory",
        "UpdateGestureTaskInventory",
        "UpdateMaterialAgentInventory",
        "UpdateMaterialTaskInventory",
        "UpdateNotecardAgentInventory",
        "UpdateNotecardTaskInventory",
        "UpdateScriptAgent",
        "UpdateScriptTask",
        "UpdateSettingsAgentInventory",
        "UpdateSettingsTaskInventory",
        "UploadAgentProfileImage",
        "UploadBakedTexture",
        "UserInfo",
        "ViewerAsset",
        "ViewerBenefits",
        "ViewerMetrics",
        "ViewerStartAuction",
        "ViewerStats",
        "VoiceSignalingRequest",
    ];

    /// LLViewerRegionImpl::buildCapabilityNames of the Second Life viewer
    /// 26.5.0 (indra/newview/llviewerregion.cpp), with AISAPI::getCapNames:
    /// the server grants only what the seed request names, so every one of
    /// them is asked (#5948).
    #[test]
    fn every_capability_of_the_second_life_viewer_is_requested() {
        for cap in SECOND_LIFE_VIEWER {
            assert!(REQUESTED_CAPS.contains(cap), "{cap}");
        }
        let mut seen = std::collections::HashSet::new();
        for cap in REQUESTED_CAPS {
            assert!(seen.insert(cap), "{cap} asked twice");
        }
    }

    #[test]
    fn opensim_pbr_terrain_is_asked_for() {
        // OpenSim sends PBR terrain materials only to viewers asking for it
        assert!(REQUESTED_CAPS.contains(&"VETPBR"));
        assert!(requested_caps(false).any(|cap| cap == "VETPBR"));
    }

    /// #5969: on Second Life, only what the Second Life viewer asks for;
    /// elsewhere, everything.
    #[test]
    fn the_names_the_second_life_viewer_does_not_ask_for_go_only_to_other_grids() {
        for cap in OFF_SECOND_LIFE_CAPS {
            assert!(REQUESTED_CAPS.contains(cap), "{cap}");
            assert!(!requested_caps(true).any(|c| c == *cap), "{cap}");
            assert!(requested_caps(false).any(|c| c == *cap), "{cap}");
        }
        assert_eq!(requested_caps(false).count(), REQUESTED_CAPS.len());
        // exactly the Second Life viewer's list: a new name Aurora alone asks
        // for goes into OFF_SECOND_LIFE_CAPS, or this fails
        let second_life: std::collections::HashSet<_> = requested_caps(true).collect();
        let reference: std::collections::HashSet<_> = SECOND_LIFE_VIEWER.iter().copied().collect();
        assert_eq!(second_life, reference);
        assert_eq!(requested_caps(true).count(), SECOND_LIFE_VIEWER.len());
    }

    #[test]
    fn the_group_profile_capabilities_are_requested() {
        for cap in ["GroupAPIv1", "GroupExperiences", "GroupMemberData"] {
            assert!(REQUESTED_CAPS.contains(&cap), "{cap}");
        }
    }

    #[test]
    fn language_capability_is_requested_and_payload_keeps_protocol_fields() {
        assert!(REQUESTED_CAPS.contains(&"UpdateAgentLanguage"));
        for language in ["en", "fr", "pt-BR"] {
            for public in [false, true] {
                let body = agent_language_body(language, public);
                let bytes = aurora_llsd::to_xml(&body);
                let decoded = aurora_llsd::from_xml(&bytes).expect("synthetic language payload");
                assert_eq!(decoded["language"].as_str(), language);
                assert_eq!(decoded["language_is_public"].as_bool(), public);
                assert_eq!(decoded.as_map().expect("language map").len(), 2);
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CapsError {
    #[error("http: {0}")]
    Http(String),
    #[error("status {0}")]
    Status(u16),
    #[error("llsd: {0}")]
    Llsd(#[from] aurora_llsd::LlsdError),
}

/// How long a region has to answer a request made to it by hand:
/// HTTP_REQUEST_TIMEOUT_DEFAULT (Second Life viewer,
/// indra/llcorehttp/_httpinternal.h). The client itself bounds the connection
/// only, and a region that accepts a request may never answer it.
pub(crate) const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// A GET answered in LLSD XML within [`REPLY_TIMEOUT`].
pub(crate) fn get_xml(http: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    http.get(url).header("Accept", "application/llsd+xml").timeout(REPLY_TIMEOUT)
}

/// [`get_xml`], asked again as llcorehttp does for every request made through
/// HttpCoroutineAdapter::getAndSuspend (HttpPolicy::retryOp,
/// HttpStatus::isRetryable: Second Life viewer, indra/llcorehttp/
/// _httppolicy.cpp and httpcommon.cpp, originally LGPL 2.1): a transport
/// failure or a 499 to 599 status, after the server's `Retry-After` or a
/// doubling wait. For a read only, which can be sent twice. `name` is the
/// capability's, for the log: its URL is a secret.
pub(crate) async fn get_xml_retried(
    http: &reqwest::Client,
    url: &str,
    name: &str,
    policy: crate::fetch::RetryPolicy,
) -> Result<Llsd, CapsError> {
    use crate::fetch::{describe_transport_error, status_retryable, transport_retryable};
    let mut retry = 0;
    loop {
        let (error, retryable, retry_after) = match get_xml(http, url).send().await {
            Ok(response) if response.status().is_success() => match http_body::read(response, http_body::CAPABILITY_REPLY).await {
                Ok(bytes) => return Ok(aurora_llsd::from_xml(&bytes)?),
                Err(e) => (
                    CapsError::Http(e.to_string()),
                    matches!(e, http_body::BodyError::Transport(_)),
                    None,
                ),
            },
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse().ok());
                (CapsError::Status(status), status_retryable(status), retry_after)
            }
            Err(e) => (CapsError::Http(describe_transport_error(&e)), transport_retryable(&e), None),
        };
        if !retryable || retry >= policy.retries {
            return Err(error);
        }
        let wait = policy.delay(retry, retry_after);
        retry += 1;
        log::info!("{name}: {error}; retry {retry} of {} in {} s", policy.retries, wait.as_secs());
        tokio::time::sleep(wait).await;
    }
}

pub async fn post_llsd(http: &reqwest::Client, url: &str, body: &Llsd) -> Result<Llsd, CapsError> {
    request_llsd(http, url, body, false).await
}

/// [`post_llsd`] counted under another kind than `cap` by the HTTP probe
/// (AURORA_PROFILE: inventory fetches).
pub async fn post_llsd_as(http: &reqwest::Client, url: &str, body: &Llsd, kind: HttpKind) -> Result<Llsd, CapsError> {
    let req = http.post(url).header("Content-Type", "application/llsd+xml").body(to_xml(body));
    send_llsd(req, kind).await
}

/// GET of an LLSD document (getAndSuspend).
pub async fn get_llsd(http: &reqwest::Client, url: &str) -> Result<Llsd, CapsError> {
    send_llsd(http.get(url), HttpKind::Cap).await
}

pub async fn get_llsd_as(http: &reqwest::Client, url: &str, kind: HttpKind) -> Result<Llsd, CapsError> {
    send_llsd(http.get(url), kind).await
}

pub(crate) async fn get_inventory_item_llsd(http: &reqwest::Client, url: &str) -> Result<Llsd, CapsError> {
    send_llsd_tracked(
        http.get(url),
        HttpKind::Inventory,
        probe::HttpRequest::start_inventory(probe::InventoryRead::Item),
    )
    .await
}

/// POST, or PUT (RenderMaterials writes, LLMaterialMgr::processPutQueue), of LLSD XML.
pub async fn request_llsd(http: &reqwest::Client, url: &str, body: &Llsd, put: bool) -> Result<Llsd, CapsError> {
    let req = if put { http.put(url) } else { http.post(url) };
    send_cap_body(req, body).await
}

/// Keep request-specific deadlines inside the HTTP probe, including
/// failures before the first response headers.
pub(crate) async fn send_cap_body(req: reqwest::RequestBuilder, body: &Llsd) -> Result<Llsd, CapsError> {
    send_llsd(req.header("Content-Type", "application/llsd+xml").body(to_xml(body)), HttpKind::Cap).await
}

/// Send a capability request that answers in LLSD, timed by the HTTP probe
/// under `kind` (AURORA_PROFILE).
///
/// XML is asked for, but the reply is read in the format it comes in, like
/// responseToLLSD (Second Life viewer, indra/llmessage/llcorehttputil.cpp),
/// and decompressed first when it is a gzip file (`http_body::gunzip`).
async fn send_llsd(req: reqwest::RequestBuilder, kind: HttpKind) -> Result<Llsd, CapsError> {
    send_llsd_tracked(req, kind, probe::HttpRequest::start(kind)).await
}

async fn send_llsd_tracked(req: reqwest::RequestBuilder, kind: HttpKind, timed: Option<probe::HttpRequest>) -> Result<Llsd, CapsError> {
    let finish = |timed: Option<probe::HttpRequest>, status: u16, bytes: usize, ok: bool| {
        if let Some(t) = timed {
            t.finish(status, bytes, ok);
        }
    };
    let resp = match send_timed(req.header("Accept", "application/llsd+xml"), GridReply::Capability).await {
        Ok(resp) => resp,
        Err(e) => {
            finish(timed, 0, 0, false);
            return Err(CapsError::Http(e.without_url().to_string()));
        }
    };
    let status = resp.status();
    if !status.is_success() {
        finish(timed, status.as_u16(), 0, false);
        return Err(CapsError::Status(status.as_u16()));
    }
    let header = |name| resp.headers().get(name).cloned();
    let (content_type, encoding) = (header(reqwest::header::CONTENT_TYPE), header(reqwest::header::CONTENT_ENCODING));
    // an inventory read is the largest answer a capability gives
    let limit = if matches!(kind, HttpKind::Inventory) {
        http_body::INVENTORY_REPLY
    } else {
        http_body::CAPABILITY_REPLY
    };
    let bytes = match http_body::read(resp, limit).await {
        Ok(bytes) => bytes,
        Err(e) => {
            finish(timed, 0, 0, false);
            return Err(CapsError::Http(e.to_string()));
        }
    };
    finish(timed, status.as_u16(), bytes.len(), true);
    let received = bytes.len();
    let bytes = http_body::gunzip(bytes, limit).map_err(|e| CapsError::Http(e.to_string()))?;
    if bytes.is_empty() {
        return Ok(Llsd::Undef);
    }
    // (neither line names the URL: it is a capability)
    let (format, _) = aurora_llsd::detect::detect(&bytes);
    match aurora_llsd::deserialize(&bytes) {
        Ok(reply) => {
            if format != Format::Xml || received != bytes.len() {
                log::debug!(
                    "capability reply of {received} bytes (type {content_type:?}, encoding {encoding:?}) read as {} bytes of LLSD {format:?}",
                    bytes.len()
                );
            }
            Ok(reply)
        }
        Err(e) => {
            log::warn!(
                "capability reply of {received} bytes (type {content_type:?}, encoding {encoding:?}) not read as LLSD {format:?}: {} bytes that start with \"{}\"",
                bytes.len(),
                bytes[..bytes.len().min(16)].escape_ascii()
            );
            Err(e.into())
        }
    }
}

/// How long the seed capability is asked for before the region is given up.
///
/// LLViewerRegionImpl::requestBaseCapabilitiesCoro (indra/newview/
/// llviewerregion.cpp, originally LGPL 2.1) asks again until more than
/// MAX_CAP_REQUEST_ATTEMPTS (30) requests have failed, each one given the
/// 30 s of llcorehttp (HTTP_REQUEST_TIMEOUT_DEFAULT) and its retries 1 to
/// 5 s apart (HTTP_RETRY_BACKOFF_MIN / MAX_DEFAULT). A simulator that lags
/// at the wrong moment, at login or on arrival, is not a region without
/// textures, inventory nor teleports for the rest of the session.
#[derive(Debug, Clone, Copy)]
pub struct SeedRetry {
    pub attempts: u32,
    pub timeout: Duration,
    pub min_wait: Duration,
    pub max_wait: Duration,
}

impl SeedRetry {
    /// LLViewerRegionImpl::requestSimulatorFeatureCoro stops after 30 attempts.
    pub const SIMULATOR_FEATURES: SeedRetry = SeedRetry {
        attempts: 30,
        ..Self::FIRESTORM
    };

    pub const FIRESTORM: SeedRetry = SeedRetry {
        attempts: 31,
        timeout: Duration::from_secs(30),
        min_wait: Duration::from_secs(1),
        max_wait: Duration::from_secs(5),
    };

    /// The wait after failed attempt number `failed` (from 1): doubled each
    /// time, up to the longest.
    pub fn wait(&self, failed: u32) -> Duration {
        let doubled = self.min_wait.saturating_mul(1u32 << failed.saturating_sub(1).min(16));
        doubled.min(self.max_wait)
    }
}

/// The wait with up to a fifth more, so that the viewers a restarting
/// simulator threw out do not all come back at the same instant.
fn jittered(wait: Duration) -> Duration {
    use std::hash::{BuildHasher, Hasher};
    // (a fresh hasher is seeded at random: no generator to carry around)
    let roll = std::collections::hash_map::RandomState::new().build_hasher().finish() % 1000;
    wait + wait.mul_f32(roll as f32 / 5000.0)
}

/// POST the list of wanted capabilities to the seed and return the map
/// (`requested_caps`: `second_life`, the login is Linden Lab's).
/// `still_wanted` is asked before each new attempt: the session ended, or
/// the region has another seed by now.
pub async fn resolve_seed(
    http: &reqwest::Client,
    seed: &str,
    second_life: bool,
    retry: SeedRetry,
    still_wanted: impl Fn() -> bool,
) -> Result<HashMap<String, String>, CapsError> {
    let req = Llsd::Array(requested_caps(second_life).map(Llsd::from).collect());
    // The seed itself may omit the scheme. libcurl would still POST it.
    let seed = crate::curl_url::ensure_scheme(seed);
    let mut last_err = CapsError::Status(0);
    for attempt in 1..=retry.attempts.max(1) {
        let reply = match tokio::time::timeout(retry.timeout, post_llsd(http, &seed, &req)).await {
            Ok(reply) => reply,
            Err(_) => Err(CapsError::Http(format!("no reply in {} s", retry.timeout.as_secs()))),
        };
        match reply {
            Ok(v) => match v.as_map() {
                Some(m) => {
                    let mut caps = HashMap::new();
                    for (k, val) in m {
                        let s = val.to_string_value();
                        if !s.is_empty() {
                            // `CURLOPT_URL` with no default protocol: libcurl 7.54.1's
                            // guess (`parseurlandfillconn`, lib/url.c; see curl_url.rs).
                            caps.insert(k.clone(), crate::curl_url::ensure_scheme_owned(s));
                        }
                    }
                    if attempt > 1 {
                        log::info!("seed capability answered at attempt {attempt}");
                    }
                    return Ok(caps);
                }
                // (Firestorm's "malformed response": asked again)
                None => last_err = CapsError::Http("malformed response".into()),
            },
            Err(e) => last_err = e,
        }
        log::warn!(
            "seed capability request failed (attempt {attempt} of {}): {last_err}",
            retry.attempts
        );
        if attempt == retry.attempts || !still_wanted() {
            break;
        }
        tokio::time::sleep(jittered(retry.wait(attempt))).await;
        if !still_wanted() {
            break;
        }
    }
    Err(last_err)
}

/// LLViewerRegionImpl::requestSimulatorFeatureCoro (llviewerregion.cpp):
/// retry failed GETs rather than disabling region-dependent tools for the
/// rest of a session. The owning simulator aborts this future on logout or
/// seed replacement; a valid map with hover explicitly disabled is final.
pub async fn simulator_features(http: &reqwest::Client, url: &str, retry: SeedRetry) -> Result<Llsd, CapsError> {
    let mut last = CapsError::Http("no SimulatorFeatures request attempted".into());
    for attempt in 1..=retry.attempts {
        let reply = tokio::time::timeout(retry.timeout, get_llsd(http, url)).await;
        last = match reply {
            Ok(Ok(features)) if features.as_map().is_some() => return Ok(features),
            Ok(Ok(_)) => CapsError::Http("malformed SimulatorFeatures response".into()),
            Ok(Err(error)) => error,
            Err(_) => CapsError::Http("SimulatorFeatures request timed out".into()),
        };
        // No capability URL or server response body in diagnostics.
        let reason = match &last {
            CapsError::Status(status) => format!("HTTP {status}"),
            CapsError::Http(_) => "transport failure or malformed response".into(),
            CapsError::Llsd(_) => "malformed LLSD".into(),
        };
        log::warn!(
            "SimulatorFeatures request failed (attempt {attempt} of {}): {reason}",
            retry.attempts
        );
        if attempt < retry.attempts {
            tokio::time::sleep(jittered(retry.wait(attempt))).await;
        }
    }
    Err(last)
}

#[derive(Debug, Clone)]
pub struct EqEvent {
    pub sim: std::net::SocketAddr,
    pub message: String,
    pub body: Llsd,
}

/// What an event queue, or a task working for the session, hands to it.
#[derive(Debug, Clone)]
pub enum EqMessage {
    Event(EqEvent),
    /// An answer for the viewer, told only while the session that asked for it
    /// lasts (session/currency.rs).
    Answer(Box<crate::types::NetEvent>),
    /// The poll of this simulator stopped after too many errors in a row:
    /// nothing it sends through the queue will arrive any more. With the
    /// number of that queue (`next_queue`): the simulator may have another
    /// one by the time this is read.
    Lost(std::net::SocketAddr, u64),
}

/// The number of the next event queue started: never 0, never twice.
pub(crate) fn next_queue() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// Which request of the grid a reading of its clock came from (the log
/// names it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridReply {
    Login,
    EventQueue,
    Capability,
    ChatService,
}

/// One quick reply of the grid that tells its clock (#4233): its HTTP
/// `Date`, the computer's clock when the request left and when the reply's
/// headers arrived, and the round trip between them on a monotonic clock.
#[derive(Debug, Clone, Copy)]
pub struct GridDate<'a> {
    pub date: &'a str,
    pub sent: std::time::SystemTime,
    pub received: std::time::SystemTime,
    pub round_trip: Duration,
    pub source: GridReply,
}

/// The longest round trip of a reply that may refine the clock. Whenever
/// the server stamped its `Date`, that moment lies between the request's
/// departure and the reply's arrival, so the reply bounds the difference
/// between the clocks within its round trip plus the second the `Date` is
/// cut to: 2 s keep the estimate within 1.5 s of the truth, well inside the
/// 5 s the Chat Service's receipt window allows, and a busy simulator's
/// quick replies still count. A held event queue poll (20 to 30 s; its
/// `Date` is when the request arrived, not when the reply left) never
/// qualifies.
pub const GRID_CLOCK_MAX_ROUND_TRIP_MS: i64 = 2_000;

/// How far the computer's clock may move during a request from what the
/// monotonic clock measured. More means the computer's clock was set
/// during it (a time sync stepping it, a fix by hand), or the computer
/// slept with the request in flight (the monotonic clock may not count
/// it): the reply's reading mixes two clocks. A step under this moves the
/// reading by as little, well under a second.
pub const GRID_CLOCK_STEP_TOLERANCE_MS: i64 = 250;

/// Whether a reply timed `round_trip_ms` on the monotonic clock and
/// `wall_ms` on the computer's can refine the grid's clock: quick, and with
/// the two clocks in step (the viewer applies the same rule).
pub fn steady_round_trip(round_trip_ms: i64, wall_ms: i64) -> bool {
    (0..=GRID_CLOCK_MAX_ROUND_TRIP_MS).contains(&round_trip_ms)
        && wall_ms.abs_diff(round_trip_ms) <= GRID_CLOCK_STEP_TOLERANCE_MS.unsigned_abs()
}

/// Where the grid's replies go (`on_grid_date`): the viewer refines its
/// reading of the grid's clock from them.
type GridDateSink = fn(&GridDate<'_>);
static GRID_DATE_SINK: std::sync::OnceLock<GridDateSink> = std::sync::OnceLock::new();

/// Hands `sink` each quick reply of the grid sent through `send_timed`;
/// set once, at start. It runs on the network's threads.
pub fn on_grid_date(sink: GridDateSink) {
    let _ = GRID_DATE_SINK.set(sink);
}

#[cfg(test)]
thread_local! {
    /// The tests' local servers count as the grid, on their own thread.
    static ANY_HOST_TELLS_GRID_TIME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a reply from `url` tells the grid's clock: on Second Life only,
/// over TLS to one of Linden Lab's hosts (simulators, the login server,
/// the grid's services), checked against Linden Lab's authority or a
/// public one (sim_tls.rs), whose clocks are the grid's; any status counts.
/// Elsewhere (OpenSim, hypergrid) each region may run on a machine with a
/// clock of its own, or behind a proxy answering with its own: the login's
/// reading stays, as in Firestorm, and the Chat Service history that needs
/// the exact clock exists on Second Life only.
fn tells_grid_time(url: &reqwest::Url) -> bool {
    #[cfg(test)]
    if ANY_HOST_TELLS_GRID_TIME.with(std::cell::Cell::get) {
        return true;
    }
    url.scheme() == "https" && url.host_str().is_some_and(crate::sim_tls::is_linden_host)
}

/// Sends `req`, timing it for the grid's clock: both clocks are read just
/// before the request leaves and as the reply's headers arrive, before its
/// body. A quick reply of the grid with a `Date` (`grid_date`,
/// `steady_round_trip`) goes to the sink (`on_grid_date`).
pub(crate) async fn send_timed(req: reqwest::RequestBuilder, source: GridReply) -> reqwest::Result<reqwest::Response> {
    let sent = std::time::SystemTime::now();
    let started = std::time::Instant::now();
    let resp = req.send().await?;
    let round_trip = started.elapsed();
    let received = std::time::SystemTime::now();
    let round_trip_ms = i64::try_from(round_trip.as_millis()).unwrap_or(i64::MAX);
    let wall_ms = match received.duration_since(sent) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    };
    if let Some(sink) = GRID_DATE_SINK.get()
        && steady_round_trip(round_trip_ms, wall_ms)
        && let Some(date) = grid_date(&resp)
    {
        sink(&GridDate {
            date,
            sent,
            received,
            round_trip,
            source,
        });
    }
    Ok(resp)
}

/// The `Date` of a reply that tells the grid's clock: from the grid
/// (`tells_grid_time`), and not a stored response a cache served, which
/// carries an `Age` and the `Date` of when it was first made (RFC 9111
/// §5.1).
fn grid_date(resp: &reqwest::Response) -> Option<&str> {
    if !tells_grid_time(resp.url()) || resp.headers().contains_key(reqwest::header::AGE) {
        return None;
    }
    resp.headers().get(reqwest::header::DATE).and_then(|d| d.to_str().ok())
}

// LLEventPollImpl::eventPollCoro (indra/newview/lleventpoll.cpp, originally
// LGPL 2.1): wait 1 s + 3 s per error already counted, give up after 15
// (about 5 minutes); the simulator holds a request 20 to 30 s, so one that
// lasted 10 s was held and brought no event.
const ERROR_RETRY: Duration = Duration::from_secs(1);
const ERROR_RETRY_INC: Duration = Duration::from_secs(3);
const MAX_ERRORS: u32 = 15;
const MIN_HELD: Duration = Duration::from_secs(10);

/// How a poll ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PollEnd {
    /// A 200, with or without events.
    Reply,
    Status(u16),
    /// A reply said to be LLSD that cannot be read: status 499 for
    /// HttpCoroLLSDHandler::handleSuccess (Second Life viewer,
    /// indra/llmessage/llcorehttputil.cpp), an error for the poll however
    /// long it was held.
    Unreadable,
    /// A 200 that is blank or of another type (a proxy's page): there it
    /// counts as no event. Here only when the poll was held, or it would be
    /// asked again at once without end.
    NotLlsd,
    /// Our own timeout.
    Timeout,
    /// The connection failed or was cut before a complete reply.
    Transport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// Poll again at once.
    Again,
    /// An error: poll again after this wait.
    Wait(Duration),
    /// The simulator closed the queue.
    Closed,
    GiveUp,
}

/// What to do after a poll that lasted `held`, with `errors` counted in a
/// row before it (LLEventPollImpl::eventPollCoro). A poll the simulator held
/// and that then ended without events is the normal "no event": a timeout,
/// one of its gateway statuses, or the held connection being cut, which is
/// how its end shows through our HTTP client about once a minute in a quiet
/// place. Counting those as errors, as before, stopped the queue for good
/// after twenty minutes without an event.
fn after_poll(end: PollEnd, held: Duration, errors: &mut u32) -> Next {
    let no_event = match end {
        PollEnd::Reply => true,
        PollEnd::Status(404 | 410) => return Next::Closed,
        PollEnd::Status(499 | 500 | 502 | 503 | 504) | PollEnd::NotLlsd | PollEnd::Timeout | PollEnd::Transport => held >= MIN_HELD,
        PollEnd::Status(_) | PollEnd::Unreadable => false,
    };
    if no_event {
        *errors = 0;
        return Next::Again;
    }
    if *errors >= MAX_ERRORS {
        return Next::GiveUp;
    }
    let wait = ERROR_RETRY + ERROR_RETRY_INC * *errors;
    *errors += 1;
    Next::Wait(wait)
}

/// A media type is written in any case.
fn is_llsd(content_type: &[u8]) -> bool {
    const LLSD: &[u8] = b"application/llsd+xml";
    content_type.get(..LLSD.len()).is_some_and(|t| t.eq_ignore_ascii_case(LLSD))
}

/// Long-poll `EventQueueGet` until the receiver is dropped, the simulator
/// closes the queue (404) or too many polls in a row fail.
pub async fn event_queue_loop(
    http: reqwest::Client,
    url: String,
    (sim, queue, lost): (std::net::SocketAddr, u64, std::sync::Arc<std::sync::atomic::AtomicBool>),
    tx: mpsc::UnboundedSender<EqMessage>,
    stats: std::sync::Arc<crate::NetStats>,
) {
    use std::sync::atomic::Ordering;
    let mut ack: Llsd = Llsd::Undef;
    let mut errors = 0u32;
    loop {
        if tx.is_closed() {
            return;
        }
        let body = llsd_map! { "ack" => ack.clone(), "done" => false };
        let started = std::time::Instant::now();
        let req = http
            .post(&url)
            .header("Content-Type", "application/llsd+xml")
            .header("Accept", "application/llsd+xml")
            .timeout(Duration::from_secs(75))
            .body(to_xml(&body));
        // (errors are described without their URL: it is a capability)
        let (end, why) = match send_timed(req, GridReply::EventQueue).await {
            Ok(resp) => match resp.status().as_u16() {
                200 => {
                    let llsd = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .is_some_and(|t| is_llsd(t.as_bytes()));
                    match http_body::read(resp, http_body::EVENT_QUEUE_REPLY).await {
                        Ok(bytes) => {
                            let mut end = (PollEnd::Reply, String::new());
                            match from_xml(&bytes) {
                                // like Firestorm, a reply without an id keeps the previous ack
                                Ok(v) if !v["id"].is_undef() => {
                                    ack = v["id"].clone();
                                    for ev in v["events"].as_array() {
                                        let e = EqEvent {
                                            sim,
                                            message: ev["message"].as_str().to_owned(),
                                            body: ev["body"].clone(),
                                        };
                                        if tx.send(EqMessage::Event(e)).is_err() {
                                            return;
                                        }
                                    }
                                }
                                Ok(_) => log::warn!("event queue for {sim}: reply without an id"),
                                Err(_) if llsd && !bytes.is_empty() => end = (PollEnd::Unreadable, "malformed LLSD".to_owned()),
                                Err(_) => end = (PollEnd::NotLlsd, "a reply that is not LLSD".to_owned()),
                            }
                            end
                        }
                        Err(e) => (PollEnd::Transport, e.to_string()),
                    }
                }
                status => (PollEnd::Status(status), format!("status {status}")),
            },
            Err(e) if e.is_timeout() => (PollEnd::Timeout, String::new()),
            Err(e) => (PollEnd::Transport, e.without_url().to_string()),
        };
        let held = started.elapsed();
        match after_poll(end, held, &mut errors) {
            Next::Again => {
                if end != PollEnd::Reply {
                    stats.eq_idle_polls.fetch_add(1, Ordering::Relaxed);
                }
            }
            Next::Closed => {
                log::info!("event queue for {sim} closed ({why})");
                return;
            }
            Next::Wait(wait) => {
                stats.eq_errors.fetch_add(1, Ordering::Relaxed);
                log::warn!(
                    "event queue for {sim}: {why} after {:.1} s, error {errors} of {MAX_ERRORS} in a row, next poll in {} s",
                    held.as_secs_f32(),
                    wait.as_secs()
                );
                // Keep healthy long polls and their acknowledgments untouched.
                // A failed poll retains its ack. Stagger its retry with the other
                // circuits on recovery, giving up immediately on session end.
                tokio::select! {
                    _=tx.closed()=>return,
                    _=retry_poll(&stats.connectivity,wait)=>{}
                }
            }
            Next::GiveUp => {
                stats.eq_errors.fetch_add(1, Ordering::Relaxed);
                log::warn!("event queue for {sim}: {why}, giving up after {MAX_ERRORS} errors in a row");
                // (seen at once by a session that reads a crossing first)
                lost.store(true, Ordering::Release);
                let _ = tx.send(EqMessage::Lost(sim, queue));
                return;
            }
        }
    }
}

async fn retry_poll(link: &crate::connectivity::Connectivity, wait: Duration) {
    let mut rx = link.subscribe();
    if !*rx.borrow_and_update() {
        tokio::select! {
            _=tokio::time::sleep(wait)=>if !*rx.borrow_and_update(){return;},
            _=rx.changed()=>{}
        }
    }
    if rx.wait_for(|quiet| !*quiet).await.is_ok() {
        tokio::time::sleep(jittered(Duration::from_millis(500))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test(start_paused = true)]
    async fn failed_poll_resumes_once_after_an_outage() {
        let link = crate::connectivity::Connectivity::default();
        let start = tokio::time::Instant::now();
        link.observe(start.into_std(), Some(Duration::from_secs(12)));
        let resume = async {
            tokio::time::sleep(Duration::from_secs(33)).await;
            link.observe(tokio::time::Instant::now().into_std(), Some(Duration::ZERO));
        };
        tokio::join!(retry_poll(&link, Duration::from_secs(1)), resume);
        assert!((Duration::from_millis(33500)..Duration::from_secs(34)).contains(&start.elapsed()));
    }

    const HELD: Duration = Duration::from_secs(30);
    const FAST: Duration = Duration::from_millis(200);

    #[test]
    fn a_quiet_place_never_stops_the_event_queue() {
        // every way a held poll ends without an event, for hours
        let mut errors = 0;
        for _ in 0..500 {
            for end in [PollEnd::Transport, PollEnd::Status(502), PollEnd::Timeout, PollEnd::NotLlsd] {
                assert_eq!(after_poll(end, HELD, &mut errors), Next::Again);
            }
        }
        assert_eq!(errors, 0);
        // the threshold is the 10 s the simulator holds a request at least
        assert_eq!(after_poll(PollEnd::Transport, MIN_HELD, &mut errors), Next::Again);
        assert_eq!(
            after_poll(PollEnd::Transport, MIN_HELD - FAST, &mut errors),
            Next::Wait(ERROR_RETRY)
        );
    }

    #[test]
    fn fast_failures_back_off_like_firestorm_then_give_up() {
        let mut errors = 0;
        let mut total = Duration::ZERO;
        for n in 0..MAX_ERRORS {
            // a refused connection, a gateway error at once, a forbidden cap
            let end = [PollEnd::Transport, PollEnd::Status(503), PollEnd::Status(403), PollEnd::NotLlsd][n as usize % 4];
            let Next::Wait(wait) = after_poll(end, FAST, &mut errors) else {
                panic!("error {n} should be retried");
            };
            assert_eq!(wait, Duration::from_secs(1 + 3 * u64::from(n)));
            total += wait;
        }
        // "~5 minutes, by the above rules" (lleventpoll.cpp)
        assert_eq!(total, Duration::from_secs(330));
        assert_eq!(after_poll(PollEnd::Transport, FAST, &mut errors), Next::GiveUp);
        // a status that is not a gateway one is an error however long it took
        let mut errors = 0;
        assert_eq!(after_poll(PollEnd::Status(403), HELD, &mut errors), Next::Wait(ERROR_RETRY));
    }

    #[test]
    fn the_llsd_media_type_is_read_in_any_case() {
        for (t, llsd) in [
            ("application/llsd+xml", true),
            ("Application/LLSD+XML; charset=utf-8", true),
            ("application/xml", false),
            ("", false),
        ] {
            assert_eq!(is_llsd(t.as_bytes()), llsd, "{t}");
        }
    }

    /// Unreadable LLSD is an error also after a held poll: a queue that
    /// answers nothing else is lost in the end, and the session told.
    #[test]
    fn unreadable_replies_lose_the_queue_however_long_they_were_held() {
        let mut errors = 0;
        for n in 0..MAX_ERRORS {
            let wait = ERROR_RETRY + ERROR_RETRY_INC * n;
            assert_eq!(after_poll(PollEnd::Unreadable, HELD, &mut errors), Next::Wait(wait));
        }
        assert_eq!(after_poll(PollEnd::Unreadable, HELD, &mut errors), Next::GiveUp);
    }

    #[test]
    fn a_reply_or_a_held_poll_forgets_the_errors() {
        for recovery in [(PollEnd::Reply, FAST), (PollEnd::Status(502), HELD), (PollEnd::Transport, HELD)] {
            let mut errors = 0;
            for _ in 0..MAX_ERRORS {
                after_poll(PollEnd::Transport, FAST, &mut errors);
            }
            assert_eq!(after_poll(recovery.0, recovery.1, &mut errors), Next::Again, "{recovery:?}");
            // back to the first wait, not to the give-up
            assert_eq!(after_poll(PollEnd::Transport, FAST, &mut errors), Next::Wait(ERROR_RETRY));
        }
    }

    #[test]
    fn a_missing_queue_is_closed_at_once() {
        let mut errors = 3;
        assert_eq!(after_poll(PollEnd::Status(404), FAST, &mut errors), Next::Closed);
        assert_eq!(after_poll(PollEnd::Status(410), HELD, &mut errors), Next::Closed);
        assert_eq!(errors, 3);
    }

    /// Serve canned HTTP replies, one connection each; `None` cuts the
    /// connection without a reply.
    async fn poll_server(replies: Vec<Option<Vec<u8>>>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        poll_server_paced(replies.into_iter().map(|reply| (Duration::ZERO, reply)).collect()).await
    }

    /// [`poll_server`], each reply written after its wait.
    async fn poll_server_paced(replies: Vec<(Duration, Option<Vec<u8>>)>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local simulator");
        let url = format!("http://{}/cap/queue", listener.local_addr().expect("local address"));
        let handle = tokio::spawn(async move {
            let mut bodies = Vec::new();
            for (wait, reply) in replies {
                let (mut socket, _) = listener.accept().await.expect("poll");
                let mut request = Vec::new();
                let body = loop {
                    let mut buf = [0; 2048];
                    let n = socket.read(&mut buf).await.expect("read poll");
                    assert_ne!(n, 0, "incomplete poll");
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some((_, body)) = text.split_once("\r\n\r\n")
                        && body.contains("</llsd>")
                    {
                        break body.to_string();
                    }
                };
                bodies.push(body);
                tokio::time::sleep(wait).await;
                if let Some(reply) = reply {
                    socket.write_all(&reply).await.expect("write reply");
                }
                crate::test_http::finish(socket);
            }
            bodies
        });
        (url, handle)
    }

    fn reply(status: &str, body: &[u8]) -> Option<Vec<u8>> {
        let mut r = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        r.extend_from_slice(body);
        Some(r)
    }

    #[tokio::test]
    async fn events_are_delivered_and_acknowledged_across_an_error() {
        let events = to_xml(&llsd_map! {
            "id" => 7,
            "events" => Llsd::Array(vec![llsd_map! { "message" => "TeleportFinish", "body" => llsd_map! { "n" => 1 } }]),
        });
        // events, then a cut connection (a counted error: 1 s wait), a reply
        // without an id, and the queue closes
        let (url, server) = poll_server(vec![
            reply("200 OK", &events),
            None,
            reply("200 OK", &to_xml(&llsd_map! { "events" => Llsd::Array(vec![]) })),
            reply("404 Not Found", b""),
        ])
        .await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sim: std::net::SocketAddr = "127.0.0.1:9".parse().expect("address");
        let http = reqwest::Client::builder().no_proxy().build().expect("HTTP client");
        let stats = std::sync::Arc::new(crate::NetStats::default());
        event_queue_loop(http, url, (sim, 1, Default::default()), tx, stats.clone()).await;
        let snap = stats.snapshot();
        assert_eq!((snap.eq_errors, snap.eq_idle_polls), (1, 0));
        let Some(EqMessage::Event(e)) = rx.recv().await else {
            panic!("event");
        };
        assert_eq!((e.sim, e.message.as_str(), e.body["n"].as_i32()), (sim, "TeleportFinish", 1));
        assert!(rx.recv().await.is_none(), "a closed queue is not a lost one");
        let bodies = server.await.expect("server");
        assert_eq!(bodies.len(), 4);
        let acks: Vec<i32> = bodies
            .iter()
            .map(|b| from_xml(b.as_bytes()).expect("poll LLSD")["ack"].as_i32())
            .collect();
        // the ack of the events is repeated until a reply brings a new id
        assert_eq!(acks, [0, 7, 7, 7]);
    }

    /// The `Date` of the event queue's quick replies reaches the viewer's
    /// clock (#4233), timed; a delayed reply, a cached one (`Age`) and one
    /// without a `Date` do not. Only Linden Lab's hosts count over TLS: a
    /// local host stands for them here, and tells nothing otherwise.
    #[tokio::test]
    async fn the_event_queue_hands_on_the_grids_date() {
        type Reading = (String, Duration, std::time::SystemTime, std::time::SystemTime);
        static DATES: parking_lot::Mutex<Vec<Reading>> = parking_lot::Mutex::new(Vec::new());
        on_grid_date(|r| DATES.lock().push((r.date.to_owned(), r.round_trip, r.sent, r.received)));
        let dated = |status: &str, seconds: u32, extra: &str, body: &[u8]| {
            let mut r = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nDate: Sun, 06 Nov 1994 08:49:{seconds:02} GMT\r\n{extra}Content-Length: {}\r\n\r\n",
                body.len()
            )
            .into_bytes();
            r.extend_from_slice(body);
            Some(r)
        };
        let empty = to_xml(&llsd_map! { "id" => 1, "events" => Llsd::Array(vec![]) });
        let run = |replies: Vec<(Duration, Option<Vec<u8>>)>| async move {
            let (url, server) = poll_server_paced(replies).await;
            let (tx, _rx) = mpsc::unbounded_channel();
            let sim: std::net::SocketAddr = "127.0.0.1:9".parse().expect("address");
            let http = reqwest::Client::builder().no_proxy().build().expect("HTTP client");
            event_queue_loop(
                http,
                url,
                (sim, 1, Default::default()),
                tx,
                std::sync::Arc::new(crate::NetStats::default()),
            )
            .await;
            server.await.expect("server");
        };
        let now = Duration::ZERO;
        let late = Duration::from_millis(u64::try_from(GRID_CLOCK_MAX_ROUND_TRIP_MS).expect("a duration") + 300);

        // a local host, as an OpenSim region's: nothing, whatever its status
        run(vec![
            (now, dated("200 OK", 1, "", &empty)),
            (now, dated("404 Not Found", 2, "", b"")),
        ])
        .await;
        assert!(DATES.lock().is_empty(), "{:?}", DATES.lock());

        ANY_HOST_TELLS_GRID_TIME.with(|any| any.set(true));
        run(vec![
            (now, dated("200 OK", 10, "", &empty)),
            (late, dated("200 OK", 11, "", &empty)),
            (now, dated("200 OK", 12, "Age: 30\r\n", &empty)),
            (now, reply("200 OK", &empty)),
            (now, dated("502 Bad Gateway", 14, "", b"")),
            (now, dated("404 Not Found", 15, "", b"")),
        ])
        .await;
        ANY_HOST_TELLS_GRID_TIME.with(|any| any.set(false));
        let readings = DATES.lock().clone();
        let dates: Vec<&str> = readings.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            dates,
            [
                "Sun, 06 Nov 1994 08:49:10 GMT",
                "Sun, 06 Nov 1994 08:49:14 GMT",
                "Sun, 06 Nov 1994 08:49:15 GMT"
            ]
        );
        for (_, round_trip, sent, received) in readings {
            let wall = received.duration_since(sent).expect("a reply after its request");
            assert!(round_trip < late, "{round_trip:?}");
            assert!(wall.abs_diff(round_trip) < Duration::from_millis(50), "{wall:?} {round_trip:?}");
        }

        let url = |u: &str| reqwest::Url::parse(u).expect("URL");
        assert!(tells_grid_time(&url("https://simhost-0a1b2c3d.agni.secondlife.io:12043/cap/abc")));
        assert!(tells_grid_time(&url("https://sim.aditi.lindenlab.com:12043/cap/abc")));
        assert!(!tells_grid_time(&url("http://simhost-0a1b2c3d.agni.secondlife.io:12043/cap/abc")));
        assert!(!tells_grid_time(&url("https://region.opensim.example:9000/CAPS/EQG/abc")));
        assert!(!tells_grid_time(&url("https://notsecondlife.io/cap/abc")));
    }

    /// A reply counts when it is quick and the computer's clock moved as
    /// the monotonic one did; not when the clock was set, or the computer
    /// slept, with the request in flight.
    #[test]
    fn only_a_quick_and_steady_round_trip_tells_the_grids_time() {
        assert!(steady_round_trip(0, 0));
        assert!(steady_round_trip(300, 310));
        assert!(steady_round_trip(GRID_CLOCK_MAX_ROUND_TRIP_MS, GRID_CLOCK_MAX_ROUND_TRIP_MS));
        assert!(!steady_round_trip(
            GRID_CLOCK_MAX_ROUND_TRIP_MS + 1,
            GRID_CLOCK_MAX_ROUND_TRIP_MS + 1
        ));
        assert!(!steady_round_trip(25_000, 25_000), "a held poll");
        assert!(!steady_round_trip(-1, -1));
        // the clock stepped 10 s forward, or back, during a 0.3 s request
        assert!(!steady_round_trip(300, 10_300));
        assert!(!steady_round_trip(300, -9_700));
        // asleep a minute with the request in flight
        assert!(!steady_round_trip(300, 60_300));
        assert!(steady_round_trip(300, 300 + GRID_CLOCK_STEP_TOLERANCE_MS));
        assert!(!steady_round_trip(300, 301 + GRID_CLOCK_STEP_TOLERANCE_MS));
    }

    #[tokio::test]
    async fn seed_post_negotiates_parcel_resources_and_advertises_object_animation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local seed server");
        let seed = format!("http://{}/seed", listener.local_addr().expect("local address"));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("seed client");
            let mut request = Vec::new();
            let body_start = loop {
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).await.expect("read seed request");
                assert_ne!(n, 0, "incomplete HTTP headers");
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let headers = std::str::from_utf8(&request[..body_start]).expect("HTTP headers");
            assert!(headers.starts_with("POST /seed HTTP/1.1\r\n"));
            let body_len: usize = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().expect("body length"))
                })
                .expect("content-length");
            while request.len() < body_start + body_len {
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).await.expect("read seed body");
                assert_ne!(n, 0, "incomplete LLSD request");
                request.extend_from_slice(&buf[..n]);
            }
            let requested = from_xml(&request[body_start..body_start + body_len]).expect("seed LLSD");
            let supports_animesh = requested.as_array().iter().any(|v| v.as_str() == "ObjectAnimation");
            // Support markers may not return a URL. Asset caps must still resolve.
            let mut caps = llsd_map! { "ViewerAsset" => "http://127.0.0.1/asset" };
            // The simulator only supplies services the viewer requested. A
            // missing parcel lookup must fail here, before querying resources.
            for name in ["RemoteParcelRequest", "LandResources", "AttachmentResources"] {
                if requested.as_array().iter().any(|v| v.as_str() == name) {
                    caps.insert(name, format!("http://127.0.0.1/{name}"));
                }
            }
            let body = to_xml(&caps);
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(headers.as_bytes()).await.expect("write headers");
            socket.write_all(&body).await.expect("write LLSD");
            crate::test_http::finish(socket);
            supports_animesh
        });
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("HTTP client");
        let resolved = resolve_seed(&http, &seed, false, SeedRetry::FIRESTORM, || true)
            .await
            .expect("seed response");
        assert!(server.await.expect("seed server"), "simulator was not told to send ObjectAnimation");
        assert_eq!(resolved.get("ViewerAsset").map(String::as_str), Some("http://127.0.0.1/asset"));
        assert!(!resolved.contains_key("ObjectAnimation"));
        for name in ["RemoteParcelRequest", "LandResources", "AttachmentResources"] {
            assert_eq!(
                resolved.get(name),
                Some(&format!("http://127.0.0.1/{name}")),
                "the seed must supply {name} before About Land can query script resources"
            );
        }
    }

    /// A grid may send a capability with no scheme. libcurl would still fetch it.
    #[tokio::test]
    async fn a_schemeless_viewer_asset_cap_is_stored_with_http() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local seed server");
        let seed = format!("http://{}/seed", listener.local_addr().expect("local address"));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("seed client");
            let mut request = Vec::new();
            loop {
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).await.expect("read seed request");
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let body = to_xml(&llsd_map! { "ViewerAsset" => "127.0.0.1:8003/cap/asset" });
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/llsd+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(headers.as_bytes()).await.expect("write headers");
            socket.write_all(&body).await.expect("write LLSD");
            crate::test_http::finish(socket);
        });
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("HTTP client");
        let resolved = resolve_seed(&http, &seed, false, SeedRetry::FIRESTORM, || true)
            .await
            .expect("seed response");
        server.await.expect("seed server");
        assert_eq!(
            resolved.get("ViewerAsset").map(String::as_str),
            Some("http://127.0.0.1:8003/cap/asset")
        );
    }

    /// A simulator that answers each seed request in turn with one of
    /// `replies` (an HTTP status; 200 comes with a capability map, 0 with a
    /// body that is not a map), then refuses. Returns its seed and the
    /// count of requests it got.
    async fn seed_server(replies: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicU32>) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let seed = format!("http://{}/seed", listener.local_addr().expect("address"));
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let n = seen.fetch_add(1, Ordering::SeqCst) as usize;
                // (the request is small: its headers and body come together
                // or in the next read)
                let mut request = Vec::new();
                let mut buf = [0; 4096];
                while !request.windows(7).any(|w| w == b"</llsd>") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let (status, body) = match replies.get(n).copied() {
                    Some(200) => ("200 OK", to_xml(&llsd_map! { "ViewerAsset" => "http://127.0.0.1/asset" })),
                    Some(0) => ("200 OK", to_xml(&Llsd::from("not a map"))),
                    Some(503) | None => ("503 Service Unavailable", Vec::new()),
                    Some(other) => panic!("no reply written for {other}"),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
                crate::test_http::finish(socket);
            }
        });
        (seed, count)
    }

    fn quick(attempts: u32) -> SeedRetry {
        SeedRetry {
            attempts,
            timeout: Duration::from_secs(5),
            min_wait: Duration::from_millis(2),
            max_wait: Duration::from_millis(8),
        }
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().expect("HTTP client")
    }

    /// Each request must be a GET; unlike a seed POST, it has no LLSD body.
    async fn features_server(replies: Vec<(u16, Vec<u8>)>) -> (String, tokio::task::JoinHandle<usize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local feature server");
        let url = format!("http://{}/features", listener.local_addr().expect("local address"));
        let task = tokio::spawn(async move {
            let count = replies.len();
            for (status, body) in replies {
                let (mut socket, _) = listener.accept().await.expect("feature request");
                let mut request = Vec::new();
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let mut bytes = [0; 2048];
                    let size = socket.read(&mut bytes).await.expect("GET headers");
                    assert_ne!(size, 0);
                    request.extend_from_slice(&bytes[..size]);
                }
                let headers = String::from_utf8(request).expect("HTTP headers");
                assert!(headers.starts_with("GET /features HTTP/1.1\r\n"));
                assert!(headers.to_ascii_lowercase().contains("accept: application/llsd+xml"));
                assert!(headers.ends_with("\r\n\r\n"));
                let head = format!(
                    "HTTP/1.1 {status} Reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.expect("response headers");
                socket.write_all(&body).await.expect("feature response");
                crate::test_http::finish(socket);
            }
            count
        });
        (url, task)
    }

    #[tokio::test]
    async fn simulator_features_retry_status_xml_and_non_map_failures_before_enabling_hover() {
        let (url, server) = features_server(vec![
            (503, Vec::new()),
            (200, b"not XML".to_vec()),
            (200, to_xml(&Llsd::from("not a map"))),
            (
                200,
                to_xml(&llsd_map! { "AvatarHoverHeightEnabled" => true, "VoiceServerType" => "webrtc" }),
            ),
        ])
        .await;
        let features = simulator_features(&client(), &url, quick(6)).await.expect("recovered features");
        assert!(features["AvatarHoverHeightEnabled"].as_bool());
        assert_eq!(features["VoiceServerType"].as_str(), "webrtc");
        assert_eq!(server.await.expect("feature server"), 4);
    }

    #[tokio::test]
    async fn a_read_is_retried_on_the_statuses_of_a_busy_server_only() {
        let policy = crate::fetch::RetryPolicy {
            retries: 2,
            backoff_min: Duration::from_millis(1),
            backoff_max: Duration::from_millis(2),
        };
        for (statuses, last) in [(&[503, 502, 503][..], 503), (&[503, 404][..], 404), (&[403][..], 403)] {
            let (url, server) = features_server(statuses.iter().map(|&s| (s, Vec::new())).collect()).await;
            let answer = get_xml_retried(&client(), &url, "Test", policy).await;
            assert!(matches!(answer, Err(CapsError::Status(s)) if s == last), "{answer:?}");
            assert_eq!(server.await.expect("server"), statuses.len());
        }
        // an answer that is not LLSD is no reason to ask again
        let (url, server) = features_server(vec![(200, b"not XML".to_vec())]).await;
        let answer = get_xml_retried(&client(), &url, "Test", policy).await;
        assert!(matches!(answer, Err(CapsError::Llsd(_))), "{answer:?}");
        assert_eq!(server.await.expect("server"), 1);
    }

    #[tokio::test]
    async fn simulator_features_do_not_retry_a_region_that_explicitly_disables_hover() {
        let (url, server) = features_server(vec![(200, to_xml(&llsd_map! { "AvatarHoverHeightEnabled" => false }))]).await;
        let features = simulator_features(&client(), &url, quick(6)).await.expect("unsupported region");
        assert!(!features["AvatarHoverHeightEnabled"].as_bool());
        assert_eq!(server.await.expect("feature server"), 1);
    }

    #[tokio::test]
    async fn simulator_features_stop_after_the_retry_limit() {
        let (url, server) = features_server(vec![(503, Vec::new()); 3]).await;
        let error = simulator_features(&client(), &url, quick(3)).await.expect_err("bounded retries");
        assert!(matches!(error, CapsError::Status(503)));
        assert_eq!(server.await.expect("feature server"), 3);
        assert_eq!(SeedRetry::SIMULATOR_FEATURES.attempts, 30);
    }

    #[tokio::test]
    async fn simulator_features_retry_a_request_that_never_answers() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local feature server");
        let url = format!("http://{}/features", listener.local_addr().expect("local address"));
        let count = std::sync::Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        let server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                seen.fetch_add(1, Ordering::SeqCst);
                held.push(socket);
            }
        });
        let retry = SeedRetry {
            timeout: Duration::from_millis(60),
            ..quick(3)
        };
        assert!(simulator_features(&client(), &url, retry).await.is_err());
        assert_eq!(count.load(Ordering::SeqCst), 3);
        server.abort();
    }

    #[test]
    fn seed_requests_are_spaced_like_firestorms_http_retries() {
        let f = SeedRetry::FIRESTORM;
        // more than MAX_CAP_REQUEST_ATTEMPTS (30) failures give the region up
        assert_eq!(f.attempts, 31);
        assert_eq!(f.timeout, Duration::from_secs(30));
        let waits: Vec<u64> = (1..=6).map(|failed| f.wait(failed).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 5, 5, 5]);
        assert_eq!(f.wait(10_000), Duration::from_secs(5));
        // a wait is never shortened, and lengthened by a fifth at most
        for _ in 0..200 {
            let j = jittered(Duration::from_secs(5));
            assert!(j >= Duration::from_secs(5) && j <= Duration::from_secs(6), "{j:?}");
        }
    }

    #[tokio::test]
    async fn a_seed_that_fails_at_first_is_asked_again_until_it_answers() {
        use std::sync::atomic::Ordering;
        // two refusals and a reply that is not a map, then the capabilities
        let (seed, count) = seed_server(vec![503, 0, 503, 200]).await;
        let caps = resolve_seed(&client(), &seed, false, quick(31), || true)
            .await
            .expect("capabilities");
        assert_eq!(caps.get("ViewerAsset").map(String::as_str), Some("http://127.0.0.1/asset"));
        assert_eq!(count.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_seed_that_never_answers_is_given_up_after_every_attempt() {
        use std::sync::atomic::Ordering;
        let (seed, count) = seed_server(Vec::new()).await;
        let err = resolve_seed(&client(), &seed, false, quick(6), || true)
            .await
            .expect_err("given up");
        assert!(matches!(err, CapsError::Status(503)), "{err}");
        assert_eq!(count.load(Ordering::SeqCst), 6);
        // the session ended, or the region changed its seed: no more requests
        let (seed, count) = seed_server(Vec::new()).await;
        let wanted = std::sync::atomic::AtomicBool::new(true);
        let stop_after_two = || count.load(Ordering::SeqCst) < 2 && wanted.load(Ordering::SeqCst);
        resolve_seed(&client(), &seed, false, quick(31), stop_after_two)
            .await
            .expect_err("stopped");
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_seed_request_left_without_reply_times_out_and_is_asked_again() {
        use std::sync::atomic::Ordering;
        // a simulator that accepts the connection and says nothing
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let seed = format!("http://{}/seed", listener.local_addr().expect("address"));
        let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = count.clone();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                seen.fetch_add(1, Ordering::SeqCst);
                held.push(socket);
            }
        });
        let retry = SeedRetry {
            timeout: Duration::from_millis(60),
            ..quick(3)
        };
        let err = resolve_seed(&client(), &seed, false, retry, || true).await.expect_err("no reply");
        assert!(matches!(err, CapsError::Http(_)), "{err}");
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }
}
