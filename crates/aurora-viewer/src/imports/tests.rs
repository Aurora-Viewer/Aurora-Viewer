use super::*;
use std::path::Path;

#[test]
fn failed_free_material_does_not_cancel_the_rest_of_the_batch() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut first = Entry::new(
        "first.gltf".into(),
        Ok(Source::Material {
            value: Default::default(),
            images: Box::new([None, None, None, None]),
        }),
        Default::default(),
    );
    let mut second = Entry::new(
        "second.gltf".into(),
        Ok(Source::Material {
            value: Default::default(),
            images: Box::new([None, None, None, None]),
        }),
        Default::default(),
    );
    first.status = Status::Preparing;
    second.status = Status::Preparing;
    let first_id = first.id;
    let second_id = second.id;
    let step = |entry: Uuid| Step {
        key: entry,
        entry: Some(entry),
        kind: Kind::Material,
        folder: Uuid::nil(),
        name: "material".into(),
        description: String::new(),
        source: Source::Material {
            value: Default::default(),
            images: Box::new([None, None, None, None]),
        },
        options: Default::default(),
        sound_options: Default::default(),
        cost: 0,
        permissions: Default::default(),
    };
    let request = Uuid::new_v4();
    let mut imports = Imports {
        entries: vec![first, second],
        current: Some((request, step(first_id))),
        queue: VecDeque::from([step(second_id)]),
        batch: 2,
        ..Default::default()
    };
    assert_eq!(imports.upload_progress(), (0, 2));

    imports.uploaded(request, Err(Error::Unknown));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(matches!(imports.entries[1].status, Status::Preparing));
    assert_eq!(imports.upload_progress(), (1, 2), "a refused row is behind too");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(imports.current.as_ref().and_then(|(_, step)| step.entry), Some(second_id));
    assert!(matches!(imports.entries[1].status, Status::Preparing));
}

fn material_step(entry: &Entry, options: import_texture::Options, images: Box<[Option<LocalImage>; 4]>) -> Step {
    Step {
        key: entry.id,
        entry: Some(entry.id),
        kind: Kind::Material,
        folder: Uuid::nil(),
        name: entry.name.clone(),
        description: String::new(),
        source: Source::Material {
            value: Default::default(),
            images,
        },
        options,
        sound_options: Default::default(),
        cost: 0,
        permissions: Default::default(),
    }
}

fn map_step(map: &LocalImage, options: import_texture::Options, cost: i32) -> Step {
    Step {
        key: map.upload_key(options),
        entry: None,
        kind: Kind::Texture,
        folder: Uuid::nil(),
        name: map.name.clone(),
        description: String::new(),
        source: Source::Texture(map.pixels.clone()),
        options,
        sound_options: Default::default(),
        cost,
        permissions: Default::default(),
    }
}

/// A paid texture whose upload is under way, with one more waiting behind it.
fn paid_texture_batch() -> (Imports, Uuid) {
    let texture = |name: &str| {
        let mut entry = Entry::new(name.into(), Ok(Source::Texture(image(16, 16))), Default::default());
        entry.status = Status::Preparing;
        entry
    };
    let step = |entry: &Entry| Step {
        key: entry.id,
        entry: Some(entry.id),
        kind: Kind::Texture,
        folder: Uuid::nil(),
        name: entry.name.clone(),
        description: String::new(),
        source: Source::Texture(image(16, 16)),
        options: Default::default(),
        sound_options: Default::default(),
        cost: 10,
        permissions: Default::default(),
    };
    let (failing, waiting) = (texture("failing.png"), texture("waiting.png"));
    let request = Uuid::new_v4();
    let imports = Imports {
        choice: Choice::Bulk,
        current: Some((request, step(&failing))),
        queue: VecDeque::from([step(&waiting)]),
        entries: vec![failing, waiting],
        ..Default::default()
    };
    (imports, request)
}

#[test]
fn a_failed_upload_leaves_the_files_added_after_it_priced() {
    let (mut imports, request) = paid_texture_batch();

    imports.uploaded(request, Err(Error::Unknown));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(
        !imports.entries[0].selected,
        "the failed row is left out, like a file that could not be read"
    );
    assert!(matches!(imports.entries[1].status, Status::Cancelled));

    imports.entries.push(Entry::new(
        "later.png".into(),
        Ok(Source::Texture(image(16, 16))),
        Default::default(),
    ));
    assert_eq!(imports.total(&prices()), Some(10), "only the new file is priced");
    // "Resume remaining files"
    imports.entries[1].status = Status::Ready;
    assert_eq!(
        imports.total(&prices()),
        Some(20),
        "the file that waited behind the failure counts again"
    );
}

#[test]
fn a_material_whose_free_map_failed_is_left_out_while_the_batch_goes_on() {
    let (mut imports, request, _, _) = failed_map_batch(0);

    imports.uploaded(request, Err(Error::Unknown));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(!imports.entries[0].selected);
    assert!(imports.entries[1].selected && matches!(imports.entries[1].status, Status::Preparing));
}

#[test]
fn restoring_a_failed_upload_selects_it_again() {
    let (mut imports, request) = paid_texture_batch();

    imports.uploaded(request, Err(Error::Unknown));
    let failed = imports.entries[0].id;
    imports.restore_draft(failed);
    assert!(imports.entries[0].selected && matches!(imports.entries[0].status, Status::Ready));
    assert_eq!(imports.total(&prices()), Some(10));
}

#[test]
fn restoring_a_draft_left_unselected_by_hand_keeps_it_unselected() {
    let mut imports = Imports::default();
    // (a reload that fails keeps the row's last source and its selection)
    let mut entry = Entry::new("edited.png".into(), Ok(Source::Texture(image(16, 16))), Default::default());
    entry.selected = false;
    entry.status = Status::Error("Invalid".into());
    let id = entry.id;
    imports.entries.push(entry);
    imports.restore_draft(id);
    assert!(matches!(imports.entries[0].status, Status::Ready));
    assert!(!imports.entries[0].selected);
}

#[test]
fn a_failed_row_selected_by_hand_still_blocks_the_price() {
    let (mut imports, request) = paid_texture_batch();

    imports.uploaded(request, Err(Error::Unknown));
    imports.entries.push(Entry::new(
        "later.png".into(),
        Ok(Source::Texture(image(16, 16))),
        Default::default(),
    ));
    imports.entries[0].selected = true;
    assert_eq!(imports.total(&prices()), None);
}

/// A checked draft read again (Refresh noticed a save) holds the price
/// until it is back: Pay never starts without it.
#[test]
fn a_checked_draft_reloading_holds_the_price() {
    let mut imports = Imports::default();
    for name in ["a.png", "b.png"] {
        imports
            .entries
            .push(Entry::new(name.into(), Ok(Source::Texture(image(16, 16))), Default::default()));
    }
    let priced = imports.total(&prices());
    assert!(priced.is_some());
    imports.entries[1].reloading = true;
    imports.entries[1].status = Status::Preparing;
    assert_eq!(imports.total(&prices()), None);
    imports.entries[1].selected = false;
    assert!(imports.total(&prices()).is_some(), "unchecked: the others are priced");
    imports.entries[1].selected = true;
    imports.entries[1].reloading = false;
    imports.entries[1].status = Status::Ready;
    assert_eq!(imports.total(&prices()), priced, "back");
}

/// A default material whose cached options still say 2K follows the shared 1K
/// limit: failure must find it with the same effective map key as the upload.
fn failed_map_batch(map_cost: i32) -> (Imports, Uuid, Uuid, Uuid) {
    let map = files::local_image((*image(2048, 2048)).clone(), "map".into());
    let options = import_texture::Options {
        max_width: 2048,
        max_height: 2048,
        ..Default::default()
    };
    let with_map = Box::new([Some(map.clone()), None, None, None]);
    let mut dependent = Entry::new(
        "dependent.gltf".into(),
        Ok(Source::Material {
            value: Default::default(),
            images: with_map.clone(),
        }),
        options,
    );
    let mut independent = Entry::new(
        "independent.gltf".into(),
        Ok(Source::Material {
            value: Default::default(),
            images: Box::new([None, None, None, None]),
        }),
        options,
    );
    dependent.status = Status::Preparing;
    independent.status = Status::Preparing;
    let (dependent_id, independent_id) = (dependent.id, independent.id);
    let mut imports = Imports {
        choice: Choice::Bulk,
        load_preferences: Preferences {
            limit_texture_size: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let capped = imports.options(&dependent);
    assert_ne!(
        map.upload_key(capped),
        map.upload_key(options),
        "the test needs the 1K cap to change the key"
    );
    let request = Uuid::new_v4();
    imports.queue = VecDeque::from([
        material_step(&dependent, capped, with_map),
        material_step(&independent, capped, Box::new([None, None, None, None])),
    ]);
    imports.entries = vec![dependent, independent];
    imports.current = Some((request, map_step(&map, capped, map_cost)));
    (imports, request, dependent_id, independent_id)
}

#[test]
fn failed_material_map_only_fails_materials_that_depend_on_it() {
    let (mut imports, request, dependent_id, independent_id) = failed_map_batch(0);

    imports.uploaded(request, Err(Error::Unknown));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(matches!(imports.entries[1].status, Status::Preparing));
    assert!(!imports.queue.iter().any(|step| step.entry == Some(dependent_id)));
    assert_eq!(
        imports.queue.iter().map(|step| step.entry).collect::<Vec<_>>(),
        vec![Some(independent_id)]
    );
}

#[test]
fn a_price_change_on_a_free_map_still_stops_the_batch() {
    let (mut imports, request, _, _) = failed_map_batch(0);

    imports.uploaded(request, Err(Error::PriceChanged(Some(10))));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(matches!(imports.entries[1].status, Status::Cancelled));
    assert!(imports.queue.is_empty());
}

#[test]
fn a_failed_paid_map_still_stops_the_batch() {
    let (mut imports, request, _, _) = failed_map_batch(10);

    imports.uploaded(request, Err(Error::Unknown));
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(matches!(imports.entries[1].status, Status::Cancelled));
    assert!(imports.queue.is_empty());
}

#[test]
fn a_free_map_that_cannot_be_encoded_only_fails_the_materials_that_use_it() {
    let (mut imports, _, dependent_id, independent_id) = failed_map_batch(0);

    assert!(imports.encoded(Err("the image could not be encoded".into())).is_none());
    assert!(imports.current.is_none());
    assert!(matches!(&imports.entries[0].status, Status::Error(reason) if reason == "the image could not be encoded"));
    assert!(matches!(imports.entries[1].status, Status::Preparing));
    assert!(!imports.queue.iter().any(|step| step.entry == Some(dependent_id)));
    assert_eq!(
        imports.queue.iter().map(|step| step.entry).collect::<Vec<_>>(),
        vec![Some(independent_id)]
    );
}

#[test]
fn a_paid_map_that_cannot_be_encoded_still_stops_the_batch() {
    let (mut imports, _, _, _) = failed_map_batch(10);

    assert!(imports.encoded(Err("the image could not be encoded".into())).is_none());
    assert!(matches!(imports.entries[0].status, Status::Error(_)));
    assert!(matches!(imports.entries[1].status, Status::Cancelled));
    assert!(imports.queue.is_empty());
}

#[test]
fn an_encoded_map_is_sent_with_its_request() {
    let (mut imports, request, _, _) = failed_map_batch(0);

    let command = imports.encoded(Ok(vec![1, 2, 3]));
    assert!(matches!(
        command,
        Some(aurora_net::NetCommand::UploadAsset { request: sent, upload }) if sent == request && upload.data == [1, 2, 3] && upload.kind == Kind::Texture
    ));
    assert!(imports.current.is_some(), "the step waits for its upload result");
    assert_eq!(imports.queue.len(), 2);
}

#[test]
fn protected_upload_defaults_survive_loading_locking_and_queueing_every_asset_type() {
    use crate::world::inventory::actions;
    use aurora_net::inventory::{InvFolder, mesh_upload::Quote};

    for lock_parent in [false, true] {
        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory.root = Uuid::from_u128(1);
        world.balance = Some(1000);
        let mut inventory = crate::ui::inventory::InventoryPreferences::default();
        let mut folders = vec![InvFolder {
            id: world.inventory.root,
            name: "Inventory".into(),
            type_default: 8,
            ..Default::default()
        }];
        let kinds = [Kind::Texture, Kind::Sound, Kind::Animation, Kind::Mesh, Kind::Material];
        for kind in kinds {
            let slot = kind.folder_slot() as u128;
            let parent = Uuid::from_u128(10 + slot);
            let destination = Uuid::from_u128(20 + slot);
            for (id, parent, type_default) in [
                (parent, world.inventory.root, -1),
                (destination, parent, -1),
                (Uuid::from_u128(30 + slot), world.inventory.root, kind.asset_type()),
            ] {
                folders.push(InvFolder {
                    id,
                    parent,
                    name: format!("Folder {id}"),
                    type_default,
                    ..Default::default()
                });
            }
            inventory.upload_folders[kind.folder_slot()] = destination;
        }
        world.inventory.created_folders(folders);
        let animation = demo::tail_animation();
        let sources = [
            Source::Texture(image(4, 4)),
            Source::Sound(Arc::new(Sound {
                source_channels: 1,
                source_bits: Some(16),
                mono: vec![0.0; 44100],
            })),
            Source::Animation {
                bytes: Arc::new(aurora_assets::import_animation::encode(&animation).expect("animation")),
                animation: Arc::new(animation),
                bvh: None,
            },
            Source::Mesh(Box::new(mesh_fixture())),
            Source::Material {
                value: Default::default(),
                images: Box::new([Some(files::local_image((*image(8, 8)).clone(), "Map".into())), None, None, None]),
            },
        ];
        let entries = sources
            .into_iter()
            .enumerate()
            .map(|(i, source)| Entry::new(format!("Asset {i}").into(), Ok(source), Default::default()))
            .collect();
        let mut imports = Imports {
            choice: Choice::Bulk,
            ..Default::default()
        };
        let request = Uuid::new_v4();
        imports.pending_files = Some(request);
        imports.tx.send(Worker::Loaded(request, entries)).expect("loaded assets");
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        imports.poll(&ctx, &jobs, &world, &inventory);
        assert_eq!(imports.entries.len(), kinds.len());
        for entry in &imports.entries {
            let kind = entry.source.as_ref().expect("source").kind();
            assert_eq!(entry.folder, inventory.upload_folders[kind.folder_slot()]);
        }
        let quote = Uuid::new_v4();
        if let Some(Source::Mesh(draft)) = &mut imports.entries[3].source {
            draft.quote = Some(Quote {
                token: quote,
                cost: 20,
                data: Default::default(),
            });
        }
        // Reproduce #1981: choose the destinations first, then lock them.
        for kind in kinds {
            let destination = inventory.upload_folders[kind.folder_slot()];
            let locked = if lock_parent {
                actions::parent(&world.inventory, destination).expect("parent")
            } else {
                destination
            };
            inventory.protected.insert(locked);
            assert!(!actions::removable(&world.inventory, locked, &inventory.protected));
        }
        let inventory = serde_json::from_slice(&serde_json::to_vec(&inventory).expect("save settings")).expect("restore settings");
        imports.sync_destinations(&Preferences::default(), &world, &inventory);
        let Some(Source::Mesh(draft)) = &imports.entries[3].source else {
            panic!("mesh")
        };
        assert_eq!(draft.quote.as_ref().expect("unchanged destination keeps quote").token, quote);
        assert!(imports.folder_plan_ready(&world));
        imports.start(&world, &inventory, &Preferences::default(), &prices());
        assert_eq!(imports.queue.len(), 6, "five assets and the material map: {}", imports.message);
        for step in &imports.queue {
            let expected = inventory.upload_folders[step.kind.folder_slot()];
            assert_eq!(step.folder, expected, "{:?}, locked parent: {lock_parent}", step.kind);
            assert_ne!(Some(step.folder), actions::system(&world.inventory, step.kind.asset_type()));
        }
    }
}

#[test]
fn protected_upload_defaults_still_reject_missing_and_restricted_destinations() {
    use aurora_net::inventory::InvFolder;
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.inventory.root = Uuid::from_u128(1);
    let mut inventory = crate::ui::inventory::InventoryPreferences::default();
    world.inventory.created_folders(vec![InvFolder {
        id: world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    for kind in [Kind::Texture, Kind::Sound, Kind::Animation, Kind::Mesh, Kind::Material] {
        let fallback = Uuid::from_u128(10 + kind.folder_slot() as u128);
        world.inventory.created_folders(vec![InvFolder {
            id: fallback,
            parent: world.inventory.root,
            name: "System".into(),
            type_default: kind.asset_type(),
            ..Default::default()
        }]);
        for folder_type in [-1, 14, 46, 48, 50] {
            let forbidden = Uuid::new_v4();
            let child = Uuid::new_v4();
            world.inventory.created_folders(vec![
                InvFolder {
                    id: forbidden,
                    parent: world.inventory.root,
                    name: "Restricted".into(),
                    type_default: folder_type,
                    ..Default::default()
                },
                InvFolder {
                    id: child,
                    parent: forbidden,
                    name: "Child".into(),
                    type_default: -1,
                    ..Default::default()
                },
            ]);
            if folder_type == -1 {
                world.inventory.folders.get_mut(&forbidden).expect("library").library = true;
                world.inventory.folders.get_mut(&child).expect("library child").library = true;
            }
            for destination in [Uuid::nil(), Uuid::new_v4(), forbidden, child] {
                inventory.upload_folders[kind.folder_slot()] = destination;
                inventory.protected.insert(destination);
                assert_eq!(
                    Imports::default_folder(&world, &inventory, kind),
                    fallback,
                    "{kind:?}, folder type {folder_type}"
                );
            }
            world.inventory.folders.remove(&child);
            world.inventory.folders.remove(&forbidden);
        }
    }
}

#[test]
fn restricted_text_uploads_clean_generated_labels_without_changing_local_paths() {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.inventory.root = Uuid::from_u128(1);
    world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: world.inventory.root,
        parent: Uuid::nil(),
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    world.balance = Some(1000);
    let mut imports = Imports::default();
    for file in ["Été.png", "桜.png"] {
        let mut entry = Entry::new(file.into(), Ok(Source::Texture(image(16, 16))), Default::default());
        entry.folder = world.inventory.root;
        assert_eq!(entry.path, PathBuf::from(file));
        assert_eq!(
            entry.name,
            crate::text_validation::generated_name(Path::new(file).file_stem().expect("stem").to_str().expect("UTF-8"), 63)
        );
        assert!(crate::text_validation::Policy::PrintableNoPipe.accepts(&entry.name));
        imports.entries.push(entry);
    }
    imports.start(&world, &Default::default(), &Default::default(), &prices());
    assert_eq!(imports.queue.len(), 2, "{}", imports.message);
    assert_eq!(imports.entries[0].path, PathBuf::from("Été.png"));
    assert_eq!(imports.entries[1].path, PathBuf::from("桜.png"));
}

#[test]
fn authored_native_animation_opens_the_normal_inspector_without_starting_or_charging_an_upload() {
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let animation = Animation {
        base_priority: 3,
        duration: 1.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 1.0,
        looping: true,
        ends_after: None,
        ease_in: 0.2,
        ease_out: 0.3,
        hand_pose: 0,
        joints: vec![aurora_assets::anim::JointMotion {
            joint_name: "mHead".into(),
            priority: 5,
            rot_keys: vec![aurora_assets::anim::RotKey {
                time: 0.0,
                rotation: glam::Quat::IDENTITY,
            }],
            pos_keys: Vec::new(),
        }],
    };
    let bytes = Arc::new(aurora_assets::import_animation::encode(&animation).unwrap());
    let animation = Arc::new(aurora_assets::anim::parse_animation_upload(&bytes).unwrap());
    let mut imports = Imports::default();
    imports.authored_animation(
        &world,
        &crate::ui::inventory::InventoryPreferences::default(),
        "Authored".into(),
        bytes.clone(),
        animation,
    );
    assert!(imports.open);
    assert_eq!(imports.choice, Choice::Bulk);
    assert_eq!(imports.entries.len(), 1);
    let entry = &imports.entries[0];
    assert_eq!(imports.active, Some(entry.id));
    assert!(matches!(entry.status, Status::Ready));
    let Some(Source::Animation {
        bytes: stored,
        animation,
        bvh: None,
    }) = &entry.source
    else {
        panic!("native source")
    };
    assert_eq!(**stored, *bytes);
    assert_eq!(animation.joints[0].priority, 5);
    assert!(imports.queue.is_empty());
    assert!(imports.current.is_none());
    assert!(!imports.confirm);
    assert_eq!(imports.spent, 0);
}
use std::time::{Duration, Instant};

#[test]
fn image_size_limit_defaults_to_2k_and_loaded_textures_and_materials_follow_the_latest_choice() {
    let mut prefs: Preferences = serde_json::from_str(r#"{"max_width":1024,"max_height":1024}"#).expect("old settings");
    assert!(
        !prefs.limit_texture_size,
        "the old implicit size limit is not an explicit new choice"
    );
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports::default();
    for limit in [false, true, false] {
        let previous = imports.entries.len();
        imports.sync_image_limits(&prefs);
        let request = Uuid::new_v4();
        imports.pending_files = Some(request);
        let loaded = vec![
            Entry::new("large.png".into(), Ok(Source::Texture(image(2048, 1024))), Default::default()),
            Entry::new("small.png".into(), Ok(Source::Texture(image(240, 180))), Default::default()),
            Entry::new("rounded.png".into(), Ok(Source::Texture(image(1100, 900))), Default::default()),
            Entry::new(
                "material.gltf".into(),
                Ok(Source::Material {
                    value: PbrMaterial::default(),
                    images: Box::new([
                        Some(files::local_image((*image(2048, 1024)).clone(), "Base color".into())),
                        None,
                        None,
                        None,
                    ]),
                }),
                Default::default(),
            ),
        ];
        imports.tx.send(Worker::Loaded(request, loaded)).expect("loaded files");
        // The user can change the choice while the file worker is running.
        prefs.limit_texture_size = limit;
        imports.sync_image_limits(&prefs);
        assert!(imports.poll(&ctx, &jobs, &world, &Default::default()).is_empty());
        let maximum = if limit { 1024 } else { 2048 };
        for entry in &imports.entries {
            assert_eq!(entry.image_size_limit, ImageSizeLimit::Default);
            assert_eq!(
                (entry.options.max_width, entry.options.max_height),
                (maximum, maximum),
                "existing and newly loaded defaults follow the shared limit"
            );
        }
        let added = &imports.entries[previous..];
        assert_eq!((added[0].options.max_width, added[0].options.max_height), (maximum, maximum));
        assert_eq!(
            added[1].source.as_ref().expect("small image").dimensions(added[1].options),
            (256, 128)
        );
        assert_eq!(
            added[2].source.as_ref().expect("rounded image").dimensions(added[2].options),
            if limit { (1024, 512) } else { (1024, 1024) }
        );
        assert_eq!((added[3].options.max_width, added[3].options.max_height), (maximum, maximum));
        let Some(Source::Material { images, .. }) = &added[3].source else {
            panic!("material source")
        };
        let map = images[0].as_ref().expect("base color map");
        assert_eq!(
            import_texture::dimensions(map.pixels.width, map.pixels.height, added[3].options),
            (maximum, maximum / 2),
            "the same shared limit controls material maps"
        );
        prefs.limit_texture_size = limit;
        prefs = serde_json::from_slice(&serde_json::to_vec(&prefs).expect("save preferences")).expect("restore preferences");
        assert_eq!(prefs.limit_texture_size, limit);
    }
}

#[test]
fn individual_image_limits_override_the_shared_choice_in_both_directions_for_every_type() {
    let pixels = image(4096, 2048);
    let material = Source::Material {
        value: PbrMaterial::default(),
        images: Box::new([Some(files::local_image((*pixels).clone(), "Map".into())), None, None, None]),
    };
    let mut imports = Imports::default();
    for source in [Source::Texture(pixels.clone()), material] {
        for limit in [ImageSizeLimit::Default, ImageSizeLimit::Size1024, ImageSizeLimit::Size2048] {
            let mut entry = Entry::new("image".into(), Ok(source.clone()), Default::default());
            entry.image_size_limit = limit;
            imports.entries.push(entry);
        }
    }
    for shared in [true, false, true] {
        let prefs = Preferences {
            limit_texture_size: shared,
            ..Default::default()
        };
        imports.sync_image_limits(&prefs);
        for choice in [Choice::Bulk, Choice::Texture, Choice::Material, Choice::Local] {
            imports.with_choice(choice, |imports| {
                for entry in &imports.entries {
                    let expected = match entry.image_size_limit {
                        ImageSizeLimit::Default => {
                            if shared {
                                1024
                            } else {
                                2048
                            }
                        }
                        ImageSizeLimit::Size512 => 512,
                        ImageSizeLimit::Size1024 => 1024,
                        ImageSizeLimit::Size2048 => 2048,
                    };
                    let options = imports.options(entry);
                    assert_eq!((options.max_width, options.max_height), (expected, expected));
                    assert_eq!(entry.options, options);
                    let source = match entry.source.as_ref().expect("source") {
                        Source::Texture(source) => source,
                        Source::Material { images, .. } => &images[0].as_ref().expect("map").pixels,
                        _ => unreachable!(),
                    };
                    assert_eq!(
                        (source.width, source.height),
                        (4096, 2048),
                        "retain original detail for later choices"
                    );
                    assert_eq!(
                        import_texture::dimensions(source.width, source.height, options),
                        (expected, expected / 2)
                    );
                }
            });
        }
    }
}

#[test]
fn changing_the_shared_limit_refreshes_default_previews_and_textured_mesh_quotes_only_once() {
    let ctx = egui::Context::default();
    let mut texture = Entry::new(
        "image.png".into(),
        Ok(Source::Texture(image(2048, 1024))),
        Preferences::default().texture(),
    );
    texture.preview = Some(ctx.load_texture(
        "old-preview",
        egui::ColorImage::from_rgba_unmultiplied([1, 1], &[255; 4]),
        Default::default(),
    ));
    texture.local = true;
    texture.preview_generation = 7;
    texture.local_generation = 7;
    let mut fixed = Entry::new(
        "fixed.png".into(),
        Ok(Source::Texture(image(2048, 1024))),
        Preferences::default().texture(),
    );
    fixed.image_size_limit = ImageSizeLimit::Size2048;
    let mut mesh = mesh_fixture();
    mesh.options.textures = true;
    let token = Uuid::new_v4();
    mesh.quote = Some(aurora_net::inventory::mesh_upload::Quote {
        token,
        cost: 20,
        data: aurora_llsd::Llsd::Undef,
    });
    let mesh = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(mesh))),
        Preferences::default().texture(),
    );
    let mut imports = Imports {
        entries: vec![texture, fixed, mesh],
        ..Default::default()
    };
    let prefs = Preferences {
        limit_texture_size: true,
        ..Default::default()
    };
    imports.sync_image_limits(&prefs);
    assert_eq!(imports.entries[0].preview_generation, 8);
    assert!(
        imports.entries[0].preview.is_none(),
        "the 2D preview loader must request the resized image"
    );
    assert_eq!(imports.entries[0].local_generation, 7, "the live local image needs republishing");
    assert_eq!(imports.entries[1].preview_generation, 0, "explicit 2K stays unchanged");
    assert_eq!(imports.entries[2].preview_generation, 1);
    let Some(Source::Mesh(mesh)) = &imports.entries[2].source else {
        panic!("mesh")
    };
    assert!(mesh.quote.is_none());
    assert_eq!(imports.discarded_quotes, vec![token]);
    imports.sync_image_limits(&prefs);
    assert_eq!(imports.entries[0].preview_generation, 8);
    assert_eq!(imports.entries[2].preview_generation, 1);
    assert_eq!(imports.discarded_quotes, vec![token]);
}

#[test]
fn changing_the_image_limit_retires_a_pending_mesh_quote_even_without_texture_uploads() {
    use std::sync::atomic::Ordering;

    let ctx = egui::Context::default();
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut mesh = mesh_fixture();
    mesh.options.textures = false;
    let request = Uuid::new_v4();
    mesh.pending = Some(request);
    let cancelled = mesh.cancel.clone();
    let entry = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(mesh))),
        Preferences::default().texture(),
    );
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    assert!(!imports.busy(), "the shared limit is editable while a fee query is pending");
    imports.sync_image_limits(&Preferences {
        limit_texture_size: true,
        ..Default::default()
    });
    assert!(cancelled.load(Ordering::Relaxed), "stop preparation at the previous limit");
    assert_eq!(imports.entries[0].preview_generation, 1);
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(
        draft.pending.is_none(),
        "a discarded generation must not leave fee calculation stuck"
    );
    assert!(
        !draft.cancel.load(Ordering::Relaxed),
        "new fee calculation has a fresh cancellation flag"
    );
    assert_eq!(imports.discarded_quotes, [request], "the session is told to drop the old request");

    imports
        .tx
        .send(Worker::MeshPrepared(id, request, Err("Cancelled old preparation".into())))
        .expect("late worker reply");
    assert!(imports.poll(&ctx, &jobs, &world, &Default::default()).is_empty());
    assert!(imports.message.is_empty(), "late work cannot report an error on the current draft");

    let next = Uuid::new_v4();
    let Some(Source::Mesh(draft)) = &mut imports.entries[0].source else {
        panic!("mesh")
    };
    draft.pending = Some(next);
    let token = Uuid::new_v4();
    imports.mesh_quoted(
        next,
        Ok(aurora_net::inventory::mesh_upload::Quote {
            token,
            cost: 10,
            data: aurora_llsd::Llsd::Undef,
        }),
    );
    imports.sync_image_limits(&Preferences::default());
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.pending.is_none());
    assert_eq!(draft.quote.as_ref().expect("new fee query succeeded").token, token);
    assert_eq!(
        imports.discarded_quotes,
        [request],
        "a completed geometry-only quote remains usable"
    );
}

#[test]
fn a_fee_reply_survives_a_change_of_view_and_a_retired_request_still_does_not() {
    let ctx = egui::Context::default();
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut mesh = mesh_fixture();
    let request = Uuid::new_v4();
    mesh.pending = Some(request);
    let entry = Entry::new(
        "mesh.dae".into(),
        Ok(Source::Mesh(Box::new(mesh))),
        Preferences::default().texture(),
    );
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    // another level or the physics shown: the preview rebuilds, nothing
    // sent changes
    imports.entries[0].invalidate_preview();
    imports
        .tx
        .send(Worker::MeshPrepared(id, request, Err("no hull".into())))
        .expect("worker reply");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let Some(Source::Mesh(draft)) = &mut imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.pending.is_none(), "the reply is taken, the fee no longer waits");
    assert_eq!(imports.message, "no hull");
    assert_eq!(draft.quote_error.as_deref(), Some("no hull"), "the Land impact card says why");
    // the answer from Second Life likewise
    let asked = Uuid::new_v4();
    draft.pending = Some(asked);
    imports.entries[0].invalidate_preview();
    let token = Uuid::new_v4();
    imports.mesh_quoted(
        asked,
        Ok(aurora_net::inventory::mesh_upload::Quote {
            token,
            cost: 10,
            data: aurora_llsd::Llsd::Undef,
        }),
    );
    let Some(Source::Mesh(draft)) = &mut imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.pending.is_none());
    assert_eq!(draft.quote.as_ref().expect("the answer is kept").token, token);
    // a change to what is sent retires the request: its answer is dropped
    let retired = Uuid::new_v4();
    draft.pending = Some(retired);
    draft.invalidate_quote();
    imports.mesh_quoted(
        retired,
        Ok(aurora_net::inventory::mesh_upload::Quote {
            token: Uuid::new_v4(),
            cost: 10,
            data: aurora_llsd::Llsd::Undef,
        }),
    );
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.quote.is_none(), "an answer for what is no longer sent is not shown");
}

#[test]
fn material_map_file_results_survive_image_limit_changes_and_prepare_at_the_current_limit() {
    let ctx = egui::Context::default();
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let map = files::local_image((*image(4096, 128)).clone(), "Large map".into());
    for (choice, maximum) in [(ImageSizeLimit::Default, 1024), (ImageSizeLimit::Size2048, 2048)] {
        let mut entry = Entry::new(
            "material.gltf".into(),
            Ok(Source::Material {
                value: Default::default(),
                images: Box::new([None, None, None, None]),
            }),
            Preferences::default().texture(),
        );
        let id = entry.id;
        let request = entry.begin_map_file_request(0).expect("start file selection");
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        imports.sync_image_limits(&Preferences {
            limit_texture_size: true,
            ..Default::default()
        });
        imports.entries[0].image_size_limit = choice;
        imports.entries[0].sync_image_size(true);
        assert_ne!(imports.entries[0].preview_generation, 0);
        imports
            .tx
            .send(Worker::Map(id, request, 0, Ok(Some(map.clone())), Vec::new()))
            .expect("file decoded");
        assert!(imports.poll(&ctx, &jobs, &world, &Default::default()).is_empty());
        let entry = &imports.entries[0];
        assert!(entry.material_map_requests[0].is_none());
        let Some(Source::Material { images, .. }) = &entry.source else {
            panic!("material")
        };
        let accepted = images[0]
            .as_ref()
            .expect("changing the size limit must not discard a selected file");
        assert!(Arc::ptr_eq(&accepted.pixels, &map.pixels));
        let prepared = import_texture::prepare(&accepted.pixels, imports.options(entry)).expect("prepare at current limit");
        assert_eq!((prepared.width, prepared.height), (maximum, maximum / 32));
    }
}

#[test]
fn material_map_file_requests_are_per_slot_and_stale_results_cannot_replace_later_choices() {
    let ctx = egui::Context::default();
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let source = || Source::Material {
        value: Default::default(),
        images: Box::new([None, None, None, None]),
    };
    let mut entry = Entry::new("material.gltf".into(), Ok(source()), Preferences::default().texture());
    let id = entry.id;
    let first = entry.begin_map_file_request(0).expect("first file");
    let latest = entry.begin_map_file_request(0).expect("replacement file");
    let other_slot = entry.begin_map_file_request(1).expect("independent normal map");
    let map = files::local_image((*image(16, 16)).clone(), "Chosen map".into());
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    for result in [Ok(Some(map.clone())), Ok(None), Err("Obsolete failure".into())] {
        imports
            .tx
            .send(Worker::Map(id, first, 0, result, Vec::new()))
            .expect("obsolete reply");
    }
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(imports.entries[0].material_map_requests[0], Some(latest));
    assert!(imports.message.is_empty());
    imports
        .tx
        .send(Worker::Map(id, other_slot, 1, Ok(Some(map.clone())), Vec::new()))
        .expect("normal map");
    imports
        .tx
        .send(Worker::Map(id, latest, 0, Ok(Some(map.clone())), Vec::new()))
        .expect("base map");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let Some(Source::Material { images, .. }) = &imports.entries[0].source else {
        panic!("material")
    };
    assert!(
        images[0].is_some() && images[1].is_some(),
        "one slot's preview revision must not cancel another slot"
    );

    for replacement in [Uuid::new_v4(), Uuid::nil()] {
        let old = imports.entries[0].begin_map_file_request(0).expect("pending file");
        imports.select_map(id, 0, replacement);
        imports
            .tx
            .send(Worker::Map(id, old, 0, Ok(Some(map.clone())), Vec::new()))
            .expect("late file");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        let Some(Source::Material { value, images }) = &imports.entries[0].source else {
            panic!("material")
        };
        assert_eq!(value.base_color_texture, (!replacement.is_nil()).then_some(replacement));
        assert!(images[0].is_none(), "replacement or removal wins over an older selected file");
    }

    let old = imports.entries[0].begin_map_file_request(0).expect("file before reload");
    imports
        .tx
        .send(Worker::Reloaded(
            id,
            Ok(vec![Entry::new(
                "material.gltf".into(),
                Ok(source()),
                Preferences::default().texture(),
            )]),
        ))
        .expect("reload with the same map contents");
    imports
        .tx
        .send(Worker::Map(id, old, 0, Ok(Some(map)), Vec::new()))
        .expect("file from before reload");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(imports.entries[0].material_map_requests.iter().all(Option::is_none));
    let Some(Source::Material { images, .. }) = &imports.entries[0].source else {
        panic!("material")
    };
    assert!(images.iter().all(Option::is_none));

    let current = imports.entries[0].begin_map_file_request(0).expect("cancelled dialog");
    imports
        .tx
        .send(Worker::Map(id, current, 0, Ok(None), Vec::new()))
        .expect("cancel current selection");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(imports.entries[0].material_map_requests[0].is_none());
}

#[test]
fn material_image_overrides_control_encoded_upload_dimensions_deduplication_and_price() {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.balance = Some(1000);
    world.inventory.root = Uuid::from_u128(720);
    world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: world.inventory.root,
        type_default: 8,
        name: "Inventory".into(),
        ..Default::default()
    }]);
    let shared = files::local_image((*image(4096, 2048)).clone(), "Shared map".into());
    let mut existing = files::local_image((*image(4, 4)).clone(), "Existing map".into());
    existing.asset = Some(Uuid::new_v4());
    let source = Source::Material {
        value: PbrMaterial::default(),
        images: Box::new([Some(shared), Some(existing), None, None]),
    };
    let prefs = Preferences {
        limit_texture_size: true,
        ..Default::default()
    };
    let mut imports = Imports::default();
    for (name, limit) in [
        ("Small", ImageSizeLimit::Size1024),
        ("Large", ImageSizeLimit::Size2048),
        ("Default", ImageSizeLimit::Default),
    ] {
        let mut entry = Entry::new(name.into(), Ok(source.clone()), prefs.texture());
        entry.folder = world.inventory.root;
        entry.image_size_limit = limit;
        imports.entries.push(entry);
    }
    imports.sync_image_limits(&prefs);
    assert_eq!(imports.total(&prices()), Some(50));
    assert!(imports.has_shared_textures());
    imports.start(&world, &Default::default(), &prefs, &prices());
    assert!(imports.message.is_empty(), "{}", imports.message);
    let maps: Vec<_> = imports.queue.iter().filter(|step| step.kind == Kind::Texture).collect();
    assert_eq!(
        maps.len(),
        2,
        "default 1K shares its upload; explicit 2K and existing assets stay distinct"
    );
    assert_eq!(maps.iter().map(|step| step.cost).sum::<i32>(), 50);
    for (step, expected) in maps.into_iter().zip([(1024, 512), (2048, 1024)]) {
        let bytes = files::encode(&step.source, step.options, step.sound_options).expect("encode material map");
        let image = aurora_assets::decode_j2k(&bytes, 0).expect("decode uploaded map");
        assert_eq!((image.width, image.height), expected);
    }
    assert_eq!(imports.queue.iter().filter(|step| step.kind == Kind::Material).count(), 3);
}

#[test]
fn per_type_permissions_preserve_old_settings_and_transfer_without_copy() {
    use aurora_net::build::perm;
    use permissions::NextOwner;
    let mut prefs: Preferences =
        serde_json::from_str(r#"{"next_modify":true,"next_copy":true,"next_transfer":false}"#).expect("old settings");
    let old = prefs.permissions();
    for kind in [Kind::Texture, Kind::Sound, Kind::Animation, Kind::Mesh, Kind::Material] {
        assert_eq!(
            prefs.permissions_for(kind),
            old,
            "old common rights migrate without changing any type"
        );
    }
    prefs.permissions_by_type.set(
        Kind::Texture,
        NextOwner {
            modify: false,
            copy: true,
            transfer: false,
            share_group: None,
            everyone_copy: None,
        },
    );
    prefs.permissions_by_type.set(
        Kind::Mesh,
        NextOwner {
            modify: true,
            copy: false,
            transfer: false,
            share_group: None,
            everyone_copy: None,
        },
    );
    assert_eq!(prefs.permissions_for(Kind::Texture).next_owner, perm::MOVE | perm::COPY);
    assert_eq!(
        prefs.permissions_for(Kind::Mesh).next_owner,
        perm::MOVE | perm::MODIFY | perm::TRANSFER
    );
    assert_eq!(prefs.permissions_for(Kind::Material), old);
    let saved = serde_json::to_vec(&prefs).expect("settings");
    let restored: Preferences = serde_json::from_slice(&saved).expect("saved settings");
    assert_eq!(restored, prefs);
}

#[test]
fn legacy_sharing_migrates_to_each_type_and_new_rows_remain_independent() {
    use aurora_net::build::perm;
    let mut prefs: Preferences = serde_json::from_str(
        r#"{"share_group":true,"everyone_copy":true,"permissions_by_type":{"texture":{"modify":false,"copy":true,"transfer":false}}}"#,
    )
    .expect("legacy sharing");
    for kind in [Kind::Texture, Kind::Sound, Kind::Animation, Kind::Mesh, Kind::Material] {
        assert_eq!(prefs.permissions_for(kind).group, perm::COPY | perm::MOVE | perm::MODIFY);
        assert_eq!(prefs.permissions_for(kind).everyone, perm::COPY);
    }
    let mut sound = prefs.next_owner_for(Kind::Sound);
    sound.share_group = Some(false);
    sound.everyone_copy = Some(false);
    prefs.permissions_by_type.set(Kind::Sound, sound);
    assert_eq!(prefs.permissions_for(Kind::Sound).group, 0);
    assert_eq!(prefs.permissions_for(Kind::Sound).everyone, 0);
    assert_ne!(prefs.permissions_for(Kind::Texture).group, 0);
    assert_ne!(prefs.permissions_for(Kind::Mesh).everyone, 0);
    let restored: Preferences = serde_json::from_slice(&serde_json::to_vec(&prefs).expect("save")).expect("restore");
    assert_eq!(restored, prefs);
}

#[test]
fn mixed_uploads_freeze_each_type_and_material_textures_use_texture_permissions() {
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::{
        build::perm,
        inventory::{InvFolder, mesh_upload::Quote},
    };
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.balance = Some(1000);
    let folder = Uuid::from_u128(700);
    world.inventory.root = folder;
    world.inventory.folders.insert(
        folder,
        Folder {
            info: InvFolder {
                id: folder,
                type_default: 8,
                name: "Inventory".into(),
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    let map = files::local_image((*image(4, 4)).clone(), "material map".into());
    let mut mesh = mesh_fixture();
    mesh.quote = Some(Quote {
        token: Uuid::new_v4(),
        cost: 20,
        data: aurora_llsd::Llsd::Undef,
    });
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    for (name, source) in [
        ("Texture", Source::Texture(image(4, 4))),
        (
            "Sound",
            Source::Sound(Arc::new(Sound {
                source_channels: 1,
                source_bits: Some(16),
                mono: vec![0.8; 44100],
            })),
        ),
        (
            "Material",
            Source::Material {
                value: Default::default(),
                images: Box::new([Some(map), None, None, None]),
            },
        ),
        ("Mesh", Source::Mesh(Box::new(mesh))),
    ] {
        let mut entry = Entry::new(name.into(), Ok(source), Default::default());
        entry.folder = folder;
        if matches!(entry.source, Some(Source::Sound(_))) {
            entry.sound.options = sound::Options {
                gain: 0.5,
                start: 0.25,
                end: Some(0.75),
                ..Default::default()
            };
        }
        imports.entries.push(entry);
    }
    let mut prefs = Preferences::default();
    prefs.permissions_by_type.set(
        Kind::Texture,
        permissions::NextOwner {
            modify: false,
            copy: true,
            transfer: false,
            share_group: None,
            everyone_copy: None,
        },
    );
    prefs.permissions_by_type.set(
        Kind::Material,
        permissions::NextOwner {
            modify: true,
            copy: true,
            transfer: false,
            share_group: Some(false),
            everyone_copy: Some(false),
        },
    );
    prefs.share_group = true;
    prefs.everyone_copy = true;
    imports.start(&world, &Default::default(), &prefs, &prices());
    assert_eq!(
        imports.queue.len(),
        5,
        "four assets and their material's texture: {}",
        imports.message
    );
    prefs.permissions_by_type.set(
        Kind::Texture,
        permissions::NextOwner {
            modify: false,
            copy: false,
            transfer: true,
            share_group: None,
            everyone_copy: None,
        },
    );
    prefs.share_group = false;
    prefs.everyone_copy = false;
    for entry in &mut imports.entries {
        entry.sound.options = Default::default();
    }
    for step in &imports.queue {
        assert_eq!(
            step.permissions.group,
            if step.kind == Kind::Material {
                0
            } else {
                perm::COPY | perm::MOVE | perm::MODIFY
            }
        );
        assert_eq!(step.permissions.everyone, if step.kind == Kind::Material { 0 } else { perm::COPY });
        if let Source::Sound(source) = &step.source {
            let edited = step.sound_options.render(source).expect("frozen sound edit");
            assert_eq!(edited.duration(), 0.5);
            assert_eq!(edited.mono[0], 0.4);
            assert_eq!(source.mono.len(), 44100);
        }
        let expected = match step.kind {
            Kind::Texture => perm::MOVE | perm::COPY,
            Kind::Material => perm::MOVE | perm::COPY | perm::MODIFY,
            Kind::Mesh | Kind::Sound => perm::MOVE | perm::TRANSFER,
            _ => panic!("unexpected fixture"),
        };
        assert_eq!(
            step.permissions.next_owner, expected,
            "the confirmed queue retains the rights for its type"
        );
    }
}

#[test]
fn sound_split_cost_names_snapshots_and_partial_retry_match_the_real_queue() {
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::InvFolder;
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.balance = Some(1000);
    let folder = Uuid::from_u128(730);
    world.inventory.root = folder;
    world.inventory.folders.insert(
        folder,
        Folder {
            info: InvFolder {
                id: folder,
                type_default: 8,
                name: "Inventory".into(),
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    let source = Arc::new(Sound {
        source_channels: 1,
        source_bits: Some(16),
        mono: vec![0.3; 44100 * 7],
    });
    let mut entry = Entry::new("Track.wav".into(), Ok(Source::Sound(source.clone())), Default::default());
    entry.folder = folder;
    entry.sound.options = sound::Options {
        gain: 0.5,
        start: 0.5,
        end: Some(6.0),
        segment: Some(2.0),
        ..Default::default()
    };
    let edit = entry.sound.options;
    let mut imports = Imports {
        choice: Choice::Sound,
        entries: vec![entry],
        ..Default::default()
    };
    assert_eq!(imports.total(&prices()), Some(30));
    imports.start(&world, &Default::default(), &Default::default(), &prices());
    assert_eq!(
        imports.queue.iter().map(|step| step.name.as_str()).collect::<Vec<_>>(),
        ["Track_01", "Track_02", "Track_03"]
    );
    imports.entries[0].sound.options.gain = 1.0;
    for step in &imports.queue {
        let Source::Sound(sound) = &step.source else { panic!("sound") };
        assert!(
            Arc::ptr_eq(sound, &source),
            "pieces share the original instead of copying it on the UI thread"
        );
        let rendered = step.sound_options.render(sound).expect("piece");
        assert!(rendered.duration() <= 2.0);
        assert_eq!(rendered.mono[0], 0.15, "confirmed gain remains frozen");
    }
    imports.entries[0].sound.options = edit;
    let request = Uuid::new_v4();
    let first = imports.queue.pop_front().expect("first piece");
    imports.current = Some((request, first));
    assert!(
        imports
            .uploaded(
                request,
                Ok(Receipt {
                    item: aurora_net::inventory::InvItem::default(),
                    cost: 10
                })
            )
            .is_some()
    );
    assert!(
        matches!(imports.entries[0].status, Status::Preparing),
        "a partial success keeps its parent draft"
    );
    let request = Uuid::new_v4();
    let second = imports.queue.pop_front().expect("second piece");
    imports.current = Some((request, second));
    imports.uploaded(request, Err(Error::Verification));
    assert!(!imports.busy());
    imports.restore_draft(imports.entries[0].id);
    assert_eq!(imports.total(&prices()), Some(20), "acknowledged pieces are not charged again");
    assert_eq!(imports.estimate(&prices()).expect("remaining price").sound_pieces, Some(2));
    imports.start(&world, &Default::default(), &Default::default(), &prices());
    assert_eq!(
        imports.queue.iter().map(|step| step.name.as_str()).collect::<Vec<_>>(),
        ["Track_02", "Track_03"]
    );
    assert_eq!(source.mono[0], 0.3);
}

#[test]
fn enlarged_maps_keep_resolution_and_reject_replaced_or_closed_previews() {
    let ctx = egui::Context::default();
    let (jobs, _) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let map = files::local_image((*image(400, 200)).clone(), "rectangular map".into());
    let entry = Entry::new(
        "material.gltf".into(),
        Ok(Source::Material {
            value: Default::default(),
            images: Box::new([Some(map.clone()), None, None, None]),
        }),
        Default::default(),
    );
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        preview_zoom: Some((id, 0)),
        ..Default::default()
    };
    imports.request_large_map(id, 0, &jobs, &ctx);
    let deadline = Instant::now() + Duration::from_secs(10);
    while imports.entries[0].material_large_pending[0] {
        assert!(Instant::now() < deadline, "large-map worker completed");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    let cached = imports.entries[0].material_large_previews[0].take().expect("large map prepared");
    assert_eq!(
        cached.2.size(),
        [400, 200],
        "the loupe uses original pixels rather than the 96-pixel thumbnail"
    );
    imports.entries[0].preview_generation = 1;
    let reply = || {
        Worker::MaterialLargePreview(
            id,
            0,
            0,
            map.key,
            Some(egui::ColorImage::filled([2, 1], egui::Color32::TRANSPARENT)),
        )
    };
    imports.tx.send(reply()).expect("worker response");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(
        imports.entries[0].material_large_previews[0].is_none(),
        "an obsolete response cannot replace the current map"
    );
    imports.entries[0].preview_generation = 0;
    imports.preview_zoom = None;
    imports.tx.send(reply()).expect("worker response");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(
        imports.entries[0].material_large_previews[0].is_none(),
        "closed previews do not retain a large GPU texture"
    );
}

#[test]
fn batch_mesh_quotes_are_required_and_added_to_the_total() {
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    imports.entries.push(Entry::new(
        "texture.png".into(),
        Ok(Source::Texture(image(16, 16))),
        Default::default(),
    ));
    for name in ["first.dae", "second.glb"] {
        let entry = Entry::new(name.into(), Ok(Source::Mesh(Box::new(mesh_fixture()))), Default::default());
        assert!(Choice::Bulk.accepts(&entry));
        imports.entries.push(entry);
    }
    assert_eq!(imports.total(&prices()), None);
    for (index, entry) in imports.entries[1..].iter_mut().enumerate() {
        let Some(Source::Mesh(draft)) = &mut entry.source else {
            panic!("mesh")
        };
        draft.quote = Some(aurora_net::inventory::mesh_upload::Quote {
            token: Uuid::new_v4(),
            cost: 20 + index as i32,
            data: aurora_llsd::Llsd::Undef,
        });
    }
    assert_eq!(imports.total(&prices()), Some(51));
    imports.entries[2].selected = false;
    assert_eq!(imports.total(&prices()), Some(30));
    imports.entries[1].local = true;
    assert!(!Choice::Bulk.accepts(&imports.entries[1]));
    assert_eq!(imports.total(&prices()), Some(10));
}

pub(crate) fn mesh_fixture() -> mesh::Draft {
    let skeleton = aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton");
    let scene = aurora_assets::import_mesh::collada::parse(demo::DAE.as_bytes(), &skeleton).expect("synthetic mesh");
    mesh::Draft::new(scene, HashMap::new())
}

/// Shared corners let the automatic reducer change geometry without a UV/normal seam.
pub(super) fn reducible_mesh_fixture() -> mesh::Draft {
    let mut draft = mesh_fixture();
    let model = &mut Arc::make_mut(&mut draft.scene).models[0];
    model.center = glam::Vec3::ZERO;
    model.size = glam::Vec3::ONE;
    model.faces.truncate(1);
    let face = &mut model.faces[0];
    let prototype = face.vertices[0].clone();
    face.vertices = [-0.5, 0.5]
        .into_iter()
        .flat_map(|x| {
            let prototype = prototype.clone();
            [-0.5, 0.5].into_iter().flat_map(move |y| {
                let prototype = prototype.clone();
                [-0.5, 0.5].into_iter().map(move |z| aurora_assets::import_mesh::Vertex {
                    position: [x, y, z],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.0; 2],
                    ..prototype.clone()
                })
            })
        })
        .collect();
    face.indices = vec![
        0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5,
    ];
    draft
}

pub(super) fn invalid_physics_fixture() -> mesh::Draft {
    let mut draft = mesh_fixture();
    for lod in &mut draft.lods[..3] {
        lod.source = mesh::LodSource::Above;
    }
    let face = &mut Arc::make_mut(&mut draft.scene).models[0].faces[0];
    let start = face.vertices.len() as u32;
    let prototype = face.vertices[0].clone();
    for position in [[0.0, 0.0, 0.0], [0.00001, 0.0, 0.0], [0.0, 0.00001, 0.0]] {
        face.vertices.push(aurora_assets::import_mesh::Vertex {
            position,
            ..prototype.clone()
        });
    }
    face.indices.extend([start, start + 1, start + 2]);
    draft.options.physics_source = 3;
    draft.options.resolution = 1000;
    draft
}

#[test]
fn mesh_physics_invalid_fee_preparation_keeps_geometry_for_repair_without_network_requests() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let entry = Entry::new(
        "physics.dae".into(),
        Ok(Source::Mesh(Box::new(invalid_physics_fixture()))),
        Default::default(),
    );
    let id = entry.id;
    let mut imports = Imports {
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        message: "Unrelated warning".into(),
        ..Default::default()
    };
    imports.quote_mesh(id, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let commands = imports.poll(&ctx, &jobs, &world, &Default::default());
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, aurora_net::NetCommand::QuoteMesh { .. }))
        );
        let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
            panic!("mesh")
        };
        if draft.pending.is_none() {
            assert_eq!(draft.prepared.as_ref().expect("geometry retained").degenerate_triangles, 1);
            assert!(draft.quote.is_none());
            assert!(
                draft
                    .inspector
                    .log
                    .contains(&aurora_i18n::tr!("import-degenerate-physics", count = 1))
            );
            break;
        }
        assert!(Instant::now() < deadline, "physics worker did not complete");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(imports.message, "Unrelated warning");
    assert!(imports.queue.is_empty() && imports.current.is_none());
}

/// A price refused in a queue names its file, and what it said goes when
/// that file's price is asked again or the file leaves the queue.
#[test]
fn a_refused_price_names_its_file_and_goes_with_the_next_request() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let entries: Vec<_> = ["first.dae", "second.dae"]
        .into_iter()
        .map(|name| Entry::new(name.into(), Ok(Source::Mesh(Box::new(mesh_fixture()))), Default::default()))
        .collect();
    let (first, second) = (entries[0].id, entries[1].id);
    let mut imports = Imports {
        choice: Choice::Mesh,
        active: Some(first),
        entries,
        ..Default::default()
    };
    fn draft(imports: &mut Imports, index: usize) -> &mut mesh::Draft {
        let Some(Source::Mesh(draft)) = &mut imports.entries[index].source else {
            panic!("mesh")
        };
        draft
    }
    let refuse = |imports: &mut Imports, index: usize| {
        let request = Uuid::new_v4();
        draft(imports, index).pending = Some(request);
        imports.mesh_quoted(
            request,
            Err(Error::Refused(aurora_net::inventory::upload::Rejection {
                status: Some(500),
                identifier: String::new(),
                messages: Vec::new(),
            })),
        );
    };
    refuse(&mut imports, 0);
    assert!(imports.message.contains(&imports.entries[0].name), "{}", imports.message);
    assert!(imports.message.contains("500"), "the server's own words follow");
    assert!(
        !imports.message.contains(aurora_i18n::tr!("import-rejected")),
        "no upload was asked for"
    );
    let said = imports.message.clone();
    assert_eq!(draft(&mut imports, 0).quote_error.as_ref(), Some(&said));

    // another file's price asked leaves it, its own takes it away
    imports.quote_mesh(second, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    assert_eq!(imports.message, said);
    imports.quote_mesh(first, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    assert!(imports.message.is_empty(), "{}", imports.message);

    // a change to what is sent takes the request back from the session
    let asked = draft(&mut imports, 0).pending.expect("asked");
    draft(&mut imports, 0).invalidate_quote();
    assert_eq!(draft(&mut imports, 0).discarded_quotes, [asked]);

    // the file taken out of the queue
    refuse(&mut imports, 1);
    assert!(!imports.message.is_empty());
    imports.entries.remove(1);
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(imports.message.is_empty(), "{}", imports.message);

    // an answer lost on the way: nothing was uploaded, so nothing to check
    let lost = ui::quote_error("first", Error::Unknown);
    assert!(lost.contains("first") && !lost.contains(aurora_i18n::tr!("import-unknown-outcome")));
}

/// The window closed while a LOD bar was held: the next price is made from
/// the new limits, never from the levels prepared before the drag.
#[test]
fn a_price_after_a_drag_never_let_go_is_made_from_the_new_levels() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut draft = mesh_fixture();
    draft.prepared = Some(Arc::new(mesh::prepare(&draft).expect("prepared")));
    let whole = draft.scene.models.iter().map(|model| model.triangles()).sum::<usize>();
    // mid-drag: the limit moved, the bar never let go
    draft.set_lod_target(1, whole / 2);
    draft.lod_moved();
    assert!(draft.prepared.is_some(), "kept while the bar is held");
    let entry = Entry::new("drag.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    imports.quote_mesh(id, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.pending.is_some(), "a price is asked");
    assert!(draft.prepared.is_none(), "the old levels are not priced");
    assert!(!draft.lods_moved);
}

#[test]
fn mesh_multi_object_file_preserves_instances_through_preparation_and_fee_payload() {
    let scene = aurora_assets::import_mesh::collada::parse(demo::multiple_dae().as_bytes(), &aurora_assets::Skeleton::default())
        .expect("multi-object file");
    let draft = mesh::Draft::new(scene, HashMap::new());
    let prepared = mesh::prepare(&draft).expect("prepare all objects");
    let request = mesh::request(
        &draft,
        &prepared,
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        "Assembly",
        "Three objects",
        Permissions::default(),
        Default::default(),
    )
    .expect("encode multi-object upload");
    let query = aurora_llsd::from_xml(&request.query).expect("fee query");
    let resources = aurora_llsd::from_xml(&request.resources).expect("upload resources");
    assert_eq!(query["asset_resources"]["instance_list"], resources["instance_list"]);
    assert_eq!(resources["mesh_list"].as_array().len(), 1, "instances share the uploaded geometry");
    assert_eq!(resources["instance_list"].as_array().len(), 3);
    for (instance, (name, x)) in resources["instance_list"]
        .as_array()
        .iter()
        .zip([("Left", -1.0), ("Middle", 1.0), ("Right", 3.0)])
    {
        assert_eq!(instance["mesh"].as_i32(), 0);
        assert_eq!(instance["mesh_name"].as_str(), name);
        assert_eq!(
            instance["position"].as_array().iter().map(|v| v.as_f64()).collect::<Vec<_>>(),
            [x, 2.0, 0.0]
        );
    }
}

#[test]
fn mesh_upload_eleven_materials_keep_valid_collision_blocks_in_both_payloads() {
    use aurora_llsd::Llsd;
    use std::io::Read;

    let faces = (0..11)
        .map(|i| {
            format!(
                r##"<triangles count="12" material="surface-{i}"><input semantic="VERTEX" source="#vertices" offset="0"/><p>0 2 1 0 3 2 4 5 6 4 6 7 0 1 5 0 5 4 3 7 6 3 6 2 0 4 7 0 7 3 1 2 6 1 6 5</p></triangles>"##
            )
        })
        .collect::<String>();
    let start = demo::DAE.find("<triangles").expect("geometry start");
    let end = demo::DAE.find("</triangles>").expect("geometry end") + "</triangles>".len();
    let dae = format!("{}{}{}", &demo::DAE[..start], faces, &demo::DAE[end..]);
    let scene =
        aurora_assets::import_mesh::collada::parse(dae.as_bytes(), &aurora_assets::Skeleton::default()).expect("eleven material slots");
    assert_eq!(scene.models.iter().map(|m| m.faces.len()).collect::<Vec<_>>(), [8, 3]);
    assert_eq!(scene.models.iter().map(|m| m.submodel).collect::<Vec<_>>(), [0, 1]);
    let draft = mesh::Draft::new(scene, HashMap::new());
    let prepared = mesh::prepare(&draft).expect("prepare both models");
    let request = mesh::request(
        &draft,
        &prepared,
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        "Eleven surfaces",
        "",
        Permissions::default(),
        Default::default(),
    )
    .expect("mesh request");
    let query = aurora_llsd::from_xml(&request.query).expect("fee request");
    let resources = aurora_llsd::from_xml(&request.resources).expect("final resources");
    assert_eq!(query["asset_resources"]["mesh_list"], resources["mesh_list"]);
    assert_eq!(query["asset_resources"]["instance_list"], resources["instance_list"]);
    assert_eq!(resources["mesh_list"].as_array().len(), 2);
    assert_eq!(resources["instance_list"].as_array().len(), 2);
    assert_eq!(resources["instance_list"][0]["physics_shape_type"].as_i32(), 2);
    assert_eq!(resources["instance_list"][1]["physics_shape_type"].as_i32(), 1);
    for (i, encoded) in resources["mesh_list"].as_array().iter().enumerate() {
        let encoded = encoded.as_binary();
        let (header, start) = aurora_llsd::from_binary(encoded).expect("mesh header");
        let range = &header["physics_convex"];
        assert!(range.is_map(), "model {i} needs its default collision block");
        let offset = start + range["offset"].as_i32() as usize;
        let size = range["size"].as_i32() as usize;
        let mut bytes = Vec::new();
        flate2::read::ZlibDecoder::new(&encoded[offset..offset + size])
            .read_to_end(&mut bytes)
            .expect("collision section");
        let (convex, _) = aurora_llsd::from_binary(&bytes).expect("convex LLSD");
        assert!(matches!(convex["BoundingVerts"], Llsd::Binary(_)), "model {i} has a real base hull");
        assert!(convex["BoundingVerts"].as_binary().len() >= 4 * 6);
        assert!(
            !header.has("submodel_id"),
            "a model with a real base hull needs no placeholder marker"
        );
        assert!(!header.has("physics_mesh"));
        let header = aurora_assets::parse_mesh_header(encoded).expect("production mesh header");
        for (level, section) in header.lods.into_iter().enumerate() {
            let section = section.expect("all four LODs are included");
            let decoded = aurora_assets::decode_mesh_lod(&encoded[section.0..section.0 + section.1]).expect("LOD geometry");
            assert_eq!(decoded.len(), if i == 0 { 8 } else { 3 });
            if level == 3 {
                assert_eq!(
                    decoded.iter().map(|f| f.indices.len() / 3).sum::<usize>(),
                    if i == 0 { 96 } else { 36 }
                );
            }
        }
    }
}

#[test]
fn mesh_edits_keep_the_last_preview_debounce_new_jobs_and_replace_only_the_current_generation() {
    let mut entry = Entry::new("mesh.dae".into(), Ok(Source::Mesh(Box::new(mesh_fixture()))), Default::default());
    let model = Arc::new(aurora_render::preview::Model {
        parts: Vec::new(),
        center: glam::Vec3::ZERO,
        radius: 1.0,
    });
    entry.model = Some(model.clone());
    entry.model_generation = Some(0);
    entry.invalidate_preview();
    entry.preview_not_before = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
    assert!(Arc::ptr_eq(entry.model.as_ref().expect("previous model visible"), &model));
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let avatars = Arc::new(crate::scene::avatar::AvatarLibrary::load());
    let world = crate::world::World::new(avatars.clone());
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    imports.request_model(id, &jobs, &ctx, avatars);
    assert!(!imports.entries[0].preview_pending, "editing has not settled: no worker started");
    let replacement = Arc::new(aurora_render::preview::Model {
        parts: Vec::new(),
        center: glam::Vec3::ONE,
        radius: 2.0,
    });
    let obsolete = Arc::new(aurora_render::preview::Model {
        parts: Vec::new(),
        center: glam::Vec3::ONE,
        radius: 9.0,
    });
    imports.tx.send(Worker::Model(id, 0, obsolete, None, 0.0)).expect("obsolete result");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(Arc::ptr_eq(
        imports.entries[0].model.as_ref().expect("previous model retained"),
        &model
    ));
    imports
        .tx
        .send(Worker::Model(id, 1, replacement.clone(), None, 0.0))
        .expect("current result");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(Arc::ptr_eq(imports.entries[0].model.as_ref().expect("replacement"), &replacement));
    assert_eq!(imports.entries[0].model_generation, Some(1));
    assert!(imports.entries[0].preview_not_before.is_none());
    imports.entries[0].preview_pending = true;
    imports.entries[0].preview_not_before = Some(std::time::Instant::now());
    imports
        .tx
        .send(Worker::PreviewFailed(id, 1, "invalid physics".into()))
        .expect("preparation failure");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(!imports.entries[0].preview_pending);
    assert!(
        imports.entries[0].preview_not_before.is_none(),
        "failed work must stop the loading indicator"
    );
    assert!(Arc::ptr_eq(
        imports.entries[0].model.as_ref().expect("previous model retained after failure"),
        &replacement
    ));
}

#[test]
fn avatar_preview_preference_round_trips_on_and_off_and_defaults_off() {
    assert!(!serde_json::from_str::<Preferences>("{}").expect("old settings").preview_on_avatar);
    for enabled in [true, false] {
        let prefs = Preferences {
            preview_on_avatar: enabled,
            ..Default::default()
        };
        let stored = serde_json::to_vec(&prefs).expect("save");
        assert_eq!(
            serde_json::from_slice::<Preferences>(&stored).expect("reload").preview_on_avatar,
            enabled
        );
    }
}

#[test]
fn triangle_budget_ignores_the_inactive_error_threshold_and_reduces_lods() {
    let mut draft = reducible_mesh_fixture();
    for lod in &mut draft.lods[..3] {
        lod.error = 0.0;
    }
    let prepared = mesh::prepare(&draft).expect("prepare");
    let high = prepared.lods[0][3].as_ref().expect("high").triangles();
    assert_eq!(high, 12);
    for lod in &prepared.lods[0][..3] {
        assert!(
            lod.as_ref().expect("generated LOD").triangles() < high,
            "triangle mode must reduce this closed model even with a saved zero error threshold"
        );
    }
    draft.lods[2].error_mode = true;
    let by_error = mesh::prepare(&draft).expect("error mode");
    assert_eq!(by_error.lods[0][2].as_ref().expect("medium").triangles(), high);
}

/// A disk file chosen for High on a Live from Blender row: the row leaves
/// its object, and Blender's next update no longer replaces the file.
#[test]
fn a_high_file_chosen_on_a_live_row_detaches_it_from_blender() {
    let draft = mesh_fixture();
    let replacement = draft.scene.clone();
    let mut entry = Entry::new("Blender object".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    entry.live_source = Some(Uuid::from_u128(77));
    entry.live_follow = true;
    entry.from_live = true;
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            3,
            1,
            Ok((replacement, HashMap::new(), "dress.dae".into(), Vec::new())),
        ))
        .expect("file result");
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    imports.poll(
        &egui::Context::default(),
        &jobs,
        &world,
        &crate::ui::inventory::InventoryPreferences::default(),
    );
    let entry = &imports.entries[0];
    assert_eq!(entry.path, std::path::PathBuf::from("dress.dae"));
    assert_eq!(entry.live_source, None);
    assert!(!entry.live_follow && !entry.from_live);
    assert!(imports.live_row(Uuid::from_u128(77)).is_none(), "the object is listed as not added");
}

#[test]
fn loading_a_valid_lod_recovers_from_a_previous_preview_failure_and_ignores_stale_errors() {
    let mut draft = mesh_fixture();
    draft.lods[2].source = mesh::LodSource::File;
    let replacement = draft.scene.clone();
    let mut entry = Entry::new("base.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let error = "invalid asset data: LOD file missing".to_owned();
    entry.preview_error = Some(error.clone());
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        message: error.clone(),
        ..Default::default()
    };
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            2,
            1,
            Ok((replacement, HashMap::new(), "replacement.dae".into(), Vec::new())),
        ))
        .expect("file result");
    imports.tx.send(Worker::PreviewFailed(id, 0, error)).expect("stale result");
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    assert!(
        imports
            .poll(
                &egui::Context::default(),
                &jobs,
                &world,
                &crate::ui::inventory::InventoryPreferences::default()
            )
            .is_empty()
    );
    let entry = &imports.entries[0];
    assert!(entry.preview_error.is_none());
    assert!(imports.message.is_empty());
    assert_eq!(entry.preview_generation, 1);
    let Some(Source::Mesh(draft)) = &entry.source else { panic!("mesh") };
    assert!(draft.lods[2].file.is_some());
    assert!(mesh::prepare(draft).is_ok());
}

fn prices() -> Prices {
    Prices {
        texture: Some(10),
        large_texture: Some(40),
        sound: Some(10),
        animation: Some(10),
    }
}

#[test]
fn mesh_import_factor_obeys_prim_size_and_linkset_span() {
    use aurora_assets::import_mesh::{Instance, Scene};
    use glam::{Mat4, Vec3};
    let instance = |x| Instance {
        model: 0,
        name: "Part".into(),
        materials: Vec::new(),
        transform: Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, Vec3::X * x),
    };
    let mut draft = mesh::Draft::new(
        Scene {
            instances: vec![instance(0.0)],
            ..Default::default()
        },
        HashMap::new(),
    );
    draft.options.scale = 2.0;
    assert_eq!(draft.dimensions_and_limit(), (Vec3::splat(4.0), 32.0));
    Arc::make_mut(&mut draft.scene).instances.push(instance(239.0));
    let (dimensions, limit) = draft.dimensions_and_limit();
    assert_eq!(dimensions, Vec3::new(482.0, 4.0, 4.0));
    assert!((limit - 240.0 / 241.0).abs() < 0.00001);
}

#[test]
fn instance_edits_retire_the_quote_and_keep_prepared_geometry() {
    let mut draft = mesh::Draft::new(Default::default(), HashMap::new());
    let prepared = Arc::new(mesh::Prepared {
        lods: Vec::new(),
        physics: Vec::new(),
        hulls: Vec::new(),
        degenerate_triangles: 0,
    });
    draft.prepared = Some(prepared.clone());
    let token = Uuid::new_v4();
    draft.quote = Some(aurora_net::inventory::mesh_upload::Quote {
        token,
        cost: 10,
        data: aurora_llsd::Llsd::Undef,
    });
    let before = draft.options.clone();
    draft.options.scale = 0.5;
    draft.options.pelvis = 0.2;
    assert!(draft.finish_edit(&before, false));
    assert!(Arc::ptr_eq(draft.prepared.as_ref().expect("geometry"), &prepared));
    assert!(draft.quote.is_none());
    assert_eq!(draft.discarded_quotes, [token]);
    let before = draft.options.clone();
    draft.options.normals = true;
    assert!(draft.finish_edit(&before, false));
    assert!(draft.prepared.is_none());
}

#[test]
fn restoring_a_failed_draft_keeps_material_edits_without_sending_or_clearing_the_warning() {
    let mut imports = Imports::default();
    let material = PbrMaterial {
        roughness_factor: 0.123,
        base_color_factor: [0.2, 0.4, 0.6, 1.0],
        ..Default::default()
    };
    let mut entry = Entry::new(
        "material.gltf".into(),
        Ok(Source::Material {
            value: material.clone(),
            images: Box::new([None, None, None, None]),
        }),
        Default::default(),
    );
    entry.status = Status::Error("Unknown result".into());
    let id = entry.id;
    imports.entries.push(entry);
    imports.message = "Verify inventory before retrying".into();
    imports.restore_draft(id);
    let Some(Source::Material { value, .. }) = &imports.entries[0].source else {
        panic!("material")
    };
    assert_eq!(*value, material);
    assert!(matches!(imports.entries[0].status, Status::Ready));
    assert!(imports.current.is_none() && imports.queue.is_empty());
    assert_eq!(imports.message, "Verify inventory before retrying");
}
pub(super) fn image(w: u32, h: u32) -> Arc<DecodedImage> {
    Arc::new(DecodedImage {
        width: w,
        height: h,
        components: 3,
        data: vec![128; w as usize * h as usize * 3],
        discard: 0,
    })
}
#[test]
fn shared_material_maps_are_charged_once_with_equivalent_effective_encoding() {
    let pixels = image(4, 4);
    let map = LocalImage {
        path: None,
        key: Uuid::new_v4(),
        name: "Shared".into(),
        pixels,
        asset: None,
        empty_alpha: false,
        from_group: false,
        stored: None,
    };
    let source = Source::Material {
        value: PbrMaterial::default(),
        images: Box::new([Some(map), None, None, None]),
    };
    let mut imports = Imports {
        choice: Choice::Material,
        ..Default::default()
    };
    imports
        .entries
        .push(Entry::new("a.gltf".into(), Ok(source.clone()), Default::default()));
    let mut second = Entry::new("b.gltf".into(), Ok(source), Default::default());
    second.image_size_limit = ImageSizeLimit::Size2048;
    second.sync_image_size(false);
    imports.entries[0].image_size_limit = ImageSizeLimit::Size1024;
    imports.entries.push(second);
    assert_eq!(imports.total(&prices()), Some(10));
    assert!(imports.has_shared_textures());
    imports.entries[1].options.lossless_small = !imports.entries[0].options.lossless_small;
    assert!(!imports.has_shared_textures(), "different effective encodings are separate uploads");
    imports.entries[1].options.lossless_small = imports.entries[0].options.lossless_small;
    if let Some(Source::Material { images, .. }) = &mut imports.entries[1].source {
        images[0].as_mut().expect("map").asset = Some(Uuid::new_v4());
    }
    imports.entries[0].selected = false;
    assert_eq!(imports.total(&prices()), Some(0));
    assert!(!imports.has_shared_textures());
    let options = imports.entries[1].options;
    let Some(Source::Material { images, .. }) = &mut imports.entries[1].source else {
        panic!("material")
    };
    let map = images[0].as_mut().unwrap();
    map.asset = None;
    let key = map.upload_key(options);
    imports.uploaded.insert(
        key,
        Receipt {
            item: Default::default(),
            cost: 10,
        },
    );
    assert!(imports.has_shared_textures(), "an already uploaded shared dependency is reused");
    assert_eq!(imports.total(&prices()), Some(0));
}
/// A material that failed after its maps were paid: its row asks for no map
/// again, whatever the map holds (the total never did).
#[test]
fn a_material_row_asks_no_fee_for_maps_already_uploaded() {
    let map = LocalImage {
        path: None,
        key: Uuid::new_v4(),
        name: "Map".into(),
        pixels: image(4, 4),
        asset: None,
        empty_alpha: false,
        from_group: false,
        stored: None,
    };
    let images = [Some(map.clone()), Some(map.clone()), Some(map.clone()), None];
    let source = Source::Material {
        value: PbrMaterial::default(),
        images: Box::new(images),
    };
    let mut imports = Imports {
        choice: Choice::Material,
        ..Default::default()
    };
    imports.entries.push(Entry::new("a.gltf".into(), Ok(source), Default::default()));
    let options = imports.options(&imports.entries[0]);
    let row = |imports: &Imports| imports.entry_cost(&imports.entries[0], &prices());
    assert_eq!((row(&imports), imports.total(&prices())), (Some(30), Some(30)));
    for (slot, left) in [(1, 20), (2, 10), (0, 0)] {
        let receipt = Receipt {
            item: Default::default(),
            cost: 10,
        };
        imports.uploaded.insert(map.upload_key(map_options(options, slot)), receipt);
        assert_eq!((row(&imports), imports.total(&prices())), (Some(left), Some(left)));
    }
}
#[test]
fn shared_image_limit_uses_area_pricing_and_failed_selected_rows_block_payment() {
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    let options = import_texture::Options {
        max_width: 2048,
        max_height: 2048,
        ..Default::default()
    };
    imports
        .entries
        .push(Entry::new("large.png".into(), Ok(Source::Texture(image(2048, 1024))), options));
    assert_eq!(imports.total(&prices()), Some(40));
    imports.load_preferences.limit_texture_size = true;
    assert_eq!(imports.total(&prices()), Some(10));
    let mut failed = Entry::new("broken.png".into(), Err("Invalid".into()), options);
    failed.selected = true;
    imports.entries.push(failed);
    assert_eq!(imports.total(&prices()), None);
}
/// The upload of a texture's row.
pub(super) fn step_of(entry: &Entry) -> Step {
    Step {
        key: entry.id,
        entry: Some(entry.id),
        kind: Kind::Texture,
        folder: Uuid::new_v4(),
        name: entry.name.clone(),
        description: String::new(),
        source: entry.source.clone().expect("source"),
        options: entry.options,
        sound_options: Default::default(),
        cost: 10,
        permissions: Permissions::default(),
    }
}

#[test]
fn cancelling_future_uploads_retains_the_in_flight_receipt() {
    let mut imports = Imports::default();
    let entry = Entry::new("texture.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    let step = step_of(&entry);
    let request = Uuid::new_v4();
    imports.current = Some((request, step));
    imports.entries.push(entry);
    imports.entries[0].status = Status::Uploading;
    imports.cancel_remaining();
    let item = aurora_net::inventory::InvItem {
        id: Uuid::new_v4(),
        asset_id: Uuid::new_v4(),
        ..Default::default()
    };
    assert!(
        imports
            .uploaded(
                Uuid::new_v4(),
                Ok(Receipt {
                    item: item.clone(),
                    cost: 10
                })
            )
            .is_none()
    );
    assert!(imports.current.is_some());
    assert_eq!(
        imports
            .uploaded(
                request,
                Ok(Receipt {
                    item: item.clone(),
                    cost: 10
                })
            )
            .expect("receipt")
            .id,
        item.id
    );
    assert!(matches!(imports.entries[0].status, Status::Done(_)));
    assert_eq!(imports.spent, 10);
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    imports.poll(&egui::Context::default(), &jobs, &world, &Default::default());
    imports.open(Choice::Bulk);
    assert!(imports.entries.is_empty());
    assert!(imports.active.is_none());
}

#[test]
fn acknowledged_uploads_leave_local_previews_and_unfinished_drafts_untouched() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    let mut local = Entry::new("local.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    local.local = true;
    local.local_published = true;
    local.preview = Some(ctx.load_texture(
        "local_preview",
        egui::ColorImage::filled([4, 4], egui::Color32::TRANSPARENT),
        Default::default(),
    ));
    let local_id = local.id;
    let local_texture = local.preview.as_ref().expect("local preview").id();
    let slot = Uuid::new_v4();
    local.local_slots.insert(slot, 42);
    imports.entries.push(local);
    let mut unselected = Entry::new("later.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    unselected.selected = false;
    let unselected_id = unselected.id;
    imports.entries.push(unselected);
    let mut cancelled = Entry::new("cancelled.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    cancelled.status = Status::Cancelled;
    let cancelled_id = cancelled.id;
    imports.entries.push(cancelled);
    let mut failed = Entry::new("failed.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    failed.status = Status::Uploading;
    let failed_id = failed.id;
    imports.entries.push(failed);
    let mut done = Entry::new("done.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    done.status = Status::Uploading;
    let done_id = done.id;
    imports.entries.push(done);
    imports.active = Some(done_id);
    let begin = |imports: &mut Imports, id| {
        let entry = imports.entries.iter().find(|entry| entry.id == id).expect("draft");
        let request = Uuid::new_v4();
        imports.current = Some((
            request,
            Step {
                key: id,
                entry: Some(id),
                kind: Kind::Texture,
                folder: entry.folder,
                name: entry.name.clone(),
                description: entry.description.clone(),
                source: entry.source.clone().expect("source"),
                options: entry.options,
                sound_options: Default::default(),
                cost: 10,
                permissions: Default::default(),
            },
        ));
        request
    };
    let request = begin(&mut imports, done_id);
    imports.uploaded(
        request,
        Ok(Receipt {
            item: aurora_net::inventory::InvItem::default(),
            cost: 10,
        }),
    );
    let request = begin(&mut imports, failed_id);
    imports.uploaded(request, Err(Error::Verification));
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(
        imports.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        [local_id, unselected_id, cancelled_id, failed_id]
    );
    assert_eq!(imports.active, Some(unselected_id));
    assert!(matches!(imports.entries[2].status, Status::Cancelled));
    assert!(matches!(imports.entries[3].status, Status::Error(_)));
    assert!(!imports.message.is_empty());
    assert_eq!(imports.spent, 10);
    imports.open(Choice::Local);
    assert_eq!(imports.active, Some(local_id));
    let local = &imports.entries[0];
    assert!(local.local_published);
    assert_eq!(local.preview.as_ref().expect("retained local preview").id(), local_texture);
    assert_eq!(local.local_slots[&slot], 42);
    assert!(imports.retired_local_slots.is_empty());
}

#[test]
fn retiring_material_rows_keeps_texture_receipts_for_the_rest_of_the_batch() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let map = files::local_image((*image(4, 4)).clone(), "shared.png".into());
    let key = map.upload_key(Default::default());
    let source = Source::Material {
        value: PbrMaterial::default(),
        images: Box::new([Some(map.clone()), None, None, None]),
    };
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    for name in ["first.gltf", "second.gltf"] {
        let mut entry = Entry::new(name.into(), Ok(source.clone()), Default::default());
        entry.status = Status::Preparing;
        imports.queue.push_back(Step {
            key: entry.id,
            entry: Some(entry.id),
            kind: Kind::Material,
            folder: Uuid::new_v4(),
            name: entry.name.clone(),
            description: String::new(),
            source: source.clone(),
            options: entry.options,
            sound_options: Default::default(),
            cost: 0,
            permissions: Default::default(),
        });
        imports.entries.push(entry);
    }
    imports.active = Some(imports.entries[0].id);
    let texture_request = Uuid::new_v4();
    imports.current = Some((
        texture_request,
        Step {
            key,
            entry: None,
            kind: Kind::Texture,
            folder: Uuid::new_v4(),
            name: map.name.clone(),
            description: String::new(),
            source: Source::Texture(map.pixels.clone()),
            options: Default::default(),
            sound_options: Default::default(),
            cost: 10,
            permissions: Default::default(),
        },
    ));
    let asset = Uuid::new_v4();
    imports.uploaded(
        texture_request,
        Ok(Receipt {
            item: aurora_net::inventory::InvItem {
                id: Uuid::new_v4(),
                asset_id: asset,
                ..Default::default()
            },
            cost: 10,
        }),
    );
    for remaining in [2, 1] {
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(imports.entries.len(), remaining);
        assert_eq!(imports.active, Some(imports.entries[0].id));
        let (request, step) = imports.current.as_ref().expect("next material");
        let Source::Material { value, .. } = &step.source else {
            panic!("material upload")
        };
        assert_eq!(value.base_color_texture, Some(asset));
        imports.uploaded(
            *request,
            Ok(Receipt {
                item: aurora_net::inventory::InvItem {
                    id: Uuid::new_v4(),
                    ..Default::default()
                },
                cost: 0,
            }),
        );
    }
    imports.poll(&ctx, &jobs, &world, &Default::default());
    imports.open(Choice::Bulk);
    assert!(imports.entries.is_empty());
    assert!(imports.active.is_none());
    assert_eq!(imports.spent, 10);
    assert_eq!(imports.total(&prices()), Some(0));
    assert_eq!(imports.uploaded[&key].item.asset_id, asset);
}

/// A material's maps are uploaded by what they hold (Alchemy's
/// `LLMaterialEditor`): base colour and emissive as colour, the normal map as
/// a normal map and lossless, metallic-roughness as data. The same picture
/// in a colour slot and in the normal slot is two uploads.
#[test]
fn a_material_s_maps_are_uploaded_by_what_they_hold() {
    use aurora_assets::j2k::TextureContent;
    let options = import_texture::Options::default();
    let contents: Vec<_> = (0..4).map(|slot| map_options(options, slot).content).collect();
    assert_eq!(
        contents,
        [
            TextureContent::Colour,
            TextureContent::Normal,
            TextureContent::Data,
            TextureContent::Colour
        ]
    );
    assert!(import_texture::lossless(1024, 1024, map_options(options, 1)));
    assert!(!import_texture::lossless(1024, 1024, map_options(options, 0)));
    let map = LocalImage {
        path: None,
        key: Uuid::new_v4(),
        name: "Shared".into(),
        pixels: image(4, 4),
        asset: None,
        empty_alpha: false,
        from_group: false,
        stored: None,
    };
    let key = |slot| map.upload_key(map_options(options, slot));
    assert_eq!(key(0), key(3));
    assert_ne!(key(0), key(1));
    assert_ne!(key(1), key(2));
}

/// A sound preview that cannot be made (a part kept past the sound's end)
/// frees Play again instead of leaving it busy.
#[test]
fn a_sound_preview_that_cannot_be_made_frees_play() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut entry = Entry::new(
        "short.wav".into(),
        Ok(Source::Sound(Arc::new(aurora_assets::import_sound::Sound {
            source_channels: 1,
            source_bits: Some(16),
            mono: vec![0.1; 4410],
        }))),
        Default::default(),
    );
    entry.sound.options.start = 5.0;
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let rig = Arc::new(crate::scene::anim::Rig::new(
        &aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton"),
    ));
    imports.play(id, &jobs, &ctx, rig);
    assert!(imports.entries[0].sound.preparing);
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(!imports.entries[0].sound.preparing, "Play is free again");
    assert_eq!(imports.play_request, None);
}

/// Refresh automatically turned off while a check of the file runs: its
/// answer reloads nothing. The jobs run inline, so a reload started by
/// mistake would read the new version within the same poll: the source
/// and the stamp left as they were show none started.
#[test]
fn a_watch_answer_after_refresh_is_turned_off_reloads_nothing() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let dir = std::env::temp_dir().join(format!("aurora-late-watch-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("folder");
    let path = dir.join("wood.png");
    let mut bytes = Vec::new();
    image::RgbaImage::new(8, 8)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("png");
    // the file on disk is another version than the row's 4 × 4 pixels
    std::fs::write(&path, bytes).expect("the new version");
    let source = image(4, 4);
    let mut entry = Entry::new(path.clone(), Ok(Source::Texture(source.clone())), Default::default());
    let read_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    let mut watch = local::Watch::new(vec![path.clone()], &vec![(path.clone(), Some((read_at, 3)))]);
    watch.pending = true;
    entry.watch = Some(watch);
    entry.local_live = false;
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    imports
        .tx
        .send(Worker::Watch(id, local::stamp(std::slice::from_ref(&path))))
        .expect("answer");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let entry = &imports.entries[0];
    assert!(!entry.reloading, "nothing reloads");
    assert!(
        matches!(&entry.source, Some(Source::Texture(kept)) if Arc::ptr_eq(kept, &source)),
        "the row's pixels"
    );
    let watch = entry.watch.as_ref().expect("watched");
    assert!(!watch.pending);
    assert_eq!(watch.stamp, vec![(path.clone(), Some((read_at, 3)))], "its stamp untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A collision file reply for a shape no longer chosen is left, its failure
/// too: switching to Hull while My preset loads keeps the footer clear. A
/// failure of the shape still chosen is said.
#[test]
fn a_collision_file_failure_for_a_shape_left_is_not_reported() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut draft = mesh_fixture();
    draft.options.physics_source = 8;
    let entry = Entry::new("box.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let shape = |imports: &mut Imports, source: i32| {
        if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
            draft.options.physics_source = source;
        }
    };
    // Hull chosen while the preset loaded
    shape(&mut imports, -1);
    imports
        .tx
        .send(Worker::MeshFile(id, 8, 1, Err("unreadable preset".into())))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(imports.message.is_empty(), "about a shape no longer used: {}", imports.message);
    // My preset still chosen: its failure is said
    shape(&mut imports, 8);
    imports
        .tx
        .send(Worker::MeshFile(id, 8, 2, Err("unreadable preset".into())))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(imports.message, "unreadable preset");
}

/// My preset's file gone when its load ran: nothing loads, no error line,
/// and the file kept from before is not My preset's (not priced as it).
/// A reply to an older request changes nothing.
#[test]
fn a_preset_file_gone_loads_nothing_and_retires_the_one_kept() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut draft = mesh_fixture();
    draft.options.physics_source = 8;
    draft.physics_preset = true;
    draft.file_asked[mesh::Draft::file_slot(8)] = 2;
    let entry = Entry::new("box.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let preset = |imports: &Imports| matches!(&imports.entries[0].source, Some(Source::Mesh(draft)) if draft.physics_preset);
    imports.tx.send(Worker::PresetMissing(id, 1)).expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(preset(&imports), "an older request's reply changes nothing");
    imports.tx.send(Worker::PresetMissing(id, 2)).expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(!preset(&imports), "the file kept is not My preset's");
    assert!(imports.message.is_empty(), "no error line");
}

/// Loading My preset retires the preset loaded before at once, before its
/// file is even looked for: a load that finds nothing never leaves the old
/// one priced as the new one.
#[test]
fn loading_a_preset_retires_the_one_loaded_before_at_once() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut draft = mesh_fixture();
    draft.options.physics_source = 8;
    draft.physics_preset = true;
    let entry = Entry::new("box.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    imports.mesh_file_path(id, PathBuf::from("/nowhere/preset.dae"), &jobs, &ctx);
    assert!(
        matches!(&imports.entries[0].source, Some(Source::Mesh(draft)) if !draft.physics_preset),
        "retired as the load is asked"
    );
}

/// A staged local preview whose row is gone (uploaded) watches what it
/// shows from the stamps of its read: the version saved after it was given
/// its source is a change at the next check.
#[test]
fn a_staged_preview_left_by_its_row_watches_from_its_read() {
    let mut row = Entry::new("wood.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    let read_at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    row.read_stamp = vec![(row.path.clone(), Some((read_at, 3)))];
    let id = row.id;
    let mut imports = Imports {
        entries: vec![row],
        ..Default::default()
    };
    let twin = imports.ensure_twin(id).expect("twin");
    if let Some(twin) = imports.entries.iter_mut().find(|entry| entry.id == twin) {
        twin.staged = true;
    }
    imports.entries.retain(|entry| entry.id != id);
    assert!(imports.sync_twins().is_empty(), "kept as a preview of its own");
    let twin = imports.entries.iter().find(|entry| entry.id == twin).expect("kept");
    let watch = twin.watch.as_ref().expect("watched");
    assert_eq!(
        watch.stamp,
        vec![(PathBuf::from("wood.png"), Some((read_at, 3)))],
        "the stamp of its read"
    );
    assert!(!twin.local_live, "Refresh off until turned on");
}

/// A manual Reload keeps the stamp of the files as it read them: a save
/// made while it ran is still a change for Refresh. A row reads again with
/// its own type's loader, whatever category is shown.
#[test]
fn a_manual_reload_keeps_the_stamp_of_what_it_read() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let dir = std::env::temp_dir().join(format!("aurora-reload-stamp-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("folder");
    let path = dir.join("wood.png");
    let png = |size: u32| {
        let mut bytes = Vec::new();
        image::RgbaImage::new(size, size)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("png");
        bytes
    };
    std::fs::write(&path, png(4)).expect("B");
    let mut entry = Entry::new(path.clone(), Ok(Source::Texture(image(4, 4))), Default::default());
    entry.watch = Some(local::Watch::stamped(vec![path.clone()]));
    entry.local_live = true;
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        choice: Choice::Sound,
        ..Default::default()
    };
    assert_eq!(Choice::of(&imports.entries[0]), Some(Choice::Texture));
    let read = local::stamp(std::slice::from_ref(&path));
    // read inline (version B), then C is saved before the reply is handled
    assert!(imports.reload(id, &jobs, &ctx));
    std::fs::write(&path, png(8)).expect("C");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let entry = &imports.entries[0];
    assert!(matches!(entry.status, Status::Ready), "read as a texture, not a sound");
    assert_eq!(entry.watch.as_ref().map(|watch| &watch.stamp), Some(&read), "C is still a change");
    assert_ne!(read, local::stamp(std::slice::from_ref(&path)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A level file above that holds fewer triangles than the levels under it
/// need for their materials is found, from the level that meets it; a file
/// with enough, or a level under it limited by error or using the one
/// above, is not a conflict.
#[test]
fn a_level_file_too_small_for_the_levels_under_it_is_found() {
    let mut draft = mesh_fixture();
    let file: usize = draft.scene.models.iter().map(aurora_assets::import_mesh::Model::triangles).sum();
    for lod in &mut draft.lods {
        lod.source = mesh::LodSource::Legacy;
        lod.error_mode = false;
    }
    draft.lods[2].source = mesh::LodSource::File;
    draft.lods[2].file = Some(draft.scene.clone());
    assert_eq!(
        mesh::file_floor_conflict(&draft.lods, file + 1),
        Some((1, 2, file)),
        "Low meets the Medium file"
    );
    assert_eq!(mesh::file_floor_conflict(&draft.lods, file), None, "the file has enough");
    draft.lods[1].source = mesh::LodSource::Above;
    assert_eq!(
        mesh::file_floor_conflict(&draft.lods, file + 1),
        Some((0, 2, file)),
        "Low uses Medium: Lowest meets the file through it"
    );
    draft.lods[0].error_mode = true;
    assert_eq!(
        mesh::file_floor_conflict(&draft.lods, file + 1),
        None,
        "limited by error: no number to compare"
    );
}

fn created(local_id: u32, scale: glam::Vec3, position: glam::Vec3) -> local::Created {
    local::Created {
        id: Uuid::new_v4(),
        local_id,
        scale,
        position,
    }
}

/// The region's reply names no request: the preview anchor is the prim of
/// the size sent where it was placed, not another Create click's prim of
/// the same size arriving first (one the build tools gave up on included),
/// nor a prim that came while the pointer looked for its place.
#[test]
fn the_preview_anchor_is_told_apart_by_its_size_and_place() {
    let size = glam::Vec3::new(0.3, 0.4, 0.5);
    let point = glam::Vec3::new(120.0, 80.0, 22.0);
    let mut rez = local::Rez {
        entry: Uuid::new_v4(),
        known: Default::default(),
        anchor: Some(local::Anchor::Armed),
        scale: None,
        point: None,
    };
    // came while armed: known once the cube is sent
    let while_armed = created(10, size, point);
    rez.sent(std::time::Instant::now(), size, point, [while_armed.id].into_iter().collect());
    // a same-size Create prim answered late, elsewhere; a default box here
    let late = created(11, size, point + glam::Vec3::new(12.0, 0.0, 0.0));
    let other_size = created(12, glam::Vec3::splat(0.5), point);
    let none = rez.anchor_prim(&HashSet::new(), &[while_armed, late, other_size]);
    assert_eq!(none, None, "none of them is the anchor");
    let anchor = created(13, size, point + glam::Vec3::new(0.0, 0.0, 0.25));
    assert_eq!(
        rez.anchor_prim(&HashSet::new(), &[late, while_armed, anchor, other_size]),
        Some(anchor.id)
    );
    assert_eq!(
        rez.anchor_prim(&[anchor.id].into_iter().collect(), &[anchor]),
        None,
        "claimed by a dropped anchor"
    );
}

/// File (or My preset) chosen for the collision with no file loaded: no
/// price is asked for the hull shown meanwhile.
#[test]
fn no_price_is_asked_while_the_chosen_physics_file_is_missing() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    for source in [5, 8] {
        let mut draft = mesh_fixture();
        draft.options.physics_source = source;
        draft.physics_file = None;
        let entry = Entry::new("chair.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
        let id = entry.id;
        let mut imports = Imports {
            choice: Choice::Mesh,
            active: Some(id),
            entries: vec![entry],
            ..Default::default()
        };
        imports.quote_mesh(id, &ctx, &jobs, &world, &Default::default(), Permissions::default());
        let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
            panic!("mesh")
        };
        assert!(draft.pending.is_none(), "source {source}: nothing asked");
        assert_eq!(imports.message, aurora_i18n::tr!("import-physics-file-needed"));
    }
    // My preset whose file did not load, over a file chosen for File: not
    // priced with that other file
    let mut draft = mesh_fixture();
    draft.options.physics_source = 8;
    draft.physics_file = Some(draft.scene.clone());
    draft.physics_preset = false;
    let entry = Entry::new("chair.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    imports.quote_mesh(id, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.pending.is_none(), "My preset waits for its own file");
}

/// A dropped anchor's prim, answering after a new placement is armed, is
/// claimed by that anchor, the oldest first, and never by the new one.
#[test]
fn a_dropped_anchor_claims_its_own_prim() {
    let now = std::time::Instant::now();
    let size = glam::Vec3::splat(0.5);
    let (old_prim, new_prim, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let point = glam::Vec3::new(30.0, 40.0, 21.0);
    let mut dropped = vec![local::Unclaimed {
        at: now,
        scale: size,
        point,
        known: [other].into_iter().collect(),
    }];
    let mut claimed = HashSet::new();
    // nothing of its size yet
    assert_eq!(
        local::claim(
            &mut dropped,
            &mut claimed,
            &[
                local::Created {
                    id: other,
                    ..created(3, size, point)
                },
                created(4, glam::Vec3::ONE, point),
                // its size, far from where it was placed
                created(5, size, point + glam::Vec3::splat(9.0)),
            ],
            now
        ),
        0
    );
    assert_eq!(dropped.len(), 1);
    // its prim comes first: claimed; the next one of that size is free
    assert_eq!(
        // listed in reused slots' order: the region's order still decides
        local::claim(
            &mut dropped,
            &mut claimed,
            &[
                local::Created {
                    id: new_prim,
                    ..created(21, size, point)
                },
                local::Created {
                    id: old_prim,
                    ..created(20, size, point)
                },
            ],
            now
        ),
        1
    );
    assert!(dropped.is_empty());
    assert!(claimed.contains(&old_prim) && !claimed.contains(&new_prim));
    // unanswered for 15 s: forgotten
    let mut late = vec![local::Unclaimed {
        at: now,
        scale: size,
        point,
        known: HashSet::new(),
    }];
    local::claim(&mut late, &mut claimed, &[], now + std::time::Duration::from_secs(16));
    assert!(late.is_empty());
}

/// Closing the window disarms a preview ready to be placed; one already
/// sent is still awaited.
#[test]
fn closing_the_window_disarms_an_unplaced_preview() {
    for (anchor, kept) in [
        (local::Anchor::Armed, false),
        (local::Anchor::Sent(std::time::Instant::now()), true),
    ] {
        let mut imports = Imports {
            local_rez: Some(local::Rez {
                entry: Uuid::new_v4(),
                known: Default::default(),
                anchor: Some(anchor),
                scale: None,
                point: None,
            }),
            ..Default::default()
        };
        imports.window_closed();
        assert_eq!(imports.local_rez.is_some(), kept);
    }
}

/// A collision file that arrives after another shape was chosen (Hull
/// meanwhile) is left: the shape chosen stays.
#[test]
fn a_late_collision_file_leaves_the_shape_chosen_since() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut draft = mesh_fixture();
    draft.options.physics_source = 4;
    let scene = draft.scene.clone();
    let entry = Entry::new("chair.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    for (request, level) in [(1, 8), (2, 4)] {
        imports
            .tx
            .send(Worker::MeshFile(
                id,
                level,
                request,
                Ok((scene.clone(), Default::default(), PathBuf::from("preset.dae"), Vec::new())),
            ))
            .expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
            panic!("mesh")
        };
        assert_eq!(draft.options.physics_source, 4, "level {level}: the shape chosen stays");
        assert!(draft.physics_file.is_none());
    }
    // still the shape that asked: taken
    if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
        draft.options.physics_source = 8;
    }
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            8,
            3,
            Ok((scene, Default::default(), PathBuf::from("preset.dae"), Vec::new())),
        ))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(draft.physics_file.is_some() && draft.physics_preset);
}

/// An animation bound again for a timing edited while paused goes on from
/// where it stood, not from its start.
#[test]
fn a_rebound_animation_goes_on_from_where_it_stood() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let animation = demo::tail_animation();
    let rig = crate::scene::anim::Rig::new(
        &aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton"),
    );
    let bound = Arc::new(crate::scene::anim::BoundAnim::bind(animation.clone(), &rig));
    let mut entry = Entry::new(
        "tail.anim".into(),
        Ok(Source::Animation {
            bytes: Arc::new(Vec::new()),
            animation: Arc::new(animation),
            bvh: None,
        }),
        Default::default(),
    );
    entry.player.resume_at = Some(0.4);
    let id = entry.id;
    let request = Uuid::new_v4();
    let mut imports = Imports {
        entries: vec![entry],
        play_request: Some(request),
        ..Default::default()
    };
    imports.tx.send(Worker::Animation(request, id, bound)).expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let player = &imports.entries[0].player;
    assert!(player.playing);
    assert!((player.position - 0.4).abs() < 1e-6, "{}", player.position);
    assert!(player.resume_at.is_none());
}

/// Play pressed, then a loop end dragged before the bind came back: the
/// reply bound with the old timing never plays; the animation is bound
/// again with the timing it has now, and plays that one.
#[test]
fn a_bind_with_a_timing_changed_meanwhile_plays_the_new_timing() {
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let animation = demo::tail_animation();
    let old = Arc::new(crate::scene::anim::BoundAnim::bind(animation.clone(), &world.avatar_lib.rig));
    let mut edited = animation.clone();
    edited.loop_out = (edited.loop_out * 0.5).max(edited.loop_in);
    edited.ease_in += 0.1;
    let entry = Entry::new(
        "tail.anim".into(),
        Ok(Source::Animation {
            bytes: Arc::new(Vec::new()),
            animation: Arc::new(edited.clone()),
            bvh: None,
        }),
        Default::default(),
    );
    let id = entry.id;
    let request = Uuid::new_v4();
    let mut imports = Imports {
        entries: vec![entry],
        play_request: Some(request),
        ..Default::default()
    };
    imports.tx.send(Worker::Animation(request, id, old)).expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_ne!(imports.play_request, Some(request), "the old request is replaced");
    // the new bind ran inline: its reply comes at the next poll
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let player = &imports.entries[0].player;
    assert!(player.playing, "it plays");
    let bound = player.bound.as_ref().expect("bound");
    assert_eq!(
        animation::metadata(&bound.anim),
        animation::metadata(&edited),
        "with the timing it has now"
    );
}

/// Refresh turned on for an ordinary queued texture stays on after the
/// reload its first save started: the next save is seen too.
#[test]
fn refresh_stays_on_after_an_ordinary_row_reloads() {
    // the reload runs at once: its reply is handled in the same poll
    let _inline = crate::scene::jobs::execute_inline_on_this_thread();
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let root = std::env::temp_dir().join(format!("aurora-refresh-{}", Uuid::new_v4()));
    demo::fixtures(&root).expect("fixtures");
    let path = root.join("texture-demo.png");
    let mut entry = Entry::new(path.clone(), Ok(Source::Texture(image(4, 4))), Default::default());
    assert!(!entry.local && entry.watch.is_none(), "an ordinary row");
    entry.watch = Some(local::Watch::stamped(vec![path.clone()]));
    entry.local_live = true;
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let saved = vec![(path, Some((std::time::SystemTime::UNIX_EPOCH, 1)))];
    imports.tx.send(Worker::Watch(id, saved.clone())).expect("answer");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert!(!imports.entries[0].reloading);
    assert!(
        matches!(&imports.entries[0].source, Some(Source::Texture(image)) if (image.width, image.height) != (4, 4)),
        "the save reloaded the file"
    );
    let watch = imports.entries[0].watch.as_ref().expect("Refresh still watches the file");
    assert_eq!(watch.stamp, saved, "the save that started the reload, so a later one differs");
    let _ = std::fs::remove_dir_all(root);
}

/// Loading another preset retires My preset's file until the new one
/// loads: an earlier load's reply is left, its file or its failure, and a
/// failed load leaves My preset with no file of its own.
#[test]
fn a_new_preset_load_retires_the_old_preset_until_it_loads() {
    let ctx = egui::Context::default();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut draft = mesh_fixture();
    let scene = draft.scene.clone();
    draft.options.physics_source = 8;
    draft.physics_file = Some(scene.clone());
    draft.physics_path = Some(PathBuf::from("B.dae"));
    draft.physics_preset = true;
    let entry = Entry::new("chair.dae".into(), Ok(Source::Mesh(Box::new(draft))), Default::default());
    let id = entry.id;
    let mut imports = Imports {
        choice: Choice::Mesh,
        active: Some(id),
        entries: vec![entry],
        ..Default::default()
    };
    let missing = std::env::temp_dir().join(format!("aurora-missing-{}.dae", Uuid::new_v4()));
    imports.mesh_file_path(id, missing, &jobs, &ctx);
    let draft = |imports: &Imports| match &imports.entries[0].source {
        Some(Source::Mesh(draft)) => (draft.physics_preset, draft.file_loading(8), draft.physics_file.is_some()),
        _ => panic!("mesh"),
    };
    assert_eq!(draft(&imports), (false, true, true), "B is shown, not priced as My preset");
    // B's own load, answered late
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            8,
            0,
            Ok((scene.clone(), Default::default(), PathBuf::from("B.dae"), Vec::new())),
        ))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    // the new file's own reply may already have come in the same poll
    let after = draft(&imports);
    assert_eq!((after.0, after.2), (false, true), "the earlier load is left");
    // the new file fails to load
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while draft(&imports).1 && std::time::Instant::now() < deadline {
        imports.poll(&ctx, &jobs, &world, &Default::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(draft(&imports), (false, false, true));
    // B's own load succeeds after C failed: still not My preset's
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            8,
            0,
            Ok((scene.clone(), Default::default(), PathBuf::from("B.dae"), Vec::new())),
        ))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(draft(&imports), (false, false, true), "B's late success is left");
    imports.quote_mesh(id, &ctx, &jobs, &world, &Default::default(), Permissions::default());
    let Some(Source::Mesh(mesh)) = &imports.entries[0].source else {
        panic!("mesh")
    };
    assert!(mesh.pending.is_none(), "no price with B for My preset");
    // two loads asked: the newer loads first, the older fails late
    if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
        draft.file_asked[4] = draft.file_done[4] + 2;
    }
    let (older, newer) = (draft_requests(&imports).1 - 1, draft_requests(&imports).1);
    imports
        .tx
        .send(Worker::MeshFile(
            id,
            8,
            newer,
            Ok((scene, Default::default(), PathBuf::from("D.dae"), Vec::new())),
        ))
        .expect("send");
    imports
        .tx
        .send(Worker::MeshFile(id, 8, older, Err("C is gone".into())))
        .expect("send");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    assert_eq!(draft(&imports), (true, false, true), "D stays My preset's file");
}

fn draft_requests(imports: &Imports) -> (u64, u64) {
    match &imports.entries[0].source {
        Some(Source::Mesh(draft)) => (draft.file_done[4], draft.file_asked[4]),
        _ => panic!("mesh"),
    }
}

/// Retain thins only a level of detail taken as the collision shape, the
/// sources its control is shown for: a collision file goes up as made.
#[test]
fn retain_thins_a_level_taken_as_the_shape_and_never_a_collision_file() {
    let mut draft = reducible_mesh_fixture();
    let whole = draft.scene.models[0].triangles();
    draft.options.retain = 0.1;
    draft.options.physics_source = 3;
    let thinned = mesh::prepare(&draft).expect("prepared").physics[0]
        .as_ref()
        .map(|model| model.triangles());
    assert!(thinned.is_some_and(|count| count < whole), "the High level, thinned");
    draft.options.physics_source = 5;
    draft.physics_file = Some(draft.scene.clone());
    let file = mesh::prepare(&draft).expect("prepared").physics[0]
        .as_ref()
        .map(|model| model.triangles());
    assert_eq!(file, Some(whole), "the file, as made");
}

/// A refresh turned on for a row of the queue watches the files its
/// source reads, as a local preview does: a material's maps too.
#[test]
fn a_refresh_of_a_queued_row_watches_the_files_its_source_reads() {
    let mut entry = Entry::new("look.gltf".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    entry.dependencies = vec!["look.gltf".into(), "look_color.png".into()];
    let paths = files::watch_paths(&entry);
    assert!(paths.contains(&std::path::PathBuf::from("look_color.png")), "its map");
    assert!(paths.contains(&std::path::PathBuf::from("look.gltf")), "its own file");
    let lone = Entry::new("lone.png".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    assert_eq!(
        files::watch_paths(&lone),
        vec![std::path::PathBuf::from("lone.png")],
        "a texture: its file"
    );
}

/// A watched row of the queue reloaded with a source that reads other
/// files (a map renamed in the document) watches those files after it, and
/// keeps the stamp of a file it already watched.
#[test]
fn a_reloaded_queued_row_watches_the_files_its_new_source_reads() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let mut entry = Entry::new("look.gltf".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    entry.dependencies = vec!["look.gltf".into(), "A.png".into()];
    entry.watch = Some(local::Watch::stamped(files::watch_paths(&entry)));
    entry.local_live = true;
    let kept = (PathBuf::from("look.gltf"), Some((std::time::SystemTime::UNIX_EPOCH, 7)));
    if let Some(watch) = &mut entry.watch {
        watch.stamp = vec![kept.clone(), (PathBuf::from("A.png"), None)];
    }
    let id = entry.id;
    let mut imports = Imports {
        entries: vec![entry],
        ..Default::default()
    };
    let mut reloaded = Entry::new("look.gltf".into(), Ok(Source::Texture(image(4, 4))), Default::default());
    reloaded.dependencies = vec!["look.gltf".into(), "B.png".into()];
    imports.tx.send(Worker::Reloaded(id, Ok(vec![reloaded]))).expect("reload");
    imports.poll(&ctx, &jobs, &world, &Default::default());
    let watch = imports.entries[0].watch.as_ref().expect("still watched");
    assert!(watch.paths.contains(&PathBuf::from("B.png")), "the new map");
    assert!(!watch.paths.contains(&PathBuf::from("A.png")), "not the old one");
    // the rule a replaced level or collision file goes through
    let entry = &mut imports.entries[0];
    entry.watch.as_mut().expect("watched").stamp = vec![kept.clone()];
    entry.dependencies.push("C.png".into());
    files::rewatch(entry, &Vec::new());
    let watch = entry.watch.as_ref().expect("watched");
    assert!(watch.paths.contains(&PathBuf::from("C.png")));
    assert!(watch.stamp.contains(&kept), "a file already watched keeps its stamp");
}

/// The first price of a long queue is still good when the last one comes, and
/// when its own turn to be sent does: the time counts once nothing holds it.
#[test]
fn a_price_waits_for_the_queue_before_its_time_counts() {
    let entries: Vec<_> = ["first.dae", "last.dae"]
        .into_iter()
        .map(|name| Entry::new(name.into(), Ok(Source::Mesh(Box::new(mesh_fixture()))), Default::default()))
        .collect();
    let mut imports = Imports {
        choice: Choice::Mesh,
        entries,
        ..Default::default()
    };
    fn draft(imports: &mut Imports, index: usize) -> &mut mesh::Draft {
        let Some(Source::Mesh(draft)) = &mut imports.entries[index].source else {
            panic!("mesh")
        };
        draft
    }
    let price = |imports: &mut Imports, index: usize| {
        let request = Uuid::new_v4();
        draft(imports, index).pending = Some(request);
        imports.mesh_quoted(
            request,
            Ok(aurora_net::inventory::mesh_upload::Quote {
                token: request,
                cost: 10,
                data: aurora_llsd::Llsd::Undef,
            }),
        );
        request
    };
    let too_old = |imports: &mut Imports| {
        for index in 0..2 {
            let draft = draft(imports, index);
            draft.quoted_at = draft.quoted_at.map(|_| Instant::now() - mesh::QUOTE_KEPT);
        }
    };
    let priced = |imports: &mut Imports| [0, 1].map(|index| draft(imports, index).quote.is_some());

    let first = price(&mut imports, 0);
    draft(&mut imports, 1).pending = Some(Uuid::new_v4());
    too_old(&mut imports);
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [true, false], "the last price is still asked");
    let last = price(&mut imports, 1);
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [true, true], "the first one's time starts now");
    assert_eq!(imports.total(&prices()), Some(20));

    // the question asked, then an upload longer than that
    imports.confirm = true;
    too_old(&mut imports);
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [true, true], "the question is open");
    imports.confirm = false;
    let step = material_step(&imports.entries[0], Default::default(), Box::new([None, None, None, None]));
    imports.current = Some((Uuid::new_v4(), step));
    too_old(&mut imports);
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [true, true], "the queue is being sent");
    imports.current = None;
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [true, true], "and its time starts again after");
    assert!(imports.discarded_quotes.is_empty());

    too_old(&mut imports);
    imports.expire_quotes();
    assert_eq!(priced(&mut imports), [false, false], "nothing holds them any more");
    assert_eq!(imports.discarded_quotes, [first, last], "the session is told to let go of them");
}

/// The doubt an upload left stays with its row, put back and priced again:
/// the footer's next message took it away.
#[test]
fn an_upload_s_doubt_stays_with_its_row_until_it_is_in() {
    let (mut imports, request) = paid_texture_batch();
    let failed = imports.entries[0].id;
    let doubt = aurora_i18n::tr!("import-unknown-outcome");
    imports.uploaded(request, Err(Error::Unknown));
    assert_eq!(imports.entries[1].unsure, None, "never sent");
    imports.restore_draft(failed);
    imports.message = "No price".into();
    assert!(matches!(imports.entries[0].status, Status::Ready));
    assert_eq!(imports.entries[0].unsure.as_deref(), Some(doubt));

    // refused for certain this time: the first one may be in all the same
    let again = |imports: &mut Imports| {
        let request = Uuid::new_v4();
        let entry = &imports.entries[0];
        let step = Step {
            kind: Kind::Texture,
            source: Source::Texture(image(16, 16)),
            cost: 10,
            ..material_step(entry, Default::default(), Box::new([None, None, None, None]))
        };
        imports.current = Some((request, step));
        request
    };
    let request = again(&mut imports);
    imports.uploaded(request, Err(Error::Rejected));
    assert_eq!(imports.entries[0].unsure.as_deref(), Some(doubt));

    let request = again(&mut imports);
    let item = aurora_net::inventory::InvItem {
        id: Uuid::new_v4(),
        ..Default::default()
    };
    imports.uploaded(request, Ok(aurora_net::inventory::upload::Receipt { item, cost: 10 }));
    assert!(matches!(imports.entries[0].status, Status::Done(_)));
    assert_eq!(imports.entries[0].unsure, None);

    // a refusal leaves no doubt
    let (mut imports, request) = paid_texture_batch();
    imports.uploaded(request, Err(Error::Rejected));
    assert_eq!(imports.entries[0].unsure, None);
}
