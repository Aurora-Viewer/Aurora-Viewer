// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsgridhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   [Firestorm] llcommon/indra_constants.h, newview/llagent.cpp, newview/llagent.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llgiveinventory.cpp, newview/llgiveinventory.h,
//   newview/llinventorybridge.cpp, newview/llinventoryfunctions.cpp,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   llinventory/llinventorytype.cpp, llinventory/llinventorytype.h,
//   newview/llmarketplacefunctions.cpp, newview/llmaterialeditor.cpp,
//   newview/llmaterialeditor.h, newview/llpaneleditwearable.cpp,
//   newview/llpaneleditwearable.h, newview/llpanelobjectinventory.cpp,
//   llinventory/llpermissions.cpp, llinventory/llpermissions.h,
//   newview/llpreviewanim.cpp, newview/llpreviewanim.h,
//   newview/llpreviewgesture.cpp, newview/llpreviewgesture.h,
//   newview/llpreviewnotecard.cpp, newview/llpreviewnotecard.h,
//   newview/llpreviewscript.cpp, newview/llsidepaneliteminfo.cpp,
//   newview/llsidepaneliteminfo.h, newview/lltexturectrl.cpp,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/llviewerinventory.cpp, newview/llviewermenu.cpp, newview/llvoavatar.cpp,
//   newview/llvoavatar.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, protected folders), Zi
//     Ree (FS:Zi, no-copy items not restored) and Hecklezz (FS:TJ, folder
//     from selection on recent tabs)
//   [Firestorm] newview/daeexport.cpp
//     Copyright (C) 2013 Latif Khalifa
//     Authors: Latif Khalifa, Cinder Biscuits
//     originally LGPL 2.1 or later
//   [Firestorm] newview/fsexportperms.cpp
//     Copyright (C) 2013 Cinder Biscuits
//     Authors: Cinder Biscuits
//     originally LGPL 2.1 or later
//   [Firestorm] newview/lfsimfeaturehandler.cpp
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//   [Second Life viewer] newview/llpanelvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvinventory.cpp, newview/rlvinventory.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLInvFVBridge clipboard, LLFolderBridge and LLItemBridge operations
//! (Firestorm indra/newview/llinventorybridge.cpp, originally LGPL 2.1).

use super::{FetchState, Inventory};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::inventory::InvItem;
use aurora_net::inventory::operations::{CopyItem, Mutation, Operation};
use aurora_net::outfits::OutfitLink;
use std::collections::HashSet;
use uuid::Uuid;

pub const COPY: u32 = 0x8000;
pub const MODIFY: u32 = 0x4000;
pub const TRANSFER: u32 = 0x2000;
pub const MOVE: u32 = 0x80000;
/// Copy, modify and transfer: what LLViewerInventoryItem::getProtectedAssetUUID
/// (indra/newview/llviewerinventory.cpp) asks before an asset UUID is shown.
pub const FULL: u32 = COPY | MODIFY | TRANSFER;

/// The permission bits `agent` holds on an inventory item, which every rule
/// on the agent's inventory and the Library reads instead of a mask of the
/// item: LLViewerInventoryItem::getPermissionMask
/// (indra/newview/llviewerinventory.cpp), that is
/// LLPermissions::allowOperationBy with no group
/// (indra/llinventory/llpermissions.cpp). The owner mask for the item's
/// owner, the everyone mask for anyone else: a Library item, owned by the
/// Library's account, allows what it allows everyone. An item with no owner
/// gets the everyone mask too, as allowOperationBy gives it (its owner never
/// equals the agent): the viewer gives the agent as owner to the items it
/// builds itself, as Firestorm does with gAgent. With no agent (before the
/// login, where Firestorm's null requester is the system) nothing is owned
/// either: no window reads the rights then, and the stricter answer is the
/// safe one.
pub fn agent_mask(item: &InvItem, agent: Uuid) -> u32 {
    if owned_by(item, agent) {
        item.owner_mask
    } else {
        item.everyone_mask
    }
}

/// Whether `agent` owns `item` itself, as [`agent_mask`] reads it: not a
/// group's item, nor someone else's (the Library's account included).
fn owned_by(item: &InvItem, agent: Uuid) -> bool {
    owns(item.group_owned, item.owner, agent)
}

/// LLPermissions::allowOperationBy's owner branch: not group-owned, and the
/// owner is the agent. A nil owner or a nil agent never matches.
fn owns(group_owned: bool, owner: Uuid, agent: Uuid) -> bool {
    !group_owned && !agent.is_nil() && owner == agent
}

/// The rights an inventory row's label names after the item's name, its
/// " (no copy)", " (no modify)" and " (no transfer)", which the inventory
/// search reads with the name: LLItemBridge::getLabelSuffix
/// (indra/newview/llinventorybridge.cpp) names them only on an item the
/// agent owns itself, and never on a link (which takes its link tag
/// instead) nor on a calling card. Returns the bits missing among
/// [`COPY`], [`MODIFY`] and [`TRANSFER`]; 0 when the label names none.
pub fn label_missing_rights(item: &InvItem, agent: Uuid) -> u32 {
    let link = matches!(item.asset_type, 24 | 25);
    let calling_card = item.asset_type == 2;
    if link || calling_card || !owned_by(item, agent) {
        return 0;
    }
    FULL & !agent_mask(item, agent)
}

/// [`agent_mask`] for an item of an object's contents, the same reading
/// (LLViewerInventoryItem::getIsFullPerm): an object we may only modify
/// keeps its owner's mask for its owner, and an item with no owner gets the
/// everyone mask.
pub fn task_agent_mask(item: &aurora_net::build::TaskItem, agent: Uuid) -> u32 {
    if owns(item.group_owned, item.owner_id, agent) {
        item.owner_mask
    } else {
        item.everyone_mask
    }
}

/// LLSidepanelItemInfo::updatePermissions (indra/newview/llsidepaneliteminfo.cpp):
/// stored objects need these flags so their changed masks are applied on rez.
/// The triples contain group, everyone and next-owner masks, in that order.
pub fn object_permission_flags(flags: u32, before: [u32; 3], after: [u32; 3]) -> u32 {
    let overrides = [0x040000, 0x080000, 0x100];
    before
        .into_iter()
        .zip(after)
        .zip(overrides)
        .fold(flags, |flags, ((before, after), flag)| {
            flags | if before != after { flag } else { 0 }
        })
}

/// Whether an object of an object's contents may be rezzed from there, by a
/// drag onto the land or onto another object: copy for the agent, transfer
/// for its owner. LLToolDragAndDrop::dad3dRezFromObjectOnLand and
/// dad3dRezFromObjectOnObject (indra/newview/lltooldraganddrop.cpp), that is
/// LLPermissions::allowCopyBy(agent, active group) and
/// allowTransferTo(null) (indra/llinventory/llpermissions.h): the owner's
/// mask must allow transfer, even for the agent's own item. Stricter than
/// the Legacy Viewer's land check (LLAgent::allowOperation, which lets a
/// member with the group power act as the owner of a group-owned item and
/// reads the group mask for any group of the agent): only the active
/// group's mask counts here, on land as on an object.
pub fn task_rez_allowed(item: &aurora_net::build::TaskItem, agent: Uuid, active_group: Uuid) -> bool {
    let copy = if !item.group_owned && item.owner_id == agent {
        item.owner_mask
    } else if !item.group_id.is_nil() && item.group_id == active_group {
        item.group_mask | item.everyone_mask
    } else {
        item.everyone_mask
    };
    copy & COPY != 0 && item.owner_mask & TRANSFER != 0
}

/// Transfer check for taking a rezzed object: Second Life viewer and
/// Firestorm, get_derezzable_objects (indra/newview/llviewermenu.cpp) and
/// LLPermissions::allowTransferTo (indra/llinventory/llpermissions.cpp).
/// Effective ownership already authorizes Take; otherwise the current
/// owner's transfer bit,
/// not the agent's inventory mask or the next-owner mask, must permit it.
/// None means the simulator's object properties are still needed. The
/// caller separately checks effective modify/transfer and removal rights.
pub fn object_take_transfer(effective_owner: bool, properties: Option<&aurora_net::build::ObjectProps>) -> Option<bool> {
    if effective_owner {
        Some(true)
    } else {
        properties.map(|p| p.owner_mask & TRANSFER != 0)
    }
}

/// Rights on a script of an object's contents, as the Second Life viewer's
/// and Firestorm's LLLiveLSLEditor::loadAsset (indra/newview/llpreviewscript.cpp)
/// and LLTaskInvFVBridge::isItemRenameable
/// (indra/newview/llpanelobjectinventory.cpp) read them:
/// LLAgent::allowOperation(op, item, GP_OBJECT_MANIPULATE)
/// (indra/newview/llagent.cpp), through LLPermissions::allowOperationBy
/// (indra/llinventory/llpermissions.cpp). The owner's mask goes to the agent
/// who owns the item, and for a group-owned item only to a member with the
/// object-manipulation power (`manipulate`); another member of the item's
/// group (`member`) gets the group's and everyone's masks, anyone else
/// everyone's. An item nobody owns allows nothing. A god's rights are the
/// caller's (`with_god`). A friend's grant to modify their objects
/// (LLAgent::isGrantedProxy) is not counted yet: stricter, see the AV plan.
/// The same rule as `task_operation_mask`, without the grant.
pub fn task_script_mask(item: &aurora_net::build::TaskItem, agent: Uuid, member: bool, manipulate: bool) -> u32 {
    task_operation_mask(item, agent, member, manipulate, false)
}

/// The rights `agent` may use on an item of an object's contents, as
/// LLAgent::allowOperation(op, item, GP_OBJECT_MANIPULATE) answers for each
/// bit (indra/newview/llagent.cpp, through LLPermissions::allowOperationBy,
/// indra/llinventory/llpermissions.cpp); LLTaskInvFVBridge::isItemRenameable
/// and renameItem (indra/newview/llpanelobjectinventory.cpp) ask it for
/// Modify. The owner's mask for the agent who owns the item, for a member
/// with the object-manipulation power (`manipulate`) when a group owns it,
/// and for a friend who granted the agent the right to modify their objects
/// (`granted`, LLAgent::isGrantedProxy; never for a group's item); the
/// group's and everyone's masks for another member of the item's group
/// (`member`); everyone's mask otherwise. An item nobody owns allows
/// nothing. A god's rights are the caller's (`with_god`).
pub fn task_operation_mask(item: &aurora_net::build::TaskItem, agent: Uuid, member: bool, manipulate: bool, granted: bool) -> u32 {
    let acts_as_owner = if item.group_owned {
        member && manipulate
    } else {
        if item.owner_id.is_nil() {
            return 0;
        }
        item.owner_id == agent || granted
    };
    if acts_as_owner {
        item.owner_mask
    } else if member && !item.group_id.is_nil() {
        item.group_mask | item.everyone_mask
    } else {
        item.everyone_mask
    }
}

/// LLTaskNotecardBridge::openItem (indra/newview/llpanelobjectinventory.cpp):
/// a group-owned notecard uses owner rights only with object-manipulation
/// power. Other members retain the group's rights.
pub fn task_notecard_mask(item: &InvItem, agent: Uuid, member: bool, manipulate: bool) -> u32 {
    if item.owner == agent || item.group_owned && manipulate {
        item.owner_mask
    } else {
        item.everyone_mask | if member { item.group_mask } else { 0 }
    }
}

/// Whether an item of an object's contents opens in a preview
/// (indra/newview/llpanelobjectinventory.cpp): a texture always
/// (LLTaskTextureBridge::openItem); a sound only when the agent may copy it
/// (LLTaskSoundBridge::buildContextMenu greys Task Open out without
/// isItemCopyable: LLAgent::allowOperation with object manipulation, the
/// reading of [`task_notecard_mask`]); an animation only from an object the
/// agent may modify, or for a god (LLTaskAnimationBridge::openItem: the
/// preview gets no item otherwise, so nothing could play). Notecards and
/// scripts keep their own rules.
pub fn task_preview_allowed(item: &InvItem, agent: Uuid, member: bool, manipulate: bool, object_modify: bool, god_level: u8) -> bool {
    match item.asset_type {
        0 => true,
        1 => with_god(task_notecard_mask(item, agent, member, manipulate), god_level) & COPY != 0,
        20 => object_modify || god_level > 0,
        _ => false,
    }
}

/// [`agent_mask`] for the agent whose inventory `inv` is.
pub fn held(inv: &Inventory, item: &InvItem) -> u32 {
    agent_mask(item, inv.owner)
}

/// LLPreviewGesture::handleDragAndDrop (indra/newview/llpreviewgesture.cpp)
/// requires unrestricted base permissions. Aurora's gesture editor also
/// requires the agent to hold those rights and excludes the Trash.
pub fn gesture_asset_allowed(inv: &Inventory, item: &InvItem) -> bool {
    matches!(item.asset_type, 1 | 20)
        && !item.asset_id.is_nil()
        && item.base_mask & held(inv, item) & FULL == FULL
        && !in_type(inv, item.id, 14)
}

/// GOD_MAINTENANCE (indra/llcommon/indra_constants.h): the god level from
/// which LLAgent::allowOperation, at its default `god_minimum`, lets a god
/// past an item's permissions.
pub const GOD_MAINTENANCE: u8 = 250;

/// A server-granted god level applied to an item's rights, as
/// LLAgent::allowOperation (indra/newview/llagent.cpp) does with its default
/// `god_minimum`: every asset right from [`GOD_MAINTENANCE`], none under it.
/// What any god may do whatever the permissions is decided by the caller
/// with `god_level > 0`, never here (the Legacy Viewer's `isGodlike()`):
/// read a script or notecard (LLPreviewLSL::loadAsset,
/// LLPreviewNotecard::loadAsset), see an asset UUID
/// (LLViewerInventoryItem::getProtectedAssetUUID,
/// isGodlikeWithoutAdminMenuFakery), take any texture as a material map
/// (LLMaterialEditor::postBuild). So OpenSim's usual levels (200 to 249)
/// read a no-modify script or notecard but cannot change it. Showing the
/// Admin menu alone never raises the level.
pub fn with_god(mask: u32, god_level: u8) -> u32 {
    if god_level >= GOD_MAINTENANCE { mask | FULL } else { mask }
}

/// Rights held on an item, with [`with_god`] for a confirmed god level.
pub fn held_for(inv: &Inventory, item: &InvItem, god_level: u8) -> u32 {
    with_god(held(inv, item), god_level)
}

/// Whether a texture may become an experience's logo (the profile's Edit
/// tab): none, or a texture the agent holds with full permissions. Stricter
/// than the Legacy Viewer, whose logo picker takes any texture: the logo is
/// shown to everyone who opens the experience, so only a texture its
/// creator let go entirely (copy, modify and transfer) goes there.
pub fn experience_logo_allowed(inv: &Inventory, asset: Uuid) -> bool {
    asset.is_nil()
        || inv
            .items
            .values()
            .any(|it| it.asset_id == asset && it.asset_type == 0 && held(inv, it) & FULL == FULL)
}

/// Whether an asset UUID met outside its inventory item (a material map)
/// may be shown: a built-in texture, or an item of the inventory holding it
/// with full permissions, like the UUID field of LLFloaterTexturePicker
/// (indra/newview/lltexturectrl.cpp).
pub fn asset_uuid_shown(inv: &Inventory, asset: Uuid) -> bool {
    use aurora_prim::te::{BLANK_NORMAL, BLANK_TEXTURE, DEFAULT_TEXTURE, TRANSPARENT_TEXTURE};
    [BLANK_TEXTURE, BLANK_NORMAL, DEFAULT_TEXTURE, TRANSPARENT_TEXTURE].contains(&asset)
        || inv.items.values().any(|it| it.asset_id == asset && held(inv, it) & FULL == FULL)
}

/// Whether an environment item may be applied to the agent alone, and so
/// kept for a parcel (`world/parcel_env.rs`), whatever its permissions: the
/// Legacy Viewer's "Settings Apply Local" is never greyed for them
/// (LLSettingsBridge::buildContextMenu and performAction
/// "apply_settings_local", indra/newview/llinventorybridge.cpp), and its
/// local environment keeps the asset id of a no-copy or no-modify item
/// (LLEnvironment::saveToSettings, indra/newview/llenvironment.cpp). Only an
/// environment with an asset to load.
pub fn environment_applies_locally(item: &InvItem) -> bool {
    item.asset_type == 56 && !item.asset_id.is_nil()
}

/// The Export permission bit (PERM_EXPORT, an OpenSim extension).
pub const EXPORT: u32 = aurora_net::build::perm::EXPORT;

/// Where an object export is asked: the grid decides which rule applies
/// (LLGridManager::isInSecondLife, LFSimFeatureHandler::exportPolicy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportGrid {
    SecondLife,
    /// An OpenSim region; `export_supported` is its "ExportSupported"
    /// simulator feature (EXPORT_ALLOWED when true, EXPORT_DENIED else).
    OpenSim {
        export_supported: bool,
    },
}

/// Whether an inventory item lets its asset (a texture, a sculpt map) be
/// written to an exported file: FSExportPermsCheck::canExportAsset
/// (indra/newview/fsexportperms.cpp, Cinder Biscuits, LGPL 2.1). On
/// Second Life and on an OpenSim region without export, only the item's
/// creator may; on an OpenSim region with export, the item's Export bit.
/// The Legacy Viewer reads the item's owner mask there; [`agent_mask`] is
/// the same for the agent's own items and stricter for the others (their
/// everyone mask), such as the Library's.
pub fn asset_export_allowed(item: &InvItem, agent: Uuid, grid: ExportGrid) -> bool {
    match grid {
        ExportGrid::OpenSim { export_supported: true } => agent_mask(item, agent) & EXPORT != 0,
        ExportGrid::SecondLife | ExportGrid::OpenSim { export_supported: false } => !agent.is_nil() && item.creator == agent,
    }
}

/// Whether an inventory item lets its PBR material be written to an exported
/// file. No reference viewer exports an object's materials: the asset rule
/// above, and what their nearest feature asks, copying an object's material
/// to give it to another, which takes an item with copy, modify and transfer
/// rights (LLMaterialEditor::canClipboardObjectsMaterial,
/// can_use_objects_material, indra/newview/llmaterialeditor.cpp). A material
/// of ours that came back restricted, or was made from a no-transfer texture,
/// is not written.
pub fn material_export_allowed(item: &InvItem, agent: Uuid, grid: ExportGrid) -> bool {
    asset_export_allowed(item, agent, grid) && agent_mask(item, agent) & (COPY | MODIFY | TRANSFER) == COPY | MODIFY | TRANSFER
}

/// Whether an inventory item lets its texture be written as a map of a PBR
/// material: the material editor takes only textures with copy and transfer
/// rights for its maps (LLMaterialEditor::postBuild,
/// setFilterPermissionMasks, indra/newview/llmaterialeditor.cpp). Beside the
/// rule of the texture itself ([`asset_export_allowed`], or its uploader).
pub fn material_map_export_allowed(item: &InvItem, agent: Uuid) -> bool {
    agent_mask(item, agent) & (COPY | TRANSFER) == COPY | TRANSFER
}

/// Whether the agent may write one wearable's slider values to an appearance
/// XML file (the Export XML button of the shape, physics and layer editors,
/// and nothing else). The Second Life viewer's editors have no such button,
/// so it is Aurora's own rule: it asks modify rights, like the Import button
/// (LLPanelEditWearable `import_btn`, allowModifyBy,
/// indra/newview/llpaneleditwearable.cpp). A no-modify shape is often a
/// bought one; its sliders stay visible, but it is not written to a file.
/// The file never carries a texture id. The export of the whole appearance
/// (`world::appearance_xml`) asks nothing, as the reference viewers'
/// LLVOAvatar::dumpArchetypeXML (indra/newview/llvoavatar.cpp).
pub fn appearance_xml_export_allowed(item: &InvItem, agent: Uuid) -> bool {
    agent_mask(item, agent) & MODIFY != 0
}

/// [`asset_uuid_shown`] for an agent that may be a god: a god sees every
/// asset UUID (LLViewerInventoryItem::getProtectedAssetUUID,
/// isGodlikeWithoutAdminMenuFakery).
pub fn asset_uuid_shown_to(inv: &Inventory, asset: Uuid, god: bool) -> bool {
    god || asset_uuid_shown(inv, asset)
}

/// The words that name an asset picked from the inventory, such as a
/// material's map: the name of an item that holds it, else its UUID when
/// [`asset_uuid_shown_to`] allows it, else `None` (the caller says the map is
/// protected). LLMaterialEditor shows a map by its texture's name and never by
/// a UUID the agent may not see (indra/newview/llmaterialeditor.cpp).
pub fn asset_label(inv: &Inventory, asset: Uuid, god: bool) -> Option<String> {
    inv.items
        .values()
        .find(|item| item.asset_id == asset)
        .map(|item| item.name.clone())
        .or_else(|| asset_uuid_shown_to(inv, asset, god).then(|| asset.to_string()))
}

pub fn parent(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    inv.folders
        .get(&id)
        .map(|f| f.info.parent)
        .or_else(|| inv.items.get(&id).map(|it| it.parent))
}
/// `id` itself or one of its parents (LLInventoryModel::isObjectDescendentOf).
/// No set of visited ids: the rules ask this for every selected entry, often
/// several times (#1580). A chain longer than the folder count is a cycle.
pub fn under(inv: &Inventory, id: Uuid, ancestor: Uuid) -> bool {
    ancestors(inv, id).any(|a| a == ancestor)
}
/// `id`, then its parent, up to the root; ends on a cycle.
pub fn ancestors(inv: &Inventory, id: Uuid) -> impl Iterator<Item = Uuid> + '_ {
    std::iter::successors(Some(id), move |id| parent(inv, *id)).take(inv.folders.len() + 1)
}
/// The worn items and every folder holding one, at any depth: an entry is
/// (or holds) something worn when it is in this set. Built once per check of
/// a selection instead of walking each worn item for each selected entry.
pub fn worn_ancestors(inv: &Inventory, worn: &HashSet<Uuid>) -> HashSet<Uuid> {
    let mut set = HashSet::new();
    for id in worn {
        for a in ancestors(inv, *id) {
            if !set.insert(a) {
                break;
            }
        }
    }
    set
}
pub fn system(inv: &Inventory, kind: i32) -> Option<Uuid> {
    super::super::appearance::system_folder(inv, kind)
}
pub fn in_type(inv: &Inventory, id: Uuid, kind: i32) -> bool {
    system(inv, kind).is_some_and(|folder| under(inv, id, folder))
}
/// Whether `item` may get a variant in the material editor's Variants card
/// (+ and Duplicate): a material the agent owns itself, out of the Library,
/// that it may copy and modify. LLMaterialEditor::onClickSaveAs
/// (indra/newview/llmaterialeditor.cpp) only asks for Copy; Modify is asked
/// too, stricter, since a variant is made to be edited.
pub fn material_variant_source(inv: &Inventory, item: &InvItem) -> bool {
    item.asset_type == 57 && owned_by(item, inv.owner) && !library(inv, item.id) && held(inv, item) & (COPY | MODIFY) == COPY | MODIFY
}
pub fn library(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.get(&id).is_some_and(|f| f.library) || parent(inv, id).and_then(|p| inv.folders.get(&p)).is_some_and(|f| f.library)
}
/// "Restore to last position" may rez the object back: in Second Life only
/// a copy of it, since a no-copy object could be lost on the way
/// (LLItemBridge::restoreToWorld, "CantRestoreToWorldNoCopy"); OpenSim
/// keeps it in any case.
pub fn restorable(it: &aurora_net::inventory::InvItem, opensim: bool) -> bool {
    opensim || it.owner_mask & COPY != 0
}
/// The next owner's rights of an item can be changed: by an owner who may
/// transfer it, never on a calling card or a landmark
/// (LLSidepanelItemInfo::refreshFromItem: can_agent_sell with PERM_TRANSFER,
/// LLInventoryType::cannotRestrictPermissions).
pub fn next_owner_editable(it: &aurora_net::inventory::InvItem) -> bool {
    it.owner_mask & TRANSFER != 0 && !matches!(it.inv_type, 2 | 3) && !matches!(it.asset_type, 2 | 3)
}
/// Can be edited (renamed or created in): not in the Library, the current
/// outfit nor Received Items. Moving and using existing entries have their
/// own checks.
/// The locked folders do not count: they only hold themselves in place
/// (`movable`).
pub fn mutable(inv: &Inventory, id: Uuid) -> bool {
    mutable_content(inv, id, system(inv, 50))
}
fn mutable_content(inv: &Inventory, id: Uuid, inbox: Option<Uuid>) -> bool {
    if !(inv.items.contains_key(&id) || inv.folders.contains_key(&id)) || library(inv, id) {
        return false;
    }
    // one parent walk checks the current outfit and the optional inbox
    // (asked per selected entry)
    let cof = system(inv, 46);
    !ancestors(inv, id).any(|a| Some(a) == cof || Some(a) == inbox)
}
/// Can leave its folder, for another one or the Trash. Port of
/// LLInvFVBridge::isItemMovable / LLFolderBridge::isItemMovable
/// (indra/newview/llinventorybridge.cpp, originally LGPL 2.1): Received
/// contents move out (no inbox check there; the inbox itself is a system
/// folder), and a locked folder (LLFolderBridge::isProtected, #1728) stays
/// in place while its contents are ordinary entries. A listed listing and
/// its version folder stay too, like every listing folder before the SLM
/// data loads (`marketplace::Holds`).
pub fn movable(inv: &Inventory, id: Uuid, protected: &HashSet<Uuid>) -> bool {
    mutable_content(inv, id, None)
        && !protected.contains(&id)
        && !inv.listing_holds.holds(inv, id)
        && inv.folders.get(&id).is_none_or(|f| matches!(f.info.type_default, -1 | 47 | 54))
}
/// get_is_item_removable / get_is_category_removable
/// (indra/newview/llinventoryfunctions.cpp): what may leave its folder may go
/// to Trash, Received contents included; a locked folder may not, but its
/// parent may, taking it along like the Legacy Viewer (the children check,
/// get_is_category_and_children_removable, only refuses system folders).
pub fn removable(inv: &Inventory, id: Uuid, protected: &HashSet<Uuid>) -> bool {
    movable(inv, id, protected)
}
/// The viewer support folders the Legacy Viewer keeps in place at the root
/// (FIRE-28977 in LLFolderBridge::isItemMovable, llinventorybridge.cpp):
/// #RLV, which RLVa only finds there (RlvInventory::getSharedRootID),
/// #Firestorm and its Aurora counterpart #Aurora. Deleting and renaming
/// stay allowed. Unlike the Legacy Viewer, only a root child is held: one
/// misplaced elsewhere can still be moved back.
pub fn pinned(inv: &Inventory, id: Uuid) -> bool {
    inv.folders
        .get(&id)
        .is_some_and(|f| !f.library && f.info.parent == inv.root && matches!(f.info.name.as_str(), "#RLV" | "#Firestorm" | "#Aurora"))
}
/// Can move to another folder than the trash: drag, cut, Move to.
pub fn relocatable(inv: &Inventory, id: Uuid, protected: &HashSet<Uuid>) -> bool {
    movable(inv, id, protected) && !pinned(inv, id)
}
/// get_is_category_renameable (indra/newview/llinventoryfunctions.cpp): a
/// locked folder keeps its rename; Received contents do not
/// (LLItemBridge::isItemRenameable refuses the inbox).
pub fn renameable(inv: &Inventory, id: Uuid) -> bool {
    mutable(inv, id)
        && inv.folders.get(&id).map_or_else(
            || {
                inv.items
                    .get(&id)
                    .is_some_and(|it| held(inv, it) & MODIFY != 0 && !matches!(it.asset_type, 2 | 24 | 25))
            },
            |f| matches!(f.info.type_default, -1 | 47 | 54),
        )
}
/// A folder that receives a new entry, a move or a paste; a locked folder
/// does too. A folder in the Current Outfit or Received Items stays closed,
/// as do the Trash (moved to by the delete path) and My Outfits
/// (`outfit_folders::move_into`).
pub fn destination(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.contains_key(&id) && mutable(inv, id) && !in_type(inv, id, 14) && !in_type(inv, id, 48)
}
/// Where a link can be pasted: `destination` plus My Outfits and its
/// folders, whose contents are links (LLFolderBridge::pasteLinkFromClipboard,
/// indra/newview/llinventorybridge.cpp, originally LGPL 2.1).
pub fn link_destination(inv: &Inventory, id: Uuid) -> bool {
    let (cof, inbox) = (system(inv, 46), system(inv, 50));
    inv.folders.contains_key(&id)
        && !library(inv, id)
        && !ancestors(inv, id).any(|a| Some(a) == cof || Some(a) == inbox)
        && !in_type(inv, id, 14)
}
/// A folder whose pasted links follow the outfit rule: My Outfits and its
/// folders, or any outfit folder (LLFolderBridge::pasteLinkFromClipboard's
/// `move_is_into_outfit`).
fn outfit_destination(inv: &Inventory, id: Uuid) -> bool {
    in_type(inv, id, 48) || inv.folders.get(&id).is_some_and(|f| f.info.type_default == 47)
}
/// What a link pasted into an outfit may point at (can_move_to_outfit,
/// indra/newview/llinventoryfunctions.cpp; LLFolderBridge::dropToOutfit,
/// indra/newview/llinventorybridge.cpp, originally LGPL 2.1): a wearable, a
/// gesture or an object to attach, never a coalesced object nor a folder.
/// Textures and snapshots, the outfit pictures of old, are not linked
/// either, and the other types are skipped.
pub fn outfit_link_target(inv: &Inventory, original: Uuid) -> bool {
    // IT_OBJECT, IT_ATTACHMENT, IT_WEARABLE, IT_GESTURE
    inv.items
        .get(&original)
        .is_some_and(|it| matches!(it.inv_type, 6 | 17 | 18 | 20) && it.flags & crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS == 0)
}
pub fn original(inv: &Inventory, mut id: Uuid) -> Option<Uuid> {
    // Most rows are no link: answer them without the cycle guard's set
    // (it allocates, and every visible row asks, for its permissions and
    // its worn label).
    if inv.folders.contains_key(&id) || inv.items.get(&id).is_some_and(|it| !matches!(it.asset_type, 24 | 25)) {
        return Some(id);
    }
    let mut seen = HashSet::new();
    while seen.insert(id) {
        if inv.folders.contains_key(&id) {
            return Some(id);
        }
        let it = inv.items.get(&id)?;
        if !matches!(it.asset_type, 24 | 25) {
            return Some(id);
        }
        id = it.asset_id;
    }
    None
}
/// The texture an inventory entry dragged into a texture swatch carries: a
/// texture or a snapshot, through its link (LLTextureCtrl::handleDragAndDrop
/// takes DAD_TEXTURE cargo, indra/newview/lltexturectrl.cpp). Folders and
/// other assets give nothing.
pub fn texture_asset(inv: &Inventory, item: Uuid) -> Option<Uuid> {
    let id = original(inv, item)?;
    inv.items
        .get(&id)
        .filter(|item| matches!(item.asset_type, 0 | 15))
        .map(|item| item.asset_id)
}
/// The texture of the inventory entry `item` (through its link) that a light
/// of this viewer alone may project (the photo mode's studio lights): a
/// texture or a snapshot the agent may copy, read afresh each time.
///
/// The light texture of a rezzed prim has no such limit in the Second Life
/// viewer, Firestorm and Alchemy (LLPanelVolume::getState,
/// indra/newview/llpanelvolume.cpp: setImmediateFilterPermMask(PERM_NONE);
/// copy and transfer are asked for a worn prim, which others receive).
/// Stricter here: a no-copy texture would go into the prim with its item,
/// and this light has no prim to take it. A no-transfer one is fine, nothing
/// of it leaves the viewer.
pub fn light_texture(inv: &Inventory, item: Uuid) -> Option<Uuid> {
    let id = original(inv, item)?;
    let held = held(inv, inv.items.get(&id)?);
    texture_asset(inv, id).filter(|asset| held & COPY != 0 && !asset.is_nil())
}
pub fn default_folder(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    let item = original(inv, id).and_then(|id| inv.items.get(&id));
    // a snapshot goes to the Photo Album, not to Textures
    // (LLItemBridge::restoreItem: IT_SNAPSHOT → FT_SNAPSHOT_CATEGORY)
    let kind = item.map(|it| if it.inv_type == 15 { 15 } else { it.asset_type });
    kind.and_then(|kind| system(inv, kind)).or(Some(inv.root).filter(|id| !id.is_nil()))
}
/// get_is_favorite / toggle_favorite (llinventoryfunctions.cpp): links show
/// and modify their original's favorite, including links to folders.
pub fn is_favorite(inv: &Inventory, id: Uuid) -> bool {
    original(inv, id).is_some_and(|id| {
        inv.folders
            .get(&id)
            .map_or_else(|| inv.items.get(&id).is_some_and(|it| it.favorite), |f| f.info.favorite)
    })
}

pub fn toggle_favorite(inv: &Inventory, id: Uuid) -> Result<Mutation, String> {
    set_favorites(inv, &[id], !is_favorite(inv, id))
}

/// set_favorite / doToSelected (llinventoryfunctions.cpp): set every selected
/// original to the requested state; aliases must not toggle it twice.
pub fn set_favorites(inv: &Inventory, ids: &[Uuid], favorite: bool) -> Result<Mutation, String> {
    let mut change = Mutation::default();
    let mut seen = HashSet::new();
    for id in ids {
        let target = original(inv, *id).ok_or(aurora_i18n::tr!("common-item-not-found"))?;
        if target == inv.root || library(inv, target) {
            return Err(aurora_i18n::tr!("common-item-not-found").into());
        }
        // Legacy set_favorite also clears a stale flag attached to the link
        // itself when removing its original from favorites.
        if !favorite && *id != target && inv.items.get(id).is_some_and(|item| item.favorite) && seen.insert(*id) {
            let update = patch(inv, *id, aurora_net::inventory::operations::metadata_favorite(false))?;
            change.operations.extend(update.operations);
            change.refresh.extend(update.refresh);
        }
        if seen.insert(target) && is_favorite(inv, target) != favorite {
            let update = patch(inv, target, aurora_net::inventory::operations::metadata_favorite(favorite))?;
            change.operations.extend(update.operations);
            change.refresh.extend(update.refresh);
        }
    }
    change.refresh.sort();
    change.refresh.dedup();
    Ok(change)
}

pub fn patch(inv: &Inventory, id: Uuid, body: Llsd) -> Result<Mutation, String> {
    // Metadata edits can also originate in previews/imports, without the
    // inventory properties field's prevalidation.
    if body.has("name") && body["name"].to_string_value() != name(inv, id) {
        crate::text_validation::require_edit(
            crate::text_validation::Policy::PrintableNoPipe,
            &name(inv, id),
            &body["name"].to_string_value(),
        )?;
    }
    if body.has("desc") && inv.items.get(&id).is_none_or(|item| body["desc"].to_string_value() != item.desc) {
        crate::text_validation::require_edit(
            crate::text_validation::Policy::MultilineNoPipe,
            inv.items.get(&id).map_or("", |item| item.desc.as_str()),
            &body["desc"].to_string_value(),
        )?;
    }
    let old = parent(inv, id).ok_or(aurora_i18n::tr!("common-item-not-found"))?;
    let mut refresh = vec![old];
    if body.has("parent_id") {
        refresh.push(body["parent_id"].as_uuid());
    }
    Ok(Mutation {
        operations: vec![Operation::Patch {
            id,
            folder: inv.folders.contains_key(&id),
            body,
        }],
        refresh,
        ..Default::default()
    })
}
pub fn name(inv: &Inventory, id: Uuid) -> String {
    inv.items
        .get(&id)
        .map(|it| it.name.clone())
        .or_else(|| inv.folders.get(&id).map(|f| f.info.name.clone()))
        .unwrap_or_default()
}
pub fn clean_name(name: &str) -> Result<String, String> {
    // Shared with received names and RLVa paths: character prevalidation
    // belongs to the editor, not to this structural/length check.
    let name = name.trim();
    if name.is_empty() || name.chars().any(|c| c.is_control() || c == '|') {
        return Err(aurora_i18n::tr!("world-inventory-actions-enter-a-valid-name").into());
    }
    Ok(name.chars().take(63).collect())
}
pub fn create_folder(parent: Uuid, name: &str) -> Result<Mutation, String> {
    let id = Uuid::new_v4();
    Ok(Mutation {
        operations: vec![Operation::Folder {
            id,
            parent,
            // Names can come from translated defaults or object/file labels,
            // rather than an edit. Keep creation usable after prevalidation.
            name: crate::text_validation::generated_name(&clean_name(name)?, 63),
            type_default: -1,
        }],
        refresh: vec![parent, id],
        ..Default::default()
    })
}
fn push_move(inv: &Inventory, id: Uuid, to: Uuid, change: &mut Mutation) -> Result<(), String> {
    if id == to || under(inv, to, id) {
        return Err(aurora_i18n::tr!("world-inventory-actions-a-folder-cannot-be-moved-into-itself").into());
    }
    let from = parent(inv, id).ok_or(aurora_i18n::tr!("common-item-not-found"))?;
    if from == to {
        return Ok(());
    }
    change.operations.push(Operation::Patch {
        id,
        folder: inv.folders.contains_key(&id),
        body: llsd_map! { "parent_id" => to },
    });
    change.refresh.extend([from, to]);
    Ok(())
}
/// The selected entries whose folder is not selected too, in their order.
/// Each entry walks its own parents against the selection: linear in the
/// selection, where comparing every pair froze the viewer on thousands (#1580).
pub fn roots(inv: &Inventory, ids: &[Uuid]) -> Vec<Uuid> {
    let selected: HashSet<_> = ids.iter().copied().collect();
    let mut seen = HashSet::new();
    ids.iter()
        .copied()
        .filter(|id| seen.insert(*id) && !ancestors(inv, *id).skip(1).any(|p| p != *id && selected.contains(&p)))
        .collect()
}
pub fn move_selection(
    inv: &Inventory,
    ids: &[Uuid],
    to: Uuid,
    protected: &HashSet<Uuid>,
    worn: &HashSet<Uuid>,
) -> Result<Mutation, String> {
    // LLFolderBridge::dragCategoryIntoFolder permits saved outfits and their
    // groups inside My Outfits, while ordinary item drops remain forbidden.
    if in_type(inv, to, 48) {
        if !mutable(inv, to) || ids.iter().any(|id| !relocatable(inv, *id, protected)) {
            return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-protected-system-or-worn-item").into());
        }
        return super::super::outfit_folders::move_into(inv, ids, to);
    }
    if !destination(inv, to) && Some(to) != system(inv, 14) {
        if in_type(inv, to, 50) {
            return Err(aurora_i18n::tr!("received-inbox-destination-blocked").into());
        }
        return Err(aurora_i18n::tr!("world-inventory-actions-this-folder-cannot-receive-the-selection").into());
    }
    let mut change = Mutation::default();
    let to_trash = Some(to) == system(inv, 14);
    let mut holds_worn = if to_trash { worn_ancestors(inv, worn) } else { HashSet::new() };
    if to_trash && let Some(current) = super::super::appearance::base(inv) {
        // Saved outfits contain links; the worn originals' ancestry alone
        // does not protect the current outfit or its containing groups.
        holds_worn.extend(ancestors(inv, current));
    }
    for id in roots(inv, ids) {
        // the Trash is a delete, checked like Delete
        let allowed = if to_trash {
            removable(inv, id, protected)
        } else {
            relocatable(inv, id, protected)
        };
        if inv.listing_holds.active.contains(&id) {
            // TooltipOutboxDragActive (LLFolderBridge::dragCategoryIntoFolder)
            return Err(aurora_i18n::tr!("marketplace-reason-drag-active").into());
        }
        if !allowed || holds_worn.contains(&id) {
            return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-protected-system-or-worn-item").into());
        }
        push_move(inv, id, to, &mut change)?;
    }
    if let Some(root) = crate::world::marketplace::root(inv).filter(|root| under(inv, to, *root)) {
        return crate::world::marketplace::validate::drop_plan(inv, root, to, ids, worn);
    }
    Ok(change)
}
fn copy_one(inv: &Inventory, id: Uuid, to: Uuid, change: &mut Mutation, visited: &mut HashSet<Uuid>) -> Result<(), String> {
    if !visited.insert(id) {
        return Err(aurora_i18n::tr!("world-inventory-actions-cycle-in-the-selected-folders").into());
    }
    if let Some(f) = inv.folders.get(&id) {
        if f.state != FetchState::Fetched {
            return Err(aurora_i18n::tr!("world-inventory-actions-load-all-subfolders-before-copying-this-folder").into());
        }
        let new = Uuid::new_v4();
        change.operations.push(Operation::Folder {
            id: new,
            parent: to,
            name: f.info.name.clone(),
            // copy_inventory_category keeps the folder's type: a copied
            // outfit stays an outfit. No other system type is copied.
            type_default: if f.info.type_default == super::super::appearance::FT_OUTFIT {
                f.info.type_default
            } else {
                -1
            },
        });
        change.refresh.extend([to, new]);
        for child in f.children.iter().chain(&f.items) {
            copy_one(inv, *child, new, change, visited)?;
        }
    } else if let Some(it) = inv.items.get(&id) {
        if matches!(it.asset_type, 24 | 25) {
            let target = original(inv, id).ok_or(aurora_i18n::tr!("common-the-link-is-broken"))?;
            change.operations.push(Operation::Links {
                parent: to,
                links: vec![OutfitLink {
                    target,
                    name: it.name.clone(),
                    desc: it.desc.clone(),
                    folder: it.asset_type == 25,
                    inv_type: it.inv_type,
                }],
            });
        } else {
            if held(inv, it) & COPY == 0 && !library(inv, id) {
                return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-no-copy-item").into());
            }
            change.copies.push(CopyItem {
                item: id,
                owner: if library(inv, id) { inv.lib_owner } else { it.owner },
                parent: to,
                name: String::new(),
            });
        }
        change.refresh.push(to);
    } else {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    }
    Ok(())
}
/// A copy of the folder or item `id` into `to`, without the destination
/// checks of `paste`: the outfit rules (`outfit_paste`) make their own.
pub fn copy_tree(inv: &Inventory, id: Uuid, to: Uuid) -> Result<Mutation, String> {
    let mut change = Mutation {
        defer_folder_contents: true,
        ..Default::default()
    };
    copy_one(inv, id, to, &mut change, &mut HashSet::new())?;
    Ok(change)
}

/// Explicit clipboard copies can go into a loaded purchase folder. The
/// delivery root and ordinary drag destinations keep their own rules.
pub fn received_purchase_folder(inv: &Inventory, to: Uuid) -> bool {
    inv.folders
        .get(&to)
        .is_some_and(|folder| folder.info.type_default == -1 && folder.state == FetchState::Fetched)
        && mutable_content(inv, to, None)
        && in_type(inv, to, 50)
}

pub fn received_purchase_copy_allowed(inv: &Inventory, items: &[Uuid], to: Uuid) -> bool {
    received_purchase_folder(inv, to)
        && matches!(items, [id] if inv.items.get(id).is_some_and(|item| {
            !matches!(item.asset_type, 24 | 25) && held(inv, item) & COPY != 0
        }))
}

pub fn copy_into_received_purchase(inv: &Inventory, items: &[Uuid], to: Uuid) -> Result<Mutation, String> {
    if !received_purchase_copy_allowed(inv, items, to) {
        return Err(aurora_i18n::tr!("received-inbox-copy-only").into());
    }
    copy_tree(inv, items[0], to)
}

pub fn paste(
    inv: &Inventory,
    ids: &[Uuid],
    to: Uuid,
    cut: bool,
    links: bool,
    protected: &HashSet<Uuid>,
    worn: &HashSet<Uuid>,
) -> Result<Mutation, String> {
    if ids.is_empty() || !(if links { link_destination(inv, to) } else { destination(inv, to) }) {
        if !ids.is_empty() && in_type(inv, to, 50) {
            return Err(aurora_i18n::tr!("received-inbox-destination-blocked").into());
        }
        return Err(aurora_i18n::tr!("world-inventory-actions-the-clipboard-is-empty-or-the-folder-is-protected").into());
    }
    if let Some(root) = crate::world::marketplace::root(inv).filter(|root| under(inv, to, *root)) {
        if links {
            return Err(aurora_i18n::tr!("marketplace-reason-linked").into());
        }
        if cut {
            // Preserve the inventory's protection checks before the Marketplace
            // validator prepares its version and stock hierarchy.
            move_selection(inv, ids, to, protected, worn)?;
        }
        return crate::world::marketplace::validate::paste_plan(inv, root, to, ids, !cut, worn);
    }
    if cut {
        return move_selection(inv, ids, to, protected, worn);
    }
    let mut change = Mutation {
        defer_folder_contents: true,
        ..Default::default()
    };
    let outfit = links && outfit_destination(inv, to);
    // a link is not linked again (LLInvFVBridge::isClipboardPasteableAsLink,
    // as `paste_allowed`; #6028), whether pasted or dropped as a link: every
    // id of the selection, before `roots` drops a link inside a selected
    // folder
    if links
        && ids
            .iter()
            .any(|id| inv.items.get(id).is_some_and(|it| matches!(it.asset_type, 24 | 25)))
    {
        return Err(aurora_i18n::tr!("world-inventory-actions-this-item-type-cannot-be-linked").into());
    }
    for id in roots(inv, ids) {
        if id == to || under(inv, to, id) {
            return Err(aurora_i18n::tr!("world-inventory-actions-a-folder-cannot-be-copied-into-itself").into());
        }
        if links {
            let id = original(inv, id).ok_or(aurora_i18n::tr!("common-the-link-is-broken"))?;
            if library(inv, id) || in_type(inv, id, 14) {
                return Err(aurora_i18n::tr!("world-inventory-actions-copy-this-item-to-your-inventory-first").into());
            }
            // an outfit links only what can be worn; the rest of the
            // clipboard is skipped, as the Legacy Viewer does
            if outfit && !outfit_link_target(inv, id) {
                continue;
            }
            let folder = inv.folders.contains_key(&id);
            let it = inv.items.get(&id);
            if it.is_some_and(|it| matches!(it.asset_type, 2 | 49)) {
                return Err(aurora_i18n::tr!("world-inventory-actions-this-item-type-cannot-be-linked").into());
            }
            change.operations.push(Operation::Links {
                parent: to,
                links: vec![OutfitLink {
                    target: id,
                    name: name(inv, id),
                    desc: it.map(|it| it.desc.clone()).unwrap_or_default(),
                    folder,
                    inv_type: it.map_or(8, |it| it.inv_type),
                }],
            });
            change.refresh.push(to);
        } else {
            copy_one(inv, id, to, &mut change, &mut HashSet::new())?;
        }
    }
    if outfit && change.operations.is_empty() {
        return Err(aurora_i18n::tr!("world-inventory-actions-this-item-type-cannot-be-linked").into());
    }
    Ok(change)
}
/// Moves links back into `to`, the folder a paste as link made them in
/// (the history's redo). `move_selection` cannot: it keeps item drops out
/// of My Outfits, where a paste as link is allowed (`link_destination`).
pub(super) fn return_links(inv: &Inventory, ids: &[Uuid], to: Uuid, protected: &HashSet<Uuid>) -> Result<Mutation, String> {
    let market = crate::world::marketplace::root(inv).is_some_and(|root| under(inv, to, root));
    if !link_destination(inv, to) || market {
        return Err(aurora_i18n::tr!("world-inventory-actions-this-folder-cannot-receive-the-selection").into());
    }

    let outfit = outfit_destination(inv, to);
    let mut change = Mutation::default();
    for id in ids {
        let link = inv.items.get(id).is_some_and(|it| matches!(it.asset_type, 24 | 25));
        if !link || !relocatable(inv, *id, protected) {
            return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-protected-system-or-worn-item").into());
        }

        // the outfit rule of the paste (`paste`), asked again: the original
        // may have gone or changed since the undo, e.g. a no-copy item
        // given away leaves a broken link
        let wearable = original(inv, *id).is_some_and(|target| outfit_link_target(inv, target));
        if outfit && !wearable {
            return Err(aurora_i18n::tr!("world-inventory-actions-this-item-type-cannot-be-linked").into());
        }

        push_move(inv, *id, to, &mut change)?;
    }

    Ok(change)
}

/// Refuses a folder whose contents are not read: its new links could not
/// be told from what it held, so the paste would leave no undo step
/// (`undo::draft`). The reason names the folder and its state.
fn unread(inv: &Inventory, folder: Uuid) -> Result<(), String> {
    let Some(f) = inv.folders.get(&folder) else {
        return Ok(());
    };
    let name = f.info.name.clone();

    match f.state {
        FetchState::Fetched => Ok(()),
        FetchState::Failed => Err(aurora_i18n::tr!("ui-inventory-failed-2", name = name)),
        FetchState::Unknown | FetchState::Fetching => Err(aurora_i18n::tr!("status-name-loading", name = name)),
    }
}

/// The most operations one change carries: the network layer refuses more
/// (`aurora_net::inventory::operations`).
const MAX_OPERATIONS: usize = 2048;

/// Paste as link into every one of `folders`, as one change: each folder
/// gets a link to each entry of `ids`, or to its original when the entry
/// is itself a link (`paste`). One folder that refuses refuses them all,
/// with its reason, so that no folder is left without its links.
pub fn paste_links_into(
    inv: &Inventory,
    ids: &[Uuid],
    folders: &[Uuid],
    protected: &HashSet<Uuid>,
    worn: &HashSet<Uuid>,
) -> Result<Mutation, String> {
    if folders.is_empty() {
        return Err(aurora_i18n::tr!("world-inventory-actions-the-clipboard-is-empty-or-the-folder-is-protected").into());
    }

    // one link per entry and per folder: counted before the plan is built,
    // so that a huge selection (2,000 entries x 2,000 folders = 4,000,000
    // links) allocates nothing the network layer would refuse anyway
    let planned = roots(inv, ids).len().saturating_mul(folders.len());
    if planned > MAX_OPERATIONS {
        return Err(aurora_i18n::tr!("inventory-operations-the-selection-is-empty-or-too-large").into());
    }

    let mut change = Mutation {
        defer_folder_contents: true,
        ..Default::default()
    };
    for folder in folders {
        unread(inv, *folder)?;
        // an outfit skips what cannot be worn (`paste`): here that would
        // leave it short of the other folders' links
        let partial = outfit_destination(inv, *folder)
            && roots(inv, ids)
                .into_iter()
                .any(|id| original(inv, id).is_some_and(|id| !outfit_link_target(inv, id)));
        if partial {
            return Err(aurora_i18n::tr!("world-inventory-actions-this-item-type-cannot-be-linked").into());
        }
        let one = paste(inv, ids, *folder, false, true, protected, worn)?;
        change.operations.extend(one.operations);
        change.refresh.extend(one.refresh);
    }

    Ok(change)
}

/// Folder from selection: a new folder in the selection's folder, the
/// selection moved into it. Port of `new_folder_from_selected`
/// (indra/newview/llinventoryfunctions.cpp, LLInventoryAction::doToSelected):
/// the items must share a folder. A worn item is moved like any other
/// (#5001), as in Firestorm, whose `LLInvFVBridge::getClipboardEntries`
/// (indra/newview/llinventorybridge.cpp, FIRE-35996) leaves the entry enabled
/// for it. The Second Life viewer and Alchemy grey it out with "Cut" when
/// `canMenuCut` fails, which a worn item makes it do; Firestorm is followed
/// because a move keeps the item's id, so it stays worn.
pub fn group(inv: &Inventory, ids: &[Uuid], protected: &HashSet<Uuid>) -> Result<Mutation, String> {
    let ids = roots(inv, ids);
    let to = ids
        .first()
        .and_then(|id| parent(inv, *id))
        .ok_or(aurora_i18n::tr!("world-inventory-actions-empty-selection"))?;
    if !destination(inv, to) || ids.iter().any(|id| parent(inv, *id) != Some(to)) {
        return Err(aurora_i18n::tr!("world-inventory-actions-select-items-from-the-same-folder").into());
    }
    let mut change = create_folder(to, crate::text_validation::default_name("common-new-folder"))?;
    let new = match &change.operations[0] {
        Operation::Folder { id, .. } => *id,
        _ => return Err(aurora_i18n::tr!("common-folder-not-found").into()),
    };
    for id in ids {
        if !relocatable(inv, id, protected) {
            return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-protected-item").into());
        }
        push_move(inv, id, new, &mut change)?;
    }
    Ok(change)
}
pub fn ungroup(inv: &Inventory, id: Uuid, protected: &HashSet<Uuid>, worn: &HashSet<Uuid>) -> Result<Mutation, String> {
    let f = inv.folders.get(&id).ok_or(aurora_i18n::tr!("common-folder-not-found"))?;
    if f.state != FetchState::Fetched || !relocatable(inv, id, protected) {
        return Err(aurora_i18n::tr!("world-inventory-actions-load-an-unprotected-folder-before-ungrouping-it").into());
    }
    let ids: Vec<_> = f.children.iter().chain(&f.items).copied().collect();
    let mut change = move_selection(inv, &ids, f.info.parent, protected, worn)?;
    let trash = system(inv, 14).ok_or(aurora_i18n::tr!("common-trash-folder-not-found"))?;
    push_move(inv, id, trash, &mut change)?;
    Ok(change)
}

pub fn demo_mutate(inv: &mut Inventory, agent: Uuid, change: Mutation) -> Result<aurora_net::inventory::operations::Reply, String> {
    let mut created = std::collections::HashMap::new();
    // the folders made, as AIS acknowledges them in its reply
    let mut made = Vec::new();
    let mut removed = change.removed;
    for op in change.operations {
        match op {
            Operation::Folder {
                id,
                parent,
                name,
                type_default,
            } => {
                let info = aurora_net::inventory::InvFolder {
                    id,
                    parent,
                    name,
                    type_default,
                    version: 1,
                    ..Default::default()
                };
                made.push(info.clone());
                inv.folders.insert(
                    id,
                    super::Folder {
                        info,
                        children: Vec::new(),
                        items: Vec::new(),
                        state: FetchState::Fetched,
                        library: false,
                    },
                );
                created.insert(id, id);
            }
            Operation::Patch { id, folder, body } => {
                if folder {
                    let f = inv.folders.get_mut(&id).ok_or(aurora_i18n::tr!("common-folder-not-found"))?;
                    if body.has("name") {
                        f.info.name = body["name"].to_string_value();
                    }
                    if body.has("parent_id") {
                        f.info.parent = body["parent_id"].as_uuid();
                    }
                    if body.has("favorite") {
                        f.info.favorite = body["favorite"]["toggled"].as_bool();
                        f.info.favorite_known = true;
                    }
                    if body.has("thumbnail") {
                        f.info.thumbnail = body["thumbnail"]["asset_id"].as_uuid();
                        f.info.thumbnail_known = true;
                    }
                } else {
                    let it = inv.items.get_mut(&id).ok_or(aurora_i18n::tr!("common-item-not-found"))?;
                    if body.has("name") {
                        it.name = body["name"].to_string_value();
                    }
                    if body.has("parent_id") {
                        it.parent = body["parent_id"].as_uuid();
                    }
                    if body.has("favorite") {
                        it.favorite = body["favorite"]["toggled"].as_bool();
                        it.favorite_known = true;
                    }
                    if body.has("thumbnail") {
                        it.thumbnail = body["thumbnail"]["asset_id"].as_uuid();
                        it.thumbnail_known = true;
                    }
                    if body.has("flags") {
                        it.flags = body["flags"].as_u32();
                    }
                    if body.has("desc") {
                        it.desc = body["desc"].to_string_value();
                    }
                    if body.has("permissions") {
                        for (key, value) in [
                            ("next_owner_mask", &mut it.next_owner_mask),
                            ("group_mask", &mut it.group_mask),
                            ("everyone_mask", &mut it.everyone_mask),
                        ] {
                            if body["permissions"].has(key) {
                                *value = body["permissions"][key].as_u32();
                            }
                        }
                    }
                    if body.has("sale_info") {
                        it.sale_type = body["sale_info"]["sale_type"].as_u32() as u8;
                        it.sale_price = body["sale_info"]["sale_price"].as_i32();
                    }
                    if body.has("linked_id") {
                        it.asset_id = body["linked_id"].as_uuid();
                    }
                }
            }
            Operation::Links { parent, links } => {
                for l in links {
                    let id = Uuid::new_v4();
                    inv.items.insert(
                        id,
                        aurora_net::inventory::InvItem {
                            id,
                            parent,
                            name: l.name,
                            desc: l.desc,
                            asset_id: l.target,
                            asset_type: if l.folder { 25 } else { 24 },
                            inv_type: l.inv_type,
                            owner: agent,
                            ..Default::default()
                        },
                    );
                }
            }
            Operation::Delete { id, .. } => removed.push(id),
            Operation::Purge(id) => {
                if let Some(f) = inv.folders.get(&id) {
                    removed.extend(f.items.iter().chain(&f.children).copied());
                }
            }
        }
    }
    inv.remove(&removed);
    for f in inv.folders.values_mut() {
        f.children.clear();
        f.items.clear();
    }
    let parents: Vec<_> = inv.folders.values().map(|f| (f.info.id, f.info.parent)).collect();
    for (id, parent) in parents {
        if let Some(f) = inv.folders.get_mut(&parent) {
            f.children.push(id);
        }
    }
    for it in inv.items.values() {
        if let Some(f) = inv.folders.get_mut(&it.parent) {
            f.items.push(it.id);
        }
    }
    inv.sort_all();
    let contents = change
        .refresh
        .iter()
        .filter_map(|id| inv.folders.get(id))
        .map(|f| aurora_net::inventory::FolderContents {
            folder_id: f.info.id,
            owner_id: agent,
            version: f.info.version + 1,
            folders: f
                .children
                .iter()
                .filter_map(|id| inv.folders.get(id).map(|f| f.info.clone()))
                .collect(),
            items: f.items.iter().filter_map(|id| inv.items.get(id).cloned()).collect(),
        })
        .collect();
    Ok(aurora_net::inventory::operations::Reply {
        contents,
        folders: made,
        moves_queued: false,
        refresh: change.refresh,
        copies: change.copies,
        removed,
        created,
    })
}

/// LLMarketplaceData::getMerchantStatus + move_*_to_marketplacelistings:
/// only stage inventory; no listing is published by this action.
pub fn marketplace(inv: &Inventory, ids: &[Uuid], copy: bool, protected: &HashSet<Uuid>, worn: &HashSet<Uuid>) -> Result<Mutation, String> {
    fn validate(inv: &Inventory, id: Uuid, copy: bool, seen: &mut HashSet<Uuid>, depth: usize) -> Result<(), String> {
        if !seen.insert(id) || depth > 8 || seen.len() > 500 {
            return Err(aurora_i18n::tr!("world-inventory-actions-the-selection-exceeds-marketplace-limits").into());
        }
        if let Some(f) = inv.folders.get(&id) {
            if f.state != FetchState::Fetched || !matches!(f.info.type_default, -1 | 47) {
                return Err(aurora_i18n::tr!("world-inventory-actions-load-the-subfolders-and-choose-a-personal-folder").into());
            }
            for child in f.children.iter().chain(&f.items) {
                validate(inv, *child, copy, seen, depth + 1)?;
            }
        } else {
            let it = inv.items.get(&id).ok_or(aurora_i18n::tr!("common-item-not-found"))?;
            if held(inv, it) & TRANSFER == 0 || matches!(it.asset_type, 2 | 24 | 25) || (copy && held(inv, it) & COPY == 0) {
                return Err(aurora_i18n::tr!("world-inventory-actions-every-item-must-be-transferable-and-for-a-copy").into());
            }
        }
        Ok(())
    }
    if ids.is_empty() {
        return Err(aurora_i18n::tr!("world-inventory-actions-empty-selection").into());
    }
    if inv.root.is_nil() {
        return Err(aurora_i18n::tr!("world-inventory-actions-inventory-unavailable").into());
    }
    let mut change = Mutation::default();
    let root = system(inv, 53).unwrap_or_else(|| {
        let id = Uuid::new_v4();
        change.operations.push(Operation::Folder {
            id,
            parent: inv.root,
            name: aurora_i18n::tr!("common-marketplace-listings").into(),
            type_default: 53,
        });
        change.refresh.extend([inv.root, id]);
        id
    });
    let holds_worn = worn_ancestors(inv, worn);
    for id in roots(inv, ids) {
        if !mutable(inv, id)
            || (!copy && !movable(inv, id, protected))
            || in_type(inv, id, 14)
            || in_type(inv, id, 53)
            || holds_worn.contains(&id)
        {
            return Err(aurora_i18n::tr!("world-inventory-actions-a-protected-worn-trashed-or-already-listed-item-cannot").into());
        }
        let mut seen = HashSet::new();
        validate(inv, id, copy, &mut seen, 0)?;
        let listing = Uuid::new_v4();
        change.operations.push(Operation::Folder {
            id: listing,
            parent: root,
            name: name(inv, id),
            type_default: -1,
        });
        change.refresh.extend([root, listing]);
        if inv.folders.contains_key(&id) {
            if copy {
                copy_one(inv, id, listing, &mut change, &mut HashSet::new())?;
            } else {
                push_move(inv, id, listing, &mut change)?;
                for item in seen
                    .into_iter()
                    .filter_map(|id| inv.items.get(&id))
                    .filter(|it| held(inv, it) & COPY == 0)
                {
                    let stock = Uuid::new_v4();
                    change.operations.push(Operation::Folder {
                        id: stock,
                        parent: item.parent,
                        name: item.name.clone(),
                        type_default: 54,
                    });
                    change.refresh.extend([item.parent, stock]);
                    push_move(inv, item.id, stock, &mut change)?;
                }
            }
        } else {
            let version = Uuid::new_v4();
            change.operations.push(Operation::Folder {
                id: version,
                parent: listing,
                name: name(inv, id),
                type_default: -1,
            });
            change.refresh.push(version);
            let item = &inv.items[&id];
            let to = if held(inv, item) & COPY == 0 {
                let stock = Uuid::new_v4();
                change.operations.push(Operation::Folder {
                    id: stock,
                    parent: version,
                    name: item.name.clone(),
                    type_default: 54,
                });
                change.refresh.push(stock);
                stock
            } else {
                version
            };
            if copy {
                copy_one(inv, id, to, &mut change, &mut HashSet::new())?;
            } else {
                push_move(inv, id, to, &mut change)?;
            }
        }
    }
    Ok(change)
}

/// Check without allocating provisional folders on every menu frame.
pub fn paste_allowed(
    inv: &Inventory,
    ids: &[Uuid],
    to: Uuid,
    cut: bool,
    links: bool,
    protected: &HashSet<Uuid>,
    worn: &HashSet<Uuid>,
) -> bool {
    fn copyable(inv: &Inventory, id: Uuid, seen: &mut HashSet<Uuid>) -> bool {
        if !seen.insert(id) {
            return false;
        }
        if let Some(f) = inv.folders.get(&id) {
            return f.state == FetchState::Fetched && f.children.iter().chain(&f.items).all(|id| copyable(inv, *id, seen));
        }
        inv.items.get(&id).is_some_and(|it| {
            if matches!(it.asset_type, 24 | 25) {
                original(inv, id).is_some()
            } else {
                held(inv, it) & COPY != 0 || library(inv, id)
            }
        })
    }
    let holds_worn = if cut && in_type(inv, to, 14) {
        worn_ancestors(inv, worn)
    } else {
        HashSet::new()
    };
    !ids.is_empty()
        && (if links {
            link_destination(inv, to)
        } else {
            destination(inv, to)
        })
        && !(links && cut)
        && ids.iter().all(|id| {
            if *id == to || under(inv, to, *id) {
                return false;
            }
            if cut {
                relocatable(inv, *id, protected) && !holds_worn.contains(id)
            } else if links {
                // LLInvFVBridge::isClipboardPasteableAsLink
                // (indra/newview/llinventorybridge.cpp): a link's actual
                // type cannot be linked (LLAssetType::lookupCanLink), so a
                // copied link does not offer Paste as link (#6028; Aurora
                // linked its original instead)
                inv.items.get(id).is_none_or(|it| !matches!(it.asset_type, 24 | 25))
                    && original(inv, *id).is_some_and(|id| {
                    !library(inv, id) && !in_type(inv, id, 14) && inv.items.get(&id).is_none_or(|it| !matches!(it.asset_type, 2 | 49))
                })
            } else {
                copyable(inv, *id, &mut HashSet::new())
            }
        })
        // an outfit takes the links of what can be worn, the rest skipped
        && (!links
            || !outfit_destination(inv, to)
            || ids.iter().any(|id| original(inv, *id).is_some_and(|id| outfit_link_target(inv, id))))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferRefusal {
    TooManyEntries,
    Protected,
    Trash,
    Worn,
    FolderUnavailable,
    Missing,
    Link,
    NoTransfer,
    EmptyFolder,
}

impl OfferRefusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::TooManyEntries => aurora_i18n::tr!("world-inventory-actions-sharing-is-limited-to-42-items-per-folder"),
            Self::Protected => aurora_i18n::tr!("inventory-give-protected"),
            Self::Trash => aurora_i18n::tr!("inventory-give-trash"),
            Self::Worn => aurora_i18n::tr!("inventory-give-take-off-first"),
            Self::FolderUnavailable => aurora_i18n::tr!("world-inventory-actions-choose-a-fully-loaded-personal-folder"),
            Self::Missing => aurora_i18n::tr!("common-item-not-found"),
            Self::Link => aurora_i18n::tr!("inventory-give-use-original"),
            Self::NoTransfer => aurora_i18n::tr!("inventory-give-transfer-required"),
            Self::EmptyFolder => aurora_i18n::tr!("world-inventory-actions-the-folder-is-empty"),
        }
    }
}

/// LLGiveInventory::giveInventoryCategory: type/UUID tuples, bounded below
/// the simulator's UDP MTU. Refuse a partially loaded folder rather than offer
/// an incomplete selection. Copy-protected contents need UI confirmation.
pub fn offer(inv: &Inventory, id: Uuid, worn: &HashSet<Uuid>) -> Result<Vec<u8>, OfferRefusal> {
    let mut todo = vec![id];
    let mut seen = HashSet::new();
    let mut bucket = Vec::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) || seen.len() > 42 {
            return Err(OfferRefusal::TooManyEntries);
        }
        // The inbox is read-only for edits. LLGiveInventory::isInventoryGiveAcceptable
        // and LLInvFVBridge::canShare allow offering its transferable contents.
        // The folder check below still excludes the system inbox itself.
        if !mutable_content(inv, id, None) {
            return Err(if inv.items.contains_key(&id) || inv.folders.contains_key(&id) {
                OfferRefusal::Protected
            } else {
                OfferRefusal::Missing
            });
        }
        if in_type(inv, id, 14) {
            return Err(OfferRefusal::Trash);
        }
        // LLGiveInventory::isInventoryGiveAcceptable checks whether the
        // object is worn independently of its owner's transfer permission.
        if worn.contains(&id) {
            return Err(OfferRefusal::Worn);
        }
        if let Some(f) = inv.folders.get(&id) {
            if f.state != FetchState::Fetched || f.info.type_default != -1 {
                return Err(OfferRefusal::FolderUnavailable);
            }
            bucket.push(8);
            bucket.extend_from_slice(id.as_bytes());
            todo.extend(f.items.iter().chain(&f.children).copied());
        } else {
            let it = inv.items.get(&id).ok_or(OfferRefusal::Missing)?;
            if matches!(it.asset_type, 24 | 25) {
                return Err(OfferRefusal::Link);
            }
            if held(inv, it) & TRANSFER == 0 {
                return Err(OfferRefusal::NoTransfer);
            }
            bucket.push(it.asset_type as u8);
            bucket.extend_from_slice(id.as_bytes());
        }
    }
    if bucket.len() == 17 && inv.folders.contains_key(&id) {
        return Err(OfferRefusal::EmptyFolder);
    }
    Ok(bucket)
}

/// Rebuild the confirmed gift from current permissions before each send.
pub fn offer_for_residents(inv: &Inventory, id: Uuid, worn: &HashSet<Uuid>, recipient_count: usize) -> Result<Vec<u8>, String> {
    let bucket = offer(inv, id, worn).map_err(OfferRefusal::text)?;
    if recipient_count > 1 && offer_has_no_copy(inv, &bucket) {
        return Err(aurora_i18n::tr!("ui-inventory-dialogs-no-copy-one-resident").into());
    }
    Ok(bucket)
}

/// Inspect the exact offer, including copy-protected descendants of a folder.
pub fn offer_has_no_copy(inv: &Inventory, bucket: &[u8]) -> bool {
    bucket.as_chunks::<17>().0.iter().any(|tuple| {
        Uuid::from_slice(&tuple[1..])
            .ok()
            .and_then(|id| inv.items.get(&id))
            .is_some_and(|it| held(inv, it) & COPY == 0)
    })
}

/// Queue one bounded batch; descendants become eligible as their parents arrive.
pub fn request_tree(inv: &mut Inventory, root: Uuid) -> bool {
    let mut todo = vec![root];
    let mut seen = HashSet::new();
    let mut requests = Vec::new();
    let mut complete = true;
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(f) = inv.folders.get(&id) else {
            continue;
        };
        if matches!(f.info.type_default, 14 | 50) {
            continue;
        }
        if f.state != FetchState::Fetched {
            complete = false;
        }
        // Only folders never asked for: this runs every frame while a window
        // loads its tree, and a folder whose read failed would be asked
        // again each frame. Failed reads come back through the background
        // walk's retries and `Inventory::retry_failed`.
        if !inv.too_big.contains(&id) && f.state == FetchState::Unknown && requests.len() + inv.queue.len() < 16 {
            requests.push(id);
        }
        todo.extend(f.children.iter().copied());
    }
    for id in requests {
        inv.request(id);
    }
    complete
}

/// Whether an animation of the inventory may be played on our own avatar in
/// world, and its item (a link followed to its original): the Director's
/// keyframes play one when the track passes them. The Legacy Viewer's "Play
/// in world" (LLAnimationBridge::buildContextMenu, "Animation Play", and
/// LLPreviewAnim::play, indra/newview/llinventorybridge.cpp and
/// llpreviewanim.cpp) plays any animation of the agent's inventory or the
/// Library whatever its permissions: playing reads none, so no mask is read
/// here either (no copy, no modify, no transfer all play). Stricter: an item
/// the agent does not own (group-owned, or someone else's outside the
/// Library) and one in the trash are not played, and one without its asset
/// (not fetched yet) waits.
pub fn animation_playable(inv: &Inventory, id: Uuid) -> Option<&InvItem> {
    let original = original(inv, id)?;
    let item = inv.items.get(&original)?;
    let owned = !item.group_owned && (item.owner == inv.owner || item.owner.is_nil() || inv.owner.is_nil());
    let playable = item.asset_type == 20 && !item.asset_id.is_nil() && !in_type(inv, original, 14) && (owned || library(inv, original));
    playable.then_some(item)
}

#[cfg(test)]
mod label_rights_tests {
    use super::*;

    #[test]
    fn the_label_names_missing_rights_only_on_the_agents_own_items() {
        let agent = Uuid::from_u128(0xA);
        let library_owner = Uuid::from_u128(0x11B);
        let cases = [
            // (case, owner, group owned, asset type, owner mask, everyone mask, missing rights named)
            ("own, full", agent, false, 0, FULL, 0, 0),
            ("own, no copy", agent, false, 0, MODIFY | TRANSFER, 0, COPY),
            ("own, no modify", agent, false, 0, COPY | TRANSFER, 0, MODIFY),
            ("own, no transfer", agent, false, 0, COPY | MODIFY, 0, TRANSFER),
            ("own, none", agent, false, 0, 0, 0, FULL),
            ("group owned", Uuid::from_u128(0x6), true, 0, COPY, 0, 0),
            ("someone else's", Uuid::from_u128(0xB), false, 0, COPY, 0, 0),
            ("Library", library_owner, false, 0, FULL, COPY, 0),
            ("own link", agent, false, 24, 0, 0, 0),
            ("own folder link", agent, false, 25, 0, 0, 0),
            ("own calling card", agent, false, 2, 0, 0, 0),
        ];
        for (case, owner, group_owned, asset_type, owner_mask, everyone_mask, missing) in cases {
            let item = InvItem {
                asset_type,
                owner,
                group_owned,
                owner_mask,
                everyone_mask,
                ..Default::default()
            };
            assert_eq!(label_missing_rights(&item, agent), missing, "{case}");
        }
    }
}

#[cfg(test)]
mod task_operation_tests {
    use super::*;
    use aurora_net::build::TaskItem;

    #[test]
    fn task_item_rights_follow_allow_operation() {
        let agent = Uuid::from_u128(0xA);
        let other = Uuid::from_u128(0xB);
        let group = Uuid::from_u128(0x6);
        let library_owner = Uuid::from_u128(0x11B);
        let item = |owner_id: Uuid, group_owned: bool, owner_mask: u32, group_mask: u32, everyone_mask: u32| TaskItem {
            owner_id: if group_owned { Uuid::nil() } else { owner_id },
            group_id: group,
            group_owned,
            owner_mask,
            group_mask,
            everyone_mask,
            ..Default::default()
        };
        // (case, item, member, manipulate, granted, rights)
        let cases = [
            ("own, full", item(agent, false, FULL, 0, 0), false, false, false, FULL),
            (
                "own, no copy",
                item(agent, false, MODIFY | TRANSFER, 0, 0),
                false,
                false,
                false,
                MODIFY | TRANSFER,
            ),
            (
                "own, no modify",
                item(agent, false, COPY | TRANSFER, 0, 0),
                false,
                false,
                false,
                COPY | TRANSFER,
            ),
            (
                "own, no transfer",
                item(agent, false, COPY | MODIFY, 0, 0),
                false,
                false,
                false,
                COPY | MODIFY,
            ),
            ("group owned, power", item(other, true, FULL, COPY, 0), true, true, false, FULL),
            ("group owned, member", item(other, true, FULL, COPY, 0), true, false, false, COPY),
            ("group owned, not member", item(other, true, FULL, COPY, 0), false, false, false, 0),
            (
                "group owned, a friend's rights do not count",
                item(other, true, FULL, 0, 0),
                false,
                false,
                true,
                0,
            ),
            (
                "someone else's",
                item(other, false, FULL, 0, TRANSFER),
                false,
                false,
                false,
                TRANSFER,
            ),
            (
                "someone else's, group member",
                item(other, false, FULL, MODIFY, 0),
                true,
                false,
                false,
                MODIFY,
            ),
            (
                "someone else's, may modify their objects",
                item(other, false, FULL, 0, 0),
                false,
                false,
                true,
                FULL,
            ),
            (
                "someone else's, granted, no modify",
                item(other, false, COPY | TRANSFER, 0, 0),
                false,
                false,
                true,
                COPY | TRANSFER,
            ),
            ("Library", item(library_owner, false, FULL, 0, COPY), false, false, false, COPY),
            ("nobody's", item(Uuid::nil(), false, FULL, FULL, FULL), true, true, true, 0),
        ];
        for (case, item, member, manipulate, granted, rights) in cases {
            assert_eq!(task_operation_mask(&item, agent, member, manipulate, granted), rights, "{case}");
        }
    }
}

#[cfg(test)]
mod texture_asset_tests {
    use super::*;
    use crate::world::inventory::Folder;

    fn item(id: Uuid, asset_type: i32, asset_id: Uuid) -> InvItem {
        InvItem {
            id,
            asset_type,
            asset_id,
            ..Default::default()
        }
    }

    #[test]
    fn a_dragged_texture_or_snapshot_gives_its_asset() {
        let mut inv = Inventory::default();
        let texture = Uuid::from_u128(1);
        let snapshot = Uuid::from_u128(2);
        let texture_id = Uuid::from_u128(11);
        let snapshot_id = Uuid::from_u128(12);
        inv.items.insert(texture, item(texture, 0, texture_id));
        inv.items.insert(snapshot, item(snapshot, 15, snapshot_id));
        assert_eq!(texture_asset(&inv, texture), Some(texture_id));
        assert_eq!(texture_asset(&inv, snapshot), Some(snapshot_id));
    }

    #[test]
    fn links_follow_to_their_texture() {
        let mut inv = Inventory::default();
        let original = Uuid::from_u128(3);
        let link = Uuid::from_u128(4);
        let asset = Uuid::from_u128(13);
        inv.items.insert(original, item(original, 0, asset));
        inv.items.insert(link, item(link, 24, original));
        assert_eq!(texture_asset(&inv, link), Some(asset));
    }

    #[test]
    fn any_texture_or_snapshot_fits_whatever_its_owner_or_rights() {
        // Firestorm's LLTextureCtrl DND filter is PERM_NONE: the profile
        // stores sl_image_id as a reference, not a copy of the pixels, so
        // the strictest reference rule is that every item fits.
        let agent = Uuid::from_u128(0xA);
        let library = Uuid::from_u128(0xB);
        let cases = [
            ("owned, full", agent, false, FULL, 0),
            ("owned, no copy", agent, false, MODIFY | TRANSFER, 0),
            ("owned, no modify", agent, false, COPY | TRANSFER, 0),
            ("owned, no transfer", agent, false, COPY | MODIFY, 0),
            ("group-owned", agent, true, 0, 0),
            ("someone else's", Uuid::from_u128(0xC), false, 0, 0),
            ("Library", library, false, 0, FULL),
            ("none", agent, false, 0, 0),
        ];
        for (case, owner, group_owned, owner_mask, everyone_mask) in cases {
            let mut inv = Inventory::default();
            let item = Uuid::from_u128(20);
            let asset = Uuid::from_u128(21);
            inv.items.insert(
                item,
                InvItem {
                    id: item,
                    asset_id: asset,
                    asset_type: 0,
                    owner,
                    group_owned,
                    owner_mask,
                    everyone_mask,
                    ..Default::default()
                },
            );
            assert_eq!(texture_asset(&inv, item), Some(asset), "{case}");
        }
    }

    #[test]
    fn folders_and_other_assets_give_nothing() {
        let mut inv = Inventory::default();
        let folder = Uuid::from_u128(5);
        let notecard = Uuid::from_u128(6);
        inv.folders.insert(
            folder,
            Folder {
                info: Default::default(),
                children: Vec::new(),
                items: Vec::new(),
                state: super::FetchState::Unknown,
                library: false,
            },
        );
        inv.items.insert(notecard, item(notecard, 7, Uuid::from_u128(17)));
        assert_eq!(texture_asset(&inv, folder), None);
        assert_eq!(texture_asset(&inv, notecard), None);
        assert_eq!(texture_asset(&inv, Uuid::from_u128(99)), None);
    }
}

#[cfg(test)]
mod animation_play_tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::InvFolder;

    #[test]
    fn an_animation_plays_like_the_legacy_viewers_play_in_world() {
        let agent = Uuid::from_u128(0xA);
        let library_owner = Uuid::from_u128(0x11B);
        let library_folder = Uuid::from_u128(0x1F);
        let mut inv = Inventory {
            owner: agent,
            lib_owner: library_owner,
            ..Default::default()
        };
        inv.folders.insert(
            library_folder,
            Folder {
                info: InvFolder {
                    id: library_folder,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: true,
            },
        );
        let cases = [
            // (case, owner, group owned, owner mask, everyone mask, in the Library, plays)
            ("own, full", agent, false, FULL, 0, false, true),
            ("own, no copy", agent, false, MODIFY | TRANSFER, 0, false, true),
            ("own, no transfer", agent, false, MODIFY | COPY, 0, false, true),
            ("own, no modify", agent, false, COPY | TRANSFER, 0, false, true),
            ("group owned", Uuid::from_u128(0x6), true, FULL, FULL, false, false),
            ("someone else's", Uuid::from_u128(0xB), false, FULL, FULL, false, false),
            ("Library", library_owner, false, FULL, COPY, true, true),
        ];
        for (n, (case, owner, group_owned, owner_mask, everyone_mask, in_library, plays)) in cases.into_iter().enumerate() {
            let id = Uuid::from_u128(n as u128 + 100);
            inv.items.insert(
                id,
                InvItem {
                    id,
                    parent: if in_library { library_folder } else { Uuid::nil() },
                    asset_type: 20,
                    asset_id: Uuid::from_u128(n as u128 + 200),
                    owner,
                    group_owned,
                    owner_mask,
                    everyone_mask,
                    ..Default::default()
                },
            );
            assert_eq!(animation_playable(&inv, id).is_some(), plays, "{case}");
        }
        // not an animation, or its asset not known yet: nothing to play
        let other = Uuid::from_u128(300);
        let item = |asset_type, asset_id| InvItem {
            id: other,
            asset_type,
            asset_id,
            owner: agent,
            owner_mask: FULL,
            ..Default::default()
        };
        inv.items.insert(other, item(0, Uuid::from_u128(301)));
        assert!(animation_playable(&inv, other).is_none());
        inv.items.insert(other, item(20, Uuid::nil()));
        assert!(animation_playable(&inv, other).is_none());
        // a link plays its original
        let link = Uuid::from_u128(302);
        inv.items.insert(
            link,
            InvItem {
                id: link,
                asset_type: 24,
                asset_id: Uuid::from_u128(100),
                owner: agent,
                ..Default::default()
            },
        );
        assert_eq!(animation_playable(&inv, link).map(|it| it.id), Some(Uuid::from_u128(100)));
        assert!(animation_playable(&inv, Uuid::from_u128(999)).is_none(), "missing");
    }
}

#[cfg(test)]
mod environment_local_tests {
    use super::*;

    fn environment(mask: u32) -> InvItem {
        InvItem {
            asset_type: 56,
            asset_id: Uuid::from_u128(0x5E7),
            base_mask: mask | MOVE,
            owner_mask: mask | MOVE,
            ..Default::default()
        }
    }

    #[test]
    fn an_environment_applies_to_myself_whatever_its_permissions_like_the_legacy_viewer() {
        let cases = [
            ("full", COPY | MODIFY | TRANSFER),
            ("no copy", MODIFY | TRANSFER),
            ("no modify", COPY | TRANSFER),
            ("no transfer", COPY | MODIFY),
            ("copy only", COPY),
            ("modify only", MODIFY),
            ("transfer only", TRANSFER),
            ("none", 0),
        ];
        for (case, mask) in cases {
            assert!(environment_applies_locally(&environment(mask)), "{case}");
        }
    }

    #[test]
    fn an_environment_applies_to_myself_whoever_owns_it_like_the_legacy_viewer() {
        // AGENTS.md §2's owner cases: "apply_settings_local" asks nothing of
        // the owner. A Library item is its folder's matter, owned by the
        // Library's owner; the context menu's test covers the folder.
        let me = Uuid::from_u128(1);
        let group = Uuid::from_u128(2);
        let cases = [
            ("mine", me, Uuid::nil(), false),
            ("group-owned", group, group, true),
            ("someone else's", Uuid::from_u128(3), Uuid::nil(), false),
            ("the Library's", Uuid::from_u128(4), Uuid::nil(), false),
        ];
        for (case, owner, group_id, group_owned) in cases {
            for mask in [FULL, 0] {
                let item = InvItem {
                    owner,
                    group_id,
                    group_owned,
                    ..environment(mask)
                };
                assert!(environment_applies_locally(&item), "{case}, mask {mask:#x}");
            }
        }
    }

    #[test]
    fn only_an_environment_with_an_asset_applies() {
        let no_asset = InvItem {
            asset_id: Uuid::nil(),
            ..environment(FULL)
        };
        assert!(!environment_applies_locally(&no_asset));
        let texture = InvItem {
            asset_type: 0,
            ..environment(FULL)
        };
        assert!(!environment_applies_locally(&texture));
    }
}

#[cfg(test)]
mod material_variant_tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::InvFolder;

    #[test]
    fn a_variant_needs_an_own_material_the_agent_may_copy_and_modify() {
        let agent = Uuid::from_u128(0xA);
        let library_owner = Uuid::from_u128(0x11B);
        let library_folder = Uuid::from_u128(0x1F);
        let mut inv = Inventory {
            owner: agent,
            lib_owner: library_owner,
            ..Default::default()
        };
        inv.folders.insert(
            library_folder,
            Folder {
                info: InvFolder {
                    id: library_folder,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: true,
            },
        );
        let cases = [
            // (case, owner, group owned, asset type, owner mask, everyone mask, in the Library, allowed)
            ("own, full", agent, false, 57, FULL, 0, false, true),
            ("own, no transfer", agent, false, 57, COPY | MODIFY, 0, false, true),
            ("own, no copy", agent, false, 57, MODIFY | TRANSFER, 0, false, false),
            ("own, no modify", agent, false, 57, COPY | TRANSFER, 0, false, false),
            ("group owned", Uuid::from_u128(0x6), true, 57, FULL, FULL, false, false),
            ("someone else's", Uuid::from_u128(0xB), false, 57, FULL, FULL, false, false),
            ("Library", library_owner, false, 57, FULL, FULL, true, false),
            ("own texture", agent, false, 0, FULL, 0, false, false),
        ];
        for (n, (case, owner, group_owned, asset_type, owner_mask, everyone_mask, in_library, allowed)) in cases.into_iter().enumerate() {
            let item = InvItem {
                id: Uuid::from_u128(n as u128 + 100),
                parent: if in_library { library_folder } else { Uuid::nil() },
                asset_type,
                owner,
                group_owned,
                owner_mask,
                everyone_mask,
                ..Default::default()
            };
            inv.items.insert(item.id, item.clone());
            assert_eq!(material_variant_source(&inv, &item), allowed, "{case}");
        }
    }
}

#[cfg(test)]
mod object_take_transfer_tests {
    use super::*;

    #[test]
    fn ownership_and_the_current_owner_mask_decide_transfer() {
        assert_eq!(object_take_transfer(true, None), Some(true));
        assert_eq!(object_take_transfer(false, None), None);
        for owner_mask in [0, COPY, MODIFY, TRANSFER, FULL] {
            let props = aurora_net::build::ObjectProps {
                owner_mask,
                everyone_mask: FULL,
                next_owner_mask: 0,
                ..Default::default()
            };
            assert_eq!(object_take_transfer(true, Some(&props)), Some(true));
            assert_eq!(object_take_transfer(false, Some(&props)), Some(owner_mask & TRANSFER != 0));
        }
    }
}
