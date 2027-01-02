// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/exogroupmutelist.cpp, newview/exogroupmutelist.h
//     Copyright (C) 2012 Katharine Berry
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsavatarsearchmenu.cpp, newview/fsavatarsearchmenu.h
//     Copyright (c) 2014 Ansariel Hiller
//     originally LGPL 2.1 only
//   [Firestorm] newview/fschathistory.cpp, newview/fschathistory.h, newview/llagent.cpp,
//   newview/llagent.h, newview/llagentwearables.cpp,
//   newview/llagentwearables.h, newview/llavataractions.cpp,
//   newview/llavataractions.h, newview/llavatarlistitem.cpp,
//   newview/llavatarlistitem.h, newview/llfloaterdisplayname.cpp,
//   newview/llfloaterdisplayname.h, newview/llfloaterimcontainer.cpp,
//   newview/llfloaterimcontainer.h, newview/llfloaterreporter.cpp,
//   newview/llfloaterreporter.h, newview/llgroupactions.cpp,
//   newview/llgroupactions.h, newview/llgrouplist.cpp, newview/llgrouplist.h,
//   newview/llinspectavatar.cpp, newview/llinspectavatar.h,
//   newview/llmutelist.cpp, newview/llmutelist.h, llui/llnotifications.cpp,
//   newview/llpanelgroupgeneral.cpp, newview/llpanelgroupgeneral.h,
//   newview/llpanelpeople.cpp, newview/llpanelpeople.h,
//   newview/llpanelpeoplemenus.cpp, newview/llpanelplaces.cpp,
//   newview/llpanelplaces.h, newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h, newview/lltoolpie.cpp,
//   newview/lltoolpie.h, newview/llviewermenu.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llvoavatarself.cpp,
//   newview/llvoavatarself.h, newview/llweb.cpp, newview/llweb.h,
//   llprimitive/object_flags.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, ban from all groups and group
//     pinning), Kitty Barnett (SL:KB, parcel and estate actions; RLVa:KB,
//     @share checks) and Ansariel Hiller (FS:Ansariel, no Share under
//     @showinv)
//   [Firestorm] newview/fscommon.cpp, newview/fscommon.h,
//   newview/fsfloaterplacedetails.cpp, newview/fsfloaterplacedetails.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fscontactsfriendsmenu.cpp, newview/fscontactsfriendsmenu.h,
//   newview/fsscrolllistctrl.cpp
//     Copyright (c) 2014 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloateraddtocontactset.cpp, newview/fsfloateraddtocontactset.h,
//   newview/fsfloatercontactsetconfiguration.cpp,
//   newview/fspanelcontactsets.cpp
//     (C) 2013 Cinder Roxley @ Second Life
//     Boost Software License 1.0
//   [Firestorm] newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsnamelistavatarmenu.cpp, newview/fsnamelistavatarmenu.h
//     Copyright (c) 2015 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsradar.cpp, newview/fsradar.h, newview/fsradarmenu.cpp,
//   newview/fsradarmenu.h, llui/fsregistrarutils.cpp, llui/fsregistrarutils.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   [Firestorm] newview/piemenu.cpp, newview/piemenu.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp,
//   newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Second Life viewer] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/skins/default/xui/en/notifications.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Right-click menus with Firestorm's entries and order: the world (land,
//! objects, our attachments, other avatars, our avatar: menu_land.xml,
//! menu_object.xml, menu_attachment_self.xml, menu_avatar_other.xml,
//! menu_attachment_other.xml, menu_avatar_self.xml) and the avatar and
//! group names of lists (menu_people_nearby.xml, menu_fs_contacts_friends.xml,
//! menu_url_agent.xml, menu_people_groups.xml). ui/menu.rs draws the list;
//! context/pie.rs draws the radial world menu from their shared entries.
//! Entries Aurora cannot do yet stay in place, greyed out with a tooltip,
//! the way Firestorm greys the ones that do not apply.
//!
//! Menus anywhere in the interface hand their choice to the app with
//! [`request`]; the app runs them with the world menu's ones.

use super::menu;
use crate::theme::Palette;
use crate::world::World;
use crate::world::names::NameScope;
use crate::world::objects::ObjKey;
use glam::Vec3;
use uuid::Uuid;

mod customize;
mod entries;
pub use customize::{Customization, Preferences};
mod avatar_textures;
pub use avatar_textures::AvatarTexturesUi;
mod object_profile;
pub use object_profile::ObjectProfileUi;
mod multi;
mod notecards;
mod pathfinding;
pub use pathfinding::PathfindingUi;
mod pie;

#[cfg(test)]
mod group_link_tests;
#[cfg(test)]
mod radar_menu_tests;
#[cfg(test)]
mod search_menu_tests;
#[cfg(test)]
#[path = "context/sound_tests.rs"]
mod sound_tests;
#[cfg(test)]
mod toggle_tests;

pub use multi::avatars_menu;

/// Object update flags (llprimitive/object_flags.h).
pub mod flags {
    pub const OBJECT_MODIFY: u32 = 1 << 2;
    pub const OBJECT_COPY: u32 = 1 << 3;
    pub const OBJECT_ANY_OWNER: u32 = 1 << 4;
    pub const OBJECT_YOU_OWNER: u32 = 1 << 5;
    pub const SCRIPTED: u32 = 1 << 6;
    pub const HANDLE_TOUCH: u32 = 1 << 7;
    pub const OBJECT_MOVE: u32 = 1 << 8;
    pub const TAKES_MONEY: u32 = 1 << 9;
    /// FLAGS_AFFECTS_NAVMESH: flagObjectPermanent.
    pub const AFFECTS_NAVMESH: u32 = 1 << 12;
    pub const OBJECT_TRANSFER: u32 = 1 << 17;
    pub const OBJECT_GROUP_OWNED: u32 = 1 << 18;
}

#[derive(Debug, Clone)]
pub enum Target {
    Ground,
    /// An object in the world.
    Object {
        key: ObjKey,
        full_id: Uuid,
        offset: Vec3,
    },
    /// One of our attachments (menu_attachment_self.xml).
    Attachment {
        key: ObjKey,
    },
    /// An avatar; `attachment` when one of its attachments was clicked
    /// (menu_attachment_other.xml adds "Object profile").
    Avatar {
        id: Uuid,
        own: bool,
        attachment: Option<Uuid>,
    },
}

#[derive(Debug, Clone)]
pub struct ContextMenu {
    pub pos: egui::Pos2,
    /// World point that was clicked.
    pub point: Vec3,
    pub target: Target,
    /// Navigation in the radial menu, reset when opening a new menu.
    pub pie_path: Vec<usize>,
    /// Ignore the opening release and repeated egui passes in the same frame.
    pub pie_input_frame: Option<u64>,
}

impl ContextMenu {
    /// The object or attachment the menu was opened on has left the world
    /// (deleted, taken, returned, died, detached): the menu has nothing left
    /// to act on. An Aurora difference: the Second Life viewer, Firestorm and
    /// Alchemy keep the pie up, its entries greyed out by their enable
    /// callbacks (indra/newview/llviewermenu.cpp); closing it is clearer. The ground and avatar menus
    /// are never closed by this.
    pub fn object_gone(&self, world: &World) -> bool {
        match &self.target {
            Target::Object { full_id, .. } => world.objects.index_of_uuid(full_id).is_none(),
            Target::Attachment { key } => world.objects.index_of(key).is_none(),
            Target::Ground | Target::Avatar { .. } => false,
        }
    }
}

/// What the object menu entries depend on (the on_enable functions of
/// llviewermenu.cpp), worked out every frame while the menu is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectFacts {
    /// Local meshes use the ordinary object menu and build selection, with
    /// only actions that can be carried out without a simulator identity.
    pub local_preview: bool,
    /// The agent owns the rezzed linkset itself (`owns_rezzed`): "Show in
    /// inventory" is on its menu.
    pub owned: bool,
    /// RLVa `@showinv`: "Show in inventory" is greyed out
    /// (enable_object_show_original, llviewermenu.cpp).
    pub inventory_hidden: bool,
    pub local_hud_scale: Option<f32>,
    pub saved_hud_scale: bool,
    pub hud_move_locked: bool,
    /// enable_object_edit on one of our attachments, body or HUD: the
    /// build tools can select it.
    pub edit: bool,
    pub attachment_item: Option<Uuid>,
    /// enable_detach: our attachment, not held by an RLVa remove lock.
    pub detach: bool,
    /// The prim the menu is about (nil in the menus of avatars and land).
    pub id: Uuid,
    /// enable_object_touch: the prim or its parent handles touches.
    pub touch: bool,
    /// enable_object_sit: not already sitting on it.
    pub sit: bool,
    /// Object.EnableStandUp: we sit on this linkset.
    pub stand: bool,
    /// enable_object_open (LLViewerObject::allowOpen).
    pub open: bool,
    /// enable_take: ours, or modifiable and transferable; not sat on.
    pub take: bool,
    /// enable_object_take_copy: the root is copyable.
    pub take_copy: bool,
    /// enable_pay_object: the prim or its parent takes money.
    pub pay: bool,
    /// enable_buy_object: for sale and not ours (once ObjectProperties came).
    pub buy: bool,
    /// LLSelectMgr::canDoDelete (getFirstDeleteableObject).
    pub delete: bool,
    /// LLSelectMgr::enableUnlinkObjects: a linkset we can modify.
    pub unlink: bool,
    /// enable_save_into_task_inventory: Build › Save back to object
    /// contents applies to the menu's selection.
    pub save_to_contents: bool,
    /// Blocked (LLMuteList), for "Block" / "Unblock".
    pub blocked: bool,
    /// Name from ObjectProperties (block list entry).
    pub name: String,
    /// The touch and sit texts of ObjectProperties: the labels of "Touch"
    /// and "Sit here" when set (enable_object_touch, enable_object_sit).
    pub touch_name: String,
    pub sit_name: String,
    /// Roots in the menu's selection: a right click on an object that is
    /// already selected keeps the selection (handleObjectSelection), and
    /// "Take" becomes "Take multiple" (Object.VisibleTakeMultiple).
    pub roots: usize,
    /// LLSelectMgr::enableLinkObjects.
    pub link: bool,
    /// object_is_wearable: "Wear", "Add" and the attachment points.
    pub wear: bool,
    /// EditableSelected: a prim of the selection we may modify (the
    /// script actions); EditableSelectedMono adds UpdateScriptTask.
    pub scripts: bool,
    pub mono: bool,
    /// Our attachment's inventory item is a favorite (None: not known).
    pub favorite: Option<bool>,
    /// Attachment.EnableDrop: ours, its item in the inventory, building
    /// allowed on the parcel.
    pub drop: bool,
    /// The skeleton of an animated object (LLAvatarEnableResetSkeleton).
    pub animesh: Option<Uuid>,
}

impl ObjectFacts {
    /// The rules on the update flags of the clicked prim, its root and all
    /// the prims of the linkset.
    pub fn from_flags(clicked: u32, parent: u32, root: u32, family: &[u32], sitting_on: bool, for_sale: bool) -> ObjectFacts {
        let has = |f: u32, bit: u32| f & bit != 0;
        let you_own = has(root, flags::OBJECT_YOU_OWNER);
        ObjectFacts {
            attachment_item: None,
            touch: has(clicked, flags::HANDLE_TOUCH) || has(parent, flags::HANDLE_TOUCH),
            sit: !sitting_on,
            stand: sitting_on,
            take: !sitting_on && (you_own || has(root, flags::OBJECT_MODIFY) && has(root, flags::OBJECT_TRANSFER)),
            take_copy: has(root, flags::OBJECT_COPY),
            pay: has(clicked, flags::TAKES_MONEY) || has(parent, flags::TAKES_MONEY),
            buy: for_sale && !you_own && has(root, flags::OBJECT_ANY_OWNER),
            delete: family.iter().any(|&f| deletable(f)),
            unlink: family.len() > 1 && has(root, flags::OBJECT_MODIFY),
            ..ObjectFacts::default()
        }
    }
}

/// The rest of what the menus show, refreshed every frame.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Our agent id.
    pub me: Uuid,
    pub seated: bool,
    pub flying: bool,
    /// RLVa would refuse a ground sit (@sit, or @unsit while seated:
    /// RlvActions::canGroundSit), standing up (@unsit: canStand) or sitting
    /// on the clicked object (canSit): those entries are greyed.
    pub ground_sit_blocked: bool,
    pub stand_blocked: bool,
    pub object_sit_blocked: bool,
    /// No takeoff from here: RLVa's @fly or a land that refuses flight
    /// (enable_fly_land, indra/newview/llviewermenu.cpp). "Fly" is greyed;
    /// "Land" never is.
    pub fly_blocked: bool,
    /// RLVa keeps the build window closed (@edit and @rez together,
    /// LLToolMgr::canEdit): "Build" is greyed.
    pub build_blocked: bool,
    /// RLVa refuses a rezzed object on its default point ("Wear", "Add":
    /// any attachment lock) and on these points of "Attach to"
    /// (object_selected_and_point_valid, indra/newview/llviewermenu.cpp).
    pub wear_default_blocked: bool,
    pub wear_blocked_points: Vec<u8>,
    /// RLVa's @showinv: "Show in inventory" of our attachment is greyed
    /// (enable_object_show_original, indra/newview/llviewermenu.cpp).
    pub show_original_blocked: bool,
    /// RLVa is on for the session: Derender is greyed on our own
    /// attachments (enable_derender_object, indra/newview/llviewermenu.cpp).
    pub rlva_enabled: bool,
    /// The Delete key runs the menu's Delete entry (#5168). Off where the
    /// build tools' own Delete shortcut already takes the key (`app.rs`).
    pub delete_key: bool,
    /// RLVa greys "Pay" on the avatar: @pay, or a name @shownames hides
    /// (enable_pay_avatar, indra/newview/llviewermenu.cpp).
    pub pay_blocked: bool,
    pub hover_height: bool,
    pub worn_shape: Option<Uuid>,
    /// Appearance > Export my appearance XML…: our whole appearance can be
    /// written (`appearance_xml::ready`) and no outfit change or export runs,
    /// the condition of the Appearance window's gear menu entry.
    pub appearance_xml_export: bool,
    pub object: ObjectFacts,
    /// Avatar: (complexity, shown as a silhouette).
    pub complexity: Option<(u32, bool)>,
    /// Rendering exception: 0 normal, 1 never fully, 2 always fully.
    pub render: u8,
    pub blocked: bool,
    /// Only their voice is blocked for us (LLMute::flagVoiceChat): the
    /// "Block voice" check of the Disturbance submenu.
    pub voice_muted: bool,
    /// The block list refuses them: a Linden (LLAvatarActions::canBlock,
    /// LLMuteList::add), so "Block voice" is greyed.
    pub voice_mute_refused: bool,
    /// The independent owner particle filter is enabled.
    pub particles_blocked: bool,
    /// Asset blacklist owner categories: 1 worn, 2 rezzed, 4 gesture.
    pub sound_blocks: u8,
    /// Our contact sets, for "Add to contact set" (getAllContactSets).
    pub contact_sets: Vec<String>,
    pub friend: bool,
    /// RLVa `@startim` forbids an IM with this resident (RlvActions::canStartIM).
    pub im_blocked: bool,
    /// RLVa `@shownames` hides this resident's name (RlvActions::canShowName
    /// (SNC_DEFAULT, id) is false): the entries that name or address them
    /// are greyed (menu_avatar_other.xml, menu_attachment_other.xml:
    /// `RLV.CanShowName`).
    pub name_hidden: bool,
    /// RLVa `@shownames` is set, whoever the resident is: the handlers of
    /// LLAvatarGiveCard and FSAddToContactSet (llviewermenu.cpp) do nothing
    /// then, for an `@shownames:<uuid>` exception too.
    pub names_hidden: bool,
    /// EditLinkedParts.
    pub edit_linked: bool,
    /// ShowPropertyLines, shared with the World menu and terrain editor.
    pub property_lines: bool,
    /// The clicked emitter and distinct emitters whose particles crossed the click.
    pub particle_sources: Vec<ParticleMenuSource>,
    /// A particle over the sky: show only the Particles submenu.
    pub particle_only: bool,
    /// "Put on ▸ Attach" and "Attach HUD" (LLVOAvatarSelf::buildMenus).
    pub attach_points: Vec<AttachChoice>,
    /// Voice is enabled: "Call" works (LLAvatarActions::canCall).
    pub voice: bool,
    /// The avatar's voice row, when they are in our voice channel.
    pub voice_volume: Option<menu::VoiceVolume>,
    /// The avatar is in view and wears something: "Inspect" lists it.
    pub worn: bool,
    pub avatar_travel: bool,
    pub following: bool,
    /// Removable clothing types and occupied attachment points in our outfit.
    pub removable_clothing: Vec<u8>,
    pub removable_points: Vec<u8>,

    /// "Freeze" / "Eject" of the avatar, whether the eject may ban, and the
    /// estate's "Kick", "Teleport home" and "Ban".
    pub moderation: crate::world::land_moderation::Rights,
    /// The region gave us a god level: the resident's Admin entries.
    pub god: bool,
}

#[derive(Debug, Clone)]
pub struct ParticleMenuSource {
    pub object: Uuid,
    pub owner: Uuid,
    pub name: String,
    pub clicked: bool,
    pub object_blocked: bool,
    pub owner_blocked: bool,
}

/// One attachment point of "Put on ▸ Attach" or "Attach HUD".
#[derive(Debug, Clone, PartialEq)]
pub struct AttachChoice {
    pub id: u8,
    pub label: String,
    /// avatar_lad.xml group (the body part submenu; 9 is HUD) and place.
    pub group: u8,
    pub pie_slice: u8,
}

#[derive(Debug, Clone)]
pub enum CtxAction {
    /// Reopen this menu in the shared arrangement editor.
    CustomizeMenu(Box<ContextMenu>),
    SitAt(Vec3),
    SitStand,
    LookAtAvatar(Uuid),
    EditPbr(Uuid),
    ObjectProfile(Uuid),
    /// Search inventory for an object seen in-world.
    FindInInventory(Uuid),
    /// "View profile" from a list of people known besides the world
    /// (friends list, group members): it opens under RLVa's `@shownames`
    /// too, as these lists name their residents (`NameScope::Roster`).
    RosterProfile(Uuid),
    /// Save as › Collada / OBJ (Object.ExportCollada) of the prim's
    /// selection.
    SaveAs(Uuid, crate::build::export::Format),
    Pathfinding {
        id: Uuid,
        characters: bool,
    },
    ResetMeshLod(Uuid),
    ShowAvatarTextures(Uuid),
    TakeOffClothing(u8),
    DetachAt(u8),
    DetachAll,
    ResetHudScale(ObjKey),
    ForgetHudScale(ObjKey),
    SetHudMoveLock(ObjKey, bool),
    Detach(ObjKey),
    /// Take a worn attachment off, then move its item to the Trash, after
    /// Inventory's "Detach and Delete" confirmation.
    DetachDelete(ObjKey),
    AttachmentInventory(Uuid),
    EditAttachment(ObjKey),
    /// "Touch" / "Edit" of a worn item in the inventory or the
    /// outfit lists, by inventory item (handle_attachment_touch /
    /// handle_attachment_edit).
    TouchWorn(Uuid),
    EditWorn(Uuid),
    /// Appearance > Export my appearance XML…: the whole avatar, the same
    /// export as the Appearance window's gear menu (`world::appearance_xml`).
    ExportAppearanceXml,
    /// "New physics" of the outfit gallery: created, worn and edited
    /// (LLAgentWearables::createWearable).
    NewPhysics,
    /// Avatar.Freeze / Avatar.Eject: asked first (LLAvatarActions::
    /// landFreeze / landEject).
    Freeze(Uuid),
    /// A list's menu is open on a resident standing on group land the
    /// viewer does not know: its parcel is asked for (selectParcelAt), and
    /// Freeze / Eject appear once it comes when the group allows them.
    ModerationParcel(Uuid),
    Eject(Uuid),
    /// Avatar.Kick / Avatar.TeleportHome / Avatar.EstateBan of the estate's
    /// owner and managers: asked first (LLAvatarActions::estateKick,
    /// estateTeleportHome, estateBan).
    EstateKick(Uuid),
    EstateTeleportHome(Uuid),
    EstateBan(Uuid),
    /// Admin › Kick / Freeze / Unfreeze (LLAvatarActions::kick, freeze,
    /// unfreeze): asked with its message first; `flags` are GodKickUser's.
    GodKick(Uuid, u32),
    Touch(ObjKey),
    Sit {
        target: Uuid,
        offset: Vec3,
    },
    /// Camera on the clicked point; it follows the resident given, the one
    /// clicked or wearing the clicked attachment (Tools.LookAtSelection "zoom").
    Zoom(Vec3, Option<Uuid>),
    GoToAvatar(Uuid),
    FollowAvatar(Uuid),
    StopFollowing,
    /// About Land on the parcel at the clicked point (LLToolPie selects it).
    AboutLand(Vec3),
    /// Buy Land on the parcel at the clicked point (Land.Buy).
    BuyLand(Vec3),
    /// A pass for the parcel at the clicked point (Land.BuyPass).
    BuyPass(Vec3),
    SetPropertyLines(bool),
    StandUp,
    SitGround,
    ToggleFly,
    ResetCamera,
    Im(Uuid),
    /// Call a resident or a group (LLAvatarActions::startCall,
    /// LLGroupActions::startCall).
    Call(Uuid),
    /// The History window on the transcript of the nearby chat (None), of
    /// a conversation, a resident or a group.
    ShowHistory(Option<Uuid>),
    OfferTeleport(Uuid),
    /// A button of a teleport card in a conversation (accept or not).
    AnswerTeleport {
        invite: u64,
        accept: bool,
    },
    /// A button of a resident's inventory offer card (keep or reject).
    AnswerInventoryOffer {
        offer: u64,
        keep: bool,
    },
    Profile(Uuid),
    /// Rendering exception of an avatar (LLRenderMuteList).
    SetRender(Uuid, u8),
    /// "Reset skeleton" / "Reset skeleton and animations" of an avatar,
    /// ours included (Avatar.ResetSkeleton, Avatar.ResetSkeletonAndAnimations).
    ResetSkeleton {
        avatar: Uuid,
        animations: bool,
    },
    /// "Stop animations" of our avatar (Tools.StopAllAnimations:
    /// LLAgent::stopCurrentAnimations).
    StopAnimations,
    /// Me › Avatar health › "Stop avatar animations": the same, the scripts
    /// keeping their animation permissions (Tools.StopAllAnimations "stop").
    StopAnimationsKeepPermissions,
    /// Me › Avatar health › "Undeform avatar" (Tools.Undeform).
    Undeform,
    /// Me › Avatar health › "Refresh attachments" (Advanced.RefreshAttachments).
    RefreshAttachments,
    /// Block / unblock a resident (LLMuteList).
    ToggleBlock(Uuid),
    /// A group chat's moderator allows or forbids a member's text
    /// (LLIMSpeakerMgr::allowTextChat).
    ModerateGroupText {
        session: Uuid,
        agent: Uuid,
        allow: bool,
    },
    /// "Eject from group" / "Ban member" of a group chat's members, asked
    /// first (`ui::chat::moderation`).
    GroupChatEject {
        group: Uuid,
        agent: Uuid,
    },
    GroupChatBan {
        group: Uuid,
        agent: Uuid,
    },
    /// "Ban from all my groups" / "Unban from all my groups", asked first
    /// (`world::group_ban_all`).
    BanFromAllGroups {
        agent: Uuid,
        ban: bool,
    },
    /// A resident's voice volume, 0..1 with 0.5 as sent (setUserVolume,
    /// LLSpeakerVolumeStorage).
    SetVoiceVolume(Uuid, f32),
    /// Block / unblock only a resident's voice (LLAvatarActions::
    /// toggleMuteVoice: LLMute::flagVoiceChat).
    ToggleVoiceMute(Uuid),
    /// Mute or unmute a resident (or everyone, None) in nearby voice for
    /// everyone, as its moderator (LLFloaterIMContainer::moderateVoice).
    ModerateVoice(Option<Uuid>, bool),
    /// Toggle the local owner particle filter, without creating a mute entry.
    ToggleOwnerParticleFilter(Uuid),
    /// One persistent owner category in the sound blacklist (ON blocks it).
    SetOwnerSoundBlock {
        owner: Uuid,
        flag: u8,
        blocked: bool,
    },
    /// "Invite to group" (LLAvatarActions::inviteToGroup): the groups where
    /// we may invite, then the chosen group's invitation window.
    InviteToGroup(Uuid),
    /// "Share" (LLAvatarActions::share): the conversation with a resident
    /// and the inventory, to drag onto the first what to give them.
    Share(Uuid),
    /// "Give calling card" (LLAvatarGiveCard: OfferCallingCard).
    GiveCallingCard(Uuid),
    /// "Create landmark" where the agent is (About Land's Landmark).
    CreateLandmark,
    /// "Set Home to Here" (LLWorldSetHomeLocation): About Land's bottom bar.
    SetHomeHere,
    /// "Show on Map": the world map, centred on a global position (About
    /// Land's bottom bar, like My Land's LLFloaterLandHoldings::buttonCore).
    ShowPlaceOnMap {
        x: f64,
        y: f64,
        z: f32,
    },
    /// "Report Abuse" on a resident, an object or nothing (LLFloaterReporter).
    ReportAbuse(crate::report_abuse::ReportTarget),
    /// Block / unblock an object (LLMute::OBJECT).
    ToggleBlockObject {
        id: Uuid,
        name: String,
    },
    /// Block the resident or group owning a remote object, never toggle it.
    BlockObjectOwner {
        owner: Uuid,
        group_owned: bool,
    },
    /// Edit the object in the build tools (handle_object_edit).
    Edit(Uuid),
    /// "Inspect": the window of the object's prims (Floater.Show "inspect").
    Inspect(Uuid),
    /// "Inspect" of an avatar: the window on everything it wears.
    InspectAvatar(Uuid),
    /// "Derender temporarily" / "Derender & blacklist" of an avatar or an
    /// object (Object.Derender / Object.DerenderPermanent, Avatar.Derender).
    Derender {
        id: Uuid,
        permanent: bool,
    },

    /// Firestorm Tools.ScriptInfo: read simulator script statistics via the bridge.
    ScriptInfo(Uuid),
    /// Extended getScriptInfo details, requested directly without a preference.
    ObjectInfo(Uuid),
    /// "Refresh textures" of an object or of something worn: every texture
    /// of its linkset is downloaded again (Object.TexRefresh).
    RefreshTextures(Uuid),
    /// "Refresh textures" of an avatar: its bakes (Avatar.TexRefresh).
    RefreshAvatarTextures(Uuid),
    /// "Force appearance update (rebake)" (Advanced.RebakeTextures).
    Rebake,
    /// "Reload avatar": every refresh of an avatar at once (`app/avatar_reload.rs`).
    ReloadAvatar(Uuid),
    /// Take / take a copy into the inventory (derez_objects).
    Take(Uuid),
    TakeCopy(Uuid),
    /// Delete to the trash (LLSelectMgr::selectDelete), asking first when
    /// it is locked, not copyable or not ours.
    Delete(Uuid),
    DeleteConfirmed(Uuid),
    /// Pay / buy / open the object (the click-action dialogs).
    Pay(Uuid),
    /// Pay a resident (Avatar.Pay, LLAvatarActions::pay).
    PayResident(Uuid),
    Buy(Uuid),
    Open(Uuid),
    /// Unlink the linkset (Tools.Unlink).
    Unlink(Uuid),
    /// "Save back to object contents" (Tools.SaveToObjectInventory), on
    /// the menu's selection.
    SaveToObjectContents,
    /// Link the selected objects (Tools.Link).
    Link(Uuid),
    /// "Take as separate items" / "Take copies as separate items"
    /// (Object.TakeSeparate / TakeSeparateCopy): one item per root.
    TakeSeparate {
        id: Uuid,
        copy: bool,
    },
    /// "Return" (Object.Return): asked first (ReturnToOwner), then
    /// DeRezObject RETURN_TO_OWNER.
    Return(Uuid),
    /// "Put on" (Object.AttachToAvatar / AttachAddToAvatar): walk to the
    /// object, then ObjectAttach; point 0 is the object's own point.
    Wear {
        id: Uuid,
        point: u8,
        add: bool,
    },
    /// The script actions on the selection (Tools.SelectedScriptAction).
    Scripts {
        id: Uuid,
        action: crate::build::script_queue::QueueKind,
    },
    /// "Drop" one of our attachments (Attachment.Drop): asked first
    /// (AttachmentDrop), then ObjectDrop.
    Drop(ObjKey),
    /// Local particle-only filtering, independent of mute/derender.
    SetParticleBlock {
        id: Uuid,
        owner: bool,
        blocked: bool,
    },
    /// "Add to / Remove from favorites" of our attachment's inventory item
    /// (Object.SetFavorite).
    AttachmentFavorite(Uuid),
    /// "Edit linked parts" (Tools.EditLinkedParts).
    EditLinkedParts(bool),
    /// Land menu: build tools, create (Land.Build) or terraform (Land.Edit).
    Build,
    EditTerrain,
    /// Change our display name (LLFloaterDisplayName).
    DisplayName,
    HoverHeight,
    OpenAppearance {
        tab: usize,
        editing: bool,
    },
    /// People floater on a tab (0 nearby, 1 friends, 2 groups).
    OpenPeople(u8),
    /// Camera on an avatar of a list, following it (Avatar.ZoomIn).
    ZoomAvatar(Uuid),
    /// Teleport to where an avatar is (FSRadar teleport_to).
    TeleportToAvatar(Uuid),
    /// World map on an avatar (Avatar.ShowOnMap).
    ShowOnMap(Uuid),
    /// Place link of a text (SLURL): place details window (FSFloaterPlaceDetails
    /// "remote_place"), world map on it, teleport there once confirmed
    /// (TeleportViaSLAPP).
    ShowPlaceInfo(String, glam::Vec3),
    ShowPlace(String, glam::Vec3),
    /// Web link clicked in a text: opened at once when trusted, else after
    /// the external link warning.
    OpenUrl(String),
    /// A web link whose text names another site, `says`: asked first.
    OpenNamedLink {
        url: String,
        says: String,
    },
    /// An "Open in browser" button (LLWeb::loadURLExternal): the system
    /// browser whatever the browser choice, after the same link checks.
    OpenUrlExternal(String),
    /// A web link a built-in browser's page opened in a new window, right
    /// after a press on that page (`ui/web_view.rs`, LLMediaCtrl
    /// MEDIA_EVENT_CLICK_LINK_HREF → LLWeb::loadURL): `external` for the
    /// "_external" target. The system browser always asks first
    /// (LLWeb::loadURLExternal's WebLaunchExternalTarget), and a warning
    /// already on screen is never replaced (`App::open_new_window_link`).
    OpenNewWindowUrl {
        url: String,
        external: bool,
    },
    /// A `secondlife:///app/...` command clicked in a text (`slapp.rs`).
    AppLink(crate::slapp::AppLink),
    /// A line a web page wants said on a channel in the user's name: asked
    /// first (`App::page_chat_question`).
    PageChat {
        channel: i32,
        text: String,
    },
    TeleportToPlace(String, glam::Vec3),
    TeleportToPlaceConfirmed(String, glam::Vec3),
    /// Rights given to a friend (GrantUserRights).
    GrantRights {
        friend: Uuid,
        rights: i32,
    },
    /// The Invisible status set or left from a friend list's menu (Firestorm
    /// puts its GlobalOnlineStatusToggle there): `World::set_invisible`.
    SetInvisible(bool),
    /// Mute / unmute a friend's online / offline alerts (#4955).
    MuteNotices {
        friend: Uuid,
        muted: bool,
    },
    /// Friendship: offer (with a message) / end, both confirmed first.
    AddFriend(Uuid),
    RemoveFriend(Uuid),
    /// Several friends removed, after one confirmation (removeFriendsDialog).
    RemoveFriends(Vec<Uuid>),
    /// A text conference with these residents (startConference).
    Conference(Vec<Uuid>),
    /// A voice conference with these residents (startAdhocCall).
    ConferenceCall(Vec<Uuid>),
    /// A teleport offer to each of them (one prompt).
    OfferTeleports(Vec<Uuid>),
    /// Ask an avatar to teleport us to them (TeleportRequest prompt).
    RequestTeleport(Uuid),
    GroupChat(Uuid),
    /// Make a group active (ActivateGroup), pin it in the lists, leave it.
    ActivateGroup(Uuid),
    /// Join a group through the confirmation of LLGroupActions::join, from a
    /// group link's menu (`group_link_menu`).
    JoinGroup(Uuid),
    /// Ask for a group's data (GroupProfileRequest) as a group link's menu
    /// opens (FSCommon::requestGroupData).
    RequestGroupData(Uuid),
    PinGroup(Uuid),
    LeaveGroup(Uuid),
    /// Block / unblock a group's chat (exoGroupMuteList).
    GroupChatBlocked(Uuid, bool),
    /// List one of our groups in our profile or not, and receive its
    /// notices or not (LLAgent::setUserGroupFlags, the other flag kept).
    GroupInProfile(Uuid, bool),
    GroupNotices(Uuid, bool),
    /// Contact sets and nicknames (LGGContactSets).
    ContactSet(crate::ui::contacts::SetEdit),
    /// "New contact set…" of an "Add to contact set" submenu: its name
    /// asked (AddNewContactSet), then these residents added to it.
    NewContactSet(Vec<Uuid>),
    /// Mark ▸ a colour of the radar and mini-map menus
    /// (Nearby.People.SetAvatarMarkColor, Minimap.Mark).
    MarkAvatars(Vec<Uuid>, crate::world::avatar_marks::Rgb),
    /// Mark ▸ Custom color…: the colour picker opens for these residents.
    MarkCustom {
        ids: Vec<Uuid>,
        source: AvatarList,
    },
    /// Mark ▸ Clear Mark(s) (Nearby.People.ClearAvatarMarkColor).
    ClearMarks(Vec<Uuid>),
    /// Mark ▸ Clear all Marks (Nearby.People.ClearAllAvatarMarkColors).
    ClearAllMarks,
}

/// "Add to contact set": one entry per set, then "New contact set…"
/// (menu_fs_contacts_friends.xml, LLAvatarActions::addToContactSet: the
/// sets of FSFloaterAddToContactSet's list and its "+", AddNewContactSet;
/// fsfloateraddtocontactset.cpp, originally under the Boost Software License,
/// Copyright (C) 2013 Cinder Roxley: its notice is at the top of
/// `ui/people/sets.rs` and in NOTICE.md).
pub fn contact_set_submenu(ui: &mut egui::Ui, p: &Palette, world: &World, ids: &[Uuid], label: &str) {
    let sets = world.contact_sets.set_names();
    menu::submenu(ui, p, "users-group", label, !ids.is_empty(), |ui| {
        if sets.is_empty() {
            menu::item_if(ui, p, "users-group", aurora_i18n::tr!("ui-contacts-no-contact-sets"), false);
        }
        for set in sets {
            if menu::item(ui, p, "users-group", &set) {
                request(
                    ui.ctx(),
                    CtxAction::ContactSet(crate::ui::contacts::SetEdit::Add { set, ids: ids.to_vec() }),
                );
            }
        }
        menu::separator(ui, p);
        if menu::item(ui, p, "plus", aurora_i18n::tr!("ui-context-new-contact-set")) {
            request(ui.ctx(), CtxAction::NewContactSet(ids.to_vec()));
        }
    });
}

/// Clicks the row `label` of the menu `body` draws: what it asked.
#[cfg(test)]
pub(crate) fn click_row(label: &str, body: &mut dyn FnMut(&mut egui::Ui)) -> Vec<CtxAction> {
    use crate::ui::widgets::elide_tests::{Frames, painted};
    let mut frames = Frames::new();
    frames.run(Vec::new(), &mut *body);
    let texts = frames.run(Vec::new(), &mut *body);
    let at = painted(&texts, label).rect.center();
    let _ = take_requests(&frames.ctx);
    frames.click(at, &mut *body);
    take_requests(&frames.ctx)
}

/// The demo's region with the avatar of `id` drawn near us, who stand.
#[cfg(test)]
pub(crate) fn world_with_avatar(id: Uuid) -> World {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    let mut avatar = crate::demo::action_avatar(false);
    avatar.local_id = 9100;
    avatar.full_id = id;
    let handle = world.main_region.expect("the demo's region");
    world.apply(aurora_net::NetEvent::ObjectUpdates {
        handle,
        objects: vec![avatar],
    });
    assert!(crate::autopilot::avatar_position(&world, id).is_some(), "drawn");
    assert!(!world.agent.is_sitting(), "standing");
    world
}

/// egui temp data: actions chosen in menus this frame.
fn requests_id() -> egui::Id {
    egui::Id::unique("aurora_context_requests")
}

/// Hand a menu choice to the app (run after the interface pass).
/// The online status entries of a friend list's menu, for the friends
/// `ids` (one, or a selection of several):
/// - whether they see us online: "visible to this friend" for one,
///   "visible to the selected friends" for several, ticked when all of them
///   do; a click gives the right to every one of them, or takes it from
///   every one (with the map, which needs it: `contacts::rights_after`);
/// - "Invisible to all friends": the Invisible status of the status menu,
///   where Firestorm's friend menus have their GlobalOnlineStatusToggle
///   (every friend sees us online, or none does). Aurora's status hides us
///   from every friend and, when it is left, gives the right back only to
///   the friends who had it: a friend hidden by hand stays hidden, so the
///   entry says what it does rather than "visible to all friends", and it
///   is not confirmed as Firestorm's ConfirmGlobalOnlineStatusToggle is.
///
/// Returns the rights to give, friend by friend (GrantUserRights).
pub(crate) fn online_status_items(ui: &mut egui::Ui, p: &Palette, world: &World, ids: &[Uuid]) -> Vec<(Uuid, i32)> {
    use crate::world::social::rights;
    let friends = &world.social.friends;
    let chosen: Vec<_> = ids.iter().filter_map(|id| friends.iter().find(|f| f.id == *id)).collect();
    let mut changes = Vec::new();
    if let Some(first) = chosen.first() {
        let on = chosen.iter().all(|f| f.rights_given & rights::ONLINE_STATUS != 0);
        let label = if chosen.len() > 1 {
            aurora_i18n::tr!("ui-context-online-status-visible-to-selected-friends")
        } else {
            aurora_i18n::tr!("common-online-status-visible-to-this-friend")
        };
        if menu::check(ui, p, "eye-filled", label, on, true) {
            changes = crate::ui::contacts::rights_for_selection(friends, ids, first.id, rights::ONLINE_STATUS, !on);
        }
    }
    let invisible = world.status.invisible.on;
    if menu::check(
        ui,
        p,
        "eye-off",
        aurora_i18n::tr!("ui-context-invisible-to-all-friends"),
        invisible,
        true,
    ) {
        request(ui.ctx(), CtxAction::SetInvisible(!invisible));
    }
    changes
}

pub fn request(ctx: &egui::Context, a: CtxAction) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<CtxAction>>(requests_id()).push(a));
}

pub fn take_requests(ctx: &egui::Context) -> Vec<CtxAction> {
    ctx.data_mut(|d| d.remove_temp::<Vec<CtxAction>>(requests_id())).unwrap_or_default()
}

/// Where an avatar is (render space): its object if loaded, else its
/// coarse location (the radar's positions).
pub fn avatar_position(world: &World, id: &Uuid) -> Option<Vec3> {
    world.avatar_map_position(*id)
}

/// egui temp data: row hovered last frame in the world menu.
const HOVERED: &str = "world_context_menu_hovered";

/// Draw the world menu; `menu` becomes `None` once it closed.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    menu: &mut Option<ContextMenu>,
    f: &Facts,
    use_pie: bool,
    prefs: &mut Preferences,
    customization: &mut Customization,
) -> bool {
    if menu.is_none() && !customization.active() {
        return false;
    }
    let saved_before = prefs.clone();
    if menu::dismiss_on_window_change(ctx) {
        *menu = None;
        ctx.data_mut(|d| d.remove::<Option<usize>>(egui::Id::unique(HOVERED)));
        customization.close(ctx, prefs);
        return *prefs != saved_before;
    }
    let Some(m) = menu.clone() else {
        customization.close(ctx, prefs);
        return *prefs != saved_before;
    };
    let mut open = true;
    let entries = entries::world_menu(&m.target, f, m.point);
    // Not while the arrangement is edited: Delete removes a separator there.
    if f.delete_key
        && !customization.editing(prefs)
        && let Some(action) = delete_key_action(ctx, &entries)
    {
        request(ctx, action);
        *menu = None;
        ctx.data_mut(|d| d.remove::<Option<usize>>(egui::Id::unique(HOVERED)));
        customization.close(ctx, prefs);
        return *prefs != saved_before;
    }
    let hovered = if use_pie && !customization.force_list() {
        let voice = match m.target {
            Target::Avatar { id, own: false, .. } => f.voice_volume.map(|v| (id, v)),
            _ => None,
        };
        let (entries, customized) = customize::radial_entries(&m, f, &entries, prefs);
        let mut radial = m;
        let hovered = pie::show(ctx, p, &mut radial, &entries, voice, &mut open, customized);
        *menu = Some(radial);
        hovered
    } else {
        if let Some(m) = menu.as_mut() {
            m.pie_path.clear();
            m.pie_input_frame = None;
        }
        menu::popup_at(ctx, egui::Id::unique("world_context_menu"), m.pos, &mut open, p, |ui| {
            // This header is outside the arrangement catalogue: it cannot be
            // dragged, hidden or moved into an icon bar. Moderation is grouped
            // with the other scene actions instead of extending this header.
            if let Target::Avatar { id, own: false, .. } = m.target
                && let Some(voice) = f.voice_volume
            {
                voice_control(ui, p, id, voice);
                menu::separator(ui, p);
            }
            // The editor resets its UI's height. A child UI starts below the
            // fixed header, so that reset cannot rewind onto the voice row.
            ui.scope(|ui| customization.show(ui, p, &m, f, &entries, prefs));
        })
    };
    // UISndPieMenuSliceHighlight0..7 when an enabled row gets hovered (the
    // eight slices of Firestorm's default pie menu, PieMenu::draw)
    let before = ctx.data_mut(|d| d.get_temp::<Option<usize>>(egui::Id::unique(HOVERED)).flatten());
    if hovered != before {
        if let Some(i) = pie_hover_sound(hovered, use_pie, customization.force_list()) {
            super::sound_cues::request(ctx, crate::ui_sound::UiSound::PieMenuSlice(i));
        }
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(HOVERED), hovered));
    }
    if !open {
        *menu = None;
        customization.close(ctx, prefs);
        ctx.data_mut(|d| d.remove::<Option<usize>>(egui::Id::unique(HOVERED)));
    }
    *prefs != saved_before
}

/// The Delete key while the world menu is open: the Legacy Viewer's hidden
/// Edit menu binds "Del" to LLEditDelete (menu_edit.xml,
/// indra/newview/llviewermenu.cpp), which deletes the menu's selection when
/// LLSelectMgr::canDoDelete allows it. Here it runs the menu's own Delete
/// row, so the same enable rule (one deletable root, RLVa's
/// rlvCanDeleteOrReturn) and the same confirmations apply. A text field that
/// has the keyboard keeps the key, as LLEditDelete prefers it.
fn delete_key_action(ctx: &egui::Context, entries: &[entries::Entry]) -> Option<CtxAction> {
    fn find(entries: &[entries::Entry]) -> Option<&CtxAction> {
        entries.iter().find_map(|e| match &e.kind {
            entries::Kind::Action(a @ CtxAction::Delete(_)) if e.enabled => Some(a),
            entries::Kind::Submenu(sub) => find(sub),
            _ => None,
        })
    }
    // Only a text field keeps the key (LLEditDelete defers to the focused
    // editor): a focused menu row or button must not, as egui focuses them
    // for keyboard navigation while the menu is open.
    if ctx.text_edit_focused() || !ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
        return None;
    }
    let action = find(entries)?.clone();
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete))
        .then_some(action)
}

/// Where an avatar menu of a list is opened: each place has its own
/// Firestorm menu, with the same entries in a different order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarList {
    /// People › Nearby (menu_people_nearby.xml).
    Nearby,
    /// The mini-map's More submenu uses the radar entries for a visible dot.
    MiniMap,
    /// People › Friends (menu_fs_contacts_friends.xml).
    Friend,
    /// A name in the chat or a conversation (menu_url_agent.xml).
    Name,
    /// A resident found by Search › People (menu_fs_avatar_search.xml,
    /// FSAvatarSearchMenu, indra/newview/fsavatarsearchmenu.cpp).
    Search,
}

/// A resident's voice row, only while they are in our voice channel and are
/// not us: LLInspectAvatar::updateVolumeSlider hides the slider and the mute
/// button otherwise, and a greyed row in every menu of everyone out of voice
/// would only push the entries down. The inspector held them; Aurora puts
/// them at the top of every menu of the resident.
pub fn voice_volume_of(world: &World, id: Uuid) -> Option<menu::VoiceVolume> {
    if id == world.agent_id || id.is_nil() || !world.calls.hears(&id) {
        return None;
    }
    let name = world.legacy_name(&id).unwrap_or_else(|| world.social.name_of(&id));
    Some(menu::VoiceVolume {
        volume: world.calls.volume(&id),
        muted: world.voice_blocked(&id),
        can_mute: !crate::world::mutes::is_linden(&name),
        moderated: world.nearby_voice_moderated(&id),
    })
}

/// The voice row and a separator under it.
fn voice_row(ui: &mut egui::Ui, p: &Palette, id: Uuid, voice: Option<menu::VoiceVolume>) {
    let Some(voice) = voice else {
        return;
    };
    voice_edit(ui, p, id, voice);
    menu::separator(ui, p);
}

/// The voice row alone, its changes handed to the app.
fn voice_edit(ui: &mut egui::Ui, p: &Palette, id: Uuid, voice: menu::VoiceVolume) {
    voice_control(ui, p, id, voice);
    voice_moderation(ui, p, id, voice);
}

fn voice_control(ui: &mut egui::Ui, p: &Palette, id: Uuid, voice: menu::VoiceVolume) {
    match menu::voice_volume(ui, p, voice) {
        Some(menu::VoiceEdit::Volume(v)) => request(ui.ctx(), CtxAction::SetVoiceVolume(id, v)),
        Some(menu::VoiceEdit::ToggleMute) => request(ui.ctx(), CtxAction::ToggleVoiceMute(id)),
        None => {}
    }
}

/// The display choices of a resident (`CtxAction::SetRender`): always in
/// full, never fully, by the preferences; the in-world menu's and the
/// people lists'.
pub(crate) fn render_choices() -> [(u8, &'static str, &'static str); 3] {
    [
        (2, "user-scan", aurora_i18n::tr!("ui-context-always-show-full-detail")),
        (1, "ghost-filled", aurora_i18n::tr!("ui-context-never-fully-render")),
        (
            0,
            "adjustments-filled",
            aurora_i18n::tr!("ui-context-display-according-to-your-preferences"),
        ),
    ]
}

fn voice_moderation(ui: &mut egui::Ui, p: &Palette, id: Uuid, voice: menu::VoiceVolume) {
    // menu_conversation.xml's moderator entries (ModerateVoiceMuteSelected /
    // UnMuteSelected, ModerateVoiceMute / Unmute)
    if let Some(moderated) = voice.moderated {
        let (icon, label) = if moderated {
            ("microphone-filled", aurora_i18n::tr!("ui-context-voice-unmute-for-everyone"))
        } else {
            ("microphone-off", aurora_i18n::tr!("ui-context-voice-mute-for-everyone"))
        };
        if menu::item(ui, p, icon, label) {
            request(ui.ctx(), CtxAction::ModerateVoice(Some(id), !moderated));
        }
        if menu::item(ui, p, "microphone-off", aurora_i18n::tr!("ui-context-voice-mute-everyone")) {
            request(ui.ctx(), CtxAction::ModerateVoice(None, true));
        }
        if menu::item(ui, p, "microphone-filled", aurora_i18n::tr!("ui-context-voice-unmute-everyone")) {
            request(ui.ctx(), CtxAction::ModerateVoice(None, false));
        }
    }
}

/// Right-click menu of an avatar name in a list. Our own name gets only
/// the profile; a resident in our voice channel gets their voice volume
/// first.
pub fn avatar_list_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, kind: AvatarList) {
    avatar_menu_reporting(ui, p, world, id, kind, NameScope::World, None, false);
}

/// `avatar_list_menu` for a row of a list of people known besides the
/// world (friends list, group members, search results): RLVa's `@shownames`
/// restricts nothing of their menu there. FSContactsFriendsMenu::
/// enableContextMenuItem (indra/newview/fscontactsfriendsmenu.cpp) and
/// FSNameListAvatarMenu::enableContextMenuItem
/// (indra/newview/fsnamelistavatarmenu.cpp, the menu LLPanelGroupGeneral and
/// the group's member lists set) test the radar entry for "Teleport to" and
/// "Track", LLAvatarActions::canZoomIn for "Zoom in" and nothing for the
/// profile; neither asks RlvActions::canShowName.
pub fn avatar_roster_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, kind: AvatarList) {
    avatar_menu_reporting(ui, p, world, id, kind, NameScope::Roster, None, true);
}

/// "Show profile" and "Zoom in" of the menu of a name in a text
/// (menu_url_agent.xml) are greyed under `@shownames`, for anyone but
/// oneself, whose menu is not this one (FSCommon::checkIsActionEnabled,
/// FS_RGSTR_ACT_SHOW_PROFILE and FS_RGSTR_ACT_ZOOM_IN,
/// indra/newview/fscommon.cpp). A click on the name still opens the profile
/// where the name is shown, as LLAgentHandler tests nothing. `own_menu`: a
/// row of a list that has its own menu (`avatar_roster_menu`), which tests
/// neither.
fn name_menu_restricted(kind: AvatarList, own_menu: bool, shownames: bool) -> bool {
    kind == AvatarList::Name && !own_menu && shownames
}

/// "Add friend" is offered to `named`, a resident `@shownames` does not
/// hide (RlvActions::canShowName): the people lists test it
/// (PeopleContextMenu "can_add", indra/newview/llpanelpeoplemenus.cpp,
/// LLPanelPeople::updateButtons); the menu of a name does not
/// (FS_RGSTR_ACT_ADD_FRIEND of FSCommon::checkIsActionEnabled asks only for
/// someone else who is not a friend), nor does the search's
/// (FSAvatarSearchMenu "can_add": anyone who is not a friend yet).
fn offers_friendship(kind: AvatarList, friend: bool, named: bool) -> bool {
    !friend && (matches!(kind, AvatarList::Name | AvatarList::Search) || named)
}

/// A name `@shownames` hides in `scope` has no menu in a chat: the Legacy
/// Viewer writes the stand-in of a hidden speaker as plain text
/// (FSChatHistory::appendMessage links a name only when
/// `!chat.mRlvNamesFiltered`) and its header opens no context menu
/// (FSChatHistoryHeader: `mShowContextMenu = false`,
/// indra/newview/fschathistory.cpp); a hidden name inside a text is plain
/// text too (RlvUtil::filterNames and filterMentions). The people lists keep
/// their restricted menu (NearbyPeopleContextMenu).
pub fn name_has_menu(world: &World, scope: NameScope, id: Uuid) -> bool {
    world.rlva_shows_name(scope, id)
}

/// The menu of a name shown in `scope`: the nearby chat names the residents
/// around as `@shownames` allows (`NameScope::World`), a conversation names
/// its people (`NameScope::Roster`, `chat::conversation_names`).
pub fn avatar_name_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, scope: NameScope) {
    avatar_menu_reporting(ui, p, world, id, AvatarList::Name, scope, None, false);
}

/// The menu of the sender of a chat line shown in `scope`: its "Report
/// abuse" carries the line (menu_avatar_icon.xml report_abuse,
/// LLFloaterReporter::showFromChat).
pub fn chat_sender_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, scope: NameScope, line: &crate::world::ChatLine) {
    avatar_menu_reporting(
        ui,
        p,
        world,
        id,
        AvatarList::Name,
        scope,
        Some(crate::report_abuse::chat_target(id, line)),
        false,
    );
}

/// RlvActions::canPayAvatar (rlvactions.cpp): under @pay the "Pay" of a
/// resident is greyed where it is offered (PeopleContextMenu, FSRadarMenu,
/// FSFloaterContacts::refreshUI, LLInspectAvatar::enablePay), instead of
/// being refused after the click.
pub fn can_pay_resident(world: &World) -> bool {
    world.rlva_can_pay()
}

/// "Share" of a resident's menus is greyed where LLAvatarActions::share
/// (indra/newview/llavataractions.cpp) refuses after the click: a resident
/// RLVa's `@share` keeps us from giving to, its exceptions left out
/// (RlvActions::canGiveInventory), and everyone while `@showinv` keeps the
/// inventory closed (FIRE-8804).
pub fn can_share_with(world: &World, id: Uuid) -> bool {
    world.rlva.allows("share", &id.to_string()) && !world.rlva.has("showinv")
}

/// We can walk to a resident: their avatar is drawn around us and we are
/// not sitting.
pub(crate) fn can_walk_to(world: &World, id: Uuid) -> bool {
    !world.agent.is_sitting() && crate::autopilot::avatar_position(world, id).is_some()
}

/// "Follow" a resident, or "Stop following" the one we follow.
pub(crate) fn follow_row(ui: &mut egui::Ui, p: &Palette, id: Uuid, travel: bool, following: bool) {
    let label = if following {
        aurora_i18n::tr!("ui-context-stop-following")
    } else {
        aurora_i18n::tr!("common-follow")
    };
    if menu::item_if(ui, p, "current-location-filled", label, travel || following) {
        request(
            ui.ctx(),
            if following {
                CtxAction::StopFollowing
            } else {
                CtxAction::FollowAvatar(id)
            },
        );
    }
}

/// @showworldmap greys the buttons and entries that open the world map on a
/// resident or a place (LLPanelProfileSecondLife::updateButtons and
/// onEnableMenu, LLPanelPlaces::updateVerbs, LLLandmarksPanel::isActionEnabled,
/// LLTeleportHistoryPanel::updateVerbs and isActionEnabled,
/// FSFloaterContacts::refreshUI): the map itself does not open.
pub fn can_show_on_map(world: &World) -> bool {
    !world.rlva.has("showworldmap")
}

/// "Show in inventory" of a rezzed object is for a linkset the agent owns
/// itself. A group-deeded one is owned by the group (its OwnerID), and its
/// items are not in the agent's inventory, even when the group's object
/// powers give it the OBJECT_YOU_OWNER flag: that flag is left out here.
pub fn owns_rezzed(owner_id: Uuid, agent_id: Uuid) -> bool {
    !agent_id.is_nil() && owner_id == agent_id
}

/// "Mute online / offline alerts", a check of a friend's menus (#4955, an
/// Aurora addition): the friends list's and the profile's. Nothing for a
/// resident who is not a friend.
pub fn notices_mute_check(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid) {
    if !world.social.is_friend(&id) {
        return;
    }
    let muted = world.contact_sets.notices_muted(&id);
    if menu::check(
        ui,
        p,
        "bell-minus-filled",
        aurora_i18n::tr!("ui-context-mute-online-alerts"),
        muted,
        true,
    ) {
        request(ui.ctx(), CtxAction::MuteNotices { friend: id, muted: !muted });
    }
}

fn avatar_menu_reporting(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    id: Uuid,
    kind: AvatarList,
    scope: NameScope,
    report: Option<crate::report_abuse::ReportTarget>,
    // a row of a list with its own Legacy menu, not the menu of a name in a
    // text (`name_menu_restricted`)
    own_menu: bool,
) {
    let ctx = ui.ctx().clone();
    let act = |a: CtxAction| request(&ctx, a);
    if id == world.agent_id {
        if menu::item(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile")) {
            act(CtxAction::Profile(id));
        }
        return;
    }
    let friend = world.social.friends.get(&id).cloned();
    let blocked = world.is_avatar_blocked(&id);
    let here = avatar_position(world, &id).is_some();
    let mappable = world.can_locate_avatar(id);
    let travel = can_walk_to(world, id);
    let following = world.following_avatar == Some(id);
    let online = friend.as_ref().is_none_or(|f| f.online);
    // A list of people known besides the world names its resident, and its
    // menu points at them in the world while RLVa hides them around us, as
    // in the Legacy Viewer: "Zoom in", "Teleport to" and "Track" of
    // FSContactsFriendsMenu and FSNameListAvatarMenu follow the object and
    // the radar entry alone (`avatar_roster_menu`).
    let name_menu_restricted = name_menu_restricted(kind, own_menu, world.rlva.has("shownames"));
    let here = here && !name_menu_restricted;
    let name = world.social.name_in(scope, &id);
    if !world.rlva_shows_name(scope, id) {
        // RLVa's restricted nearby/name menu exposes no profile, identity
        // clipboard or conversation-history routes (RlvActions::canShowName).
        // The teleport offer and request stay in the people lists, as in the
        // Legacy Viewer's PeopleContextMenu. A chat opens no menu on a
        // hidden name (`name_has_menu`); another list of names (the bumps)
        // gets this one without the teleports.
        if kind != AvatarList::Name {
            if menu::item_if(
                ui,
                p,
                "send-filled",
                aurora_i18n::tr!("common-offer-teleport"),
                online && world.rlva_can_offer_teleport(id),
            ) {
                act(CtxAction::OfferTeleport(id));
            }
            if menu::item_if(ui, p, "car-filled", aurora_i18n::tr!("common-request-teleport"), online) {
                act(CtxAction::RequestTeleport(id));
            }
        }
        if menu::item_if(ui, p, "zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), here) {
            act(CtxAction::ZoomAvatar(id));
        }
        let text = if blocked {
            aurora_i18n::tr!("common-unblock")
        } else {
            aurora_i18n::tr!("common-block")
        };
        if menu::item(ui, p, "ban", text) {
            act(CtxAction::ToggleBlock(id));
        }
        return;
    }
    // (not for a resident whose name is hidden: LLAvatarListItem::setShowVoiceVolume)
    voice_row(ui, p, id, voice_volume_of(world, id));
    let profile = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "user-filled", aurora_i18n::tr!("common-view-profile"), !name_menu_restricted) {
            act(match scope {
                NameScope::Roster => CtxAction::RosterProfile(id),
                _ => CtxAction::Profile(id),
            });
        }
    };
    // "can_send_im" of FSNameListAvatarMenu: RLVa @startim greys IM and the
    // call it would start (LLAvatarActions::startCall refuses it too)
    let can_im = world.rlva_can_start_im(id);
    let im = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "message-circle-filled", aurora_i18n::tr!("ui-context-send-im"), can_im) {
            act(CtxAction::Im(id));
        }
    };
    let offer_tp = |ui: &mut egui::Ui| {
        if menu::item_if(
            ui,
            p,
            "send-filled",
            aurora_i18n::tr!("common-offer-teleport"),
            online && world.rlva_can_offer_teleport(id),
        ) {
            act(CtxAction::OfferTeleport(id));
        }
    };
    let tp_to = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "location-filled", aurora_i18n::tr!("common-teleport-to"), mappable) {
            act(CtxAction::TeleportToAvatar(id));
        }
    };
    let zoom = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "zoom-in-filled", aurora_i18n::tr!("common-zoom-2"), here) {
            act(CtxAction::ZoomAvatar(id));
        }
    };
    let navigation = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "walk", aurora_i18n::tr!("ui-context-go-to-avatar"), travel) {
            act(CtxAction::GoToAvatar(id));
        }
        follow_row(ui, p, id, travel, following);
    };
    // Avatar.Share of menu_fs_radar.xml and menu_fs_avatar_search.xml
    let share = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "share", aurora_i18n::tr!("common-share"), can_share_with(world, id)) {
            act(CtxAction::Share(id));
        }
    };
    let block = |ui: &mut egui::Ui| {
        if menu::check(ui, p, "ban", aurora_i18n::tr!("common-block"), blocked, true) {
            act(CtxAction::ToggleBlock(id));
        }
    };
    let copy = |ui: &mut egui::Ui| {
        if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("common-copy-name")) {
            ui.ctx().copy_text(name.clone());
        }
        if menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-url")) {
            ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/about"));
        }
        if menu::item(ui, p, "at", aurora_i18n::tr!("common-copy-mention-uri")) {
            ui.ctx().copy_text(format!("secondlife:///app/agent/{id}/mention"));
        }
    };
    let add_friend = |ui: &mut egui::Ui| {
        if offers_friendship(kind, friend.is_some(), world.rlva_can_name(id))
            && menu::item(ui, p, "user-plus", aurora_i18n::tr!("common-become-friends"))
        {
            act(CtxAction::AddFriend(id));
        }
    };
    // PeopleContextMenu's `can_delete` (indra/newview/llpanelpeoplemenus.cpp)
    // refuses a friend whose name RLVa hides, in the nearby and the recent
    // lists; the friends list's own menu (FSContactsFriendsMenu) and a
    // name's ask nothing.
    let removable = !matches!(kind, AvatarList::Nearby | AvatarList::MiniMap) || world.rlva_can_name(id);
    let remove_friend = |ui: &mut egui::Ui| {
        if friend.is_some() && removable && menu::item(ui, p, "user-minus", aurora_i18n::tr!("common-remove-this-friend")) {
            act(CtxAction::RemoveFriend(id));
        }
    };
    let request_tp = |ui: &mut egui::Ui| {
        if menu::item_if(ui, p, "car-filled", aurora_i18n::tr!("common-request-teleport"), online) {
            act(CtxAction::RequestTeleport(id));
        }
    };
    // the transcript of the conversation with this resident (enabled while
    // the account keeps transcripts; the window says when there is none)
    let history = |ui: &mut egui::Ui| {
        if menu::item_if(
            ui,
            p,
            "history",
            aurora_i18n::tr!("common-view-conversation-history"),
            world.chat_log.dir().is_some(),
        ) {
            act(CtxAction::ShowHistory(Some(id)));
        }
    };
    match kind {
        AvatarList::Nearby | AvatarList::MiniMap => {
            profile(ui);
            navigation(ui);
            im(ui);
            offer_tp(ui);
            request_tp(ui);
            tp_to(ui);
            if menu::item_if(
                ui,
                p,
                "phone-filled",
                aurora_i18n::tr!("common-voice-call"),
                world.calls.voice_enabled && can_im,
            ) {
                act(CtxAction::Call(id));
            }
            // menu_fs_radar.xml's ScriptInfo (Avatar.getScriptInfo), as the
            // avatar's own menu in the world offers it
            if menu::item(ui, p, "code", aurora_i18n::tr!("ui-context-script-information")) {
                act(CtxAction::ScriptInfo(id));
            }
            menu::separator(ui, p);
            history(ui);
            menu::separator(ui, p);
            add_friend(ui);
            remove_friend(ui);
            contact_set_submenu(ui, p, world, &[id], aurora_i18n::tr!("ui-context-add-to-contact-set"));
            // Avatar.InviteToGroup (can_invite: always)
            if menu::item(ui, p, "users-plus", aurora_i18n::tr!("ui-context-invite-to-group")) {
                act(CtxAction::InviteToGroup(id));
            }
            menu::separator(ui, p);
            zoom(ui);
            if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map-2"), mappable) {
                act(CtxAction::ShowOnMap(id));
            }
            // menu_fs_radar.xml's MarkAvatar, before Share
            crate::ui::avatar_marks::submenu(ui, p, world, &[id], kind);
            share(ui);
            if menu::item_if(ui, p, "coin-filled", aurora_i18n::tr!("common-pay"), can_pay_resident(world)) {
                act(CtxAction::PayResident(id));
            }
            block(ui);
            // menu_fs_radar.xml / menu_mini_map.xml: Freeze, Parcel Eject,
            // then the estate's Teleport Home, Kick and Ban, each only where
            // we have the right (Avatar.VisibleFreezeEject,
            // Avatar.VisibleKickTeleportHome); gathered in the same
            // "Moderation" submenu as the world menu's
            let rights = world.resident_rights(id);
            if world.resident_needs_parcel(id) {
                act(CtxAction::ModerationParcel(id));
            }
            if rights.allowed || rights.estate {
                menu::submenu(
                    ui,
                    p,
                    "shield-filled",
                    aurora_i18n::tr!("ui-context-moderation-options"),
                    true,
                    |ui| {
                        if rights.allowed {
                            if menu::item(ui, p, "snowflake", aurora_i18n::tr!("ui-context-freeze")) {
                                act(CtxAction::Freeze(id));
                            }
                            if menu::item(ui, p, "player-eject-filled", aurora_i18n::tr!("ui-context-eject")) {
                                act(CtxAction::Eject(id));
                            }
                        }
                        if rights.estate {
                            if rights.allowed {
                                menu::separator(ui, p);
                            }
                            for (icon, label, action) in [
                                (
                                    "home-filled",
                                    aurora_i18n::tr!("ui-context-estate-teleport-home"),
                                    CtxAction::EstateTeleportHome(id),
                                ),
                                ("door-exit", aurora_i18n::tr!("ui-context-estate-kick"), CtxAction::EstateKick(id)),
                                ("ban", aurora_i18n::tr!("ui-context-estate-ban"), CtxAction::EstateBan(id)),
                            ] {
                                if menu::item(ui, p, icon, label) {
                                    act(action);
                                }
                            }
                        }
                    },
                );
            }
            // menu_fs_radar.xml / menu_mini_map.xml: Avatar.Derender and
            // Avatar.DerenderPermanent (LLAvatarActions::derender), always enabled
            for (icon, label, permanent) in [
                ("eye-off", aurora_i18n::tr!("ui-context-derender-temporarily"), false),
                ("eye-closed", aurora_i18n::tr!("ui-context-derender-blacklist"), true),
            ] {
                if menu::item(ui, p, icon, label) {
                    act(CtxAction::Derender { id, permanent });
                }
            }
            // menu_fs_radar.xml's "Render Settings" (Nearby.People.SetRenderMode,
            // CheckRenderMode): the in-world menu's display choices
            let render = world.render_exceptions.get(&id).copied().unwrap_or(0);
            menu::submenu(ui, p, "gauge-filled", aurora_i18n::tr!("ui-context-display-options"), true, |ui| {
                for (mode, icon, label) in render_choices() {
                    if menu::check(ui, p, icon, label, render == mode, true) && render != mode {
                        act(CtxAction::SetRender(id, mode));
                    }
                }
            });
        }
        AvatarList::Friend => {
            profile(ui);
            im(ui);
            history(ui);
            contact_set_submenu(ui, p, world, &[id], aurora_i18n::tr!("common-add-to-contact-set"));
            zoom(ui);
            tp_to(ui);
            if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map-2"), mappable) {
                act(CtxAction::ShowOnMap(id));
            }
            offer_tp(ui);
            request_tp(ui);
            if menu::item_if(ui, p, "coin-filled", aurora_i18n::tr!("common-pay"), can_pay_resident(world)) {
                act(CtxAction::PayResident(id));
            }
            navigation(ui);
            remove_friend(ui);
            menu::separator(ui, p);
            copy(ui);
            if friend.is_some() {
                menu::separator(ui, p);
                for (friend, rights) in online_status_items(ui, p, world, &[id]) {
                    act(CtxAction::GrantRights { friend, rights });
                }
                notices_mute_check(ui, p, world, id);
            }
        }
        AvatarList::Name => {
            profile(ui);
            im(ui);
            history(ui);
            add_friend(ui);
            contact_set_submenu(ui, p, world, &[id], aurora_i18n::tr!("ui-context-add-to-contact-set"));
            zoom(ui);
            tp_to(ui);
            offer_tp(ui);
            request_tp(ui);
            navigation(ui);
            remove_friend(ui);
            menu::separator(ui, p);
            if menu::item(ui, p, "flag-filled", aurora_i18n::tr!("ui-context-report-abuse")) {
                act(CtxAction::ReportAbuse(
                    report.clone().unwrap_or(crate::report_abuse::ReportTarget::Avatar(id)),
                ));
            }
            block(ui);
            menu::separator(ui, p);
            copy(ui);
        }
        AvatarList::Search => {
            // menu_fs_avatar_search.xml's entries in its order, then the
            // ones Aurora's menu of a name had already given the search
            // (history, zoom, teleport to, go to and follow, report, copy)
            profile(ui);
            add_friend(ui);
            contact_set_submenu(ui, p, world, &[id], aurora_i18n::tr!("ui-context-add-to-contact-set"));
            remove_friend(ui);
            im(ui);
            // "can_call": LLAvatarActions::canCall, and @startim as above
            if menu::item_if(
                ui,
                p,
                "phone-filled",
                aurora_i18n::tr!("common-voice-call"),
                world.calls.voice_enabled && can_im,
            ) {
                act(CtxAction::Call(id));
            }
            share(ui);
            if menu::item_if(ui, p, "coin-filled", aurora_i18n::tr!("common-pay"), can_pay_resident(world)) {
                act(CtxAction::PayResident(id));
            }
            offer_tp(ui);
            request_tp(ui);
            // Avatar.GroupInvite: always enabled
            if menu::item(ui, p, "users-plus", aurora_i18n::tr!("ui-context-invite-to-group")) {
                act(CtxAction::InviteToGroup(id));
            }
            menu::separator(ui, p);
            history(ui);
            zoom(ui);
            tp_to(ui);
            navigation(ui);
            menu::separator(ui, p);
            if menu::item(ui, p, "flag-filled", aurora_i18n::tr!("ui-context-report-abuse")) {
                act(CtxAction::ReportAbuse(
                    report.clone().unwrap_or(crate::report_abuse::ReportTarget::Avatar(id)),
                ));
            }
            block(ui);
            // "group_ban_separator" and BanFromAllGroups: shown only where
            // we may ban them in one group at least (canBanFromAnyGroup)
            if crate::world::group_ban_all::can_ban_anywhere(&world.groups.groups, id, world.agent_id) {
                menu::separator(ui, p);
                super::chat::moderation::ban_all_entries(ui, p, world, id, false);
            }
            menu::separator(ui, p);
            copy(ui);
        }
    }
    admin_submenu(ui, p, world, id, act);
}

/// Admin, while the region keeps our god level, outside the world menus: the
/// profile's Kick / Freeze / Unfreeze (menu_fs_profile_overflow.xml,
/// Profile.EnableItem: gAgent.isGodlike()) and the inspector's Kick
/// (menu_inspect_avatar_gear.xml, InspectAvatar.EnableGod), gathered as in
/// the world menu. GodKickUser reaches them anywhere on the grid.
pub fn admin_submenu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, act: impl Fn(CtxAction)) {
    use aurora_net::god::{KICK_DEFAULT, KICK_FREEZE, KICK_UNFREEZE};
    if world.god_level == 0 || id == world.agent_id {
        return;
    }
    menu::separator(ui, p);
    menu::submenu(ui, p, "crown-filled", aurora_i18n::tr!("admin-menu"), true, |ui| {
        for (icon, label, flags) in [
            ("logout", aurora_i18n::tr!("admin-kick-menu"), KICK_DEFAULT),
            ("snowflake", aurora_i18n::tr!("admin-freeze-menu"), KICK_FREEZE),
            ("sun-filled", aurora_i18n::tr!("admin-unfreeze-menu"), KICK_UNFREEZE),
        ] {
            if menu::item(ui, p, icon, label) {
                act(CtxAction::GodKick(id, flags));
            }
        }
    });
}

/// Right-click menu of one of our groups (menu_people_groups.xml), plus
/// Aurora's "Block group chat" (exoGroupMuteList).
pub fn group_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid) {
    let ctx = ui.ctx().clone();
    let act = |a: CtxAction| request(&ctx, a);
    // LLGroupList::onContextMenuItemEnable (indra/newview/llgrouplist.cpp):
    // under RLVa @setgroup Activate is greyed, and Leave for the active
    // group
    if menu::item_if(
        ui,
        p,
        "circle-check-filled",
        aurora_i18n::tr!("common-activate"),
        world.groups.active != id && world.rlva_can_change_group(),
    ) {
        act(CtxAction::ActivateGroup(id));
    }
    if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-view-info")) {
        super::group_profile::request_open(ui.ctx(), id);
    }
    if menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl-2")) {
        ui.ctx().copy_text(format!("secondlife:///app/group/{id}/about"));
    }
    // RLVa @startim with the group (LLGroupActions::startIM / startCall
    // refuse both): greyed here instead
    let can_im = world.rlva_can_start_im(id);
    if menu::item_if(ui, p, "message-circle-filled", aurora_i18n::tr!("common-chat"), can_im) {
        act(CtxAction::GroupChat(id));
    }
    // LLGroupActions::startCall (enabled with voice, isVoiceCallEnabled)
    if menu::item_if(
        ui,
        p,
        "phone-filled",
        aurora_i18n::tr!("common-voice-call"),
        world.calls.voice_enabled && can_im,
    ) {
        act(CtxAction::Call(id));
    }
    let pin = if world.groups.favorites.contains(&id) {
        aurora_i18n::tr!("common-unpin-group")
    } else {
        aurora_i18n::tr!("common-pin-group")
    };
    if menu::item(ui, p, "pin-filled", pin) {
        act(CtxAction::PinGroup(id));
    }
    // the row's bell already switches the notices, and "Block group chat"
    // below is the chat switch: only the listing in our profile here
    group_settings_rows(ui, p, world, id, false);
    let blocked = world.mutes.group_chat_muted(&id);
    if menu::check(ui, p, "message-off", aurora_i18n::tr!("ui-context-block-group-chat"), blocked, true) {
        act(CtxAction::GroupChatBlocked(id, !blocked));
    }
    menu::separator(ui, p);
    if menu::item_if(ui, p, "logout", aurora_i18n::tr!("common-quit"), world.rlva_can_leave_group(id)) {
        act(CtxAction::LeaveGroup(id));
    }
}

/// Our own settings in one of our groups, as check rows of the Legacy
/// lists' group menus: "Show in my profile", then with `notices_and_chat`
/// "Receive group notices" and "Receive group chat". Nothing for a group we
/// are not in. Firestorm and Alchemy offer them in the group profile
/// (LLPanelGroupGeneral, "My Group Settings" / "Me") and the listing also as
/// the eye button of the groups list's rows (LLGroupListItem::
/// onVisibilityBtnClick, indra/newview/llgrouplist.cpp); none of them in
/// menu_people_groups.xml. Visible difference: these menu rows are Aurora's,
/// so that the Legacy lists reach the settings without the eye button. The
/// one helper keeps the Legacy People menu ([`group_menu`]) and the
/// contacts list's in step.
pub fn group_settings_rows(ui: &mut egui::Ui, p: &Palette, world: &World, id: Uuid, notices_and_chat: bool) {
    let Some((notices, profile)) = world.groups.group(&id).map(|g| (g.accept_notices, g.list_in_profile)) else {
        return;
    };
    if menu::check(ui, p, "id-filled", aurora_i18n::tr!("people-groups-in-profile"), profile, true) {
        request(ui.ctx(), CtxAction::GroupInProfile(id, !profile));
    }
    if !notices_and_chat {
        return;
    }
    if menu::check(
        ui,
        p,
        "bell-filled",
        aurora_i18n::tr!("people-groups-receive-notices"),
        notices,
        true,
    ) {
        request(ui.ctx(), CtxAction::GroupNotices(id, !notices));
    }
    let chat = !world.mutes.group_chat_muted(&id);
    if menu::check(ui, p, "messages-filled", aurora_i18n::tr!("people-groups-receive-chat"), chat, true) {
        request(ui.ctx(), CtxAction::GroupChatBlocked(id, chat));
    }
}

/// Which rows of a group link's menu ([`group_link_menu`]) are enabled.
/// Port of the group cases of FSCommon::checkIsActionEnabled
/// (indra/newview/fscommon.cpp, the `FSRegistrarUtils::checkIsEnabled`
/// callbacks of menu_url_group.xml; originally LGPL 2.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupLinkItems {
    /// FS_RGSTR_CHK_GROUP_NOT_ACTIVE: one of ours, not the active one, and
    /// RlvActions::canChangeActiveGroup.
    pub activate: bool,
    /// FS_RGSTR_CHK_CAN_JOIN_GROUP: LLAgent::canJoinGroups,
    /// canChangeActiveGroup, the group's data known with open enrollment,
    /// and not one of ours.
    pub join: bool,
    /// FS_RGSTR_CHK_CAN_LEAVE_GROUP: one of ours, and not the active group
    /// under `@setgroup`.
    pub leave: bool,
    /// Url.CopyLabel copies the link's label: greyed while the name is
    /// still the loading placeholder (stricter: the Legacy label is never
    /// a placeholder).
    pub copy_name: bool,
}

impl GroupLinkItems {
    /// The states for group `id`, whose name is known when `name_known`.
    pub fn of(world: &World, id: Uuid, name_known: bool) -> Self {
        let member = world.groups.is_member(&id);
        let can_change = world.rlva_can_change_group();
        let open = world.search.groups.get(&id).is_some_and(|g| g.open_enrollment);
        Self {
            activate: member && world.groups.active != id && can_change,
            join: !member && can_change && open && super::group_profile::create::can_join_groups(world),
            leave: member && world.rlva_can_leave_group(id),
            copy_name: name_known,
        }
    }
}

/// The right-click menu of a group's name link (menu_url_group.xml): View
/// info, Activate, Join, Leave, Copy name, Copy SLurl. `name` is None while
/// the name is unknown. As FSCommon::requestGroupData does when the menu
/// opens, the group's data is asked for if missing: Join stays greyed until
/// it is there.
pub fn group_link_menu(resp: &egui::Response, p: &Palette, world: &World, id: Uuid, name: Option<&str>) {
    if resp.secondary_clicked() && !world.search.groups.contains_key(&id) {
        request(&resp.ctx, CtxAction::RequestGroupData(id));
    }
    menu::context_menu(resp, p, |ui| {
        let items = GroupLinkItems::of(world, id, name.is_some());
        let ctx = ui.ctx().clone();
        let act = |a: CtxAction| request(&ctx, a);
        if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-view-info")) {
            super::group_profile::request_open(ui.ctx(), id);
        }
        menu::separator(ui, p);
        if menu::item_if(ui, p, "circle-check-filled", aurora_i18n::tr!("common-activate"), items.activate) {
            act(CtxAction::ActivateGroup(id));
        }
        if menu::item_if(ui, p, "users-plus", aurora_i18n::tr!("search-group-join"), items.join) {
            act(CtxAction::JoinGroup(id));
        }
        if menu::item_if(ui, p, "logout", aurora_i18n::tr!("ui-contacts-leave-group"), items.leave) {
            act(CtxAction::LeaveGroup(id));
        }
        menu::separator(ui, p);
        if menu::item_if(ui, p, "copy-filled", aurora_i18n::tr!("search-group-copy-name"), items.copy_name)
            && let Some(name) = name
        {
            ui.ctx().copy_text(name.to_owned());
        }
        if menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl-2")) {
            ui.ctx().copy_text(format!("secondlife:///app/group/{id}/about"));
        }
    });
}

/// The avatar wearing object `idx`, if it is an attachment.
pub fn wearer(world: &World, idx: usize) -> Option<Uuid> {
    let mut o = world.objects.get(idx)?;
    for _ in 0..64 {
        if o.parent_id == 0 {
            return None;
        }
        let parent = world.objects.get(world.objects.parent_of(o)?)?;
        if parent.is_avatar() {
            return Some(parent.full_id);
        }
        o = parent;
    }
    None
}

/// handle_take in llviewermenu.cpp: ConfirmObjectTakeLock,
/// ConfirmObjectTakeNoOwn and ConfirmObjectTakeLockNoOwn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeWarning {
    locked: bool,
    not_owned: bool,
}

impl TakeWarning {
    pub fn from_flags(flags: impl IntoIterator<Item = u32>) -> Option<Self> {
        let mut warning = Self {
            locked: false,
            not_owned: false,
        };
        for f in flags {
            warning.locked |= f & flags::OBJECT_MOVE == 0;
            warning.not_owned |= f & flags::OBJECT_YOU_OWNER == 0;
        }
        (warning.locked || warning.not_owned).then_some(warning)
    }

    /// A delayed confirmation must not authorize a new kind of warning.
    pub fn covers(self, f: u32) -> bool {
        (self.locked || f & flags::OBJECT_MOVE != 0) && (self.not_owned || f & flags::OBJECT_YOU_OWNER != 0)
    }

    pub fn text(self) -> String {
        let mut lines = Vec::new();
        if self.locked {
            lines.push(aurora_i18n::tr!("ui-context-at-least-one-object-is-locked"));
        }
        if self.not_owned {
            lines.push(aurora_i18n::tr!("ui-context-take-not-owned"));
            lines.push(aurora_i18n::tr!("ui-context-take-permissions-warning"));
        }
        format!("{}\n\n{}", lines.join("\n"), aurora_i18n::tr!("ui-context-take-question"))
    }
}

/// You can delete what you own or may modify, or what no one owns
/// (LLObjectSelection::getFirstDeleteableObject,
/// indra/newview/llselectmgr.cpp).
pub fn deletable(flags: u32) -> bool {
    flags & (flags::OBJECT_MODIFY | flags::OBJECT_YOU_OWNER) != 0 || flags & flags::OBJECT_ANY_OWNER == 0
}

/// What LLSelectMgr::selectDelete asks about before deleting: something
/// locked, not copyable or not ours (ConfirmObjectDelete* of
/// notifications.xml, French skin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteWarning {
    locked: bool,
    no_copy: bool,
    not_ours: bool,
}

impl DeleteWarning {
    /// None: nothing to ask about, the delete goes on at once.
    pub fn from_flags(flags: impl IntoIterator<Item = u32>) -> Option<Self> {
        let mut warning = Self {
            locked: false,
            no_copy: false,
            not_ours: false,
        };
        for f in flags {
            warning.locked |= f & flags::OBJECT_MOVE == 0;
            warning.no_copy |= f & flags::OBJECT_COPY == 0;
            warning.not_ours |= f & flags::OBJECT_YOU_OWNER == 0;
        }
        (warning.locked || warning.no_copy || warning.not_ours).then_some(warning)
    }

    /// Whether a yes to this question also answers `other`: it names
    /// everything `other` warns about.
    pub fn covers(self, other: Self) -> bool {
        (self.locked || !other.locked) && (self.no_copy || !other.no_copy) && (self.not_ours || !other.not_ours)
    }

    pub fn text(self) -> String {
        let mut lines = Vec::new();
        if self.locked {
            lines.push(aurora_i18n::tr!("ui-context-at-least-one-object-is-locked"));
        }
        if self.no_copy {
            lines.push(aurora_i18n::tr!("ui-context-at-least-one-object-is-no-copy"));
        }
        if self.not_ours {
            lines.push(aurora_i18n::tr!("ui-context-at-least-one-object-is-not-yours"));
        }
        aurora_i18n::tr!(
            "ui-context-are-you-sure-you-want-to-delete-these-objects",
            value0 = lines.join("\n")
        )
    }
}

/// The delete confirmation; Some(true) to delete, Some(false) to cancel.
pub fn delete_confirm(ctx: &egui::Context, p: &Palette, text: &str) -> Option<bool> {
    use crate::ui::widgets::{ActionKind, action_button};
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("object_delete_confirm")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-context-delete-object"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(12.5).color(p.muted));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = egui::Vec2::new(0.0, 26.0);
            let delete = aurora_i18n::tr!("common-delete");
            if action_button(ui, p, "trash-filled", delete, ActionKind::Danger, size).clicked() {
                answer = Some(true);
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// A question of the object menus with an optional "ignore" box
/// (okcancelignore or mandatory okcancelbuttons in notifications.xml).
/// Some(true) goes on, Some(false) cancels; the caller saves `dont_ask`
/// once the answer is yes, like `teleport_confirm`.
pub struct Question<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    pub yes: &'a str,
    pub no: &'a str,
    pub allow_ignore: bool,
}

pub fn ask(ctx: &egui::Context, p: &Palette, q: &Question, dont_ask: &mut bool) -> Option<bool> {
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique(q.id)).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(RichText::new(q.title).size(15.0).strong().color(p.ink));
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(q.text).size(12.5).color(p.muted));
        ui.add_space(8.0);
        if q.allow_ignore {
            super::widgets::checkbox(
                ui,
                p,
                dont_ask,
                RichText::new(aurora_i18n::tr!("ui-context-do-not-show-again"))
                    .size(12.5)
                    .color(p.muted),
            );
            ui.add_space(8.0);
        }
        ui.horizontal(|ui| {
            if super::widgets::default_button(super::widgets::flat_button(ui, p, q.yes)).clicked() {
                answer = Some(true);
            }
            if super::widgets::flat_button(ui, p, q.no).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// One button of `choose`: icon, label and face.
pub type Choice<'a> = (&'a str, &'a str, crate::ui::widgets::ActionKind);

/// A question answered by one of its own buttons, then "Cancel" (the
/// yesnocancelbuttons / okcancelbuttons templates: FreezeAvatarFullname,
/// EjectAvatarFullname). Some(Some(i)) for `choices[i]`, Some(None) on
/// "Cancel" or Escape.
pub fn choose(ctx: &egui::Context, p: &Palette, id: &str, title: &str, lines: &[&str], choices: &[Choice]) -> Option<Option<usize>> {
    use crate::ui::widgets::{ActionKind, action_button};
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(title).size(15.0).strong().color(p.ink));
        for line in lines {
            ui.add_space(6.0);
            crate::ui::widgets::dialog_text(ui, RichText::new(*line).size(12.5).color(p.muted));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = egui::Vec2::new(0.0, 26.0);
            for (i, &(icon, label, kind)) in choices.iter().enumerate() {
                if action_button(ui, p, icon, label, kind, size).clicked() {
                    answer = Some(Some(i));
                }
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                answer = Some(None);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(None);
    }
    answer
}

/// TeleportViaSLAPP: the question of a teleport asked by a place link.
pub fn place_teleport_question(region: &str) -> String {
    aurora_i18n::tr!("ui-context-do-you-really-want-to-teleport-to", region = region.to_string())
}

/// A teleport confirmation (TeleportFromLandmark, TeleportToHistoryEntry,
/// TeleportViaSLAPP: the "okcancelignore" template of notifications.xml).
/// Some(true) teleports, Some(false) cancels; `dont_ask` is the "Do not
/// show again" box, which the caller saves as `Settings::confirm_teleports`
/// once the teleport is accepted. Firestorm keeps the box whatever the
/// answer (LLNotification::respond, llnotifications.cpp): here "Cancel"
/// leaves the setting alone, a refused teleport silences nothing.
pub fn teleport_confirm(ctx: &egui::Context, p: &Palette, id: &str, text: &str, dont_ask: &mut bool) -> Option<bool> {
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(
            RichText::new(aurora_i18n::tr!("common-teleport-2"))
                .size(15.0)
                .strong()
                .color(p.ink),
        );
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(12.5).color(p.muted));
        ui.add_space(8.0);
        super::widgets::checkbox(
            ui,
            p,
            dont_ask,
            RichText::new(aurora_i18n::tr!("ui-context-do-not-show-again"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if super::widgets::default_button(super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-teleport-3"))).clicked() {
                answer = Some(true);
            }
            if super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// Before a Hypergrid teleport that leaves worn items behind (`world::suitcase`):
/// the grid it goes to and what will be missing there. Some(true) teleports
/// anyway, Some(false) cancels; `dont_ask` is the "Do not show again" box,
/// which the caller saves once the teleport is accepted.
pub fn suitcase_confirm(
    ctx: &egui::Context,
    p: &Palette,
    grid: &str,
    items: &[crate::world::suitcase::LeftBehind],
    dont_ask: &mut bool,
) -> Option<bool> {
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("hypergrid_suitcase_confirm")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.horizontal(|ui| {
            super::widgets::glyph(ui, "alert-triangle-filled", p.amber, 20.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-hypergrid-suitcase-title"))
                    .size(15.0)
                    .strong()
                    .color(p.ink),
            );
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!(
                    "ui-hypergrid-suitcase-text",
                    count = items.len() as i64,
                    grid = grid.to_owned()
                ))
                .size(12.5)
                .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        // the items as the inventory shows them, in a card of their own
        super::widgets::surface(ui, p, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(176.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for item in items {
                        ui.horizontal(|ui| {
                            let icon = super::inventory::item_icon(item.asset_type, item.inv_type, item.flags);
                            let tint = super::inventory::item_icon_color(item.asset_type, item.inv_type, p);
                            super::widgets::glyph(ui, icon, tint, 16.0);
                            ui.add(egui::Label::new(RichText::new(&item.name).size(12.5).color(p.ink)).truncate());
                        });
                    }
                });
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("ui-hypergrid-suitcase-hint"))
                    .size(11.5)
                    .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        super::widgets::checkbox(
            ui,
            p,
            dont_ask,
            RichText::new(aurora_i18n::tr!("ui-context-do-not-show-again"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(10.0);
        // the action, then Cancel (the default), like the other confirmations
        ui.horizontal(|ui| {
            if super::widgets::flat_button(ui, p, aurora_i18n::tr!("ui-hypergrid-suitcase-go")).clicked() {
                answer = Some(true);
            }
            if super::widgets::default_button(super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel"))).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// A teleport the simulator refused or could not finish
/// (`world::teleport_failure`): the Legacy Viewer's `CouldNotTeleportReason`
/// alert, "Teleport failed." and the reason, with the line that explains an
/// OpenSim Hypergrid refusal under it. True once closed.
pub fn teleport_failed(ctx: &egui::Context, p: &Palette, world: &World, reason: &str, hint: Option<&str>) -> bool {
    use egui::RichText;
    let mut closed = false;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("teleport_failed")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.horizontal(|ui| {
            super::widgets::glyph(ui, "alert-triangle-filled", p.amber, 20.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("teleport-failed-title"))
                    .size(15.0)
                    .strong()
                    .color(p.ink),
            );
        });
        ui.add_space(6.0);
        // its links clickable, as the alert's text parses them (the Skill
        // Gaming FAQ of RegionTPSpecialUsageBlocked)
        super::chat::text_with_links(ui, p, world, NameScope::World.into(), reason, &[], 12.5, p.ink);
        if let Some(hint) = hint {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(RichText::new(hint).size(12.0).color(p.muted))
                    .wrap()
                    .selectable(true),
            );
        }
        ui.add_space(10.0);
        if super::widgets::default_button(super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-ok"))).clicked() {
            closed = true;
        }
    });
    closed || modal.should_close()
}

/// Warning before opening a web link outside the trusted domains (phishing,
/// fake login pages...). Some(true) opens it, Some(false) cancels;
/// `dont_warn` is the "Do not warn me again" box. A dangerous link
/// (`danger`: the reason, from `link_trust`) gets the red version, without
/// that box: it always warns.
///
/// `launch`: the question before the system browser opens a link a page
/// opened in a new window, Firestorm's WebLaunchExternalTarget
/// (notifications.xml, LLWeb::loadURLExternal): asked every time, without
/// the "Do not warn me again" box.
///
/// `says`: the other site the link's text names, asked every time too.
pub fn external_link_confirm(
    ctx: &egui::Context,
    p: &Palette,
    url: &str,
    dont_warn: &mut bool,
    danger: Option<&str>,
    launch: bool,
    says: Option<&str>,
) -> Option<bool> {
    use egui::RichText;
    let mut answer = None;
    // asked every time too: no "Do not warn me again" box
    let script = crate::link_preview::leads_to_script(url);
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("external_link_confirm")).show(ctx, |ui| {
        ui.set_width(380.0);
        // the link status icons of docs/BRANDING.md, the question before the
        // system browser included
        let (icon, col, title) = match danger {
            Some(_) => ("circle-x-filled", p.danger, aurora_i18n::tr!("ui-context-dangerous-link")),
            None if launch => (
                "alert-triangle-filled",
                p.amber,
                aurora_i18n::tr!("ui-context-open-in-your-web-browser"),
            ),
            None => (
                "alert-triangle-filled",
                p.amber,
                aurora_i18n::tr!("ui-context-think-before-clicking"),
            ),
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            if let Some(t) = super::icons::global(icon) {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(t.id(), rect, uv, col);
            }
            ui.label(RichText::new(title).size(15.0).strong().color(p.ink));
        });
        ui.add_space(6.0);
        if let Some(why) = danger {
            ui.label(RichText::new(why).size(12.5).strong().color(p.danger));
            ui.add_space(4.0);
        }
        if let Some(says) = says {
            ui.label(
                RichText::new(super::chat::other_site_words(url, says))
                    .size(12.5)
                    .strong()
                    .color(p.amber),
            );
            ui.add_space(4.0);
        }
        for line in external_link_lines(danger.is_some(), launch)
            .iter()
            .filter(|_| says.is_none() || danger.is_some())
        {
            crate::ui::widgets::dialog_text(ui, RichText::new(line.text()).size(12.5).color(p.muted));
        }
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(RichText::new(url).size(12.0).monospace().color(p.ink))
                .wrap()
                .selectable(true),
        );
        if script {
            ui.add_space(6.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-context-link-to-a-script"))
                    .size(12.5)
                    .strong()
                    .color(p.amber),
            );
        }
        ui.add_space(8.0);
        if danger.is_none() && !launch && says.is_none() && !script {
            super::widgets::checkbox(
                ui,
                p,
                dont_warn,
                RichText::new(aurora_i18n::tr!("ui-context-do-not-warn-me-again"))
                    .size(12.5)
                    .color(p.muted),
            );
            ui.add_space(8.0);
        }
        // the action, then "Cancel", like the other confirmations
        ui.horizontal(|ui| {
            let visit = if danger.is_some() {
                aurora_i18n::tr!("ui-context-visit-anyway")
            } else {
                aurora_i18n::tr!("ui-context-visit-link")
            };
            let visit = super::widgets::flat_button(ui, p, visit);
            // the question of a page's new window comes while the page has the
            // keyboard: it is answered with the pointer
            let visit = if launch { visit } else { super::widgets::default_button(visit) };
            if visit.clicked() {
                answer = Some(true);
            }
            if super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

/// The paragraphs under the title of `external_link_confirm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkLine {
    /// Aurora recommends against a dangerous link.
    Danger,
    /// A web page wants the system browser to open the address.
    Launch,
    /// The site is not one of the trusted ones.
    Unknown,
}

impl LinkLine {
    fn text(self) -> &'static str {
        match self {
            LinkLine::Danger => aurora_i18n::tr!("ui-context-aurora-recommends-against-opening-this-link-if-it-asks"),
            LinkLine::Launch => aurora_i18n::tr!("ui-context-a-web-page-wants-to-open-this-address-in-your"),
            LinkLine::Unknown => aurora_i18n::tr!("ui-context-this-link-leads-to-a-site-that-is-not"),
        }
    }
}

/// A dangerous link the system browser would open says both: the danger, then
/// that "Visit anyway" opens the system browser (`launch`).
fn external_link_lines(danger: bool, launch: bool) -> Vec<LinkLine> {
    match (danger, launch) {
        (true, true) => vec![LinkLine::Danger, LinkLine::Launch],
        (true, false) => vec![LinkLine::Danger],
        (false, true) => vec![LinkLine::Launch],
        (false, false) => vec![LinkLine::Unknown],
    }
}

/// The answer to a place link naming another grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridLinkAnswer {
    Switch,
    /// An unknown grid, added by hand in the grid manager: the link itself
    /// reaches it over https only, a grid on plain http is added there.
    Add,
    Cancel,
}

/// A link opened from outside the viewer names another grid than the login
/// screen's: switch to `address` (`name`: the grid manager's name for it)?
/// `Switch` on "Switch grid", `Add` on "Add in grid manager…" (an
/// unknown grid only), `Cancel` on "Cancel" or a click outside.
pub fn grid_link_confirm(ctx: &egui::Context, p: &Palette, address: &str, name: Option<&str>) -> Option<GridLinkAnswer> {
    use egui::RichText;
    let mut answer = None;
    let modal = crate::ui::widgets::Modal::new(egui::Id::unique("grid_link_confirm")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            if let Some(t) = super::icons::global("alert-triangle-filled") {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(t.id(), rect, uv, p.amber);
            }
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-login-grid-link-title"))
                    .size(15.0)
                    .strong()
                    .color(p.ink),
            );
        });
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(
            ui,
            RichText::new(aurora_i18n::tr!("ui-login-grid-link-text")).size(12.5).color(p.muted),
        );
        ui.add_space(6.0);
        if let Some(name) = name {
            ui.label(RichText::new(name).size(12.5).strong().color(p.ink));
        }
        ui.add(
            egui::Label::new(RichText::new(address).size(12.0).monospace().color(p.ink))
                .wrap()
                .selectable(true),
        );
        ui.add_space(8.0);
        // the action, then "Cancel", like the other confirmations
        ui.horizontal(|ui| {
            if super::widgets::flat_button(ui, p, aurora_i18n::tr!("ui-login-grid-link-switch")).clicked() {
                answer = Some(GridLinkAnswer::Switch);
            }
            if name.is_none() && super::widgets::flat_button(ui, p, aurora_i18n::tr!("ui-login-grid-link-add")).clicked() {
                answer = Some(GridLinkAnswer::Add);
            }
            if super::widgets::default_button(super::widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel"))).clicked() {
                answer = Some(GridLinkAnswer::Cancel);
            }
        });
        if name.is_none() {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("ui-login-grid-link-add-hint"))
                        .size(11.5)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(GridLinkAnswer::Cancel);
    }
    answer
}

fn pie_hover_sound(hovered: Option<usize>, use_pie: bool, force_list: bool) -> Option<u8> {
    if use_pie && !force_list {
        hovered.filter(|i| *i < 8).map(|i| i as u8)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dangerous_link_for_the_system_browser_says_where_it_opens() {
        assert_eq!(
            external_link_lines(true, true),
            [LinkLine::Danger, LinkLine::Launch],
            "the danger, then that the system browser opens it"
        );
        assert_eq!(external_link_lines(true, false), [LinkLine::Danger]);
        assert_eq!(external_link_lines(false, true), [LinkLine::Launch]);
        assert_eq!(external_link_lines(false, false), [LinkLine::Unknown]);
    }

    /// The answer Enter gives to the link warning of `url`, once it is open.
    fn enter_answers(url: &str, launch: bool) -> Option<bool> {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut answer = None;
        // the button is clicked on the pass after the key
        for events in [vec![], vec![], vec![], vec![enter], vec![], vec![]] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                if answer.is_none() {
                    answer = external_link_confirm(ui.ctx(), &p, url, &mut false, None, launch, None);
                }
            }));
        }
        answer
    }

    #[test]
    fn enter_answers_a_links_question_and_not_a_new_windows() {
        assert_eq!(enter_answers("https://example.org", false), Some(true), "a link the user clicked");
        assert_eq!(enter_answers("https://example.org", true), None, "the page has the keyboard");
    }

    /// What has the keyboard focus when Delete is pressed.
    #[derive(Clone, Copy, PartialEq)]
    enum Focus {
        Nothing,
        Text,
        Button,
    }

    /// One frame with the Delete key pressed and `focus` focused.
    fn delete_key_frame(entries: &[entries::Entry], focus: Focus) -> Option<CtxAction> {
        let ctx = egui::Context::default();
        let delete = egui::Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut got = None;
        for events in [Vec::new(), vec![delete]] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let mut text = String::new();
                let field = ui.text_edit_singleline(&mut text);
                let button = ui.button("row");
                match focus {
                    Focus::Text => field.request_focus(),
                    Focus::Button => button.request_focus(),
                    Focus::Nothing => {}
                }
                got = delete_key_action(ui.ctx(), entries);
            });
            // a build with debug assertions (the merge queue's) refuses a frame
            // output dropped with its texture changes unhandled
            output.textures_delta.clear();
        }
        got
    }

    #[test]
    fn delete_key_runs_the_object_menus_delete_only_when_it_is_enabled() {
        let id = Uuid::from_u128(7);
        let target = Target::Object {
            key: ObjKey { region: 1, local_id: 10 },
            full_id: id,
            offset: Vec3::ZERO,
        };
        let mut facts = Facts::default();
        facts.object.delete = true;
        let entries = entries::world_menu(&target, &facts, Vec3::ZERO);
        assert!(matches!(delete_key_frame(&entries, Focus::Nothing), Some(CtxAction::Delete(who)) if who == id));
        // A focused menu row (keyboard navigation) does not take the key.
        assert!(matches!(delete_key_frame(&entries, Focus::Button), Some(CtxAction::Delete(who)) if who == id));
        // A focused text field keeps the key (LLEditDelete prefers it).
        assert!(delete_key_frame(&entries, Focus::Text).is_none());
        // Greyed Delete (not deletable, or RLVa's rlvCanDeleteOrReturn): nothing.
        facts.object.delete = false;
        let entries = entries::world_menu(&target, &facts, Vec3::ZERO);
        assert!(delete_key_frame(&entries, Focus::Nothing).is_none());
        // A worn attachment's menu has no Delete row.
        let entries = entries::world_menu(
            &Target::Attachment {
                key: ObjKey { region: 1, local_id: 10 },
            },
            &facts,
            Vec3::ZERO,
        );
        assert!(delete_key_frame(&entries, Focus::Nothing).is_none());
    }

    #[test]
    fn dropdown_menus_do_not_play_pie_slice_sounds() {
        for i in 0..12 {
            assert_eq!(pie_hover_sound(Some(i), false, false), None);
            assert_eq!(pie_hover_sound(Some(i), true, true), None);
        }
    }

    #[test]
    fn radial_menus_retain_their_slice_sounds() {
        for i in 0..8 {
            assert_eq!(pie_hover_sound(Some(i), true, false), Some(i as u8));
        }
        assert_eq!(pie_hover_sound(Some(8), true, false), None);
        assert_eq!(pie_hover_sound(None, true, false), None);
    }

    #[test]
    fn remote_friend_menu_location_clicks_follow_live_received_rights() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        use crate::world::social::{Friend, rights};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(7);
        world.social.friends.push(Friend {
            id,
            online: true,
            rights_given: rights::MAP_LOCATION,
            rights_has: 0,
        });
        let p = crate::theme::Theme::default().palette();
        for kind in [AvatarList::Friend, AvatarList::Name, AvatarList::Nearby, AvatarList::Search] {
            for (key, map) in [
                ("common-teleport-to", false),
                ("common-show-on-map-2", true),
                ("common-zoom-2", false),
            ] {
                if map && matches!(kind, AvatarList::Name | AvatarList::Search) {
                    continue;
                }
                let mut frames = Frames::new();
                let mut point = egui::Pos2::ZERO;
                for (received, online) in [(0, true), (rights::MAP_LOCATION, true), (0, true), (rights::MAP_LOCATION, false)] {
                    world.social.friends[0].rights_has = received;
                    world.social.friends[0].online = online;
                    for _ in 0..2 {
                        let texts = frames.run(Vec::new(), |ui| avatar_list_menu(ui, &p, &world, id, kind));
                        point = painted(&texts, aurora_i18n::text(key)).rect.center();
                    }
                    for pressed in [true, false] {
                        frames.run(
                            vec![
                                egui::Event::PointerMoved(point),
                                egui::Event::PointerButton {
                                    pos: point,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            |ui| avatar_list_menu(ui, &p, &world, id, kind),
                        );
                    }
                    let actions = take_requests(&frames.ctx);
                    let enabled = received != 0 && online && key != "common-zoom-2";
                    assert_eq!(actions.len(), usize::from(enabled), "{kind:?}, {key}, {received}, {online}");
                    if enabled {
                        assert!(
                            matches!(actions[0], CtxAction::ShowOnMap(i) if map && i == id)
                                || matches!(actions[0], CtxAction::TeleportToAvatar(i) if !map && i == id)
                        );
                    }
                }
            }
        }
    }

    /// RlvActions::canPayAvatar: the entry is greyed, not refused after the click.
    #[test]
    fn rlva_pay_of_a_residents_list_menu_is_greyed_under_pay() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = Uuid::from_u128(7);
        let p = crate::theme::Theme::default().palette();
        assert!(can_pay_resident(&world) && can_show_on_map(&world));
        for restricted in [false, true] {
            if restricted {
                world.rlva.configure(true);
                assert!(world.rlva.receive(&aurora_net::ChatMessage {
                    from_name: "Fixture".into(),
                    source_id: Uuid::from_u128(99),
                    owner_id: Uuid::nil(),
                    source_type: aurora_net::ChatSourceType::Object,
                    chat_type: aurora_net::ChatType::OwnerSay,
                    region: None,
                    position: glam::Vec3::ZERO,
                    message: "@pay=n,showworldmap=n".into(),
                }));
                assert!(!can_pay_resident(&world) && !can_show_on_map(&world));
            }
            for kind in [AvatarList::Friend, AvatarList::Nearby, AvatarList::Search] {
                let mut frames = Frames::new();
                let mut point = egui::Pos2::ZERO;
                for _ in 0..2 {
                    let texts = frames.run(Vec::new(), |ui| avatar_list_menu(ui, &p, &world, id, kind));
                    point = painted(&texts, aurora_i18n::text("common-pay")).rect.center();
                }
                for pressed in [true, false] {
                    frames.run(
                        vec![
                            egui::Event::PointerMoved(point),
                            egui::Event::PointerButton {
                                pos: point,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                        |ui| avatar_list_menu(ui, &p, &world, id, kind),
                    );
                }
                let actions = take_requests(&frames.ctx);
                assert_eq!(actions.len(), usize::from(!restricted), "{kind:?}, restricted {restricted}");
                assert!(actions.iter().all(|a| matches!(a, CtxAction::PayResident(i) if *i == id)));
            }
        }
    }

    /// "Share" of the radar's, the mini-map's and the search's menus:
    /// greyed for a resident `@share` forbids, its exceptions left out, and
    /// for everyone under `@showinv`.
    #[test]
    fn share_of_a_residents_list_menu_follows_rlva() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let id = Uuid::from_u128(7);
        let p = crate::theme::Theme::default().palette();
        world.rlva_configure(true);
        let except = format!("@share:{id}=add");
        for (command, allowed) in [("", true), ("@share=n", false), (&except, true), ("@showinv=n", false)] {
            if !command.is_empty() {
                world.rlva_console_input(command);
            }
            assert_eq!(can_share_with(&world, id), allowed, "after {command:?}");
            for kind in [AvatarList::Nearby, AvatarList::MiniMap, AvatarList::Search] {
                let asked = click_row(aurora_i18n::text("common-share"), &mut |ui| {
                    avatar_list_menu(ui, &p, &world, id, kind)
                });
                assert_eq!(asked.len(), usize::from(allowed), "{kind:?} after {command:?}");
                assert!(asked.iter().all(|a| matches!(a, CtxAction::Share(i) if *i == id)), "{asked:?}");
            }
        }
    }

    #[test]
    fn a_god_has_the_admin_submenu_in_every_residents_list_menu_but_its_own() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let other = Uuid::from_u128(7);
        let p = crate::theme::Theme::default().palette();
        let admin = aurora_i18n::text("admin-menu");
        for kind in [AvatarList::Nearby, AvatarList::Friend, AvatarList::Name, AvatarList::Search] {
            for (level, id, shown) in [(0, other, false), (200, other, true), (200, world.agent_id, false)] {
                world.god_level = level;
                let mut frames = Frames::new();
                frames.run(Vec::new(), |ui| avatar_list_menu(ui, &p, &world, id, kind));
                let texts = frames.run(Vec::new(), |ui| avatar_list_menu(ui, &p, &world, id, kind));
                assert_eq!(texts.iter().any(|t| t.source == admin), shown, "{kind:?}, level {level}");
                if !shown {
                    continue;
                }
                // its entries send GodKickUser with the Legacy Viewer's flags
                let heading = painted(&texts, admin).rect.center();
                let mut entry = None;
                for _ in 0..30 {
                    let texts = frames.run(vec![egui::Event::PointerMoved(heading)], |ui| {
                        avatar_list_menu(ui, &p, &world, id, kind);
                    });
                    entry = texts
                        .iter()
                        .find(|t| t.source == aurora_i18n::text("admin-freeze-menu"))
                        .map(|t| t.rect.center());
                    if entry.is_some() {
                        break;
                    }
                }
                let at = entry.expect("the Admin submenu opens on hover");
                let _ = take_requests(&frames.ctx);
                for pressed in [true, false] {
                    frames.run(
                        vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::PointerButton {
                                pos: at,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                        |ui| avatar_list_menu(ui, &p, &world, id, kind),
                    );
                }
                let actions = take_requests(&frames.ctx);
                assert!(
                    matches!(actions.as_slice(), [CtxAction::GodKick(i, aurora_net::god::KICK_FREEZE)] if *i == other),
                    "{kind:?}: {actions:?}"
                );
            }
        }
    }

    #[test]
    fn rlva_hidden_identity_menu_keeps_zoom_and_block_without_profile_or_clipboard_routes() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Menu fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let ctx = egui::Context::default();
        theme.apply(&ctx, 1.0);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0))),
                ..Default::default()
            },
            |ui| {
                avatar_list_menu(ui, &p, &world, id, AvatarList::Name);
            },
        );
        // This headless fixture inspects shapes without a texture consumer.
        output.textures_delta.clear();
        fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => {
                    for s in shapes {
                        collect(s, texts);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for shape in output.shapes {
            collect(&shape.shape, &mut texts);
        }
        assert!(texts.iter().any(|t| t.contains(aurora_i18n::tr!("common-zoom-2"))));
        assert!(
            texts
                .iter()
                .any(|t| t.contains(aurora_i18n::tr!("common-block")) || t.contains(aurora_i18n::tr!("common-unblock")))
        );
        for label in [
            aurora_i18n::tr!("common-view-profile"),
            aurora_i18n::tr!("common-copy-name"),
            aurora_i18n::tr!("common-copy-url"),
            aurora_i18n::tr!("common-copy-mention-uri"),
            aurora_i18n::tr!("common-view-conversation-history"),
            aurora_i18n::tr!("common-offer-teleport"),
            aurora_i18n::tr!("common-request-teleport"),
        ] {
            assert!(!texts.iter().any(|t| t.contains(label)), "unexpected identity route: {label}");
        }
    }

    /// A chat opens no menu on a name `@shownames` hides, as the Legacy
    /// Viewer writes it as plain text (FSChatHistory::appendMessage) and its
    /// header refuses the context menu (`mShowContextMenu`). A conversation
    /// names its people, so their menu stays.
    #[test]
    fn a_name_shownames_hides_has_no_menu_in_a_chat() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        let me = world.agent_id;
        assert!(name_has_menu(&world, NameScope::World, id), "no restriction");
        world.rlva.configure(true);
        let restrict = |world: &mut World, command: String| {
            world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
                from_name: "Menu fixture".into(),
                source_id: Uuid::from_u128(1),
                owner_id: me,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: command,
            }));
            world.refresh_rlva_privacy();
        };
        restrict(&mut world, "@shownames=n".into());
        assert!(!name_has_menu(&world, NameScope::World, id), "a hidden speaker of the nearby chat");
        assert!(name_has_menu(&world, NameScope::Roster, id), "a conversation names its people");
        assert!(name_has_menu(&world, NameScope::World, me), "oneself");
        restrict(&mut world, format!("@shownames:{id}=add"));
        assert!(name_has_menu(&world, NameScope::World, id), "an exception");
    }

    /// The Legacy Viewer's rules for the entries `@shownames` greys in the
    /// menus of the lists and of a name (issue #3547).
    #[test]
    fn shownames_greys_the_profile_of_a_name_menu_and_the_friendship_offer_of_the_lists() {
        // FSCommon::checkIsActionEnabled: the menu of a name alone, and only
        // under the restriction
        assert!(name_menu_restricted(AvatarList::Name, false, true));
        assert!(!name_menu_restricted(AvatarList::Name, false, false));
        // FSNameListAvatarMenu (a group's members): no `@shownames` test
        assert!(!name_menu_restricted(AvatarList::Name, true, true));
        for list in [AvatarList::Nearby, AvatarList::MiniMap, AvatarList::Friend] {
            assert!(!name_menu_restricted(list, false, true), "{list:?}");
            assert!(!name_menu_restricted(list, true, true), "{list:?}");
            // PeopleContextMenu "can_add": a resident who is named, not a friend
            assert!(offers_friendship(list, false, true), "{list:?}");
            assert!(!offers_friendship(list, false, false), "{list:?}: hidden by @shownames");
            assert!(!offers_friendship(list, true, true), "{list:?}: a friend already");
        }
        // FS_RGSTR_ACT_ADD_FRIEND: the menu of a name has no `@shownames` test
        assert!(offers_friendship(AvatarList::Name, false, false));
        assert!(offers_friendship(AvatarList::Name, false, true));
        assert!(!offers_friendship(AvatarList::Name, true, true));
        // FSAvatarSearchMenu: no `@shownames` test either (its results name
        // their residents), neither on the profile nor on "can_add"
        assert!(!name_menu_restricted(AvatarList::Search, false, true));
        assert!(offers_friendship(AvatarList::Search, false, false));
        assert!(!offers_friendship(AvatarList::Search, true, true));
    }

    /// `@shownames=n` hides no name in a conversation (issue #3547): the
    /// menu of a name there keeps the conversation history, the friendship
    /// offer and the copies for a resident standing nearby, with "View
    /// profile" greyed (`name_menu_restricted`). A hidden name of the nearby
    /// chat has none of them.
    #[test]
    fn a_name_shown_in_a_conversation_keeps_its_menu_under_shownames() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Menu fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let texts_of = |scope: NameScope| {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0))),
                    ..Default::default()
                },
                |ui| avatar_menu_reporting(ui, &p, &world, id, AvatarList::Name, scope, None, false),
            );
            output.textures_delta.clear();
            fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            for shape in output.shapes {
                collect(&shape.shape, &mut texts);
            }
            texts
        };
        let routes = [
            aurora_i18n::tr!("common-view-profile"),
            aurora_i18n::tr!("common-copy-name"),
            aurora_i18n::tr!("common-copy-url"),
            aurora_i18n::tr!("common-view-conversation-history"),
            aurora_i18n::tr!("common-become-friends"),
        ];
        let roster = texts_of(NameScope::Roster);
        for label in routes {
            assert!(
                roster.iter().any(|t| t.contains(label)),
                "a conversation's name menu lacks: {label}"
            );
        }
        let world_names = texts_of(NameScope::World);
        for label in routes {
            assert!(!world_names.iter().any(|t| t.contains(label)), "a hidden name offers: {label}");
        }
    }

    /// The friends list's menu (FSContactsFriendsMenu) and a group's member
    /// list's (FSNameListAvatarMenu) have no `@shownames` test: a resident
    /// the restriction hides around us keeps "Zoom in", "Teleport to", the
    /// map and the profile there. The menu of a name in a text
    /// (FSCommon::checkIsActionEnabled) greys the profile and the zoom.
    #[test]
    fn a_roster_menu_points_at_a_resident_shownames_hides_around_us() {
        use crate::ui::widgets::elide_tests::{Frames, painted};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != world.agent_id)
            .map(|(_, o)| o.full_id)
            .unwrap();
        world.social.friends.push(crate::world::social::Friend {
            id,
            online: true,
            rights_given: 0,
            rights_has: 0,
        });
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Menu fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        world.refresh_rlva_privacy();
        assert!(!world.rlva_shows_name(NameScope::World, id));
        let p = crate::theme::Theme::default().palette();
        // what a click on the entry `key` of `menu` asks of the app
        let click = |key: &'static str, menu: &dyn Fn(&mut egui::Ui)| {
            let mut frames = Frames::new();
            let mut point = egui::Pos2::ZERO;
            for _ in 0..2 {
                let texts = frames.run(Vec::new(), menu);
                point = painted(&texts, aurora_i18n::text(key)).rect.center();
            }
            for pressed in [true, false] {
                frames.run(
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    menu,
                );
            }
            take_requests(&frames.ctx)
        };
        let friends: &dyn Fn(&mut egui::Ui) = &|ui| avatar_roster_menu(ui, &p, &world, id, AvatarList::Friend);
        let members: &dyn Fn(&mut egui::Ui) = &|ui| avatar_roster_menu(ui, &p, &world, id, AvatarList::Name);
        let in_a_text: &dyn Fn(&mut egui::Ui) = &|ui| avatar_name_menu(ui, &p, &world, id, NameScope::Roster);
        for (list, menu) in [("friends", friends), ("members", members)] {
            let asked = click("common-zoom-2", menu);
            assert!(
                matches!(asked.as_slice(), [CtxAction::ZoomAvatar(i)] if *i == id),
                "{list}: {asked:?}"
            );
            let asked = click("common-teleport-to", menu);
            assert!(
                matches!(asked.as_slice(), [CtxAction::TeleportToAvatar(i)] if *i == id),
                "{list}: {asked:?}"
            );
            let asked = click("common-view-profile", menu);
            assert!(
                matches!(asked.as_slice(), [CtxAction::RosterProfile(i)] if *i == id),
                "{list}: {asked:?}"
            );
        }
        let asked = click("common-show-on-map-2", friends);
        assert!(matches!(asked.as_slice(), [CtxAction::ShowOnMap(i)] if *i == id), "{asked:?}");
        for key in ["common-zoom-2", "common-view-profile"] {
            let asked = click(key, in_a_text);
            assert!(asked.is_empty(), "a name in a text, {key}: {asked:?}");
        }
    }

    #[test]
    fn modifier_click_opens_the_editing_of_an_attachment_the_tools_can_select() {
        fn label_pos(shape: &egui::epaint::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("common-edit") => Some(t.pos + egui::vec2(4.0, 4.0)),
                egui::epaint::Shape::Vec(v) => v.iter().find_map(label_pos),
                _ => None,
            }
        }
        for edit in [true, false] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let key = ObjKey { region: 1, local_id: 42 };
            let facts = Facts {
                object: ObjectFacts {
                    edit,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut current = Some(ContextMenu {
                pos: egui::pos2(200.0, 80.0),
                point: Vec3::ZERO,
                target: Target::Attachment { key },
                pie_path: Vec::new(),
                pie_input_frame: None,
            });
            let mut frame = |events: Vec<egui::Event>| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        show(
                            ui.ctx(),
                            &theme.palette(),
                            &mut current,
                            &facts,
                            false,
                            &mut Default::default(),
                            &mut Default::default(),
                        );
                    },
                );
                output.textures_delta.clear();
                output
            };
            for _ in 0..3 {
                frame(Vec::new());
            }
            let output = frame(Vec::new());
            let pos = output.shapes.iter().find_map(|s| label_pos(&s.shape)).expect("Modifier menu row");
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            let requests = take_requests(&ctx);
            if edit {
                assert!(matches!(&requests[..], [CtxAction::EditAttachment(k)] if *k == key));
            } else {
                assert!(requests.is_empty());
            }
        }
    }

    fn voice_world() -> (World, Uuid) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let tess = Uuid::from_u128(2);
        world.social.names.insert(tess, "Tess Touch".into());
        (world, tess)
    }

    #[test]
    fn only_a_resident_in_our_voice_channel_gets_the_voice_row() {
        use crate::world::mutes::{MuteType, flag};
        let (mut world, tess) = voice_world();
        assert_eq!(voice_volume_of(&world, tess), None, "out of voice: no row");
        world.calls.voice_peers.extend([tess, world.agent_id]);
        assert_eq!(voice_volume_of(&world, world.agent_id), None, "never ourselves");
        assert_eq!(
            voice_volume_of(&world, tess),
            Some(menu::VoiceVolume {
                volume: 0.5,
                muted: false,
                can_mute: true,
                moderated: None,
            })
        );
        world.calls.set_volume(tess, 0.8);
        assert_eq!(voice_volume_of(&world, tess).map(|v| v.volume), Some(0.8));
        // the voice flag of the block list mutes them; a full block too
        world
            .block_flags(tess, "Tess Touch", MuteType::Agent, flag::VOICE_CHAT)
            .expect("voice block");
        assert_eq!(voice_volume_of(&world, tess).map(|v| v.muted), Some(true));
        // a Linden's voice cannot be muted from the row
        let oz = Uuid::from_u128(3);
        world.social.names.insert(oz, "Oz Linden".into());
        world.calls.voice_peers.insert(oz);
        assert_eq!(voice_volume_of(&world, oz).map(|v| v.can_mute), Some(false));
    }

    #[test]
    fn the_voice_percentage_puts_the_volume_as_sent_at_100() {
        assert_eq!(menu::volume_percent(0.0), 0);
        assert_eq!(menu::volume_percent(0.5), 100);
        assert_eq!(menu::volume_percent(0.8), 160);
        assert_eq!(menu::volume_percent(1.0), 200);
        assert_eq!(menu::volume_percent(3.0), 200);
    }

    /// The rectangle of a text painted this frame.
    fn text_rect(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<egui::Rect> {
        fn find(shape: &egui::epaint::Shape, text: &str) -> Option<egui::Rect> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == text => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
                egui::epaint::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|s| find(&s.shape, text))
    }

    #[test]
    fn the_voice_row_tops_the_menu_and_its_clicks_keep_a_more_menu_open() {
        let (mut world, tess) = voice_world();
        world.calls.voice_peers.insert(tess);
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let popup = std::cell::Cell::new(egui::Id::NULL);
        let mut frame = |events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    // a "more" button's menu, closed by any click like a stock menu button
                    let resp = ui.allocate_response(egui::vec2(40.0, 20.0), egui::Sense::click());
                    popup.set(egui::Popup::default_response_id(&resp));
                    menu::dropdown(&resp, &p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        avatar_list_menu(ui, &p, &world, tess, AvatarList::Nearby)
                    });
                },
            );
            output.textures_delta.clear();
            output
        };
        frame(Vec::new());
        egui::Popup::open_id(&ctx, popup.get());
        for _ in 0..3 {
            frame(Vec::new());
        }
        let output = frame(Vec::new());
        let percent = text_rect(&output.shapes, "100 %").expect("voice row percentage");
        let profile = text_rect(&output.shapes, aurora_i18n::tr!("common-view-profile")).expect("profile row");
        assert!(percent.bottom() <= profile.top(), "the voice row comes first");
        let click = |frame: &mut dyn FnMut(Vec<egui::Event>) -> egui::FullOutput, pos: egui::Pos2| {
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        };
        // a click near the start of the slider (where the labels start): a lower volume
        click(&mut frame, egui::pos2(profile.left() + 12.0, percent.center().y));
        let requests = take_requests(&ctx);
        assert!(
            !requests.is_empty()
                && requests
                    .iter()
                    .all(|r| matches!(r, CtxAction::SetVoiceVolume(id, v) if *id == tess && *v < 0.5)),
            "{requests:?}"
        );
        assert!(egui::Popup::is_id_open(&ctx, popup.get()), "the slider leaves the menu open");
        // the mute button, right of the percentage
        click(&mut frame, egui::pos2(percent.right() + 16.0, percent.center().y));
        let requests = take_requests(&ctx);
        assert!(
            matches!(&requests[..], [CtxAction::ToggleVoiceMute(id)] if *id == tess),
            "{requests:?}"
        );
        assert!(egui::Popup::is_id_open(&ctx, popup.get()), "the mute button leaves the menu open");
        // an entry still closes it
        click(&mut frame, profile.center());
        assert!(matches!(&take_requests(&ctx)[..], [CtxAction::Profile(id)] if *id == tess));
        frame(Vec::new());
        assert!(!egui::Popup::is_id_open(&ctx, popup.get()));
    }

    #[test]
    fn scene_voice_header_stays_above_customizable_rows() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let id = Uuid::from_u128(123);
        let facts = Facts {
            voice_volume: Some(menu::VoiceVolume {
                volume: 0.5,
                muted: false,
                can_mute: true,
                moderated: None,
            }),
            ..Default::default()
        };
        let mut prefs = Preferences::default();
        let mut customization = Customization::default();
        for editing in [false, true] {
            let mut current = Some(ContextMenu {
                target: Target::Avatar {
                    id,
                    own: false,
                    attachment: Some(Uuid::from_u128(456)),
                },
                pos: egui::pos2(80.0, 80.0),
                point: Vec3::ZERO,
                pie_path: Vec::new(),
                pie_input_frame: None,
            });
            if editing {
                customization.edit(&ctx, current.as_ref().expect("menu"), &facts, &mut prefs);
            }
            let mut output = egui::FullOutput::default();
            for _ in 0..4 {
                // This layout/input test has no renderer to apply texture deltas.
                output = crate::ui::login::test_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                        ..Default::default()
                    },
                    |ui| {
                        show(ui.ctx(), &p, &mut current, &facts, false, &mut prefs, &mut customization);
                    },
                ));
            }
            let volume = text_rect(&output.shapes, "100 %").expect("volume");
            let profile = text_rect(&output.shapes, aurora_i18n::tr!("common-view-profile")).expect("profile");
            assert!(
                volume.bottom() < profile.top(),
                "editing={editing}: {volume:?} overlaps {profile:?}"
            );
            let saved = prefs.clone();
            let slider = egui::pos2(profile.left() + 12.0, volume.center().y);
            let mute = egui::pos2(volume.right() + 16.0, volume.center().y);
            for (at, is_mute) in [(slider, false), (mute, true)] {
                take_requests(&ctx);
                for pressed in [true, false] {
                    let _ = crate::ui::login::test_output(ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                            events: vec![
                                egui::Event::PointerMoved(at),
                                egui::Event::PointerButton {
                                    pos: at,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            ..Default::default()
                        },
                        |ui| {
                            show(ui.ctx(), &p, &mut current, &facts, false, &mut prefs, &mut customization);
                        },
                    ));
                }
                let actions = take_requests(&ctx);
                if is_mute {
                    assert!(
                        matches!(&actions[..], [CtxAction::ToggleVoiceMute(who)] if *who == id),
                        "{actions:?}"
                    );
                } else {
                    assert!(
                        !actions.is_empty()
                            && actions
                                .iter()
                                .all(|a| matches!(a, CtxAction::SetVoiceVolume(who, v) if *who == id && *v < 0.5)),
                        "{actions:?}"
                    );
                }
                assert!(current.is_some(), "voice controls leave the scene menu open");
                assert_eq!(prefs, saved, "fixed voice controls never customize the menu");
            }
            customization.close(&ctx, &mut prefs);
        }
    }

    const MINE: u32 = flags::OBJECT_YOU_OWNER | flags::OBJECT_ANY_OWNER | flags::OBJECT_MODIFY | flags::OBJECT_COPY;
    const THEIRS: u32 = flags::OBJECT_ANY_OWNER;

    #[test]
    fn take_warning_distinguishes_locked_non_owned_and_mixed_roots() {
        let own = MINE | flags::OBJECT_MOVE;
        let other = THEIRS | flags::OBJECT_MOVE | flags::OBJECT_MODIFY | flags::OBJECT_TRANSFER;
        assert_eq!(TakeWarning::from_flags([]), None);
        assert_eq!(TakeWarning::from_flags([own, own & !flags::OBJECT_COPY]), None);
        let locked = TakeWarning::from_flags([own, MINE]).unwrap();
        assert!(locked.locked && !locked.not_owned);
        let non_owned = TakeWarning::from_flags([own, other]).unwrap();
        assert!(!non_owned.locked && non_owned.not_owned);
        let mixed = TakeWarning::from_flags([MINE, other]).unwrap();
        assert!(mixed.locked && mixed.not_owned);
        assert!(!locked.covers(other));
        assert!(!non_owned.covers(MINE));
        assert!(mixed.covers(MINE) && mixed.covers(other));
        assert!(locked.text().contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-locked")));
        assert!(non_owned.text().contains(aurora_i18n::tr!("ui-context-take-permissions-warning")));
    }

    #[test]
    fn own_object_can_be_taken_copied_and_deleted() {
        let f = ObjectFacts::from_flags(MINE, 0, MINE, &[MINE, MINE], false, false);
        assert!(f.take && f.take_copy && f.delete && f.unlink);
        assert!(!f.buy && !f.pay && !f.touch);
    }

    #[test]
    fn someone_elses_object_cannot_be_deleted_unless_modifiable() {
        let f = ObjectFacts::from_flags(THEIRS, 0, THEIRS, &[THEIRS], false, true);
        assert!(!f.delete && !f.take && !f.take_copy && !f.unlink);
        assert!(f.buy);
        // modify rights given by its owner: deletable, not takeable without transfer
        let m = THEIRS | flags::OBJECT_MODIFY;
        let f = ObjectFacts::from_flags(m, 0, m, &[m], false, false);
        assert!(f.delete && !f.take);
        // public (no owner) objects can be deleted
        assert!(ObjectFacts::from_flags(0, 0, 0, &[0], false, false).delete);
    }

    #[test]
    fn delete_asks_first_for_locked_no_copy_or_others_objects() {
        let mine = MINE | flags::OBJECT_MOVE;
        let delete_warning = |flags: [u32; 2]| DeleteWarning::from_flags(flags).map(DeleteWarning::text);
        assert_eq!(delete_warning([mine, mine]), None);
        let w = delete_warning([mine, mine & !flags::OBJECT_COPY]).unwrap_or_default();
        assert!(
            w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-no-copy"))
                && !w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-locked"))
                && !w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-not-yours"))
        );
        let w = delete_warning([THEIRS | flags::OBJECT_MODIFY; 2]).unwrap_or_default();
        assert!(
            w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-locked"))
                && w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-no-copy"))
                && w.contains(aurora_i18n::tr!("ui-context-at-least-one-object-is-not-yours"))
        );
    }

    #[test]
    fn touch_and_pay_follow_the_parent_and_sitting_blocks_take() {
        let f = ObjectFacts::from_flags(0, flags::HANDLE_TOUCH | flags::TAKES_MONEY, MINE, &[MINE], true, false);
        assert!(f.touch && f.pay);
        assert!(f.stand && !f.sit && !f.take);
    }

    /// A world menu opened on an object or one of our attachments is over
    /// once that object leaves the world; ground and avatar menus never are.
    #[test]
    fn a_menu_is_over_once_its_object_leaves_the_world() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(118)).expect("demo object 118");
        let (key, full_id) = world.objects.get(idx).map(|o| (o.key, o.full_id)).expect("demo object 118");
        let menu = |target| ContextMenu {
            pos: egui::Pos2::ZERO,
            point: Vec3::ZERO,
            target,
            pie_path: Vec::new(),
            pie_input_frame: None,
        };
        let object = menu(Target::Object {
            key,
            full_id,
            offset: Vec3::ZERO,
        });
        let attachment = menu(Target::Attachment { key });
        let ground = menu(Target::Ground);
        let avatar = menu(Target::Avatar {
            id: Uuid::from_u128(5),
            own: false,
            attachment: Some(full_id),
        });
        assert!(!object.object_gone(&world) && !attachment.object_gone(&world));
        world.objects.remove(&key);
        assert!(object.object_gone(&world), "the object's menu closes");
        assert!(attachment.object_gone(&world), "the attachment's menu closes");
        assert!(!ground.object_gone(&world) && !avatar.object_gone(&world));
    }

    /// `menu::hide_menus` run earlier in the frame (the build tools' Delete
    /// key) closes the world menu, pie or list, in that frame only: a menu
    /// opened in a later frame stays.
    #[test]
    fn hidden_menus_close_the_world_menu_in_that_frame_only() {
        use crate::ui::widgets::elide_tests::Frames;
        for use_pie in [true, false] {
            let mut frames = Frames::new();
            let theme = crate::theme::Theme::default();
            theme.apply(&frames.ctx, 1.0);
            let p = theme.palette();
            let opened = || {
                Some(ContextMenu {
                    target: Target::Ground,
                    pos: egui::pos2(300.0, 300.0),
                    point: Vec3::ZERO,
                    pie_path: Vec::new(),
                    pie_input_frame: None,
                })
            };
            let facts = Facts::default();
            let mut prefs = Preferences::default();
            let mut editor = Customization::default();
            let mut menu = opened();
            let mut frame = |menu: &mut Option<ContextMenu>, hide: bool| {
                frames.run(Vec::new(), |ui| {
                    if hide {
                        menu::hide_menus(ui.ctx());
                    }
                    show(ui.ctx(), &p, menu, &facts, use_pie, &mut prefs, &mut editor);
                });
            };
            for _ in 0..3 {
                frame(&mut menu, false);
            }
            assert!(menu.is_some(), "pie={use_pie}: the menu is up");
            frame(&mut menu, true);
            assert!(menu.is_none(), "pie={use_pie}: hidden in the frame it is drawn");
            menu = opened();
            for _ in 0..3 {
                frame(&mut menu, false);
            }
            assert!(menu.is_some(), "pie={use_pie}: a menu opened later stays");
        }
    }

    /// "Mute online / offline alerts" (#4955): in the friends list's menu
    /// (Aurora's People and Contacts rows, the Legacy People list) for a
    /// friend, checked while muted, and never for someone who is not a
    /// friend.
    #[test]
    fn the_friend_menu_offers_the_alerts_mute_to_friends_only() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let friend = Uuid::from_u128(0xF00D);
        let stranger = Uuid::from_u128(0xBEEF);
        world.social.form_friendship(friend);
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let texts_of = |world: &World, id: Uuid, draw: &dyn Fn(&mut egui::Ui, &World, Uuid)| {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 1600.0))),
                    ..Default::default()
                },
                |ui| draw(ui, world, id),
            );
            output.textures_delta.clear();
            fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => texts.push(t.galley.text().to_owned()),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, texts)),
                    _ => {}
                }
            }
            let mut texts = Vec::new();
            for shape in output.shapes {
                collect(&shape.shape, &mut texts);
            }
            texts
        };
        let label = aurora_i18n::tr!("ui-context-mute-online-alerts");
        let roster = |ui: &mut egui::Ui, w: &World, id: Uuid| avatar_roster_menu(ui, &p, w, id, AvatarList::Friend);
        let check = |ui: &mut egui::Ui, w: &World, id: Uuid| notices_mute_check(ui, &p, w, id);
        assert!(texts_of(&world, friend, &roster).iter().any(|t| t == label));
        assert!(texts_of(&world, friend, &check).iter().any(|t| t == label));
        assert!(!texts_of(&world, stranger, &roster).iter().any(|t| t == label));
        assert!(texts_of(&world, stranger, &check).is_empty());
        // the same entry, whatever the state: muting changes its check only
        world.contact_sets.set_notices_muted(friend, true);
        assert!(texts_of(&world, friend, &check).iter().any(|t| t == label));
    }
}
