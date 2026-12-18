// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloateropenobject.cpp, newview/llfloateropenobject.h,
//   newview/llinventorybridge.cpp, newview/llpanelobjectinventory.cpp,
//   llinventory/llpermissions.cpp, llinventory/llpermissions.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, locked contents)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Task-to-agent inventory transfers: LLTaskInvFVBridge::startDrag,
//! LLFolderBridge::dragItemIntoFolder and warn_move_inventory (Firestorm
//! indra/newview/llpanelobjectinventory.cpp / llinventorybridge.cpp, LGPL 2.1).

use super::BuildTool;
use crate::world::{
    World,
    inventory::{Inventory, actions},
};
use aurora_net::build::{ObjectProps, TaskItem, perm};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    Copy,
    Move { scripted: bool },
}

/// Which Firestorm rule a transfer out of an object's contents follows.
///
/// - `Item`: one row or a selection, dragged or copied out
///   (`LLTaskInvFVBridge::startDrag`, `isItemMovable`, indra/newview/
///   llpanelobjectinventory.cpp). A no-copy item never leaves a worn
///   attachment, owned or not.
/// - `Contents`: the whole contents at once, Open > Copy to inventory or the
///   drag of the root "Contents" folder (`move_inv_category_world_to_agent`,
///   indra/newview/llinventorybridge.cpp). A no-copy item moves out of an
///   object the agent owns, worn or on the ground.
///
/// A drag keeps the rule it started under, so its drop is checked the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rule {
    #[default]
    Item,
    Contents,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TransferRequest {
    pub object: Uuid,
    pub item: TaskItem,
    pub folder: Uuid,
    /// The rule the drag or menu started under (the drop is checked again).
    pub rule: Rule,
    /// The strength of the warning the user accepted (true = scripted).
    pub approved: Option<bool>,
    pub ignore_warning: bool,
}

#[cfg(test)]
#[path = "task_inventory_tests.rs"]
mod tests;

/// A stronger warning is required if the object became scripted meanwhile.
pub fn approved(accepted: Option<bool>, scripted: bool) -> bool {
    accepted == Some(true) || accepted == Some(scripted)
}

pub fn owned(world: &World, object: Uuid, props: Option<&ObjectProps>) -> bool {
    world
        .objects
        .index_of_uuid(&object)
        .and_then(|i| world.objects.get(i))
        .is_some_and(|o| {
            o.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER != 0
                || o.owner_id == world.agent_id
                || props.is_some_and(|p| p.owner_id == world.agent_id)
        })
}

/// The item rule: one item, or a selection of items.
pub fn kind(world: &World, object: Uuid, item: &TaskItem, object_owned: bool) -> Result<TransferKind, &'static str> {
    kind_under(world, object, item, object_owned, Rule::Item)
}

pub fn kind_under(world: &World, object: Uuid, item: &TaskItem, object_owned: bool, rule: Rule) -> Result<TransferKind, &'static str> {
    let idx = world
        .objects
        .index_of_uuid(&object)
        .ok_or(aurora_i18n::tr!("task-transfer-source-gone"))?;
    let o = world.objects.get(idx).ok_or(aurora_i18n::tr!("task-transfer-source-gone"))?;
    if item.is_folder || item.item_id.is_nil() || item.parent_id != object {
        return Err(aurora_i18n::tr!("task-transfer-unavailable"));
    }
    // LLTaskInvFVBridge::isItemMovable and startDrag: nothing leaves a locked
    // attachment or the restraining seat, not even as a copy.
    if world.rlva_contents_locked(idx) {
        return Err(aurora_i18n::tr!("rlva-blocked"));
    }
    // LLPermissions::allowCopyBy(agent, active group), allowTransferTo(agent).
    let mask = if !item.group_owned && item.owner_id == world.agent_id {
        item.owner_mask
    } else if !item.group_id.is_nil() && item.group_id == world.groups.active {
        item.group_mask | item.everyone_mask
    } else {
        item.everyone_mask
    };
    let copy = mask & perm::COPY != 0;
    let transfer = !item.group_owned && item.owner_id == world.agent_id || item.owner_mask & perm::TRANSFER != 0;
    let attached = world
        .objects
        .get(super::root_of(world, idx))
        .is_some_and(|root| root.parent_id != 0 && root.attachment_point() != 0);
    // Item rule, LLTaskInvFVBridge::startDrag (indra/newview/
    // llpanelobjectinventory.cpp): a no-copy item of any attachment cannot be
    // dragged out, owned or not. Whole-contents rule,
    // move_inv_category_world_to_agent (indra/newview/llinventorybridge.cpp):
    // a no-copy item moves out of an object the agent owns, worn or on the
    // ground, and someone else's worn attachment still cannot give one up.
    if !copy && attached && (rule == Rule::Item || !object_owned) {
        return Err(aurora_i18n::tr!("task-transfer-attachment-no-copy"));
    }
    if copy && transfer {
        return Ok(TransferKind::Copy);
    }
    if object_owned {
        let scripted = o.update_flags & (1 << 6) != 0;
        return Ok(TransferKind::Move { scripted });
    }
    Err(aurora_i18n::tr!("task-transfer-no-permission"))
}

pub fn destination(inv: &Inventory, folder: Uuid, item: &TaskItem) -> bool {
    if !inv.folders.contains_key(&folder) || !actions::mutable(inv, folder) {
        return false;
    }
    let mut at = folder;
    let mut seen = HashSet::new();
    while seen.insert(at) {
        let Some(f) = inv.folders.get(&at) else { return false };
        if f.library || matches!(f.info.type_default, 46..=48 | 50 | 53 | 54) {
            return false;
        }
        if f.info.type_default == 23 && !(item.asset_type == 3 || item.asset_type == 24 && item.inv_type == 3) {
            return false;
        }
        if at == inv.root {
            return true;
        }
        at = f.info.parent;
    }
    false
}

/// "Copy to inventory" of a whole object's contents into one new folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentsTransfer {
    /// The no-copy items, moved out of the object instead of copied.
    pub moved: Vec<Uuid>,
    /// The object holds scripts (MoveInventoryFromScriptedObject).
    pub scripted: bool,
}

/// "Copy to inventory" of `items` under `rule`. `Rule::Contents` is
/// move_inv_category_world_to_agent (indra/newview/llinventorybridge.cpp):
/// each item copyable and transferable, or the object ours and the no-copy
/// ones moved; one refused item refuses the whole copy. `Rule::Item` is a
/// selection of items (the selected-items menus), which follows the item rule.
pub fn contents_transfer(
    world: &World,
    object: Uuid,
    items: &[TaskItem],
    object_owned: bool,
    rule: Rule,
) -> Result<ContentsTransfer, String> {
    let items: Vec<_> = items.iter().filter(|item| !item.is_folder).collect();
    if items.is_empty() {
        return Err(aurora_i18n::tr!("contents-copy-nothing").into());
    }
    let mut transfer = ContentsTransfer {
        moved: Vec::new(),
        scripted: items.iter().any(|item| item.asset_type == 10),
    };
    for item in items {
        match kind_under(world, object, item, object_owned, rule) {
            Ok(TransferKind::Copy) => {}
            Ok(TransferKind::Move { scripted }) => {
                transfer.scripted |= scripted;
                transfer.moved.push(item.item_id);
            }
            Err(reason) => {
                return Err(aurora_i18n::tr!(
                    "contents-copy-item-refused",
                    name = item.name.as_str(),
                    reason = reason
                ));
            }
        }
    }
    Ok(transfer)
}

/// The new folder's name: the object's (LLFloaterOpenObject::moveToInventory),
/// without what an inventory name cannot hold.
pub fn contents_folder_name(object_name: &str) -> String {
    let name: String = object_name.chars().filter(|c| !c.is_control() && *c != '|').collect();
    let name = name.trim();
    if name.is_empty() {
        crate::text_validation::generated_name(crate::text_validation::default_name("common-object"), 63)
    } else {
        crate::text_validation::generated_name(name, 63)
    }
}

impl BuildTool {
    /// The item rule, for the selected-items menus and the item drags.
    pub fn task_transfer_kind(&self, world: &World, object: Uuid, item: &TaskItem) -> Result<TransferKind, &'static str> {
        self.task_transfer_kind_under(world, object, item, Rule::Item)
    }

    pub fn task_transfer_kind_under(&self, world: &World, object: Uuid, item: &TaskItem, rule: Rule) -> Result<TransferKind, &'static str> {
        let mut result = kind_under(world, object, item, owned(world, object, self.props.get(&object)), rule)?;
        if let TransferKind::Move { scripted } = &mut result {
            *scripted |= self
                .contents
                .objects
                .get(&object)
                .is_some_and(|inv| inv.items.iter().any(|item| item.asset_type == 10));
        }
        Ok(result)
    }
}

pub fn from_inventory(object: Uuid, item: &aurora_net::inventory::InvItem) -> TaskItem {
    TaskItem {
        item_id: item.id,
        parent_id: object,
        creator_id: item.creator,
        owner_id: item.owner,
        last_owner_id: item.last_owner,
        group_id: item.group_id,
        group_owned: item.group_owned,
        base_mask: item.base_mask,
        owner_mask: item.owner_mask,
        group_mask: item.group_mask,
        everyone_mask: item.everyone_mask,
        next_owner_mask: item.next_owner_mask,
        asset_id: item.asset_id,
        asset_type: item.asset_type as i8,
        inv_type: item.inv_type as i8,
        flags: item.flags,
        name: item.name.clone(),
        description: item.desc.clone(),
        creation_date: item.created_at as i32,
        sale_type: item.sale_type,
        sale_price: item.sale_price,
        ..Default::default()
    }
}
