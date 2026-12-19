// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Take destination: the folder the objects were rezzed from, like
//! handle_take (indra/newview/llviewermenu.cpp).

use super::*;
use crate::world::inventory::{FetchState, Folder, Inventory};
use aurora_net::inventory::InvFolder;
use std::sync::Arc;

const TRASH: u128 = 3;

fn folder(inv: &mut Inventory, id: u128, parent: u128, t: i32, library: bool) {
    inv.folders.insert(
        Uuid::from_u128(id),
        Folder {
            info: InvFolder {
                id: Uuid::from_u128(id),
                parent: Uuid::from_u128(parent),
                name: format!("Folder {id}"),
                type_default: t,
                version: 1,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Unknown,
            library,
        },
    );
}

fn inventory() -> Inventory {
    let mut inv = Inventory::default();
    folder(&mut inv, 1, 0, 8, false);
    folder(&mut inv, 2, 1, -1, false); // Builds
    folder(&mut inv, TRASH, 1, 14, false);
    folder(&mut inv, 4, TRASH, -1, false); // trashed
    folder(&mut inv, 5, 1, -1, false); // Other builds
    folder(&mut inv, 6, 0, -1, true); // Library
    inv
}

fn ids(ids: &[u128]) -> Vec<Uuid> {
    ids.iter().map(|&i| Uuid::from_u128(i)).collect()
}

fn take(folders: &[u128]) -> Option<Uuid> {
    take_folder(&inventory(), ids(folders), Uuid::from_u128(TRASH))
}

#[test]
fn objects_rezzed_from_one_folder_go_back_to_it() {
    assert_eq!(take(&[2]), Some(Uuid::from_u128(2)));
    assert_eq!(take(&[2, 2, 2]), Some(Uuid::from_u128(2)));
}

#[test]
fn an_unknown_rez_folder_does_not_count() {
    // handle_take skips a nil FolderID (an object rezzed by a script, or
    // whose properties have not arrived).
    assert_eq!(take(&[0, 2, 0]), Some(Uuid::from_u128(2)));
    assert_eq!(take(&[0, 0]), None);
    assert_eq!(take(&[]), None);
}

#[test]
fn objects_from_different_folders_go_to_objects() {
    assert_eq!(take(&[2, 5]), None);
}

#[test]
fn a_missing_trashed_or_library_folder_is_not_used() {
    assert_eq!(take(&[99]), None);
    assert_eq!(take(&[TRASH]), None);
    assert_eq!(take(&[4]), None);
    assert_eq!(take(&[6]), None);
}

#[test]
fn take_uses_the_rez_folder_and_take_copy_the_objects_folder() {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
        world.apply(event);
    }
    let objects = BuildTool::folder_of_type(&world, 6);
    // Shopping, a user folder under Landmarks
    let rezzed_from = crate::demo::u(crate::demo::place::SHOPS_FOLDER);
    assert!(world.inventory.folders.contains_key(&rezzed_from));
    let idx = world.objects.index_of_uuid(&crate::demo::action_id(99614)).unwrap();
    let full_id = world.objects.get(idx).unwrap().full_id;
    let mut tool = BuildTool::default();
    assert_eq!(tool.take_destination(&world, &[idx], false), objects);
    tool.props.insert(
        full_id,
        ObjectProps {
            folder_id: rezzed_from,
            ..Default::default()
        },
    );
    assert_eq!(tool.take_destination(&world, &[idx], false), rezzed_from);
    assert_eq!(tool.take_destination(&world, &[idx], true), objects);
}

#[test]
fn the_demo_coalesces_a_take_of_several_objects_into_one_item() {
    use crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS;
    use aurora_net::NetEvent;
    use aurora_net::build::derez;
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events().into_iter().chain(crate::demo::selection_cycle_events()) {
        world.apply(event);
    }
    let key = |id| {
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(id)).unwrap();
        world.objects.get(idx).unwrap().key
    };
    let (a, b) = (key(99610), key(99614));
    assert_eq!(a.region, b.region);
    let items = |local_ids: Vec<u32>, destination| {
        let mut sim = super::demo_sim::DemoSim::default();
        let events = sim.reply(
            &world,
            &BuildCmd::DeRez {
                handle: a.region,
                local_ids,
                destination,
                destination_id: Uuid::from_u128(30),
                group_id: Uuid::nil(),
            },
        );
        events
            .into_iter()
            .find_map(|e| match e {
                NetEvent::InventoryUpdated { items, .. } => Some(items),
                _ => None,
            })
            .expect("a take answers with an inventory item")
    };
    for destination in [derez::TAKE_INTO_AGENT_INVENTORY, derez::ACQUIRE_TO_AGENT_INVENTORY] {
        let both = items(vec![a.local_id, b.local_id], destination);
        assert_eq!(both.len(), 1);
        assert_ne!(both[0].flags & OBJECT_HAS_MULTIPLE_ITEMS, 0);
        assert_eq!(both[0].parent, Uuid::from_u128(30));
        let one = items(vec![b.local_id], destination);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].flags & OBJECT_HAS_MULTIPLE_ITEMS, 0);
    }
}

fn take_fixture() -> (World, BuildTool, [ObjKey; 2]) {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events()
        .into_iter()
        .chain(crate::demo::object_menu::events(Vec3::ZERO, Vec3::X))
    {
        world.apply(event);
    }
    let region = world.main_region.unwrap();
    let keys = [crate::demo::object_menu::BELL, crate::demo::object_menu::CRATE].map(|local_id| ObjKey { region, local_id });
    let tool = BuildTool {
        selection: keys.to_vec(),
        ..Default::default()
    };
    (world, tool, keys)
}

fn derez_commands(tool: &BuildTool) -> Vec<(Vec<u32>, u8, Uuid)> {
    tool.out
        .iter()
        .filter_map(|cmd| match cmd {
            NetCommand::Build(BuildCmd::DeRez {
                local_ids,
                destination,
                destination_id,
                ..
            }) => Some((local_ids.clone(), *destination, *destination_id)),
            _ => None,
        })
        .collect()
}

#[test]
fn locked_or_non_owned_take_waits_and_copy_does_not() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for (locked, other) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut world, mut tool, keys) = take_fixture();
            let i = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(i).unwrap();
            if locked {
                o.update_flags &= !OBJECT_MOVE;
            }
            if other {
                o.update_flags &= !OBJECT_YOU_OWNER;
                o.owner_id = crate::demo::DEMO_NOVA;
            }
            let pending = tool.request_take(&mut world, false, separate);
            assert_eq!(pending.is_some(), locked || other);
            if let Some(pending) = pending {
                assert!(derez_commands(&tool).is_empty());
                assert!(pending.warning.covers(o_flags(&world, keys[0])));
                // Cancel drops the saved request, without sending anything.
                drop(pending);
                assert!(derez_commands(&tool).is_empty());
                assert!(keys.iter().all(|key| world.objects.index_of(key).is_some()));
            } else {
                assert_eq!(derez_commands(&tool).len(), if separate { 2 } else { 1 });
            }
            tool.selection = keys.to_vec();
            tool.out.clear();
            assert!(tool.request_take(&mut world, true, separate).is_none());
            let commands = derez_commands(&tool);
            assert_eq!(commands.len(), if separate { 2 } else { 1 });
            assert!(commands.iter().all(|(_, d, _)| *d == derez::ACQUIRE_TO_AGENT_INVENTORY));
        }
    }
}

fn o_flags(world: &World, key: ObjKey) -> u32 {
    world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().update_flags
}

#[test]
fn confirmed_take_keeps_original_roots_destination_and_combined_or_separate_mode() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for (locked, other) in [(true, false), (false, true), (true, true)] {
            let (mut world, mut tool, keys) = take_fixture();
            let i = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(i).unwrap();
            if locked {
                o.update_flags &= !(OBJECT_MOVE | OBJECT_COPY);
            }
            if other {
                o.update_flags &= !OBJECT_YOU_OWNER;
                o.owner_id = crate::demo::DEMO_NOVA;
            }
            world.inventory = inventory();
            let destination = Uuid::from_u128(2);
            for key in keys {
                let id = world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().full_id;
                tool.props.insert(
                    id,
                    ObjectProps {
                        folder_id: destination,
                        ..Default::default()
                    },
                );
            }
            let pending = tool.request_take(&mut world, false, separate).expect("warning required");
            assert_eq!(pending.destination, destination);
            assert!(derez_commands(&tool).is_empty());
            // Closing a menu discards its temporary selection. An unrelated
            // selection must not replace the confirmed roots.
            let unrelated = ObjKey {
                region: keys[0].region,
                local_id: crate::demo::object_menu::SPARKLES,
            };
            tool.selection = vec![unrelated];
            tool.confirm_take(&mut world, pending);
            let commands = derez_commands(&tool);
            assert_eq!(commands.len(), if separate { 2 } else { 1 });
            assert!(
                commands
                    .iter()
                    .all(|(_, d, folder)| *d == derez::TAKE_INTO_AGENT_INVENTORY && *folder == destination)
            );
            assert_eq!(
                commands.iter().flat_map(|(ids, _, _)| ids.iter().copied()).collect::<Vec<_>>(),
                keys.map(|key| key.local_id)
            );
            assert_eq!(tool.selection, vec![unrelated]);
        }
    }
}

#[test]
fn a_stale_or_newly_restricted_take_confirmation_sends_nothing() {
    use crate::ui::context::flags::*;
    for changed in 0..5 {
        let (mut world, mut tool, keys) = take_fixture();
        let i = world.objects.index_of(&keys[0]).unwrap();
        world.objects.get_mut(i).unwrap().update_flags &= !OBJECT_MOVE;
        let mut pending = tool.request_take(&mut world, false, true).expect("locked root asks");
        match changed {
            0 => world.objects.remove(&keys[0]),
            1 => pending.roots[0].1 = Uuid::nil(),
            2 => world.main_region = None,
            3 => world.objects.get_mut(i).unwrap().update_flags &= !(OBJECT_YOU_OWNER | OBJECT_TRANSFER),
            // Still takeable, but the original warning did not cover a
            // transfer from another owner.
            _ => world.objects.get_mut(i).unwrap().update_flags &= !OBJECT_YOU_OWNER,
        }
        tool.confirm_take(&mut world, pending);
        assert!(derez_commands(&tool).is_empty(), "changed={changed}");
    }
}
