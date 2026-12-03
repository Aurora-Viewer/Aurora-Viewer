// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpaneleditwearable.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::world::appearance::{self, Action};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

pub(crate) fn fixture(kind: u8) -> (World, State, Uuid) {
    static LIBRARY: OnceLock<Arc<crate::scene::avatar::AvatarLibrary>> = OnceLock::new();
    let library = LIBRARY
        .get_or_init(|| Arc::new(crate::scene::avatar::AvatarLibrary::load()))
        .clone();
    let mut world = World::new(library);
    world.agent_id = Uuid::from_u128(42);
    world.inventory.root = Uuid::from_u128(43);
    appearance::seed_demo(&mut world.inventory, world.agent_id);
    let id = Uuid::from_u128(9000 + u128::from(kind));
    let item = InvItem {
        id,
        parent: appearance::system_folder(&world.inventory, if kind < 4 { 13 } else { 5 }).unwrap_or(world.inventory.root),
        asset_id: Uuid::from_u128(10000 + u128::from(kind)),
        owner: world.agent_id,
        creator: world.agent_id,
        owner_mask: 0x7fff_ffff,
        base_mask: 0x7fff_ffff,
        next_owner_mask: 0x7fff_ffff,
        asset_type: if kind < 4 { 13 } else { 5 },
        inv_type: 18,
        flags: u32::from(kind),
        name: format!("Wearable {kind}"),
        ..Default::default()
    };
    world.inventory.add_items(vec![item]);
    let (change, _) = appearance::plan(
        &world.inventory,
        Action::WearItem {
            item: id,
            replace: false,
            point: 0,
        },
        &HashMap::new(),
    )
    .expect("wear plan");
    appearance::demo_mutate(&mut world.inventory, world.agent_id, &change).expect("wear");
    let mut state = State::default();
    assert!(state.open_item(&mut world, id).is_some());
    let item = &world.inventory.items[&id];
    let asset = item.asset_id;
    let data = crate::world::inventory::wearable::create(kind, &item.name, world.agent_id);
    assert!(state.loaded(&mut world, id, asset, &data));
    assert!(state.draft.is_some());
    (world, state, id)
}

#[test]
fn every_remaining_wearable_loads_and_saves_its_real_kind_and_texture_slots() {
    for kind in (1..=14).chain(std::iter::once(16)) {
        let (world, mut state, id) = fixture(kind);
        let NetCommand::SaveWearable { item, data, copy_name, .. } = state.save(&world, None).expect("save") else {
            panic!("wearable save")
        };
        let saved = Wearable::parse(&data).expect("saved wearable");
        assert_eq!(saved.kind, kind);
        assert_eq!(item.id, id);
        assert!(copy_name.is_none());
        assert!(slots(kind).iter().all(|slot| saved.textures.contains_key(slot)));
    }
}

#[test]
fn texture_edits_are_dirty_preserve_other_slots_and_require_an_inventory_texture() {
    let (mut world, mut state, id) = fixture(14);
    let original = state.draft.as_ref().expect("draft").original.textures.clone();
    let asset = Uuid::from_u128(50000);
    assert!(!state.set_texture(&world, 26, asset), "an id with no inventory texture");
    assert_eq!(state.message, aurora_i18n::tr!("wearable-texture-inventory"));
    let mut notecard = world.inventory.items[&id].clone();
    notecard.id = Uuid::from_u128(50002);
    notecard.asset_id = asset;
    notecard.asset_type = 7;
    notecard.inv_type = 7;
    world.inventory.add_items(vec![notecard]);
    assert!(!state.set_texture(&world, 26, asset), "an item that is not a texture");
    let mut texture = world.inventory.items[&id].clone();
    texture.id = Uuid::from_u128(50001);
    texture.asset_id = asset;
    texture.asset_type = 0;
    texture.inv_type = 0;
    texture.owner_mask = crate::world::inventory::actions::COPY;
    world.inventory.add_items(vec![texture]);
    assert!(state.set_texture(&world, 26, asset), "no-transfer texture on transferable clothing");
    assert!(!state.set_texture(&world, 99, asset), "unrelated slots stay untouched");
    assert!(state.draft.as_ref().expect("draft").dirty());
    let NetCommand::SaveWearable { data, .. } = state.save(&world, None).expect("save") else {
        panic!("save")
    };
    let saved = Wearable::parse(&data).expect("saved");
    assert_eq!(saved.textures[&26], asset);
    assert_eq!(saved.textures[&27], original[&27]);
    assert_eq!(saved.textures[&28], original[&28]);
}

/// init_texture_ctrl (indra/newview/llpaneleditwearable.cpp) filters the
/// wearable swatches with PERM_NONE: every inventory texture the agent has
/// fits, whatever its rights, on transferable and no-transfer clothing alike.
#[test]
fn every_inventory_texture_fits_whatever_its_rights() {
    use crate::world::inventory::actions::{COPY, FULL, MODIFY, TRANSFER};
    let (agent, other, library) = (Uuid::from_u128(42), Uuid::from_u128(77), Uuid::from_u128(78));
    let cases: [(&str, Uuid, bool, u32, u32); 8] = [
        ("the owner's", agent, false, COPY | MODIFY, 0),
        ("group-owned", other, true, FULL, COPY),
        ("someone else's", other, false, FULL, 0),
        ("a Library item", library, false, FULL, COPY | TRANSFER),
        ("no copy", agent, false, MODIFY | TRANSFER, 0),
        ("no transfer", agent, false, COPY | MODIFY, 0),
        ("no modify", agent, false, COPY | TRANSFER, 0),
        ("full permissions", agent, false, FULL, 0),
    ];
    for transferable in [true, false] {
        for (n, (label, owner, group_owned, owner_mask, everyone_mask)) in cases.into_iter().enumerate() {
            let (mut world, mut state, id) = fixture(16);
            if !transferable {
                let layer = world.inventory.items.get_mut(&id).expect("layer");
                layer.base_mask &= !TRANSFER;
                layer.owner_mask &= !TRANSFER;
                state.draft.as_mut().expect("draft").item.base_mask &= !TRANSFER;
            }
            let asset = Uuid::from_u128(51000 + n as u128);
            let mut texture = world.inventory.items[&id].clone();
            texture.id = Uuid::from_u128(52000 + n as u128);
            texture.asset_id = asset;
            texture.asset_type = 0;
            texture.inv_type = 0;
            texture.owner = owner;
            texture.group_owned = group_owned;
            texture.owner_mask = owner_mask;
            texture.everyone_mask = everyone_mask;
            world.inventory.add_items(vec![texture]);
            let slot = slots(16)[0];
            assert!(
                state.set_texture(&world, slot, asset),
                "{label} (transferable layer: {transferable})"
            );
            assert!(state.message.is_empty(), "{label}");
            assert!(state.save(&world, None).is_some(), "{label} saves");
        }
    }
}

#[test]
fn local_wearable_textures_save_their_references_and_failed_saves_keep_the_draft() {
    for kind in (1..=14).chain([16]) {
        let (mut world, mut state, _) = fixture(kind);
        let local = Uuid::new_v4();
        let material = Uuid::new_v4();
        world.local_assets.insert(local, ("Local tattoo.png".into(), false));
        world.local_assets.insert(material, ("Local material.gltf".into(), true));
        let original = state.draft.as_ref().expect("draft").original.textures.clone();
        for &slot in slots(kind) {
            assert!(!state.set_texture(&world, slot, material));
            assert!(state.set_texture(&world, slot, local));
        }
        assert!(state.draft.as_ref().expect("draft").dirty());
        for name in [None, Some(String::from("Local copy"))] {
            let NetCommand::SaveWearable {
                request, data, copy_name, ..
            } = state.save(&world, name.clone()).expect("local save")
            else {
                panic!("wearable save")
            };
            assert_eq!(copy_name, name);
            let encoded = Wearable::parse(&data).unwrap();
            assert_eq!(encoded.kind, kind);
            assert!(slots(kind).iter().all(|slot| encoded.textures.get(slot) == Some(&local)));
            assert!(state.saved(&mut world, request, Err("Save failed".into())).is_none());
            assert!(state.draft.as_ref().unwrap().dirty());
        }
        assert!(state.draft.as_ref().expect("draft").pending.is_none());
        if kind == 13 {
            let slot = slots(kind)[0];
            state.alpha_previous.insert(slot, local);
            state
                .draft
                .as_mut()
                .expect("draft")
                .edited
                .textures
                .insert(slot, crate::scene::avatar::IMG_INVISIBLE);
            state.update(&mut world);
        }
        world.local_assets.remove(&local);
        state.update(&mut world);
        if kind == 13 {
            let slot = slots(kind)[0];
            let previous = state.alpha_previous.remove(&slot).expect("restored alpha map");
            assert_eq!(previous, original[&slot]);
            state.draft.as_mut().expect("draft").edited.textures.insert(slot, previous);
        }
        assert_eq!(state.draft.as_ref().expect("draft").edited.textures, original);
        assert!(state.save(&world, None).is_some(), "removing the local file restores savable slots");
    }
}

#[test]
fn saved_local_skin_and_layer_references_reopen_and_removed_files_fall_back() {
    for kind in [1, 14, 16] {
        let (mut world, mut state, item) = fixture(kind);
        let local = Uuid::new_v4();
        world.local_assets.insert(local, ("Local texture".into(), false));
        for slot in slots(kind) {
            assert!(state.set_texture(&world, *slot, local));
        }
        let NetCommand::SaveWearable { request, data, .. } = state.save(&world, None).unwrap() else {
            panic!("save")
        };
        let mut updated = world.inventory.items[&item].clone();
        updated.asset_id = Uuid::new_v4();
        let asset = updated.asset_id;
        assert_eq!(state.saved(&mut world, request, Ok(updated)), Some((item, item)));
        assert!(!state.draft.as_ref().unwrap().dirty());
        state.close(&mut world);
        assert!(state.open_item(&mut world, item).is_some());
        assert!(state.loaded(&mut world, item, asset, &Ok(data)));
        assert!(has_local_textures(&world, state.draft.as_ref().unwrap()));
        world.local_assets.remove(&local);
        state.update(&mut world);
        let draft = state.draft.as_ref().unwrap();
        assert!(draft.edited.textures.values().all(|texture| *texture != local));
        assert!(state.save(&world, None).is_some());
    }
}

#[test]
fn removing_a_local_file_during_save_preserves_the_acknowledged_asset() {
    let (mut world, mut state, item) = fixture(14);
    let local = Uuid::new_v4();
    world.local_assets.insert(local, ("Local texture".into(), false));
    let slot = slots(14)[0];
    assert!(state.set_texture(&world, slot, local));
    let NetCommand::SaveWearable { request, data, .. } = state.save(&world, None).unwrap() else {
        panic!("save")
    };
    world.local_assets.remove(&local);
    state.update(&mut world);
    assert_eq!(state.draft.as_ref().unwrap().edited.textures[&slot], local);
    let mut updated = world.inventory.items[&item].clone();
    updated.asset_id = Uuid::new_v4();
    assert_eq!(state.saved(&mut world, request, Ok(updated)), Some((item, item)));
    state.update(&mut world);
    let draft = state.draft.as_ref().unwrap();
    assert_eq!(draft.original.textures, Wearable::parse(&data).unwrap().textures);
    assert_ne!(draft.edited.textures[&slot], local);
    assert!(draft.dirty(), "the removal still needs to be saved after the first reply");
    assert!(state.save(&world, None).is_some());
}

#[test]
fn removing_a_local_texture_preserves_originally_absent_slots() {
    for kind in [4, 14] {
        let (mut world, mut state, _) = fixture(kind);
        let slot = slots(kind)[0];
        let draft = state.draft.as_mut().expect("draft");
        draft.original.textures.remove(&slot);
        draft.edited.textures.remove(&slot);
        let local = Uuid::new_v4();
        world.local_assets.insert(local, ("local.png".into(), false));
        assert!(state.set_texture(&world, slot, local));
        world.local_assets.remove(&local);
        state.update(&mut world);
        let draft = state.draft.as_ref().expect("draft");
        assert_eq!(draft.edited.textures, draft.original.textures);
        assert!(!draft.dirty());
        assert!(state.save(&world, None).is_some());
    }
}

#[test]
fn picker_rollback_preserves_prior_edits_and_ok_can_save_only_confirmed_inventory_textures() {
    let (mut world, mut state, id) = fixture(14);
    let local = Uuid::new_v4();
    world.local_assets.insert(local, ("local.png".into(), false));
    let mut image = world.inventory.items[&id].clone();
    image.id = Uuid::new_v4();
    image.asset_id = Uuid::new_v4();
    image.asset_type = 0;
    let inventory = image.asset_id;
    world.inventory.add_items(vec![image]);
    for before in [None, Some(Uuid::nil()), Some(inventory)] {
        let draft = state.draft.as_mut().expect("draft");
        if let Some(before) = before {
            draft.edited.textures.insert(26, before);
        } else {
            draft.edited.textures.remove(&26);
        }
        state.open_picker(&world, 26);
        assert!(state.preview_picker(&world, local));
        assert!(state.save(&world, None).is_none());
        assert!(state.save(&world, Some("Unconfirmed".into())).is_none());
        state.draft.as_mut().expect("draft").edited.params.insert(1071, 0.25);
        assert!(state.finish_picker(&world, None));
        assert_eq!(state.draft.as_ref().expect("draft").edited.textures.get(&26).copied(), before);
        assert_eq!(state.draft.as_ref().expect("draft").edited.params[&1071], 0.25);
    }
    state.open_picker(&world, 26);
    assert!(state.preview_picker(&world, inventory));
    assert!(state.save(&world, None).is_none());
    assert!(
        !state.finish_picker(&world, Some(inventory)),
        "OK keeps the already rendered choice without another bake"
    );
    let NetCommand::SaveWearable { data, .. } = state.save(&world, None).expect("confirmed choice saves") else {
        panic!("save")
    };
    assert_eq!(Wearable::parse(&data).expect("asset").textures[&26], inventory);
}

#[test]
fn switching_picker_slots_keeps_applied_choices_and_cancel_handles_removed_local_files() {
    let (mut world, mut state, id) = fixture(14);
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    world.local_assets.insert(first, ("first.png".into(), false));
    world.local_assets.insert(second, ("second.png".into(), false));
    assert!(state.set_texture(&world, 26, first));
    state.open_picker(&world, 26);
    assert!(state.preview_picker(&world, second));
    state.open_picker(&world, 27);
    assert_eq!(state.picker_slot, Some(27));
    assert_eq!(state.draft.as_ref().expect("draft").edited.textures[&26], second);
    state.finish_picker(&world, None);
    assert!(state.set_texture(&world, 26, first));
    state.open_picker(&world, 26);
    assert!(state.preview_picker(&world, second));
    world.local_assets.remove(&first);
    state.update(&mut world);
    state.finish_picker(&world, None);
    let draft = state.draft.as_ref().expect("draft");
    assert_eq!(draft.edited.textures.get(&26), draft.original.textures.get(&26));
    state.open_picker(&world, 26);
    assert!(state.preview_picker(&world, second));
    world.inventory.items.get_mut(&id).expect("tattoo").owner_mask &= !crate::world::inventory::actions::MODIFY;
    assert!(!state.preview_picker(&world, Uuid::nil()));
    state.finish_picker(&world, None);
    let draft = state.draft.as_ref().expect("draft");
    assert_eq!(
        draft.edited.textures.get(&26),
        draft.original.textures.get(&26),
        "cancellation still works after Modify is lost"
    );
}

#[test]
fn lost_modify_copy_rights_stale_assets_and_removed_layers_cannot_be_saved() {
    let (mut world, mut state, id) = fixture(1);
    world.inventory.items.get_mut(&id).expect("skin").owner_mask &= !crate::world::inventory::actions::MODIFY;
    assert!(state.save(&world, None).is_none());
    assert!(state.save(&world, Some("Unmodified copy".into())).is_some());
    state.draft.as_mut().expect("draft").pending = None;
    world.inventory.items.get_mut(&id).expect("skin").owner_mask = 0;
    assert!(state.save(&world, Some("Denied".into())).is_none());
    world.inventory.items.get_mut(&id).expect("skin").owner_mask = 0x7fff_ffff;
    world.inventory.items.get_mut(&id).expect("skin").asset_id = Uuid::new_v4();
    assert!(state.save(&world, None).is_none());
    state.update(&mut world);
    assert!(state.draft.is_none());
}

#[test]
fn the_inventory_texture_is_checked_again_when_saving_after_the_picker_closes() {
    let (mut world, mut state, id) = fixture(14);
    let texture_id = Uuid::from_u128(54001);
    let asset = Uuid::from_u128(54002);
    let mut texture = world.inventory.items[&id].clone();
    texture.id = texture_id;
    texture.asset_id = asset;
    texture.asset_type = 0;
    world.inventory.add_items(vec![texture]);
    assert!(state.set_texture(&world, 26, asset));
    world.inventory.items.get_mut(&texture_id).expect("texture").owner_mask = 0;
    assert!(state.save(&world, None).is_some(), "rights never block a texture");
    state.draft.as_mut().expect("draft").pending = None;
    world.inventory.items.remove(&texture_id).expect("texture");
    assert!(state.save(&world, None).is_none(), "a texture gone from the inventory");
    assert_eq!(state.message, aurora_i18n::tr!("wearable-texture-inventory"));
    assert!(state.draft.as_ref().expect("draft").pending.is_none());
}

#[test]
fn saving_a_copy_replaces_only_the_edited_layer_and_preserves_layer_order() {
    let (mut world, state, id) = fixture(14);
    let mut second = world.inventory.items[&id].clone();
    second.id = Uuid::from_u128(60001);
    world.inventory.add_items(vec![second.clone()]);
    let (change, _) = appearance::plan(
        &world.inventory,
        Action::WearItem {
            item: second.id,
            replace: false,
            point: 0,
        },
        &HashMap::new(),
    )
    .expect("add second");
    appearance::demo_mutate(&mut world.inventory, world.agent_id, &change).expect("second worn");
    let cof = appearance::cof(&world.inventory).expect("COF");
    let before = appearance::folder_links(&world.inventory, cof);
    let mut copy = state.draft.as_ref().expect("draft").item.clone();
    copy.id = Uuid::from_u128(60002);
    world.inventory.add_items(vec![copy.clone()]);
    let (change, sync) = appearance::plan(&world.inventory, Action::ReplaceWearable { old: id, new: copy.id }, &HashMap::new())
        .expect("replace only the saved layer");
    assert!(sync);
    assert!(change.links.iter().any(|link| link.target == second.id));
    assert!(!change.links.iter().any(|link| link.target == id));
    assert_eq!(change.links.len(), before.len());
    assert_eq!(
        change.links.iter().find(|link| link.target == copy.id).expect("copy link").desc,
        before.iter().find(|link| link.target == id).expect("old link").desc
    );
}

#[test]
fn blank_and_transparent_textures_are_allowed_on_tattoo_skin_and_universal_layers() {
    for kind in [1, 14, 16] {
        for texture in [aurora_prim::te::BLANK_TEXTURE, aurora_prim::te::TRANSPARENT_TEXTURE] {
            let (world, mut state, _) = fixture(kind);
            let slot = slots(kind)[0];
            assert!(
                state.set_texture(&world, slot, texture),
                "built-in texture should be accepted for wearable kind {kind}"
            );
            assert!(state.message.is_empty());
            assert_eq!(state.draft.as_ref().unwrap().edited.textures.get(&slot), Some(&texture));
            let NetCommand::SaveWearable { data, .. } = state.save(&world, None).expect("save succeeds") else {
                panic!("expected SaveWearable");
            };
            let saved = Wearable::parse(&data).expect("saved wearable parsed");
            assert_eq!(saved.textures.get(&slot), Some(&texture));
        }
    }
}

/// The second line of a wearable asset: the name the asset itself carries.
fn asset_name(data: &[u8]) -> String {
    String::from_utf8_lossy(data).lines().nth(1).unwrap_or_default().to_owned()
}

/// LLPanelEditWearable::saveChanges → LLAgentWearables::saveWearable with
/// `new_name`: the item update carries the new name with the new asset,
/// whose own name stays the worn wearable's (createCopy without a name).
#[test]
fn save_renames_the_item_with_the_new_asset_and_the_asset_keeps_its_name() {
    for kind in [1, 4, 16] {
        let (mut world, mut state, id) = fixture(kind);
        let old = world.inventory.items[&id].name.clone();
        assert!(!state.unsaved(&world));
        state.name = Some("  Evening shirt  ".into());
        assert!(!state.draft.as_ref().expect("draft").dirty(), "the values are untouched");
        assert!(state.unsaved(&world), "a typed name alone is an unsaved change (isDirty)");
        let NetCommand::SaveWearable {
            request,
            item,
            data,
            copy_name,
            rename,
        } = state.save(&world, None).expect("a name-only change saves, asset included")
        else {
            panic!("save")
        };
        assert_eq!(item.id, id);
        assert!(copy_name.is_none());
        assert_eq!(rename.as_deref(), Some("Evening shirt"), "trimmed, as correctInventoryName");
        assert_eq!(asset_name(&data), old, "kind {kind}: the asset keeps the item's name");
        assert_eq!(world.inventory.items[&id].name, old, "nothing renamed before the grid answers");
        let mut read_back = (*item).clone();
        read_back.asset_id = Uuid::new_v4();
        read_back.name = "Evening shirt".into();
        assert_eq!(state.saved(&mut world, request, Ok(read_back)), Some((id, id)));
        assert_eq!(world.inventory.items[&id].name, "Evening shirt");
        assert!(state.name.is_none(), "the field shows the name read back");
        assert!(!state.unsaved(&world));
    }
}

#[test]
fn a_failed_save_keeps_the_typed_name_and_closing_drops_it() {
    let (mut world, mut state, id) = fixture(14);
    state.name = Some("Ink".into());
    let Some(NetCommand::SaveWearable { request, .. }) = state.save(&world, None) else {
        panic!("save")
    };
    assert!(state.saved(&mut world, request, Err("Save failed".into())).is_none());
    assert_eq!(state.name.as_deref(), Some("Ink"));
    assert!(state.unsaved(&world));
    // Cancel, or Discard in the closing prompt (revertChanges): the item
    // keeps its name and the next opening shows it again.
    state.close(&mut world);
    assert!(state.name.is_none());
    assert_eq!(world.inventory.items[&id].name, "Wearable 14");
    assert!(state.open_item(&mut world, id).is_some());
    assert!(state.name.is_none());
}

#[test]
fn an_empty_or_unchanged_name_renames_nothing() {
    for typed in ["", "   ", "Wearable 4", " Wearable 4 "] {
        let (world, mut state, _) = fixture(4);
        state.name = Some(typed.into());
        assert!(!state.unsaved(&world), "{typed:?}");
        state.draft.as_mut().expect("draft").edited.params.insert(803, 0.5);
        let Some(NetCommand::SaveWearable { rename, .. }) = state.save(&world, None) else {
            panic!("save")
        };
        assert!(rename.is_none(), "{typed:?}: saveWearable's name_changed is false");
    }
}

#[test]
fn a_name_renamed_in_the_inventory_meanwhile_is_not_sent_back() {
    let (mut world, mut state, id) = fixture(4);
    world.inventory.items.get_mut(&id).expect("shirt").name = "Renamed elsewhere".into();
    state.draft.as_mut().expect("draft").edited.params.insert(803, 0.5);
    let Some(NetCommand::SaveWearable { rename, data, .. }) = state.save(&world, None) else {
        panic!("save")
    };
    assert!(rename.is_none());
    assert_eq!(asset_name(&data), "Renamed elsewhere");
}

#[test]
fn save_as_copies_under_its_own_name_and_never_renames_the_original() {
    let (world, mut state, _) = fixture(4);
    state.name = Some("Typed name".into());
    let Some(NetCommand::SaveWearable {
        copy_name, rename, data, ..
    }) = state.save(&world, Some("Copy name".into()))
    else {
        panic!("save as")
    };
    assert_eq!(copy_name.as_deref(), Some("Copy name"));
    assert!(rename.is_none());
    assert_eq!(asset_name(&data), "Copy name", "saveWearableAs: createCopy with the new name");
}

/// The name rules: panel_edit_wearable.xml's 63 bytes, the inventory's
/// characters (`Policy::PrintableNoPipe`, a character the name already had
/// may stay), correctInventoryName's trim.
#[test]
fn the_new_name_follows_the_inventory_name_rules() {
    assert_eq!(new_name("Old", "New"), Ok(Some("New".into())));
    assert_eq!(new_name("Old", "  Old "), Ok(None));
    assert_eq!(new_name("Old", ""), Ok(None));
    for refused in ["A|B", "Café", "桜", "Tab\there"] {
        assert!(new_name("Old", refused).is_err(), "{refused:?}");
    }
    assert_eq!(
        new_name("Café", "Café 2"),
        Ok(Some("Café 2".into())),
        "a character the name had stays"
    );
    assert_eq!(
        new_name("Old", &"x".repeat(70)),
        Ok(Some("x".repeat(crate::shape_editor::NAME_BYTES)))
    );
    let long = format!("{} y", "x".repeat(62));
    assert_eq!(new_name("Old", &long), Ok(Some("x".repeat(62))), "no space left at the cut");
    let current = "名前";
    let typed = format!("{current}{}", "a".repeat(60));
    let name = new_name(current, &typed).expect("valid").expect("renamed");
    assert!(
        name.len() <= crate::shape_editor::NAME_BYTES && name.starts_with(current),
        "{name}: {} bytes",
        name.len()
    );
}

/// Who may rename the item from the editor: the modify right, as
/// LLPermissions::allowModifyBy, and the inventory's Rename rule
/// (`actions::renameable`), for an item of the owner, a group-owned item,
/// someone else's item, a Library item, no copy, no transfer, no modify and
/// full permissions.
#[test]
fn the_name_field_follows_the_modify_right_and_the_inventorys_rename_rule() {
    use crate::world::inventory::actions::{COPY, FULL, MODIFY, TRANSFER};
    let (agent, other) = (Uuid::from_u128(42), Uuid::from_u128(77));
    let cases: [(&str, Uuid, bool, u32, u32, bool); 9] = [
        ("the owner's", agent, false, COPY | MODIFY, 0, true),
        ("group-owned", other, true, FULL, 0, false),
        ("group-owned, everyone may modify", other, true, FULL, MODIFY, true),
        ("someone else's", other, false, FULL, 0, false),
        ("a Library item", other, false, FULL, FULL, false),
        ("no copy", agent, false, MODIFY | TRANSFER, 0, true),
        ("no transfer", agent, false, COPY | MODIFY, 0, true),
        ("no modify", agent, false, COPY | TRANSFER, 0, false),
        ("full permissions", agent, false, FULL, 0, true),
    ];
    for (label, owner, group_owned, owner_mask, everyone_mask, allowed) in cases {
        let (mut world, mut state, id) = fixture(4);
        if label == "a Library item" {
            let library = Uuid::from_u128(88);
            world.inventory.folders.insert(
                library,
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id: library,
                        name: "Library clothing".into(),
                        type_default: -1,
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state: crate::world::inventory::FetchState::Fetched,
                    library: true,
                },
            );
            world.inventory.items.get_mut(&id).expect("shirt").parent = library;
        }
        let item = world.inventory.items.get_mut(&id).expect("shirt");
        item.owner = owner;
        item.group_owned = group_owned;
        item.owner_mask = owner_mask;
        item.everyone_mask = everyone_mask;
        let draft = state.draft.as_ref().expect("draft");
        assert_eq!(can_rename(&world, draft), allowed, "{label}");
        // Save checks it again: a name typed before the right was lost is
        // never sent.
        state.name = Some("Renamed".into());
        let saved = state.save(&world, None);
        assert_eq!(
            matches!(&saved, Some(NetCommand::SaveWearable { rename: Some(name), .. }) if name == "Renamed"),
            allowed,
            "{label}"
        );
        if !allowed {
            assert!(saved.is_none(), "{label}: refused, not saved without the name");
            assert_eq!(state.message, aurora_i18n::tr!("wearable-save-denied"), "{label}");
        }
    }
}

/// The shape and physics editors have no name field: their `Draft::dirty`
/// is what it was, and only the layer editor's `unsaved` reads a name.
#[test]
fn only_the_layer_editor_counts_a_typed_name() {
    let (world, state, _) = fixture(4);
    let draft = state.draft.as_ref().expect("draft");
    assert!(!draft.dirty());
    assert!(!unsaved(&world, draft, None));
    assert!(unsaved(&world, draft, Some("Another name")));
    assert!(!draft.dirty(), "Draft::dirty never reads a name");
}
