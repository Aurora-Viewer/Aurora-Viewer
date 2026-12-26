// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvlocks.cpp, newview/rlvlocks.h
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Temporary attachments have no inventory record. Their point and source
//! locks still apply, and detaching addresses the object in its simulator.
use super::super::{World, objects::ObjKey};
use uuid::Uuid;

impl World {
    /// RlvAttachmentLocks::hasLockedHUD / RlvActions::canViewWireframe:
    /// actual worn HUDs count, including temporary and folder-locked ones.
    pub fn rlva_has_locked_hud(&self) -> bool {
        let locks = super::inventory::FolderLocks::default();
        self.rlva.inventory_locked()
            && self
                .rlva_worn_attachment_points()
                .into_iter()
                .any(|(item, point)| self.rlva_hud_locked(&locks, item, point))
    }

    /// The worn HUDs RLVa locks (`rlva_has_locked_hud`), by the id of their
    /// root: the ones Show HUDs leaves on screen when it is turned off.
    pub fn rlva_locked_huds(&self) -> Vec<Uuid> {
        if !self.rlva.inventory_locked() {
            return Vec::new();
        }
        let locks = super::inventory::FolderLocks::default();
        self.rlva_worn_attachments()
            .filter(|&(_, item, point)| self.rlva_hud_locked(&locks, item, point))
            .map(|(root, ..)| root)
            .collect()
    }

    /// Whether attachment `item`, worn on `point`, is a HUD the user cannot
    /// take off.
    fn rlva_hud_locked(&self, locks: &super::inventory::FolderLocks, item: Uuid, point: u8) -> bool {
        self.avatar_lib.attach_points.get(&point).is_some_and(|point| point.hud)
            && (!self.rlva_attachment_remove_at(item, point, Uuid::nil()) || !self.rlva_item_folders_removable_in(locks, item, Uuid::nil()))
    }

    /// RlvAttachmentLocks::hasLockedAttachmentPoint(RLV_LOCK_REMOVE)
    /// (rlvlocks.h): a point is locked against removal (@remattach, or
    /// @detach with a point, worn or not), or a worn attachment cannot come
    /// off (its own @detach=n, a lock on its folder or on the folder of one
    /// of its links under #RLV). Advanced › Release Keys is greyed out then
    /// (LLToolsEnableReleaseKeys, llviewermenu.cpp).
    pub fn rlva_has_locked_attachment(&self) -> bool {
        if !self.rlva.inventory_locked() {
            return false;
        }
        let nil = Uuid::nil();
        if self.rlva.rules_for("remattach", nil).next().is_some()
            || self.rlva.rules_for("detach", nil).any(|(_, option)| !option.is_empty())
        {
            return true;
        }
        let locks = super::inventory::FolderLocks::default();
        self.rlva_worn_attachment_points().into_iter().any(|(item, point)| {
            !self.rlva_attachment_remove_at(item, point, nil) || !self.rlva_item_folders_removable_in(&locks, item, nil)
        })
    }

    /// Resolve only a real linkset worn by this agent, including child prims.
    pub(crate) fn rlva_own_attachment_root(&self, source: Uuid) -> Option<Uuid> {
        let mut index = self.objects.index_of_uuid(&source)?;
        for _ in 0..64 {
            let object = self.objects.get(index)?;
            let parent = self
                .objects
                .parent_of(object)
                .and_then(|index| self.objects.get(index).map(|parent| (index, parent)))?;
            if parent.1.is_avatar() {
                return (parent.1.full_id == self.agent_id && object.attachment_point() != 0).then_some(object.full_id);
            }
            index = parent.0;
        }
        None
    }

    pub(super) fn rlva_worn_attachment_points(&self) -> std::collections::HashMap<Uuid, u8> {
        self.rlva_worn_attachments().map(|(_, item, point)| (item, point)).collect()
    }

    /// The attachments our avatar wears: the root's id, the item (the root's
    /// id again for one without an inventory record) and the point.
    fn rlva_worn_attachments(&self) -> impl Iterator<Item = (Uuid, Uuid, u8)> + '_ {
        let agent = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i));
        agent
            .into_iter()
            .flat_map(|agent| self.objects.children_of(&agent.key).iter())
            .filter_map(|i| self.objects.get(*i))
            // (not the copies drawn from the cache, world/avatar_cache)
            .filter(|o| o.attachment_point() != 0 && !o.is_client_preview())
            .map(|o| {
                (
                    o.full_id,
                    o.attachment_item_id().filter(|id| !id.is_nil()).unwrap_or(o.full_id),
                    o.attachment_point(),
                )
            })
    }

    pub fn rlva_temporary_attachment(&self, item: Uuid) -> Option<ObjKey> {
        if self.inventory.items.contains_key(&item) {
            return None;
        }
        let agent = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i))?;
        self.objects
            .children_of(&agent.key)
            .iter()
            .filter_map(|i| self.objects.get(*i))
            .find(|o| {
                !o.is_client_preview()
                    && o.full_id == item
                    && o.attachment_point() != 0
                    && o.attachment_item_id().is_none_or(|id| id.is_nil() || id == item)
            })
            .map(|o| o.key)
    }

    pub(super) fn rlva_attachment_remove_at(&self, item: Uuid, point: u8, actor: Uuid) -> bool {
        !self.rlva_point_locked("remattach", point, actor)
            && !self.rlva.rules_for("detach", Uuid::nil()).any(|(source, option)| {
                if option.is_empty() {
                    self.rlva_attachment_item(source) == Some(item)
                } else {
                    super::inventory::point(option) == Some(point)
                }
            })
    }

    pub(super) fn rlva_temporary_removable(&self, item: Uuid, actor: Uuid) -> bool {
        let point = self
            .rlva_temporary_attachment(item)
            .and_then(|key| self.objects.index_of(&key))
            .and_then(|i| self.objects.get(i))
            .map(|o| o.attachment_point())
            .or_else(|| self.rlva.watchdog.known.get(&item).filter(|a| a.root == item).map(|a| a.point));
        point.is_some_and(|point| self.rlva_attachment_remove_at(item, point, actor))
    }

    pub(super) fn rlva_unloaded_attachment_removable(&self, item: Uuid, actor: Uuid) -> bool {
        // Manual recovery still honors source/point locks. Without the item
        // we cannot determine its folder locks or scripted nostrip state.
        if !actor.is_nil()
            || [
                "sharedunwear",
                "unsharedunwear",
                "detachthis",
                "detachallthis",
                "detachthis_except",
                "detachallthis_except",
            ]
            .iter()
            .any(|name| self.rlva.has(name))
        {
            return false;
        }
        self.worn_attachment(&item)
            .and_then(|i| self.objects.get(i))
            .is_some_and(|object| object.attachment_point() != 0)
            // every copy comes off with the item, as in `rlva_can_remove`
            && self
                .attachment_points_of(item)
                .all(|point| self.rlva_attachment_remove_at(item, point, actor))
    }

    /// An attachment with no inventory record yet counts too: an object worn
    /// from the ground comes back with an item the inventory has not heard
    /// of, and only its point can be judged. RlvAttachmentLockWatchdog::onAttach
    /// (rlvlocks.cpp, originally LGPL 2.1) only refuses what a recorded wear
    /// or a pending reattach refuses, so this is never looser than it.
    pub(super) fn rlva_temporary_addable(&self, item: Uuid, point: u8, _actor: Uuid) -> bool {
        let Some(worn) = self
            .rlva_temporary_attachment(item)
            .and_then(|key| self.objects.index_of(&key))
            .or_else(|| self.worn_attachment(&item))
        else {
            return false;
        };
        let point = if point == 0 {
            self.objects.get(worn).map_or(0, |o| o.attachment_point())
        } else {
            point
        };
        self.rlva_point_addable(point)
    }
}
