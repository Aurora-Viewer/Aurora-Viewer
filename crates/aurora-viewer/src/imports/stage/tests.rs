use super::*;
use std::sync::atomic::Ordering;

fn world() -> crate::world::World {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.inventory.root = Uuid::from_u128(1);
    world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    world
}

fn local(source: Source) -> Entry {
    let mut entry = Entry::new("cached-source.gltf".into(), Ok(source), Preferences::default().texture());
    entry.local = true;
    entry.local_published = true;
    entry.local_restore_active = true;
    entry.local_slots.insert(Uuid::new_v4(), 12);
    entry
}

/// Stages the checked local rows ready to go, through the shared core of
/// "Add to the upload" (`stage_local`), several at once.
fn stage_checked(
    imports: &mut Imports,
    world: &crate::world::World,
    inventory: &crate::ui::inventory::InventoryPreferences,
    prefs: &Preferences,
) -> usize {
    let ids: Vec<Uuid> = imports
        .entries
        .iter()
        .filter(|entry| {
            entry.local && entry.selected && !entry.reloading && entry.source.is_some() && matches!(entry.status, Status::Ready)
        })
        .map(|entry| entry.id)
        .collect();
    imports.stage_local(&ids, world, inventory, prefs)
}

#[test]
fn checked_local_files_become_independent_drafts_without_uploading_or_retiring_the_previews() {
    let world = world();
    let mut mesh = local(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture())));
    mesh.name = "Edited mesh".into();
    mesh.description = "Keep this description".into();
    let token = Uuid::new_v4();
    if let Some(Source::Mesh(draft)) = &mut mesh.source {
        draft.options.scale = 0.75;
        draft.options.physics_source = 5;
        draft.physics_path = Some("collision.dae".into());
        draft.lods[1].source = mesh::LodSource::File;
        draft.lods[1].path = Some("low.dae".into());
        draft.pending = Some(Uuid::new_v4());
        draft.quote = Some(aurora_net::inventory::mesh_upload::Quote {
            token,
            cost: 10,
            data: Default::default(),
        });
        draft.progress.store(19, Ordering::Relaxed);
    }
    let read_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    mesh.read_stamp = vec![(mesh.path.clone(), Some((read_at, 3)))];
    let first = Arc::new(Preferences::default());
    mesh.loaded_with = Some(first.clone());
    let mesh_id = mesh.id;
    let mut unchecked = local(Source::Texture(crate::imports::tests::image(16, 16)));
    unchecked.selected = false;
    let ordinary = Entry::new(
        "existing.png".into(),
        Ok(Source::Texture(crate::imports::tests::image(16, 16))),
        Default::default(),
    );
    let mut material = local(Source::Material {
        value: PbrMaterial::default(),
        images: Box::new([None, None, None, None]),
    });
    material.material_index = 2;
    material.name = "Edited material".into();
    let mut imports = Imports {
        choice: Choice::Local,
        entries: vec![mesh, unchecked, ordinary, material],
        tab: ui::Tab::Folder,
        ..Default::default()
    };
    imports.type_filters[4] = false;
    let original_ids: Vec<_> = imports.entries.iter().map(|entry| entry.id).collect();
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Preferences::default()), 2);
    assert_eq!(imports.entries.len(), 6);
    assert_eq!(imports.entries[..4].iter().map(|entry| entry.id).collect::<Vec<_>>(), original_ids);
    assert_eq!(imports.choice, Choice::Bulk);
    assert_eq!(imports.tab, ui::Tab::Batch);
    assert_eq!(imports.active, Some(imports.entries[4].id));
    assert!(imports.type_filters[4], "reveal selected files previously hidden by a type filter");
    for copy in &imports.entries[4..] {
        assert!(!original_ids.contains(&copy.id));
        assert!(!copy.local && copy.selected && !copy.local_published && !copy.local_restore_active);
        assert!(copy.local_slots.is_empty() && copy.local_mesh_ids.is_empty() && copy.watch.is_none());
        assert_eq!(copy.folder, world.inventory.root);
        assert!(matches!(copy.status, Status::Ready));
    }
    assert_eq!(imports.entries[4].name, "Edited mesh");
    // Refresh and Reset settings on the row it becomes: what it was read
    // from, and the preferences of its first load
    assert_eq!(imports.entries[4].read_stamp, imports.entries[0].read_stamp);
    assert!(
        imports.entries[4]
            .loaded_with
            .as_ref()
            .is_some_and(|prefs| Arc::ptr_eq(prefs, &first))
    );
    assert_eq!(imports.entries[4].description, "Keep this description");
    assert_eq!(imports.entries[5].name, "Edited material");
    assert_eq!(imports.entries[5].material_index, 2);
    let Some(Source::Mesh(original)) = &imports.entries[0].source else {
        panic!("original")
    };
    let Some(Source::Mesh(copy)) = &imports.entries[4].source else {
        panic!("copy")
    };
    assert_eq!(imports.entries[0].id, mesh_id);
    assert!(imports.entries[0].local_published && imports.entries[0].local_restore_active);
    assert_eq!(original.quote.as_ref().unwrap().token, token);
    assert!(original.pending.is_some() && !original.cancel.load(Ordering::Relaxed));
    assert_eq!(original.progress.load(Ordering::Relaxed), 19);
    assert!(!Arc::ptr_eq(&original.cancel, &copy.cancel) && !Arc::ptr_eq(&original.progress, &copy.progress));
    assert!(copy.quote.is_none() && copy.pending.is_none() && copy.prepared.is_none() && copy.discarded_quotes.is_empty());
    assert_eq!(copy.options.scale, 0.75);
    assert_eq!(copy.options.physics_source, 5);
    assert_eq!(copy.physics_path, original.physics_path);
    assert_eq!(copy.lods[1].path, original.lods[1].path);
    assert!(imports.queue.is_empty() && imports.current.is_none() && imports.pending_confirmed.is_none() && !imports.confirm);
    assert_eq!(imports.spent, 0);
}

#[test]
fn material_snapshots_keep_distinct_submaterials_from_the_same_file_and_follow_shared_routing() {
    let world = world();
    let mut imports = Imports {
        choice: Choice::Local,
        ..Default::default()
    };
    for index in 0..2 {
        let mut entry = local(Source::Material {
            value: PbrMaterial {
                metallic_factor: index as f32 * 0.5,
                ..Default::default()
            },
            images: Box::new([
                Some(files::local_image((*crate::imports::tests::image(16, 16)).clone(), "Map".into())),
                None,
                None,
                None,
            ]),
        });
        entry.name = format!("Material {index}");
        entry.image_size_limit = if index == 0 {
            ImageSizeLimit::Size1024
        } else {
            ImageSizeLimit::Size2048
        };
        entry.material_index = index;
        imports.entries.push(entry);
    }
    let prefs = Preferences {
        use_default_folders: false,
        folder_layout: Some(folders::Layout::Type),
        ..Default::default()
    };
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &prefs), 2);
    for (index, copy) in imports.entries[2..].iter().enumerate() {
        let Some(Source::Material { value, images }) = &copy.source else {
            panic!("material")
        };
        assert_eq!(copy.material_index, index);
        assert_eq!(copy.image_size_limit, imports.entries[index].image_size_limit);
        let maximum = if index == 0 { 1024 } else { 2048 };
        assert_eq!((copy.options.max_width, copy.options.max_height), (maximum, maximum));
        assert_eq!(value.metallic_factor, index as f32 * 0.5);
        assert!(images[0].is_some());
        assert_eq!(
            copy.upload_path.as_ref().unwrap(),
            &vec![aurora_net::inventory::operations::folder_name(aurora_i18n::tr!(
                "import-folders-materials"
            ))]
        );
    }
    assert!(imports.queue.is_empty() && imports.spent == 0);
}

#[test]
fn local_staging_obeys_loading_and_confirmation_without_batch_caps() {
    let world = world();
    let mut imports = Imports {
        choice: Choice::Local,
        ..Default::default()
    };
    imports.entries.push(local(Source::Texture(crate::imports::tests::image(16, 16))));
    imports.pending_files = Some(Uuid::new_v4());
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Default::default()), 0);
    imports.pending_files = None;
    imports.confirm = true;
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Default::default()), 0);
    imports.confirm = false;
    // a row still loading has no "Add to the upload" yet
    imports.entries[0].reloading = true;
    let still_loading = imports.entries[0].id;
    assert_eq!(
        imports.stage_local_entry(still_loading, &world, &Default::default(), &Default::default()),
        0
    );
    imports.entries[0].reloading = false;
    while imports.entries.len() < 512 {
        let mut entry = local(Source::Texture(crate::imports::tests::image(1, 1)));
        entry.selected = false;
        imports.entries.push(entry);
    }
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Default::default()), 1);
    assert_eq!(imports.entries.len(), 513);
    assert_eq!(imports.choice, Choice::Bulk);
    assert!(imports.message.is_empty());
    imports.entries.clear();
    imports.choice = Choice::Local;
    let image = Arc::new(DecodedImage {
        width: 1024,
        height: 1024,
        components: 4,
        data: vec![128; 1024 * 1024 * 4],
        discard: 0,
    });
    for index in 0..256 {
        let mut entry = local(Source::Texture(image.clone()));
        entry.selected = index == 0;
        imports.entries.push(entry);
    }
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Default::default()), 1);
    assert_eq!(imports.entries.len(), 257, "shared pixels do not prevent preparing an upload");
    assert!(imports.queue.is_empty() && imports.spent == 0);
}

#[test]
fn local_texture_references_become_upload_dependencies_and_server_references_stay_existing() {
    let world = world();
    let mut texture = local(Source::Texture(crate::imports::tests::image(16, 16)));
    texture.selected = false;
    let id = texture.id;
    let server = Uuid::new_v4();
    let material = local(Source::Material {
        value: PbrMaterial {
            base_color_texture: Some(id),
            normal_texture: Some(server),
            ..Default::default()
        },
        images: Box::new([None, None, None, None]),
    });
    let mut imports = Imports {
        choice: Choice::Local,
        entries: vec![texture, material],
        ..Default::default()
    };
    assert_eq!(stage_checked(&mut imports, &world, &Default::default(), &Default::default()), 1);
    let Some(Source::Material { value, images }) = &imports.entries[2].source else {
        panic!("material")
    };
    assert!(value.base_color_texture.is_none());
    assert_eq!(value.normal_texture, Some(server));
    let image = images[0].as_ref().unwrap();
    assert_eq!(image.key, id);
    assert!(
        image.asset.is_none(),
        "the ordinary material upload will upload this dependency instead of sending a local UUID"
    );
    assert!(images[1].is_none());
    assert_eq!(
        imports.entries.len(),
        3,
        "an unchecked texture is only a material dependency, not a standalone draft"
    );
    let Some(Source::Material { value, .. }) = &imports.entries[1].source else {
        panic!("original")
    };
    assert_eq!(value.base_color_texture, Some(id));
    assert!(imports.queue.is_empty() && imports.spent == 0);
}

#[test]
fn add_to_the_upload_moves_a_local_row_into_the_queue_and_keeps_its_world_preview() {
    let world = world();
    let mut mesh = local(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture())));
    mesh.local_model = 1;
    mesh.local_use_scale = true;
    mesh.preview_generation = 7;
    mesh.local_live = true;
    mesh.watch = Some(crate::imports::local::Watch::stamped(vec![mesh.path.clone()]));
    let local_id = mesh.id;
    let mut imports = Imports {
        entries: vec![mesh],
        ..Default::default()
    };
    imports.local_targets.insert(
        Uuid::new_v4(),
        crate::imports::local::Target {
            entry: local_id,
            model: 1,
            use_scale: true,
            scene: false,
        },
    );
    assert_eq!(
        imports.stage_local_entry(local_id, &world, &Default::default(), &Preferences::default()),
        1
    );
    let row = imports.active.expect("the new row is selected");
    assert_ne!(row, local_id);
    // listed once: the file left "Only in your viewer" for the queue
    let listed: Vec<_> = imports.entries.iter().filter(|e| Imports::listed(e)).map(|e| e.id).collect();
    assert_eq!(listed, vec![row]);
    let twin = imports.entries.iter().find(|e| e.id == local_id).expect("kept as the row's twin");
    assert!(twin.local && twin.twin_of == Some(row) && !twin.local_live && twin.watch.is_none());
    let copy = imports.entries.iter().find(|e| e.id == row).expect("row");
    assert!(
        !copy.local && copy.local_live && copy.watch.is_some(),
        "the file watch moved to the row"
    );
    assert_eq!((copy.local_model, copy.local_use_scale, copy.preview_generation), (1, true, 7));
    // still shown where it was, now through the row, and nothing to redo
    assert_eq!(imports.shown_by(row), Some(local_id));
    assert_eq!(imports.shown_on(row), 1);
    assert!(imports.sync_twins().is_empty());
    assert_eq!(
        imports.entries.iter().find(|e| e.id == local_id).map(|e| e.preview_generation),
        Some(7)
    );
    // a twin already moved is not staged again
    assert_eq!(
        imports.stage_local_entry(local_id, &world, &Default::default(), &Preferences::default()),
        0
    );
}

/// A local preview added to the upload becomes its row's twin; when the
/// row leaves the queue (removed, Clear queue) it is a local preview of its
/// own again, with its file's watch, never removed with the row.
#[test]
fn a_staged_local_preview_comes_back_when_its_row_leaves() {
    let world = world();
    let preview = local(Source::Texture(crate::imports::tests::image(16, 16)));
    let id = preview.id;
    let mut imports = Imports {
        entries: vec![preview],
        ..Default::default()
    };
    imports.entries[0].local_live = true;
    let staged = imports.stage_local_entry(id, &world, &Default::default(), &Preferences::default());
    assert_eq!(staged, 1);
    let row = imports.active.expect("the new row");
    let twin = imports.entries.iter().find(|entry| entry.id == id).expect("twin");
    assert!(twin.staged && twin.twin_of == Some(row) && !twin.local_live);
    assert!(imports.kept_local(twin), "kept for the next session like its own");
    assert!(imports.unstage(row));
    let back = imports.entries.iter().find(|entry| entry.id == id).expect("local preview");
    assert!(back.twin_of.is_none() && !back.staged && back.local_live);
    assert!(Imports::listed(back), "Only in your viewer again");
    // a twin made by Preview (Try it on) is no local preview of its own
    assert!(!imports.unstage(row));
    // a check running when the watch moves is not waited for: the new
    // owner checks again at once
    if let Some(local) = imports.entries.iter_mut().find(|entry| entry.id == id) {
        let mut watch = local::Watch::stamped(vec![local.path.clone()]);
        watch.pending = true;
        local.watch = Some(watch);
    }
    let staged = imports.stage_local_entry(id, &world, &Default::default(), &Preferences::default());
    assert_eq!(staged, 1);
    let row = imports.active.expect("the new row");
    let next = imports
        .entries
        .iter()
        .find(|entry| entry.id == row)
        .and_then(|entry| entry.watch.as_ref())
        .map(|watch| (watch.pending, watch.next));
    assert!(
        next.is_some_and(|(pending, at)| !pending && at <= std::time::Instant::now()),
        "the row checks now"
    );
    if let Some(watch) = imports
        .entries
        .iter_mut()
        .find(|entry| entry.id == row)
        .and_then(|entry| entry.watch.as_mut())
    {
        watch.pending = true;
    }
    assert!(imports.unstage(row));
    let back = imports
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.watch.as_ref())
        .expect("watch back");
    assert!(!back.pending, "not waiting for the row's answer");
    assert!(!back.stamp.is_empty(), "the row reloaded nothing: the stamp holds");
    imports.entries.retain(|entry| entry.id != row);
    // its row removed while reloading a save: the preview reads the file
    // again at its next check
    let staged = imports.stage_local_entry(id, &world, &Default::default(), &Preferences::default());
    assert_eq!(staged, 1);
    let row = imports.active.expect("the new row");
    if let Some(copy) = imports.entries.iter_mut().find(|entry| entry.id == row) {
        copy.reloading = true;
    }
    assert!(imports.unstage(row));
    let back = imports
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.watch.as_ref())
        .expect("watch back");
    assert!(back.stamp.is_empty(), "checked again");
    imports.entries.retain(|entry| entry.id != row);
    // its row gone another way (uploaded and retired): back too, not removed
    let staged = imports.stage_local_entry(id, &world, &Default::default(), &Preferences::default());
    assert_eq!(staged, 1);
    let row = imports.active.expect("the new row");
    imports.entries.retain(|entry| entry.id != row);
    assert!(imports.sync_twins().is_empty());
    let back = imports.entries.iter().find(|entry| entry.id == id).expect("local preview");
    assert!(back.twin_of.is_none() && !back.staged);
}

#[test]
fn set_local_mesh_auto_reload_updates_staged_watch_owner_and_skips_hidden_twin() {
    let world = world();
    let mut mesh = local(Source::Mesh(Box::new(crate::imports::tests::mesh_fixture())));
    mesh.local_live = true;
    mesh.watch = Some(crate::imports::local::Watch::stamped(vec![mesh.path.clone()]));
    let local_id = mesh.id;
    let mut imports = Imports {
        entries: vec![mesh],
        ..Default::default()
    };
    assert_eq!(
        imports.stage_local_entry(local_id, &world, &Default::default(), &Preferences::default()),
        1
    );
    let row = imports.active.expect("staged row");

    assert_eq!(imports.set_local_mesh_auto_reload(false), 1);
    let copy = imports.entries.iter().find(|e| e.id == row).expect("staged row");
    let twin = imports.entries.iter().find(|e| e.id == local_id).expect("hidden twin");
    assert!(!copy.local_live, "staged watch owner should turn off");
    assert!(!twin.local_live, "hidden twin should remain off");

    assert_eq!(imports.set_local_mesh_auto_reload(true), 1);
    let copy = imports.entries.iter().find(|e| e.id == row).expect("staged row");
    let twin = imports.entries.iter().find(|e| e.id == local_id).expect("hidden twin");
    assert!(copy.local_live, "staged watch owner should turn back on");
    assert!(!twin.local_live, "hidden twin must stay off while staged");
}
