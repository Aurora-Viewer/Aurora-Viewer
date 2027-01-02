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
    world.inventory.owner = world.agent_id;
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
fn texture_edits_are_dirty_preserve_other_slots_and_take_inventory_or_typed_textures() {
    let (mut world, mut state, id) = fixture(14);
    let original = state.draft.as_ref().expect("draft").original.textures.clone();
    // A UUID typed in the picker with no inventory item, as Firestorm applies
    // it (LLTextureCtrl::onFloaterCommit, PICKER_UNKNOWN): a creator's
    // bake-on-mesh UUID from a notecard.
    let typed = Uuid::from_u128(50003);
    assert!(state.set_texture(&world, 27, typed), "a typed id with no inventory texture");
    assert!(state.message.is_empty());
    let asset = Uuid::from_u128(50000);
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
    assert_eq!(saved.textures[&27], typed);
    assert_eq!(saved.textures[&28], original[&28]);
}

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
fn a_texture_gone_from_the_inventory_still_saves_like_firestorm() {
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
    // LLPanelEditWearable saves the slot's id whatever the inventory holds.
    assert!(state.save(&world, None).is_some(), "a texture gone from the inventory");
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
fn full_color_picker_writes_tint_on_every_preview_and_restores_on_cancel() {
    // Kinds 1-3 have no tint; kinds 4-16 do.
    let (_, skin_state, _) = fixture(1);
    assert!(tint_rgb(skin_state.draft.as_ref().unwrap()).is_none());
    let (mut world, mut state, _) = fixture(4);
    let rgb = tint_rgb(state.draft.as_ref().unwrap()).unwrap();
    assert_eq!(rgb, [1.0, 1.0, 1.0]);
    state.toggle_color_picker(&mut world, [0.25, 0.5, 0.75]);
    assert!(state.color_picker.is_open());
    state.color_event(&mut world, crate::ui::color_picker::Event::Preview([0.1, 0.2, 0.3]));
    let draft = state.draft.as_ref().unwrap();
    assert_eq!(draft.edited.params[&803], 0.1);
    assert_eq!(draft.edited.params[&804], 0.2);
    assert_eq!(draft.edited.params[&805], 0.3);
    assert!(draft.dirty());
    // Accept keeps the value and closes the session.
    state.color_event(&mut world, crate::ui::color_picker::Event::Accept([0.4, 0.5, 0.6]));
    assert!(!state.color_picker.is_open());
    assert_eq!(state.draft.as_ref().unwrap().edited.params[&803], 0.4);
    // A second open captures the new tint as the original; Cancel restores it.
    let current = tint_rgb(state.draft.as_ref().unwrap()).unwrap();
    state.toggle_color_picker(&mut world, current);
    state.color_event(&mut world, crate::ui::color_picker::Event::Preview([0.0, 0.0, 0.0]));
    state.color_event(&mut world, crate::ui::color_picker::Event::Cancel);
    assert!(!state.color_picker.is_open());
    assert_eq!(state.draft.as_ref().unwrap().edited.params[&803], 0.4);
}

#[test]
fn the_tint_picker_refuses_to_open_while_an_xml_import_runs() {
    // An XML import writes the draft's tint channels: while it runs, the
    // picker must stay closed, or its Cancel would restore the captured
    // tint over the imported one.
    let (mut world, mut state, _) = fixture(4);
    let rgb = tint_rgb(state.draft.as_ref().unwrap()).unwrap();
    // Control: with no import running, the picker opens.
    state.toggle_color_picker(&mut world, rgb);
    assert!(state.color_picker.is_open());
    state.color_event(&mut world, crate::ui::color_picker::Event::Cancel);
    assert!(!state.color_picker.is_open());
    // spawn sets the job synchronously, so busy() stays true until poll
    // consumes the outcome; the path need not exist.
    let draft = state.draft.take().expect("draft");
    state.xml.start_file(
        &egui::Context::default(),
        &draft,
        std::path::PathBuf::from("nonexistent-appearance.xml"),
    );
    state.draft = Some(draft);
    assert!(state.xml.busy());
    state.toggle_color_picker(&mut world, rgb);
    assert!(!state.color_picker.is_open());
}

#[test]
fn suspending_for_shape_restores_the_tint_and_rebakes_it() {
    // Shape keeps the draft and its bake, so restoring the tint must start a
    // new generation: the completed bake would otherwise keep the previewed one.
    let (mut world, mut state, _) = fixture(4);
    let local = Uuid::new_v4();
    world.local_assets.insert(local, ("shirt.png".into(), false));
    assert!(state.set_texture(&world, slots(4)[0], local));
    let original = tint_rgb(state.draft.as_ref().unwrap()).unwrap();
    state.toggle_color_picker(&mut world, original);
    state.color_event(&mut world, crate::ui::color_picker::Event::Preview([0.1, 0.2, 0.3]));
    // Preview already advanced the generation through changed(); capture it
    // here so the assertion below tests suspension alone, not the preview.
    let after_preview = state.preview.test_generation();
    assert!(state.suspend_for_shape(&world));
    assert!(!state.open && state.suspended_for_shape);
    assert!(state.preview.test_generation() > after_preview);
    assert_eq!(tint_rgb(state.draft.as_ref().unwrap()).unwrap(), original);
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
