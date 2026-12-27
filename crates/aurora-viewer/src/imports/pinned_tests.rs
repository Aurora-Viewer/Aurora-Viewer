use super::*;
use aurora_net::inventory::InvFolder;

const ROOT: Uuid = Uuid::from_u128(1);
const TARGET: Uuid = Uuid::from_u128(2);
const TRASH: Uuid = Uuid::from_u128(3);
const BATCH: Uuid = Uuid::from_u128(4);
const TRASH_TYPE: i32 = 14;

/// A world with the root, two plain folders and the trash.
fn world() -> crate::world::World {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.inventory.root = ROOT;
    world.balance = Some(1000);
    let folder = |id, parent, name: &str, type_default| InvFolder {
        id,
        parent,
        name: name.into(),
        type_default,
        ..Default::default()
    };
    world.inventory.created_folders(vec![
        folder(ROOT, Uuid::nil(), "Inventory", 8),
        folder(TARGET, ROOT, "Tattoos", -1),
        folder(TRASH, ROOT, "Trash", TRASH_TYPE),
        folder(BATCH, ROOT, "Batch", -1),
    ]);
    world
}

fn texture() -> Entry {
    Entry::new(
        "kiss.png".into(),
        Ok(Source::Texture(super::super::tests::image(16, 16))),
        Default::default(),
    )
}

fn prices() -> Prices {
    Prices {
        texture: Some(10),
        large_texture: Some(40),
        sound: Some(10),
        animation: Some(10),
    }
}

/// Imports holding `count` textures loaded by a pick pinned to TARGET.
fn pinned(count: usize) -> Imports {
    let mut imports = Imports {
        choice: Choice::Texture,
        ..Default::default()
    };
    let request = Uuid::new_v4();
    imports.pin_request = Some((request, TARGET));
    let mut entries: Vec<Entry> = (0..count).map(|_| texture()).collect();
    imports.pin_loaded(request, &mut entries);
    imports.entries.extend(entries);
    imports
}

#[test]
fn a_pinned_pick_keeps_its_folder_under_the_default_folders() {
    let world = world();
    let mut imports = pinned(2);
    let mut other = texture();
    other.folder = TARGET;
    imports.entries.push(other);

    imports.sync_destinations(&Preferences::default(), &world, &Default::default());

    assert_eq!(imports.entries[0].folder, TARGET);
    assert_eq!(imports.entries[1].folder, TARGET);
    assert_eq!(imports.entries[2].folder, ROOT, "an unpinned file follows the default folders");
}

#[test]
fn a_pinned_pick_uploads_into_its_folder() {
    let world = world();
    let mut imports = pinned(1);
    let prefs = Preferences::default();
    imports.sync_destinations(&prefs, &world, &Default::default());

    imports.start(&world, &Default::default(), &prefs, &prices());

    assert_eq!(imports.queue.len(), 1);
    assert_eq!(imports.queue[0].folder, TARGET);
    assert_eq!(imports.queue[0].kind, Kind::Texture);
}

#[test]
fn a_pinned_pick_stays_out_of_the_folder_plan() {
    let world = world();
    let mut imports = pinned(1);
    let prefs = Preferences {
        use_default_folders: false,
        folder_layout: Some(folders::Layout::Flat),
        ..Default::default()
    };

    imports.sync_destinations(&prefs, &world, &Default::default());

    assert_eq!(imports.entries[0].folder, TARGET);
    assert!(imports.entries[0].upload_path.is_none(), "no folder to create for it");
    assert!(imports.folder_plan_valid(&world));
    assert!(imports.folder_plan_ready(&world));
}

#[test]
fn a_trashed_folder_releases_its_pin() {
    let mut world = world();
    let mut imports = pinned(1);
    if let Some(folder) = world.inventory.folders.get_mut(&TARGET) {
        folder.info.parent = TRASH;
    }

    imports.sync_destinations(&Preferences::default(), &world, &Default::default());

    assert!(!imports.is_pinned(&imports.entries[0]));
    assert_eq!(imports.entries[0].folder, ROOT);
}

#[test]
fn another_pick_is_not_pinned() {
    let mut imports = Imports {
        pin_request: Some((Uuid::new_v4(), TARGET)),
        ..Default::default()
    };
    let mut entries = vec![texture()];

    imports.pin_loaded(Uuid::new_v4(), &mut entries);

    assert!(imports.pinned.is_empty());
    assert_ne!(entries[0].folder, TARGET);
    assert!(imports.pin_request.is_none(), "a stale pin does not wait for a later pick");
}

/// Imports holding `source`, loaded by a pick pinned to TARGET.
fn pinned_source(source: Source) -> Imports {
    let mut imports = Imports {
        choice: Choice::Bulk,
        ..Default::default()
    };
    let request = Uuid::new_v4();
    imports.pin_request = Some((request, TARGET));
    let mut entries = vec![Entry::new("pick".into(), Ok(source), Default::default())];
    imports.pin_loaded(request, &mut entries);
    imports.entries.extend(entries);
    imports
}

#[test]
fn a_pinned_materials_textures_go_to_its_folder() {
    let world = world();
    let map = files::local_image((*super::super::tests::image(16, 16)).clone(), "map".into());
    let mut imports = pinned_source(Source::Material {
        value: Default::default(),
        images: Box::new([Some(map), None, None, None]),
    });
    let prefs = Preferences::default();
    imports.sync_destinations(&prefs, &world, &Default::default());

    imports.start(&world, &Default::default(), &prefs, &prices());

    let texture = imports
        .queue
        .iter()
        .find(|step| step.kind == Kind::Texture)
        .expect("the map's upload");
    assert_eq!(texture.folder, TARGET);
}

/// The folders of the first entry's fee request: the mesh's, its textures'.
fn quoted_folders(imports: &mut Imports, world: &crate::world::World) -> (Uuid, Uuid) {
    let id = imports.entries[0].id;
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();

    imports.quote_mesh(id, &ctx, &jobs, world, &Default::default(), Default::default());

    // The fee request is prepared on a worker.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let commands = imports.poll(&ctx, &jobs, world, &Default::default());
        if let Some(upload) = commands.into_iter().find_map(|command| match command {
            aurora_net::NetCommand::QuoteMesh { upload, .. } => Some(upload),
            _ => None,
        }) {
            return (upload.folder, upload.texture_folder);
        }
        assert!(std::time::Instant::now() < deadline, "no fee request");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_pinned_meshs_textures_go_to_its_folder() {
    let world = world();
    let mut imports = pinned_source(Source::Mesh(Box::new(super::super::tests::mesh_fixture())));
    imports.sync_destinations(&Preferences::default(), &world, &Default::default());

    assert_eq!(quoted_folders(&mut imports, &world), (TARGET, TARGET));
}

#[test]
fn a_pinned_mesh_ignores_the_folder_plan() {
    let world = world();
    let mut imports = pinned_source(Source::Mesh(Box::new(super::super::tests::mesh_fixture())));
    let prefs = Preferences {
        use_default_folders: false,
        batch_folder: BATCH,
        folder_layout: Some(folders::Layout::Flat),
        ..Default::default()
    };
    imports.sync_destinations(&prefs, &world, &Default::default());

    assert_eq!(quoted_folders(&mut imports, &world), (TARGET, TARGET));

    imports.pinned.clear();
    imports.sync_destinations(&prefs, &world, &Default::default());

    assert_eq!(
        quoted_folders(&mut imports, &world),
        (BATCH, BATCH),
        "an unpinned mesh follows the plan"
    );
}

#[test]
fn a_pinned_pick_takes_every_type_after_an_images_only_import() {
    let mut imports = Imports::default();
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    imports.open_type_window(&ctx, Choice::Texture);
    assert_ne!(imports.type_filters, [true; 5], "images only");

    imports.upload_assets_to(&jobs, &ctx, Preferences::default().texture(), TARGET);

    assert_eq!(imports.type_filters, [true; 5]);
    assert_eq!(imports.pin_request, imports.pending_files.map(|request| (request, TARGET)));
    assert!(imports.pin_request.is_some());
}

#[test]
fn a_busy_importer_takes_no_pinned_pick() {
    let ctx = egui::Context::default();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let reading = Imports {
        pending_files: Some(Uuid::new_v4()),
        ..Default::default()
    };
    let confirming = Imports {
        confirm: true,
        ..Default::default()
    };
    assert!(Imports::default().can_pick());

    for mut imports in [reading, confirming] {
        assert!(!imports.can_pick());
        imports.open_type_window(&ctx, Choice::Texture);
        let filters = imports.type_filters;

        imports.upload_assets_to(&jobs, &ctx, Preferences::default().texture(), TARGET);

        assert!(imports.pin_request.is_none());
        assert_eq!(imports.type_filters, filters, "the list keeps the types it shows");
    }
}
