// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llvovolume.cpp, newview/llvovolume.h,
//   newview/llfloaterinspect.cpp, newview/lltoolpie.cpp,
//   newview/lltoolselect.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Avatars that stand still while something they carry is being edited.
//!
//! Port of LLSelectMgr::pauseAssociatedAvatars (indra/newview/llselectmgr.cpp,
//! originally LGPL 2.1): as long as an attachment is in the selection — from
//! the right click that opens its menu, through the build floater, until the
//! selection is dropped — the avatar wearing it pauses its animations, and an
//! animated object pauses its own skeleton (an animated attachment pauses
//! both). The pause is local: nothing is sent, other viewers see the avatar
//! move as before. On release the animations resume where they stopped
//! (LLMotionController::unpauseAllMotions only clears the flag), in the
//! default Legacy timing; Aurora's optional synchronized playback keeps
//! every motion on the shared clock and catches up after any pause, these
//! included (`anim::Controller::set_paused`). HUD attachments do not pause anything
//! (LLSelectMgr::getSelectTypeForObject gives them SELECT_TYPE_HUD).
use std::collections::HashSet;

use aurora_prim::extra::EXTENDED_MESH_ANIMATED;
use uuid::Uuid;

use super::{SelectType, select_type};
use crate::world::World;
use crate::world::objects::ObjKey;

/// Skeleton owners (avatars, animated object roots) to pause for `selection`.
pub fn paused_skeletons(world: &World, selection: &[ObjKey]) -> HashSet<Uuid> {
    let mut paused = HashSet::new();
    for key in selection {
        let Some(idx) = world.objects.index_of(key) else {
            continue;
        };
        // LLViewerObject::getAvatarAncestor, for an attachment only
        if select_type(world, idx) == SelectType::Attachment
            && let Some(avatar) = avatar_ancestor(world, idx)
        {
            paused.insert(avatar);
        }
        // LLViewerObject::isAnimatedObject: the linkset root carries the flag
        let root = root(world, idx);
        if let Some(o) = world.objects.get(root)
            && o.extra.extended_mesh_flags.unwrap_or(0) & EXTENDED_MESH_ANIMATED != 0
        {
            paused.insert(o.full_id);
        }
    }
    paused
}

/// Skeletons to pause for another avatar's attachment that the open
/// right-click menu is about. Aurora does not put it in the build
/// selection, but Firestorm's right click selects it for as long as
/// the menu is open (LLToolPie::handleRightClickPick ->
/// LLToolSelect::handleObjectSelection, temp_select), so its wearer stands
/// still on our screen only, as [`paused_skeletons`] does for a selection.
/// The select filters do not apply: under temp_select,
/// LLToolSelect::handleObjectSelection turns them off and forces the
/// selection (LLSelectMgr::canSelectObject returns on mForceSelection).
pub fn menu_paused_skeletons(world: &World, attachment: Option<Uuid>) -> HashSet<Uuid> {
    let Some(idx) = attachment.and_then(|id| world.objects.index_of_uuid(&id)) else {
        return HashSet::new();
    };
    let Some(key) = world.objects.get(idx).map(|o| o.key) else {
        return HashSet::new();
    };
    paused_skeletons(world, &[key])
}

/// Skeletons to pause for the linksets an open Inspect window shows.
/// LLFloaterInspect::onOpen keeps the selection (`mObjectSelection`), so
/// LLSelectMgr::deselectUnused does not drop it when the menu closes: the
/// wearer of an inspected attachment (ours or someone's) and an inspected
/// animated object stay still until the window closes.
pub fn held_skeletons(world: &World, ids: &[Uuid]) -> HashSet<Uuid> {
    let keys: Vec<ObjKey> = ids
        .iter()
        .filter_map(|id| world.objects.index_of_uuid(id))
        .filter_map(|idx| world.objects.get(idx).map(|o| o.key))
        .collect();
    paused_skeletons(world, &keys)
}

fn avatar_ancestor(world: &World, mut idx: usize) -> Option<Uuid> {
    for _ in 0..64 {
        let o = world.objects.get(idx)?;
        let parent = world.objects.parent_of(o)?;
        let p = world.objects.get(parent)?;
        if p.is_avatar() {
            return Some(p.full_id);
        }
        idx = parent;
    }
    None
}

/// The prim right below an avatar, or the topmost one.
fn root(world: &World, mut idx: usize) -> usize {
    for _ in 0..64 {
        let Some(o) = world.objects.get(idx) else { break };
        let Some(parent) = world.objects.parent_of(o) else { break };
        if world.objects.get(parent).is_none_or(|p| p.is_avatar()) {
            break;
        }
        idx = parent;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{BuildSettings, BuildTool};

    fn world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(ev);
        }
        world
    }

    fn local(world: &World, local_id: u32) -> usize {
        world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == local_id)
            .map(|(i, _)| i)
            .expect("demo object")
    }

    #[test]
    fn our_avatar_pauses_while_one_of_its_attachments_is_selected() {
        let mut world = world();
        let child = local(&world, crate::demo::worn::CHILD);
        let s = BuildSettings::default();
        let mut tool = BuildTool::default();
        assert!(paused_skeletons(&world, &tool.selection).is_empty());
        // the right click that opens the attachment's menu selects it
        assert!(tool.select_for_menu(&mut world, &s, child));
        assert_eq!(paused_skeletons(&world, &tool.selection), HashSet::from([world.agent_id]));
        // menu closed without editing: the selection goes, and the pause with it
        tool.release_menu_selection(&world);
        assert!(paused_skeletons(&world, &tool.selection).is_empty());
    }

    #[test]
    fn the_pause_lasts_while_the_build_floater_holds_the_selection() {
        let mut world = world();
        let root = local(&world, crate::demo::worn::ROOT);
        let s = BuildSettings::default();
        let mut tool = BuildTool::default();
        tool.select_for_menu(&mut world, &s, root);
        // "Edit": the build tools take the selection over
        tool.open = true;
        tool.release_menu_selection(&world);
        assert_eq!(paused_skeletons(&world, &tool.selection), HashSet::from([world.agent_id]));
        // the floater closes and drops it
        tool.open = false;
        tool.deselect_all(&world);
        assert!(paused_skeletons(&world, &tool.selection).is_empty());
    }

    #[test]
    fn edit_linked_parts_of_a_worn_object_pause_its_wearer_too() {
        let world = world();
        let child = local(&world, crate::demo::worn::CHILD);
        let key = world.objects.get(child).unwrap().key;
        assert_eq!(paused_skeletons(&world, &[key]), HashSet::from([world.agent_id]));
    }

    #[test]
    fn world_objects_pause_nothing_but_an_animated_object_pauses_its_skeleton() {
        let mut world = world();
        let (idx, o) = world
            .objects
            .iter()
            .find(|(i, o)| !o.is_avatar() && o.parent_id == 0 && select_type(&world, *i) == SelectType::World)
            .map(|(i, o)| (i, o.key))
            .expect("a world object of the demo");
        assert!(paused_skeletons(&world, &[o]).is_empty());
        // flagged as an animated object (LLVOVolume::isAnimatedObject)
        let full_id = {
            let ob = world.objects.get_mut(idx).unwrap();
            ob.extra.extended_mesh_flags = Some(EXTENDED_MESH_ANIMATED);
            ob.full_id
        };
        assert_eq!(paused_skeletons(&world, &[o]), HashSet::from([full_id]));
    }

    #[test]
    fn a_hud_attachment_pauses_nothing() {
        let mut world = world();
        let root = local(&world, crate::demo::worn::ROOT);
        // worn on HUD point 31 (the nibbles of the attachment point swapped)
        world.objects.get_mut(root).unwrap().state = 0xF1;
        assert_eq!(select_type(&world, root), SelectType::Hud);
        let key = world.objects.get(root).unwrap().key;
        assert!(paused_skeletons(&world, &[key]).is_empty());
    }

    /// Another demo resident wearing the backpack (demo::worn::worn_by).
    fn worn_by_other(world: &mut World) -> (Uuid, Uuid) {
        let (local_id, wearer) = world
            .objects
            .iter()
            .find(|(_, o)| o.is_avatar() && o.full_id != world.agent_id)
            .map(|(_, o)| (o.key.local_id, o.full_id))
            .expect("another avatar in the demo");
        world.apply(crate::demo::worn::worn_by(local_id, wearer));
        let id = world
            .objects
            .iter()
            .find(|(_, o)| o.key.local_id == crate::demo::worn::OTHER_ROOT)
            .map(|(_, o)| o.full_id)
            .expect("the backpack worn by another avatar");
        (wearer, id)
    }

    #[test]
    fn a_menu_on_someone_elses_attachment_pauses_its_wearer_only() {
        let mut world = world();
        let (wearer, attachment) = worn_by_other(&mut world);
        assert_eq!(menu_paused_skeletons(&world, Some(attachment)), HashSet::from([wearer]));
        // menu closed, or opened on the avatar's body: nobody
        assert!(menu_paused_skeletons(&world, None).is_empty());
        // an object that is gone pauses nobody
        assert!(menu_paused_skeletons(&world, Some(Uuid::from_u128(0xDEAD))).is_empty());
    }

    #[test]
    fn someone_elses_animated_attachment_pauses_both_skeletons() {
        let mut world = world();
        let (wearer, attachment) = worn_by_other(&mut world);
        let idx = world.objects.index_of_uuid(&attachment).unwrap();
        world.objects.get_mut(idx).unwrap().extra.extended_mesh_flags = Some(EXTENDED_MESH_ANIMATED);
        assert_eq!(menu_paused_skeletons(&world, Some(attachment)), HashSet::from([wearer, attachment]));
    }

    #[test]
    fn select_filters_do_not_stop_the_menu_pause() {
        // the menu's temporary selection is forced past every filter
        // (LLToolSelect::handleObjectSelection, temp_select); the filters live
        // in BuildSettings and menu_paused_skeletons does not read them
        let mut world = world();
        let (wearer, attachment) = worn_by_other(&mut world);
        let owner = world
            .objects
            .get(world.objects.index_of_uuid(&attachment).unwrap())
            .unwrap()
            .owner_id;
        assert_ne!(owner, world.agent_id, "someone else's object, refused by Select only my objects");
        assert_eq!(menu_paused_skeletons(&world, Some(attachment)), HashSet::from([wearer]));
    }

    #[test]
    fn an_open_inspect_window_keeps_the_wearer_still() {
        // LLFloaterInspect holds the selection after the menu closes
        let mut world = world();
        let (wearer, attachment) = worn_by_other(&mut world);
        assert_eq!(held_skeletons(&world, &[attachment]), HashSet::from([wearer]));
        assert!(held_skeletons(&world, &[]).is_empty());
        // a world object of the demo pauses nobody
        let object = world
            .objects
            .iter()
            .find(|(i, o)| !o.is_avatar() && o.parent_id == 0 && select_type(&world, *i) == SelectType::World)
            .map(|(_, o)| o.full_id)
            .expect("a world object of the demo");
        assert!(held_skeletons(&world, &[object]).is_empty());
    }
}
