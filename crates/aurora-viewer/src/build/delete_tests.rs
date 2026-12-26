// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/llselectmgr.cpp, newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llselectmgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, what RLVa keeps from Delete)
//   [Firestorm] newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Alchemy] newview/llselectmgr.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, what RLVa keeps from Delete)
//   [Alchemy] newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Delete key asks before it deletes what LLSelectMgr::selectDelete asks
//! about (indra/newview/llselectmgr.cpp): locked, not copyable or not ours.

use super::*;
use crate::ui::context::flags::{OBJECT_ANY_OWNER, OBJECT_COPY, OBJECT_GROUP_OWNED, OBJECT_MODIFY, OBJECT_MOVE, OBJECT_YOU_OWNER};
use std::sync::Arc;

const OURS: u32 = OBJECT_MOVE | OBJECT_COPY | OBJECT_MODIFY | OBJECT_YOU_OWNER | OBJECT_ANY_OWNER;
/// Two linksets of two prims, and a lone prim.
const A: u32 = 99610;
const A_CHILD: u32 = 99611;
const B: u32 = 99612;
const C: u32 = 99614;

/// The build tools open on `selected`, every prim ours, unlocked and
/// copyable.
fn fixture(selected: &[u32]) -> (World, BuildTool) {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
        world.apply(event);
    }
    for local_id in A..=C {
        set_flags(&mut world, local_id, OURS);
    }
    let mut tool = BuildTool::default();
    tool.open_build(Tool::Edit);
    tool.selection = selected.iter().map(|&id| key(&world, id)).collect();
    tool.out.clear();
    (world, tool)
}

fn key(world: &World, local_id: u32) -> ObjKey {
    ObjKey {
        region: world.main_region.unwrap(),
        local_id,
    }
}

fn set_flags(world: &mut World, local_id: u32, flags: u32) {
    let index = world.objects.index_of(&key(world, local_id)).unwrap();
    world.objects.get_mut(index).unwrap().update_flags = flags;
}

fn selected(tool: &BuildTool) -> Vec<u32> {
    tool.selection.iter().map(|key| key.local_id).collect()
}

/// The objects sent to the trash.
fn deleted(tool: &BuildTool) -> Vec<u32> {
    let mut all: Vec<u32> = tool
        .out
        .iter()
        .filter_map(|cmd| match cmd {
            NetCommand::Build(BuildCmd::DeRez {
                local_ids, destination, ..
            }) => {
                assert_eq!(*destination, aurora_net::build::derez::TRASH);
                Some(local_ids.clone())
            }
            _ => None,
        })
        .flatten()
        .collect();
    all.sort_unstable();
    all
}

fn rlva(world: &mut World, issuer: u32, command: &str) {
    let index = world.objects.index_of(&key(world, issuer)).unwrap();
    let source_id = world.objects.get(index).unwrap().full_id;
    assert!(world.rlva.receive(&aurora_net::ChatMessage {
        from_name: "Controller".to_owned(),
        source_id,
        owner_id: world.agent_id,
        source_type: aurora_net::ChatSourceType::Object,
        chat_type: aurora_net::ChatType::OwnerSay,
        region: None,
        position: Vec3::ZERO,
        message: command.to_owned(),
    }));
}

#[test]
fn what_is_ours_unlocked_and_copyable_goes_at_once() {
    let (mut world, mut tool) = fixture(&[A, C]);
    assert!(tool.request_delete(&mut world).is_none());
    assert_eq!(deleted(&tool), [A, C]);
    assert!(tool.selection.is_empty());
}

#[test]
fn locked_no_copy_or_others_objects_wait_for_a_yes() {
    for missing in 1..8u32 {
        let without = [OBJECT_MOVE, OBJECT_COPY, OBJECT_YOU_OWNER]
            .iter()
            .enumerate()
            .filter(|(bit, _)| missing & (1 << bit) != 0)
            .fold(0, |all, (_, flag)| all | flag);
        let (mut world, mut tool) = fixture(&[C]);
        set_flags(&mut world, C, OURS & !without);
        let pending = tool.request_delete(&mut world).expect("asks first");
        assert_eq!(
            Some(pending.warning),
            crate::ui::context::DeleteWarning::from_flags([OURS & !without]),
            "the words of the menus' Delete"
        );
        assert!(tool.out.is_empty(), "nothing is sent while it is open");
        assert_eq!(selected(&tool), [C], "a No leaves the object selected");
        assert!(tool.confirm_delete(&mut world, &pending).is_none());
        assert_eq!(deleted(&tool), [C]);
        assert!(tool.selection.is_empty());
    }
}

#[test]
fn one_locked_object_makes_a_mixed_selection_ask_once_for_all() {
    for order in [[A, B, C], [C, B, A]] {
        let (mut world, mut tool) = fixture(&order);
        set_flags(&mut world, B, OURS & !OBJECT_MOVE);
        let pending = tool.request_delete(&mut world).expect("asks first");
        assert!(tool.out.is_empty());
        assert!(tool.confirm_delete(&mut world, &pending).is_none());
        assert_eq!(deleted(&tool), [A, B, C]);
    }
}

/// LLObjectSelection::getFirstDeleteableObject: ours, modifiable or no one's.
#[test]
fn what_nobody_lets_us_delete_is_not_asked_about() {
    let theirs = OBJECT_MOVE | OBJECT_COPY | OBJECT_ANY_OWNER;
    for (flags, asks) in [
        (theirs, false),
        (theirs | OBJECT_GROUP_OWNED, false),
        (theirs | OBJECT_MODIFY, true),
        (theirs | OBJECT_GROUP_OWNED | OBJECT_MODIFY, true),
        (OBJECT_MOVE | OBJECT_COPY, true),
    ] {
        let (mut world, mut tool) = fixture(&[C]);
        set_flags(&mut world, C, flags);
        assert_eq!(tool.request_delete(&mut world).is_some(), asks, "{flags:#x}");
        assert!(tool.out.is_empty());
    }
    // one deletable object is enough, like the menus' Delete
    let (mut world, mut tool) = fixture(&[A, C]);
    set_flags(&mut world, C, theirs);
    assert!(tool.request_delete(&mut world).is_some());
}

/// LLViewerObject::permMove and the others of a child answer with its root's.
/// With Edit linked, deleting the whole linkset of a selected child is
/// Aurora's own: the reference viewers send nothing then.
#[test]
fn a_linkset_answers_with_its_root() {
    for unit in [A, A_CHILD] {
        let (mut world, mut tool) = fixture(&[unit]);
        tool.selection_linked = unit == A_CHILD;
        set_flags(&mut world, A_CHILD, OURS & !OBJECT_MOVE);
        assert!(tool.request_delete(&mut world).is_none(), "the root is not locked");
        assert_eq!(deleted(&tool), [A]);

        let (mut world, mut tool) = fixture(&[unit]);
        tool.selection_linked = unit == A_CHILD;
        set_flags(&mut world, A, OURS & !OBJECT_MOVE);
        let pending = tool.request_delete(&mut world).expect("the root is locked");
        assert!(tool.out.is_empty());
        assert!(tool.confirm_delete(&mut world, &pending).is_none());
        assert_eq!(deleted(&tool), [A]);
        assert!(tool.selection.is_empty());
    }
}

#[test]
fn a_yes_deletes_only_what_was_asked_about_and_is_still_selected() {
    let (mut world, mut tool) = fixture(&[A, B]);
    set_flags(&mut world, A, OURS & !OBJECT_MOVE);
    let pending = tool.request_delete(&mut world).expect("asks first");
    // B left the selection, C joined it
    tool.selection = vec![key(&world, A), key(&world, C)];
    assert!(tool.confirm_delete(&mut world, &pending).is_none());
    assert_eq!(deleted(&tool), [A]);
    assert_eq!(selected(&tool), [C], "what joined it stays, selected");

    // all of it replaced, or none left
    for now in [vec![key(&world, C)], Vec::new()] {
        let (mut world, mut tool) = fixture(&[A]);
        set_flags(&mut world, A, OURS & !OBJECT_MOVE);
        let pending = tool.request_delete(&mut world).expect("asks first");
        tool.selection = now.clone();
        assert!(tool.confirm_delete(&mut world, &pending).is_none());
        assert!(tool.out.is_empty());
        assert_eq!(tool.selection, now);
    }
}

#[test]
fn an_object_gone_or_replaced_under_the_same_local_id_is_left_out() {
    let (mut world, mut tool) = fixture(&[A, C]);
    set_flags(&mut world, A, OURS & !OBJECT_MOVE);
    let pending = tool.request_delete(&mut world).expect("asks first");
    let index = world.objects.index_of(&key(&world, C)).unwrap();
    world.objects.get_mut(index).unwrap().full_id = Uuid::from_u128(77);
    assert!(tool.confirm_delete(&mut world, &pending).is_none());
    assert_eq!(deleted(&tool), [A]);

    let (mut world, mut tool) = fixture(&[C]);
    set_flags(&mut world, C, OURS & !OBJECT_MOVE);
    let pending = tool.request_delete(&mut world).expect("asks first");
    let handle = world.main_region.unwrap();
    world.apply(aurora_net::NetEvent::ObjectsKilled {
        handle,
        local_ids: vec![C],
    });
    assert!(tool.confirm_delete(&mut world, &pending).is_none());
    assert!(deleted(&tool).is_empty());
}

#[test]
fn a_warning_the_question_did_not_give_is_asked_again() {
    let (mut world, mut tool) = fixture(&[C]);
    set_flags(&mut world, C, OURS & !OBJECT_MOVE);
    let first = tool.request_delete(&mut world).expect("asks first");
    set_flags(&mut world, C, OURS & !(OBJECT_MOVE | OBJECT_COPY));
    let second = tool.confirm_delete(&mut world, &first).expect("asks about no copy too");
    assert_ne!(second.warning, first.warning);
    assert!(tool.out.is_empty());
    // fewer reasons to ask than the question gave: it was answered
    set_flags(&mut world, C, OURS);
    assert!(tool.confirm_delete(&mut world, &second).is_none());
    assert_eq!(deleted(&tool), [C]);
}

/// LLSelectMgr::canDoDelete with rlvCanDeleteOrReturn (Firestorm, Alchemy).
#[test]
fn rlva_keeps_the_objects_before_and_while_the_question_is_open() {
    for locked in [false, true] {
        let flags = if locked { OURS & !OBJECT_MOVE } else { OURS };
        for command in ["@edit=n", "@rez=n"] {
            for enabled in [false, true] {
                let (mut world, mut tool) = fixture(&[C]);
                set_flags(&mut world, C, flags);
                world.rlva_configure(true);
                rlva(&mut world, A, command);
                world.rlva_configure(enabled);
                assert_eq!(tool.request_delete(&mut world).is_some(), locked && !enabled, "{command}");
                assert_eq!(deleted(&tool).is_empty(), locked || enabled, "{command}");
                assert_eq!(selected(&tool).is_empty(), !locked && !enabled, "{command}");
            }
        }
    }
    let (mut world, mut tool) = fixture(&[C]);
    set_flags(&mut world, C, OURS & !OBJECT_MOVE);
    world.rlva_configure(true);
    let pending = tool.request_delete(&mut world).expect("no restriction yet");
    rlva(&mut world, A, "@edit=n");
    assert!(tool.confirm_delete(&mut world, &pending).is_none());
    assert!(tool.out.is_empty());
    assert_eq!(selected(&tool), [C]);
}

/// The menus' question, on every prim of the linksets: a yes to it does not
/// answer for an object that got locked while it was open.
#[test]
fn the_menus_question_is_about_the_objects_as_they_are_now() {
    let (mut world, _) = fixture(&[]);
    let id = |world: &World, local| {
        world
            .objects
            .get(world.objects.index_of(&key(world, local)).unwrap())
            .unwrap()
            .full_id
    };
    let ids = [id(&world, A), id(&world, C)];
    assert!(delete_asks(&world, &ids).is_none());
    set_flags(&mut world, A_CHILD, OURS & !OBJECT_COPY);
    let asked = delete_asks(&world, &ids).expect("a no copy part");
    assert!(delete_asks(&world, &ids[1..]).is_none());
    assert!(asked.covers(delete_asks(&world, &ids).unwrap()));
    set_flags(&mut world, C, OURS & !OBJECT_MOVE);
    assert!(!asked.covers(delete_asks(&world, &ids).unwrap()), "locked meanwhile");
}

/// The world menu's Delete takes the whole selection its object is part of:
/// its question is about all of it, not the object clicked alone.
#[test]
fn the_menus_question_counts_the_whole_selection() {
    let (mut world, mut tool) = fixture(&[A, C]);
    let mut settings = BuildSettings::default();
    set_flags(&mut world, C, OURS & !OBJECT_COPY);
    let idx = |world: &World, local| world.objects.index_of(&key(world, local)).unwrap();
    let id = |world: &World, local| world.objects.get(idx(world, local)).unwrap().full_id;
    let ids = tool.action_objects(&world, &settings, id(&world, A));
    assert_eq!(ids, [id(&world, A), id(&world, C)]);
    assert!(delete_asks(&world, &ids).is_some(), "C is no copy");
    // outside the selection, or with "Edit linked" changed since: alone
    assert_eq!(tool.action_objects(&world, &settings, id(&world, B)), [id(&world, B)]);
    settings.edit_linked = true;
    assert_eq!(tool.action_objects(&world, &settings, id(&world, A)), [id(&world, A)]);
    settings.edit_linked = false;
    // and that is what the action takes
    let a = idx(&world, A);
    assert!(tool.select_for_action(&mut world, &settings, a));
    assert_eq!(selected(&tool), [A, C]);
}

/// The number of an object that went is another's: that one is not returned.
#[test]
fn a_return_takes_the_objects_asked_about_not_their_numbers() {
    let (mut world, _) = fixture(&[]);
    let region = world.main_region.unwrap();
    let index = |world: &World, local| world.objects.index_of(&key(world, local)).unwrap();
    let ids: Vec<Uuid> = [A, C, A_CHILD]
        .iter()
        .map(|&local| world.objects.get(index(&world, local)).unwrap().full_id)
        .collect();
    assert_eq!(
        still_returnable(&world, region, &ids),
        [A, C],
        "a linked part is not returned alone"
    );
    assert!(still_returnable(&world, region + 256, &ids).is_empty());
    world.apply(aurora_net::NetEvent::ObjectsKilled {
        handle: region,
        local_ids: vec![C],
    });
    let mut other = selection_tests::cycle_update(C);
    other.full_id = Uuid::from_u128(0x7181);
    world.apply(aurora_net::NetEvent::ObjectUpdates {
        handle: region,
        objects: vec![other],
    });
    assert_eq!(
        still_returnable(&world, region, &[Uuid::from_u128(0x7181)]),
        [C],
        "the new holder of the number"
    );
    assert_eq!(still_returnable(&world, region, &ids), [A]);
}

#[test]
fn nothing_selected_or_something_worn_neither_asks_nor_deletes() {
    let (mut world, mut tool) = fixture(&[]);
    assert!(tool.request_delete(&mut world).is_none());
    assert!(tool.out.is_empty());

    for event in crate::demo::hud::events() {
        world.apply(event);
    }
    let hud = key(&world, crate::demo::hud::FIRST);
    let index = world.objects.index_of(&hud).unwrap();
    world.objects.get_mut(index).unwrap().update_flags = OURS & !OBJECT_MOVE;
    tool.selection = vec![hud];
    assert!(tool.attachment_selected(&world));
    assert!(tool.request_delete(&mut world).is_none());
    assert!(tool.out.is_empty());
    assert_eq!(tool.selection, [hud]);
}

/// The reference viewers' selection keeps the LLViewerObject, whatever region
/// it is in when the yes comes.
#[test]
fn an_object_that_crossed_into_another_region_is_still_the_one_asked_about() {
    let (mut world, mut tool) = fixture(&[C]);
    let locked = OURS & !OBJECT_MOVE;
    set_flags(&mut world, C, locked);
    let pending = tool.request_delete(&mut world).expect("asks first");
    let mut update = selection_tests::cycle_update(C);
    update.update_flags = locked;
    let new = selection_tests::cross_east(&mut world, update, 7614);
    let rekeys = world.take_rekeyed();
    tool.follow_rekeyed(&world, &rekeys);
    assert_eq!(tool.selection, [new]);
    assert!(tool.confirm_delete(&mut world, &pending).is_none());
    assert_eq!(deleted(&tool), [new.local_id]);
    assert!(tool.selection.is_empty());
}
