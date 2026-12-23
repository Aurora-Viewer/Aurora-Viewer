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
    let props = keys
        .iter()
        .map(|key| {
            let id = world.objects.get(world.objects.index_of(key).unwrap()).unwrap().full_id;
            (
                id,
                ObjectProps {
                    object_id: id,
                    owner_id: world.agent_id,
                    owner_mask: aurora_net::build::perm::UNRESTRICTED,
                    full: true,
                    ..Default::default()
                },
            )
        })
        .collect();
    let tool = BuildTool {
        selection: keys.to_vec(),
        props,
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
                tool.props.get_mut(&o.full_id).unwrap().owner_id = crate::demo::DEMO_NOVA;
            }
            let pending = tool.request_take(&mut world, false, separate, None);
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
            assert!(tool.request_take(&mut world, true, separate, None).is_none());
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
                tool.props.get_mut(&o.full_id).unwrap().owner_id = crate::demo::DEMO_NOVA;
            }
            world.inventory = inventory();
            let destination = Uuid::from_u128(2);
            for key in keys {
                let id = world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().full_id;
                tool.props.get_mut(&id).unwrap().folder_id = destination;
            }
            let pending = tool.request_take(&mut world, false, separate, None).expect("warning required");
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
fn mixed_take_confirms_only_initially_permitted_roots_in_both_modes() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for (transfer_flag, permission_gained) in [(false, false), (false, true), (true, false), (true, true)] {
            let (mut world, mut tool, keys) = take_fixture();
            let denied = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(denied).unwrap();
            o.owner_id = crate::demo::DEMO_NOVA;
            o.update_flags &= !(OBJECT_YOU_OWNER | OBJECT_TRANSFER | OBJECT_MOVE);
            o.update_flags |= OBJECT_MODIFY | OBJECT_ANY_OWNER;
            if transfer_flag {
                o.update_flags |= OBJECT_TRANSFER;
            }
            let denied_id = o.full_id;
            let props = tool.props.get_mut(&denied_id).unwrap();
            props.owner_id = crate::demo::DEMO_NOVA;
            props.owner_mask &= !aurora_net::build::perm::TRANSFER;
            // An owned root can still be taken when its owner mask has no transfer.
            let own_id = world.objects.get(world.objects.index_of(&keys[1]).unwrap()).unwrap().full_id;
            tool.props.get_mut(&own_id).unwrap().owner_mask &= !aurora_net::build::perm::TRANSFER;
            let expected_warning = crate::ui::context::TakeWarning::from_flags(keys.map(|key| o_flags(&world, key)));
            let pending = tool.request_take(&mut world, false, separate, None).expect("mixed selection asks");
            assert_eq!(Some(pending.warning), expected_warning);
            assert_eq!(pending.original_roots.len(), 2);
            assert_eq!(pending.roots.len(), 1);
            assert_eq!(pending.roots[0].0, keys[1]);
            assert!(derez_commands(&tool).is_empty());
            if permission_gained {
                world.objects.get_mut(denied).unwrap().update_flags |= OBJECT_TRANSFER;
                tool.props.get_mut(&denied_id).unwrap().owner_mask |= aurora_net::build::perm::TRANSFER;
            }
            let destination = pending.destination;
            tool.confirm_take(&mut world, pending);
            assert_eq!(
                derez_commands(&tool),
                vec![(vec![keys[1].local_id], derez::TAKE_INTO_AGENT_INVENTORY, destination)]
            );
            assert!(tool.selection.is_empty(), "the original selection is cleared");
            assert!(world.objects.index_of(&keys[0]).is_some());
        }
    }
}

#[test]
fn group_owned_take_uses_effective_owner_or_modify_and_transfer_flags() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for (rights, allowed) in [
            (OBJECT_MODIFY, false),
            (OBJECT_TRANSFER, false),
            (OBJECT_MODIFY | OBJECT_TRANSFER, true),
            (OBJECT_YOU_OWNER, true),
        ] {
            let (mut world, mut tool, keys) = take_fixture();
            let i = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(i).unwrap();
            o.owner_id = Uuid::from_u128(42);
            // A group-owned root is locked for each case; the group flag
            // alone does not grant the right to take it.
            o.update_flags = OBJECT_ANY_OWNER | OBJECT_GROUP_OWNED | rights;
            let props = tool.props.get_mut(&o.full_id).unwrap();
            props.owner_id = Uuid::nil();
            props.group_id = Uuid::from_u128(42);
            props.owner_mask = if rights & OBJECT_TRANSFER != 0 {
                aurora_net::build::perm::TRANSFER
            } else {
                0
            };
            tool.selection = vec![keys[0]];
            let pending = tool.request_take(&mut world, false, separate, None);
            assert_eq!(pending.is_some(), allowed);
            assert!(derez_commands(&tool).is_empty());
            if let Some(pending) = pending {
                let destination = pending.destination;
                tool.confirm_take(&mut world, pending);
                assert_eq!(
                    derez_commands(&tool),
                    vec![(vec![keys[0].local_id], derez::TAKE_INTO_AGENT_INVENTORY, destination)]
                );
            } else {
                assert!(!tool.status.is_empty());
                assert_eq!(tool.selection, vec![keys[0]]);
            }
        }
    }
}

#[test]
fn a_stale_or_newly_restricted_take_confirmation_sends_nothing() {
    use crate::ui::context::flags::*;
    for changed in 0..6 {
        let (mut world, mut tool, keys) = take_fixture();
        let i = world.objects.index_of(&keys[0]).unwrap();
        world.objects.get_mut(i).unwrap().update_flags &= !OBJECT_MOVE;
        world.inventory = inventory();
        let destination = Uuid::from_u128(2);
        for key in keys {
            let id = world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().full_id;
            tool.props.get_mut(&id).unwrap().folder_id = destination;
        }
        let mut pending = tool.request_take(&mut world, false, true, None).expect("locked root asks");
        match changed {
            0 => world.objects.remove(&keys[0]),
            1 => pending.roots[0].1 = Uuid::nil(),
            2 => world.main_region = None,
            3 => world.objects.get_mut(i).unwrap().update_flags &= !(OBJECT_YOU_OWNER | OBJECT_TRANSFER),
            // Still takeable, but the original warning did not cover a
            // transfer from another owner.
            4 => world.objects.get_mut(i).unwrap().update_flags &= !OBJECT_YOU_OWNER,
            _ => {
                world.inventory.folders.remove(&destination);
            }
        }
        tool.confirm_take(&mut world, pending);
        assert!(derez_commands(&tool).is_empty(), "changed={changed}");
        assert!(!tool.status.is_empty(), "changed={changed}");
    }
}

#[test]
fn confirmed_take_rechecks_owner_transfer_mask_even_if_update_flags_are_unchanged() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        let (mut world, mut tool, keys) = take_fixture();
        let i = world.objects.index_of(&keys[0]).unwrap();
        let o = world.objects.get_mut(i).unwrap();
        o.update_flags &= !OBJECT_YOU_OWNER;
        o.update_flags |= OBJECT_MODIFY | OBJECT_TRANSFER;
        o.owner_id = crate::demo::DEMO_NOVA;
        let id = o.full_id;
        tool.props.get_mut(&id).unwrap().owner_id = crate::demo::DEMO_NOVA;
        let pending = tool.request_take(&mut world, false, separate, None).expect("non-owned root asks");
        assert_eq!(pending.roots.len(), 2);
        assert!(derez_commands(&tool).is_empty());
        tool.props.get_mut(&id).unwrap().owner_mask &= !aurora_net::build::perm::TRANSFER;
        tool.confirm_take(&mut world, pending);
        assert!(derez_commands(&tool).is_empty());
        assert!(!tool.status.is_empty());
    }
}

#[test]
fn take_waits_for_pending_owner_properties_before_freezing_the_roots() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for mixed in [false, true] {
            for allowed in [false, true] {
                let (mut world, mut tool, keys) = take_fixture();
                let index = world.objects.index_of(&keys[0]).unwrap();
                let object = world.objects.get_mut(index).unwrap();
                object.owner_id = crate::demo::DEMO_NOVA;
                object.update_flags &= !OBJECT_YOU_OWNER;
                object.update_flags |= OBJECT_MODIFY | OBJECT_TRANSFER;
                let id = object.full_id;
                let mut props = tool.props.remove(&id).unwrap();
                props.owner_id = crate::demo::DEMO_NOVA;
                props.owner_mask = if allowed { aurora_net::build::perm::TRANSFER } else { 0 };
                if !mixed {
                    tool.selection = vec![keys[0]];
                }
                let mut pending = tool.request_take(&mut world, false, separate, None).expect("properties pending");
                assert!(pending.waiting_for_properties());
                assert!(pending.roots.is_empty());
                assert!(tool.out.iter().any(|c| matches!(c,
                    NetCommand::Build(BuildCmd::Select { handle, local_ids })
                        if *handle == keys[0].region && local_ids.contains(&keys[0].local_id))));
                assert!(derez_commands(&tool).is_empty());
                // The temporary menu selection can be released while waiting.
                tool.selection.clear();
                assert!(tool.advance_take(&world, &mut pending, Instant::now()));
                assert!(pending.waiting_for_properties());
                tool.on_properties(&world, vec![props], pending.property_ids());
                assert_eq!(tool.advance_take(&world, &mut pending, Instant::now()), allowed || mixed);
                assert!(derez_commands(&tool).is_empty());
                if !mixed && !allowed {
                    assert!(!tool.status.is_empty());
                    continue;
                }
                assert!(!pending.waiting_for_properties());
                let expected: Vec<_> = keys
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| if *i == 0 { allowed } else { mixed })
                    .map(|(_, k)| k.local_id)
                    .collect();
                tool.confirm_take(&mut world, pending);
                let commands = derez_commands(&tool);
                assert_eq!(commands.len(), if separate { expected.len() } else { 1 });
                assert_eq!(
                    commands.iter().flat_map(|(ids, _, _)| ids.iter().copied()).collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }
}

#[test]
fn take_resolves_the_destination_from_eligible_roots_after_properties_arrive() {
    use crate::ui::context::flags::*;
    use aurora_net::build::derez;
    for separate in [false, true] {
        // Agreed folders, conflicting folders and a denied root from a
        // different folder. Only the eligible roots decide the destination.
        for (allowed, second_folder, expected_folder) in [(true, 2, 2), (true, 5, 7), (false, 5, 2)] {
            let (mut world, mut tool, keys) = take_fixture();
            world.inventory = inventory();
            folder(&mut world.inventory, 7, 1, 6, false);
            let properties = keys.map(|key| {
                let index = world.objects.index_of(&key).unwrap();
                let object = world.objects.get_mut(index).unwrap();
                object.update_flags &= !OBJECT_YOU_OWNER;
                object.update_flags |= OBJECT_MODIFY | OBJECT_TRANSFER;
                object.owner_id = crate::demo::DEMO_NOVA;
                let mut props = tool.props.remove(&object.full_id).unwrap();
                props.owner_id = object.owner_id;
                let first = key == keys[0];
                props.owner_mask = if first || allowed { aurora_net::build::perm::TRANSFER } else { 0 };
                props.folder_id = Uuid::from_u128(if first { 2 } else { second_folder });
                props
            });
            let mut pending = tool.request_take(&mut world, false, separate, None).expect("properties pending");
            assert!(pending.waiting_for_properties());
            assert_eq!(pending.destination, Uuid::from_u128(7));
            tool.selection.clear();
            let [first, second] = properties;
            tool.on_properties(&world, vec![first], pending.property_ids());
            assert!(tool.advance_take(&world, &mut pending, Instant::now()));
            assert!(pending.waiting_for_properties());
            assert!(derez_commands(&tool).is_empty());
            tool.on_properties(&world, vec![second], pending.property_ids());
            assert!(tool.advance_take(&world, &mut pending, Instant::now()));
            assert!(!pending.waiting_for_properties());
            let destination = Uuid::from_u128(expected_folder);
            assert_eq!(pending.destination, destination);
            assert!(derez_commands(&tool).is_empty());

            // Later folder metadata must not redirect an already displayed
            // question. Its destination remains frozen until confirmation.
            for key in keys {
                let id = world.objects.get(world.objects.index_of(&key).unwrap()).unwrap().full_id;
                tool.props.get_mut(&id).unwrap().folder_id = Uuid::from_u128(5);
            }
            assert!(tool.advance_take(&world, &mut pending, Instant::now()));
            assert_eq!(pending.destination, destination);
            tool.confirm_take(&mut world, pending);
            let commands = derez_commands(&tool);
            let expected = if allowed { keys.as_slice() } else { &keys[..1] };
            assert_eq!(commands.len(), if separate { expected.len() } else { 1 });
            assert!(
                commands
                    .iter()
                    .all(|(_, d, folder)| *d == derez::TAKE_INTO_AGENT_INVENTORY && *folder == destination)
            );
            assert_eq!(
                commands.iter().flat_map(|(ids, _, _)| ids.iter().copied()).collect::<Vec<_>>(),
                expected.iter().map(|key| key.local_id).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn unresolved_take_properties_cannot_dispatch_and_expire() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for expire in [false, true] {
            let (mut world, mut tool, keys) = take_fixture();
            let i = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(i).unwrap();
            o.update_flags &= !OBJECT_YOU_OWNER;
            o.update_flags |= OBJECT_MODIFY | OBJECT_TRANSFER;
            tool.props.remove(&o.full_id);
            let mut pending = tool.request_take(&mut world, false, separate, None).expect("properties pending");
            assert!(pending.waiting_for_properties());
            if expire {
                let after_timeout = pending.waiting_since.unwrap() + Duration::from_secs(30);
                assert!(!tool.advance_take(&world, &mut pending, after_timeout));
            }
            tool.confirm_take(&mut world, pending);
            assert!(derez_commands(&tool).is_empty());
            assert!(!tool.status.is_empty());
        }
    }
}

#[test]
fn delayed_take_preserves_current_selection_policy_in_both_modes() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for restriction in 0..3 {
            let (mut world, mut tool, keys) = take_fixture();
            let denied = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(denied).unwrap();
            o.update_flags &= !(OBJECT_YOU_OWNER | OBJECT_TRANSFER);
            o.owner_id = crate::demo::DEMO_NOVA;
            let denied_id = o.full_id;
            let issuer = world.objects.get(world.objects.index_of(&keys[1]).unwrap()).unwrap().full_id;
            world.rlva_configure(true);
            let pending = tool.request_take(&mut world, false, separate, None).expect("mixed selection asks");
            assert_eq!(pending.roots.len(), 1);
            let text = match restriction {
                0 => "@interact=n".to_owned(),
                1 => {
                    world.agent.position = Vec3::splat(100.0);
                    "@fartouch:0.01=n".to_owned()
                }
                _ => format!("@editobj:{denied_id}=n"),
            };
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Controller".to_owned(),
                source_id: issuer,
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: text,
            }));
            assert!(!BuildTool::take_saved_policy(&world, &pending, Instant::now()));
            tool.confirm_take(&mut world, pending);
            assert!(derez_commands(&tool).is_empty());
            assert!(!tool.status.is_empty());
        }
    }
}

#[test]
fn pending_take_keeps_property_replies_across_cache_trimming() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        let (mut world, mut tool, keys) = take_fixture();
        let properties = keys.map(|key| {
            let i = world.objects.index_of(&key).unwrap();
            let o = world.objects.get_mut(i).unwrap();
            o.update_flags &= !OBJECT_YOU_OWNER;
            o.update_flags |= OBJECT_MODIFY | OBJECT_TRANSFER;
            o.owner_id = crate::demo::DEMO_NOVA;
            let mut props = tool.props.remove(&o.full_id).unwrap();
            props.owner_id = o.owner_id;
            props
        });
        let ids = properties.each_ref().map(|p| p.object_id);
        let mut pending = tool.request_take(&mut world, false, separate, None).expect("properties pending");
        tool.selection.clear();
        let [first, second] = properties;
        tool.on_properties(&world, vec![first], pending.property_ids());
        let unrelated = || {
            (100_000..104_100)
                .map(|id| ObjectProps {
                    object_id: Uuid::from_u128(id),
                    full: true,
                    ..Default::default()
                })
                .collect::<Vec<_>>()
        };
        tool.on_properties(&world, unrelated(), pending.property_ids());
        assert!(tool.props.contains_key(&ids[0]));
        assert!(tool.advance_take(&world, &mut pending, Instant::now()));
        assert!(pending.waiting_for_properties());
        tool.on_properties(&world, vec![second], pending.property_ids());
        assert!(tool.advance_take(&world, &mut pending, Instant::now()));
        assert!(!pending.waiting_for_properties());
        assert_eq!(pending.roots.len(), 2);
        tool.on_properties(&world, unrelated(), pending.property_ids());
        assert!(ids.iter().all(|id| tool.props.contains_key(id)));
        assert!(derez_commands(&tool).is_empty());
        tool.confirm_take(&mut world, pending);
        let commands = derez_commands(&tool);
        assert_eq!(commands.len(), if separate { 2 } else { 1 });
        assert_eq!(
            commands.iter().flat_map(|(ids, _, _)| ids.iter().copied()).collect::<Vec<_>>(),
            keys.map(|key| key.local_id)
        );
    }
}

#[test]
fn take_preserves_a_reachable_clicked_surface_until_it_changes() {
    use crate::ui::context::flags::*;
    for separate in [false, true] {
        for changed in [false, true] {
            let (mut world, mut tool, keys) = take_fixture();
            tool.selection = vec![keys[0]];
            let index = world.objects.index_of(&keys[0]).unwrap();
            let o = world.objects.get_mut(index).unwrap();
            o.update_flags &= !OBJECT_MOVE;
            o.scale = Vec3::splat(6.0);
            let issuer = o.full_id;
            let now = Instant::now();
            let (position, rotation, _) = Scene::object_transform_unshifted(&world, index, now).unwrap();
            let point = position + rotation * Vec3::X * 3.0;
            world.agent.position = point + rotation * Vec3::X * 0.5;
            world.rlva_configure(true);
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Controller".to_owned(),
                source_id: issuer,
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: Vec3::ZERO,
                message: "@fartouch=n".to_owned(),
            }));
            assert!(!world.rlva_within_fartouch(index));
            let near = TakeNearSurface::capture(&world, index, point, now).expect("near surface");
            assert_eq!(near.reachable_root(&world, now), Some(keys[0]));
            let pending = tool
                .request_take(&mut world, false, separate, Some(near))
                .expect("near surface asks");
            assert!(!pending.waiting_for_properties());
            assert!(derez_commands(&tool).is_empty());
            if changed {
                world.agent.position += rotation * Vec3::X * 10.0;
            }
            tool.confirm_take(&mut world, pending);
            assert_eq!(derez_commands(&tool).len(), if changed { 0 } else { 1 });
        }
    }
}
