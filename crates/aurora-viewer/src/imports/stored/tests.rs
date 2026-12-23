use super::*;

/// One 32 × 32 image, decoded with its alpha channel.
const IMAGE: usize = 32 * 32 * 4;

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aurora-import-stored-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        Self(root)
    }
    /// An image of its own colours, half transparent.
    fn image(&self, name: &str, seed: u8) -> PathBuf {
        let path = self.0.join(name);
        image::RgbaImage::from_fn(32, 32, |x, y| image::Rgba([seed, x as u8 * 7, y as u8 * 5, 128]))
            .save(&path)
            .expect("image");
        path
    }
    fn map(&self, name: &str, seed: u8) -> PathBuf {
        let path = self.0.join(name);
        image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([seed, x as u8 * 7, y as u8 * 5]))
            .save(&path)
            .expect("map");
        path
    }
    fn images(&self, count: u8) -> Vec<PathBuf> {
        (0..count).map(|index| self.image(&format!("{index}.png"), index * 20)).collect()
    }
    /// The four maps of a material; its packed map comes from two files.
    fn material(&self, name: &str, seed: u8) -> Vec<PathBuf> {
        vec![
            self.map(&format!("{name}_BaseColor.png"), seed),
            self.map(&format!("{name}_Normal_DirectX.png"), seed + 1),
            self.map(&format!("{name}_Roughness.png"), seed + 2),
            self.map(&format!("{name}_Metallic.png"), seed + 3),
            self.map(&format!("{name}_Emissive.png"), seed + 4),
        ]
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        // only this test's own UUID folder
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(paths: Vec<PathBuf>, local: bool, limit: usize) -> Vec<Entry> {
    let prefs = Preferences::default();
    files::load_paths_within(
        paths,
        if local { Choice::Local } else { Choice::Bulk },
        prefs.texture(),
        30,
        &prefs,
        local,
        [true; 5],
        Budget::of(limit),
    )
}

fn kept(entries: &[Entry]) -> usize {
    entries
        .iter()
        .filter_map(|entry| entry.source.as_ref())
        .map(Source::retained_bytes)
        .sum()
}

fn stored(entry: &Entry) -> bool {
    matches!(entry.source, Some(Source::Stored(..)))
}

fn encoded(entry: &Entry) -> Result<Vec<u8>, String> {
    files::encode(entry.source.as_ref().expect("source"), entry.options, Default::default()).map_err(String::from)
}

/// Every map of a row, as its preview and its upload read them.
fn maps(entry: &Entry) -> [Option<(Uuid, Vec<u8>)>; 4] {
    let mut source = entry.source.clone().expect("source");
    source.load_pixels().expect("maps");
    let Source::Material { images, .. } = source else {
        panic!("material")
    };
    images.map(|image| image.map(|image| (image.key, image.pixels.data.clone())))
}

#[test]
fn files_and_folders_keep_their_pixels_up_to_the_budget_and_load_every_row() {
    let folder = Folder::new();
    let paths = folder.images(6);
    let prefs = Preferences::default();
    for entries in [
        load(paths, false, 2 * IMAGE),
        files::load_folder_within(&folder.0, &prefs, prefs.texture(), 30, Budget::of(2 * IMAGE)),
    ] {
        assert_eq!(entries.len(), 6);
        assert_eq!(kept(&entries), 2 * IMAGE);
        assert_eq!(
            entries.iter().map(stored).collect::<Vec<_>>(),
            [false, false, true, true, true, true]
        );
        for entry in &entries {
            assert!(matches!(entry.status, Status::Ready));
            let source = entry.source.as_ref().expect("source");
            assert_eq!(source.kind(), Kind::Texture);
            assert_eq!(
                source.dimensions(entry.options),
                entries[0].source.as_ref().unwrap().dimensions(entry.options)
            );
        }
    }
}

#[test]
fn a_small_import_keeps_every_pixel() {
    let folder = Folder::new();
    let entries = load(folder.images(6), false, KEPT_BYTES);
    assert!(entries.iter().all(|entry| !stored(entry)));
    assert_eq!(kept(&entries), 6 * IMAGE);
}

#[test]
fn one_image_larger_than_the_budget_keeps_its_pixels() {
    let folder = Folder::new();
    let entries = load(folder.images(2), false, IMAGE / 2);
    assert!(!stored(&entries[0]));
    assert!(stored(&entries[1]));
}

#[test]
fn a_texture_that_let_go_of_its_pixels_previews_and_uploads_the_same_bytes() {
    let folder = Folder::new();
    let paths = folder.images(3);
    let mut resident = load(paths.clone(), false, KEPT_BYTES);
    let mut released = load(paths, false, IMAGE);
    assert!(stored(&released[2]));
    for (one, other) in resident.iter().zip(&released) {
        assert_eq!(one.empty_alpha, other.empty_alpha);
        assert_eq!(encoded(one).expect("upload"), encoded(other).expect("upload"));
    }

    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let preview = |entry: Entry| {
        let id = entry.id;
        let mut imports = Imports::default();
        imports.entries.push(entry);
        imports.request_preview(id, &jobs, &ctx);
        match imports.rx.recv_timeout(std::time::Duration::from_secs(60)).expect("preview") {
            Worker::Preview(_, _, pixels, alpha) => (pixels, alpha),
            Worker::PreviewFailed(_, _, error) => panic!("{error}"),
            _ => panic!("another reply"),
        }
    };
    assert!(preview(resident.remove(2)) == preview(released.remove(2)));
}

#[test]
fn a_material_that_let_go_of_its_maps_builds_the_same_ones() {
    let folder = Folder::new();
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    let resident = load(paths.clone(), false, KEPT_BYTES);
    let released = load(paths, false, 1);
    assert_eq!((resident.len(), released.len()), (2, 2));
    let Some(Source::Material { images, .. }) = &released[1].source else {
        panic!("material")
    };
    assert!(
        images
            .iter()
            .flatten()
            .all(|image| image.stored.is_some() && image.pixels.width == 32)
    );
    assert_eq!(kept(&released), kept(&released[..1]), "the second keeps nothing");
    assert!(maps(&resident[1]).iter().all(Option::is_some));
    assert!(maps(&resident[1]) == maps(&released[1]));
}

#[test]
fn a_file_changed_or_gone_since_its_import_fails_its_row() {
    let folder = Folder::new();
    let paths = folder.images(4);
    let entries = load(paths.clone(), false, IMAGE);
    // another picture of the same size in pixels
    std::fs::write(&paths[1], std::fs::read(&paths[0]).expect("file")).expect("write");
    let file = std::fs::File::options().write(true).open(&paths[1]).expect("file");
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .expect("date");
    std::fs::remove_file(&paths[2]).expect("remove");
    let names = ["", "1.png", "2.png"];
    for row in [1, 2] {
        assert!(stored(&entries[row]));
        assert_eq!(
            encoded(&entries[row]).expect_err("changed"),
            aurora_i18n::tr!("import-file-changed", file = names[row])
        );
    }
    assert!(encoded(&entries[0]).is_ok(), "its pixels were kept");
    assert!(encoded(&entries[3]).is_ok(), "its file is the one imported");
}

#[test]
fn a_material_fails_when_one_of_its_files_changed() {
    let folder = Folder::new();
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    let mut entries = load(paths.clone(), false, 1);
    std::fs::remove_file(&paths[8]).expect("remove");
    let mut source = entries.remove(1).source.expect("source");
    assert_eq!(
        source.load_pixels().expect_err("changed").to_string(),
        file_changed("Rock_Metallic.png")
    );
}

#[test]
fn a_row_read_in_an_unknown_version_keeps_its_pixels() {
    let folder = Folder::new();
    let mut entry = load(folder.images(1), false, KEPT_BYTES).remove(0);
    entry.read_stamp[0].1 = None;
    assert!(entry.store_pixels().is_none());
    assert!(!stored(&entry));
}

#[test]
fn local_previews_keep_their_pixels() {
    let folder = Folder::new();
    let entries = load(folder.images(3), true, 1);
    assert_eq!(kept(&entries), 3 * IMAGE);
}

#[test]
fn a_map_chosen_for_a_slot_keeps_its_pixels() {
    let folder = Folder::new();
    let mut entry = load(folder.material("Crate", 10), false, KEPT_BYTES).remove(0);
    let chosen = files::local_image(
        DecodedImage {
            width: 1,
            height: 1,
            components: 3,
            data: vec![1, 2, 3],
            discard: 0,
        },
        "chosen".into(),
    );
    if let Some(Source::Material { images, .. }) = &mut entry.source {
        images[3] = Some(chosen);
    }
    assert!(entry.store_pixels().is_some());
    assert_eq!(kept(std::slice::from_ref(&entry)), 3);
    assert_eq!(maps(&entry)[3].as_ref().expect("map").1, [1, 2, 3]);
    assert!(entry.store_pixels().is_none(), "nothing more to let go of");
}

#[test]
fn the_queue_stays_within_the_budget_over_several_batches() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports::default();
    for path in folder.images(5) {
        imports.entries.extend(load(vec![path], false, KEPT_BYTES));
    }
    let preview = load(vec![folder.image("local.png", 200)], true, KEPT_BYTES);
    imports.entries.extend(preview);
    imports.release_past(Budget::of(2 * IMAGE), &jobs);
    assert_eq!(
        imports.entries.iter().map(stored).collect::<Vec<_>>(),
        [false, false, true, true, true, false],
        "the local preview keeps its own"
    );
    for entry in &imports.entries {
        encoded(entry).expect("upload");
    }
}

#[test]
fn try_it_on_shows_a_texture_that_let_go_of_its_pixels() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, 1),
        ..Default::default()
    };
    let row = imports.entries[1].id;
    assert!(stored(&imports.entries[1]));
    let twin = imports.ensure_twin(row).expect("twin");
    imports.publish_local(twin, &jobs, &egui::Context::default(), None);
    match imports.rx.recv_timeout(std::time::Duration::from_secs(60)).expect("preview") {
        Worker::Local(id, _, result) => {
            assert_eq!(id, twin);
            assert_eq!(result.expect("published").textures.len(), 1);
        }
        _ => panic!("another reply"),
    }
}

#[test]
fn a_texture_that_let_go_of_its_pixels_fills_a_material_map() {
    let folder = Folder::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, 1),
        ..Default::default()
    };
    let pixels = match &imports.entries[1].source {
        Some(Source::Stored(_, stored)) => stored.read().expect("pixels"),
        _ => panic!("kept"),
    };
    let twin = imports.ensure_twin(imports.entries[1].id).expect("twin");
    let material = load(folder.material("Crate", 10), false, KEPT_BYTES).remove(0);
    let row = material.id;
    imports.entries.push(material);
    imports.select_map(row, 3, twin);
    let material = imports.entries.iter().find(|entry| entry.id == row).expect("material");
    let chosen = maps(material)[3].clone().expect("map");
    assert!(!chosen.1.is_empty());
    assert_eq!(chosen.1, pixels.data, "the map is the image, decoded again");
}

/// Answers of the workers taken until `done`.
fn settle(imports: &mut Imports, jobs: &crate::scene::jobs::Jobs, done: impl Fn(&Imports) -> bool) {
    let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(imports) {
        assert!(std::time::Instant::now() < deadline, "worker completed");
        imports.poll(&ctx, jobs, &world, &Default::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn file_changed(name: &str) -> String {
    aurora_i18n::tr!("import-file-changed", file = name)
}

fn gone(name: &str) -> Unread {
    Unread::Changed(vec![name.into()])
}

/// Saves the file with another time, its bytes the same.
fn touch(path: &std::path::Path) {
    let file = std::fs::File::options().write(true).open(path).expect("file");
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
        .expect("date");
}

/// Keeps every read of a file out, as a program that holds it does on
/// Windows, until it is dropped.
struct Held {
    #[cfg(windows)]
    _file: std::fs::File,
    #[cfg(unix)]
    path: PathBuf,
}
impl Held {
    #[cfg(windows)]
    fn new(path: &std::path::Path) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::File::options().read(true).share_mode(0).open(path).expect("file");
        Some(Self { _file: file })
    }
    /// None for root, who can read every file.
    #[cfg(unix)]
    fn new(path: &std::path::Path) -> Option<Self> {
        Self::mode(path, 0o000);
        let held = Self { path: path.to_owned() };
        std::fs::File::open(path).is_err().then_some(held)
    }
    #[cfg(unix)]
    fn mode(path: &std::path::Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
    }
}
#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        Self::mode(&self.path, 0o644);
    }
}

/// A world to upload in, with the rows of `imports` going to its root.
fn upload_world(imports: &mut Imports) -> crate::world::World {
    let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.balance = Some(1000);
    world.inventory.root = Uuid::from_u128(1);
    world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
        id: world.inventory.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    for entry in &mut imports.entries {
        entry.folder = world.inventory.root;
    }
    world
}

/// What Upload sends first, or None when it ends with nothing sent.
fn first_upload(imports: &mut Imports, jobs: &crate::scene::jobs::Jobs) -> Option<aurora_net::NetCommand> {
    let world = upload_world(imports);
    imports.start(&world, &Default::default(), &Default::default(), &PRICES);
    assert!(imports.busy(), "{}", imports.message);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while imports.busy() {
        assert!(std::time::Instant::now() < deadline, "worker completed");
        let sent = imports.poll(&egui::Context::default(), jobs, &world, &Default::default()).pop();
        if sent.is_some() {
            return sent;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

#[test]
fn a_save_that_keeps_the_time_and_the_length_is_told_by_its_pixels() {
    let folder = Folder::new();
    let paths = vec![folder.image("0.bmp", 1), folder.image("1.bmp", 2)];
    let entries = load(paths.clone(), false, IMAGE);
    assert!(stored(&entries[1]));
    assert!(encoded(&entries[1]).is_ok());
    let before = std::fs::metadata(&paths[1]).expect("file");
    folder.image("1.bmp", 3);
    let file = std::fs::File::options().write(true).open(&paths[1]).expect("file");
    file.set_modified(before.modified().expect("date")).expect("date");
    assert_eq!(local::stamp(&paths[1..]), entries[1].read_stamp, "the stamp cannot tell");
    assert_eq!(before.len(), file.metadata().expect("file").len());
    assert_eq!(encoded(&entries[1]).expect_err("changed"), file_changed("1.bmp"));
}

#[test]
fn pixels_whose_hash_was_not_taken_are_kept() {
    let folder = Folder::new();
    let mut entries = load(folder.images(2), false, KEPT_BYTES);
    let other = entries[0].fingerprint.clone();
    entries[1].fingerprint = other;
    assert!(entries[1].store_pixels().is_none(), "the hash of another image");
    entries[0].fingerprint = None;
    assert!(entries[0].store_pixels().is_none());
}

#[test]
fn a_map_asks_only_about_the_files_it_is_made_from() {
    let folder = Folder::new();
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    paths.push(folder.map("Rock_AO.png", 70));
    let mut entry = load(paths.clone(), false, 1).remove(1);
    let expected = maps(&entry);
    // the normal map taken off and its file deleted
    let Some(Source::Material { images, .. }) = &mut entry.source else {
        panic!("material")
    };
    images[1] = None;
    std::fs::remove_file(&paths[6]).expect("remove");
    let now = maps(&entry);
    for slot in [0, 2, 3] {
        assert!(now[slot].is_some() && now[slot] == expected[slot], "map {slot}");
    }
    // every file of a packed map counts
    let stored = |slot: usize| match &entry.source {
        Some(Source::Material { images, .. }) => images[slot].clone().and_then(|image| image.stored).expect("stored"),
        _ => panic!("material"),
    };
    std::fs::remove_file(&paths[10]).expect("remove");
    assert_eq!(stored(2).read().expect_err("changed").to_string(), file_changed("Rock_AO.png"));
    assert!(stored(0).read().is_ok());
}

#[test]
fn a_packed_map_is_made_from_its_own_file_and_the_occlusion() {
    let folder = Folder::new();
    let paths = vec![
        folder.map("Crate_BaseColor.png", 1),
        folder.map("Crate_ORM.png", 2),
        folder.map("Crate_AO.png", 3),
    ];
    assert_eq!(files::loose_material_files(&paths, 0), paths[..1]);
    assert!(files::loose_material_files(&paths, 1).is_empty());
    assert_eq!(files::loose_material_files(&paths, 2), paths[1..]);
    assert!(files::loose_material_files(&paths, 3).is_empty());
}

#[test]
fn a_changed_file_found_by_the_preview_holds_the_price_until_it_is_loaded_again() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let paths = folder.images(3);
    let mut imports = Imports {
        entries: load(paths.clone(), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    let prices = Prices {
        texture: Some(10),
        ..Default::default()
    };
    assert_eq!(imports.total(&prices), Some(30));
    let id = imports.entries[2].id;
    let saved = std::fs::read(&paths[2]).expect("file");
    std::fs::remove_file(&paths[2]).expect("remove");

    imports.request_preview(id, &jobs, &ctx);
    settle(&mut imports, &jobs, |imports| !imports.entries[2].preview_pending);
    let error = file_changed("2.png");
    assert!(matches!(&imports.entries[2].status, Status::Error(reason) if *reason == error));
    assert!(imports.entries[2].selected, "a file to fix stays in the batch");
    assert_eq!(imports.message, error);
    assert_eq!(imports.total(&prices), None, "nothing is paid for meanwhile");
    imports.entries[2].selected = false;
    assert_eq!(imports.total(&prices), Some(20), "unless the row is left out");
    imports.entries[2].selected = true;

    std::fs::write(&paths[2], saved).expect("write");
    assert!(imports.reload(id, &jobs, &ctx));
    settle(&mut imports, &jobs, |imports| !imports.entries[2].reloading);
    assert!(matches!(imports.entries[2].status, Status::Ready));
    assert!(imports.message.is_empty(), "the footer lets go of the error: {}", imports.message);
    assert_eq!(imports.total(&prices), Some(30));
}

#[test]
fn an_enlarged_map_whose_file_is_gone_is_asked_for_once() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    let mut imports = Imports {
        entries: load(paths.clone(), false, 1),
        ..Default::default()
    };
    imports.open_type_window(&ctx, Choice::Material);
    let id = imports.entries[1].id;
    std::fs::remove_file(&paths[5]).expect("remove");
    imports.preview_zoom = Some((id, 0));
    assert!(ui::loupe_asks(&ctx, &mut imports));
    imports.request_large_map(id, 0, &jobs, &ctx);
    settle(&mut imports, &jobs, |imports| !imports.entries[1].material_large_pending[0]);
    assert!(matches!(&imports.entries[1].status, Status::Error(reason) if *reason == file_changed("Rock_BaseColor.png")));
    assert!(!ui::loupe_asks(&ctx, &mut imports), "not at every frame");
    imports.preview_zoom = None;
    ui::loupe_asks(&ctx, &mut imports);
    imports.preview_zoom = Some((id, 0));
    assert!(ui::loupe_asks(&ctx, &mut imports), "opened again, it tries again");
}

const PRICES: Prices = Prices {
    texture: Some(10),
    large_texture: None,
    sound: None,
    animation: None,
};

#[test]
fn a_changed_file_found_by_try_it_on_holds_the_price_until_it_is_loaded_again() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let textures = folder.images(2);
    let mut maps = folder.material("Crate", 10);
    maps.extend(folder.material("Rock", 60));
    // the second row's file, the base colour of the material
    for (paths, file) in [(textures.clone(), textures[1].clone()), (maps.clone(), maps[5].clone())] {
        let name = file.file_name().expect("name").to_string_lossy().into_owned();
        let mut imports = Imports {
            entries: load(paths, false, 1),
            choice: Choice::Bulk,
            ..Default::default()
        };
        let price = imports.total(&PRICES);
        assert!(price.is_some(), "{name}");
        let row = imports.entries[1].id;
        let saved = std::fs::read(&file).expect("file");
        std::fs::remove_file(&file).expect("remove");

        let twin = imports.ensure_twin(row).expect("twin");
        imports.publish_local(twin, &jobs, &ctx, None);
        settle(&mut imports, &jobs, |imports| {
            !imports.message.is_empty() && imports.message_preview.is_some()
        });
        let error = file_changed(&name);
        assert!(
            matches!(&imports.entries[1].status, Status::Error(reason) if *reason == error),
            "{name}"
        );
        assert!(imports.entries[1].selected);
        assert_eq!(imports.message, error);
        assert_eq!(imports.total(&PRICES), None, "nothing is paid for meanwhile");
        let shown = imports.entries.iter().find(|entry| entry.id == twin).expect("twin");
        assert!(!shown.local_pending && shown.local_failed_generation == Some(shown.preview_generation));

        std::fs::write(&file, saved).expect("write");
        assert!(imports.reload(row, &jobs, &ctx));
        settle(&mut imports, &jobs, |imports| !imports.entries[1].reloading);
        assert!(matches!(imports.entries[1].status, Status::Ready), "{name}");
        assert!(imports.message.is_empty(), "the footer lets go of the error: {}", imports.message);
        assert_eq!(imports.total(&PRICES), price);
        assert!(imports.sync_twins().is_empty());
        let shown = imports.entries.iter().find(|entry| entry.id == twin).expect("twin");
        assert!(
            shown.local_failed_generation.is_none() && shown.preview_error.is_none(),
            "shown again"
        );
    }
}

#[test]
fn a_twin_of_the_source_a_row_had_before_leaves_the_row_alone() {
    let folder = Folder::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, 1),
        ..Default::default()
    };
    let twin = imports.ensure_twin(imports.entries[1].id).expect("twin");
    let generation = imports.entries[2].preview_generation;
    imports.entries[1].preview_generation += 1;
    imports.unreadable(twin, generation, gone("1.png"));
    assert!(matches!(imports.entries[1].status, Status::Ready));
    assert!(imports.entries[1].preview_error.is_none());
}

#[test]
fn a_changed_file_is_not_resumed_after_a_cancelled_upload() {
    let folder = Folder::new();
    let load = || Imports {
        entries: load(folder.images(3), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    let check = |imports: &Imports| {
        assert!(matches!(&imports.entries[2].status, Status::Error(reason) if *reason == file_changed("1.png")));
        assert!(matches!(imports.entries[1].status, Status::Cancelled), "the others can be resumed");
        assert_eq!(imports.total(&PRICES), None);
    };
    let found = |imports: &mut Imports| {
        let (id, generation) = (imports.entries[2].id, imports.entries[2].preview_generation);
        imports.unreadable(id, generation, gone("1.png"));
    };
    // found while the row waited for its turn, then cancelled
    let mut imports = load();
    for entry in &mut imports.entries {
        entry.status = Status::Preparing;
    }
    found(&mut imports);
    assert!(
        matches!(imports.entries[2].status, Status::Preparing),
        "its step answers for itself"
    );
    imports.cancel_remaining();
    check(&imports);
    // cancelled, then found
    let mut imports = load();
    for entry in &mut imports.entries {
        entry.status = Status::Preparing;
    }
    imports.cancel_remaining();
    found(&mut imports);
    check(&imports);
    // found in an upload the row got past, then loaded again: the next upload
    // owes nothing to it
    let mut imports = load();
    imports.entries[2].unreadable = Some("changed".into());
    let world = upload_world(&mut imports);
    imports.start(&world, &Default::default(), &Default::default(), &PRICES);
    assert!(imports.message.is_empty(), "{}", imports.message);
    assert!(matches!(imports.entries[2].status, Status::Preparing));
    imports.cancel_remaining();
    assert!(matches!(imports.entries[2].status, Status::Cancelled));
}

#[test]
fn a_restored_texture_reads_its_file_again() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let paths = folder.images(2);
    let mut imports = Imports {
        entries: load(paths.clone(), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    let id = imports.entries[1].id;
    imports.request_preview(id, &jobs, &ctx);
    settle(&mut imports, &jobs, |imports| imports.entries[1].preview.is_some());
    // gone before its upload step
    std::fs::remove_file(&paths[1]).expect("remove");
    let error = file_changed("1.png");
    imports.entries[1].failed(error.clone());
    imports.restore_draft(id);
    assert!(matches!(imports.entries[1].status, Status::Ready));
    assert!(imports.entries[1].preview.is_none(), "the window asks for its preview again");
    imports.request_preview(id, &jobs, &ctx);
    settle(&mut imports, &jobs, |imports| !imports.entries[1].preview_pending);
    assert!(matches!(&imports.entries[1].status, Status::Error(reason) if *reason == error));
    assert_eq!(imports.total(&PRICES), None);
}

#[test]
fn a_changed_packed_map_names_every_file_it_is_made_from() {
    let folder = Folder::new();
    let name = |map: &str| format!("Crate_{map}.bmp");
    let paths: Vec<_> = ["BaseColor", "Roughness", "Metallic"]
        .iter()
        .zip(1..)
        .map(|(map, seed)| folder.map(&name(map), seed))
        .collect();
    let mut entry = load(paths.clone(), false, KEPT_BYTES).remove(0);
    assert!(entry.store_pixels().is_some());
    let before = std::fs::metadata(&paths[2]).expect("file");
    folder.map(&name("Metallic"), 90);
    let file = std::fs::File::options().write(true).open(&paths[2]).expect("file");
    file.set_modified(before.modified().expect("date")).expect("date");
    let mut source = entry.source.take().expect("source");
    let error = source.load_pixels().expect_err("changed").to_string();
    for map in ["Roughness", "Metallic"] {
        assert!(error.contains(&name(map)), "{map}: {error}");
    }
    assert!(!error.contains(&name("BaseColor")), "{error}");
}

#[test]
fn the_footer_forgets_a_file_whose_row_was_taken_out() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, IMAGE),
        ..Default::default()
    };
    let (id, generation) = (imports.entries[1].id, imports.entries[1].preview_generation);
    imports.unreadable(id, generation, gone("1.png"));
    imports.entries.remove(1);
    settle(&mut imports, &jobs, |imports| imports.message_preview.is_none());
    assert!(imports.message.is_empty());
}

#[test]
fn a_changed_file_is_found_before_anything_is_paid_for() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let paths = folder.images(4);
    let mut imports = Imports {
        entries: load(paths.clone(), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    // the last of the batch, and never previewed
    let saved = std::fs::read(&paths[3]).expect("file");
    folder.image("3.png", 200);
    touch(&paths[3]);
    assert!(first_upload(&mut imports, &jobs).is_none(), "nothing is sent");
    let error = file_changed("3.png");
    assert!(matches!(&imports.entries[3].status, Status::Error(reason) if *reason == error));
    assert_eq!(imports.message, error);
    for entry in &imports.entries[..3] {
        assert!(matches!(entry.status, Status::Ready), "as before Upload");
    }
    assert_eq!((imports.spent, imports.total(&PRICES)), (0, None));

    std::fs::write(&paths[3], saved).expect("write");
    assert!(imports.reload(imports.entries[3].id, &jobs, &ctx));
    settle(&mut imports, &jobs, |imports| !imports.entries[3].reloading);
    assert!(imports.message.is_empty());
    assert!(first_upload(&mut imports, &jobs).is_some());
}

#[test]
fn a_material_with_changed_files_names_them_all_before_any_map_is_paid_for() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    let mut imports = Imports {
        entries: load(paths.clone(), false, 1),
        choice: Choice::Bulk,
        ..Default::default()
    };
    // the base colour, and one of the two files of the packed map
    std::fs::remove_file(&paths[5]).expect("remove");
    std::fs::remove_file(&paths[8]).expect("remove");
    assert!(first_upload(&mut imports, &jobs).is_none());
    let error = file_changed("Rock_BaseColor.png / Rock_Metallic.png");
    assert!(matches!(&imports.entries[1].status, Status::Error(reason) if *reason == error));
    assert!(matches!(imports.entries[0].status, Status::Ready));
}

#[test]
fn a_packed_map_names_each_of_its_files_that_moved() {
    let folder = Folder::new();
    let paths = folder.material("Crate", 10);
    let mut entry = load(paths.clone(), false, KEPT_BYTES).remove(0);
    assert!(entry.store_pixels().is_some());
    for (index, name) in [(2, "Crate_Roughness.png"), (3, "Crate_Metallic.png")] {
        folder.map(name, 200);
        touch(&paths[index]);
    }
    let error = entry.source.take().expect("source").load_pixels().expect_err("changed");
    let Unread::Changed(files) = error else { panic!("{error}") };
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.contains(&paths[2]) && files.contains(&paths[3]));
}

#[test]
fn a_map_already_uploaded_is_not_read_again() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let paths = folder.material("Crate", 10);
    let mut imports = Imports {
        entries: load(paths.clone(), false, KEPT_BYTES),
        choice: Choice::Bulk,
        ..Default::default()
    };
    assert!(imports.entries[0].store_pixels().is_some());
    let entry = &imports.entries[0];
    let Some(Source::Material { images, .. }) = &entry.source else {
        panic!("material")
    };
    let key = images[0].as_ref().expect("map").upload_key(map_options(imports.options(entry), 0));
    let receipt = Receipt {
        item: aurora_net::inventory::InvItem {
            asset_id: Uuid::new_v4(),
            ..Default::default()
        },
        cost: 10,
    };
    imports.uploaded.insert(key, receipt);
    std::fs::remove_file(&paths[0]).expect("remove");
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
}

#[test]
fn rows_that_keep_their_pixels_upload_with_no_look_at_their_files() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let paths = folder.images(2);
    let mut imports = Imports {
        entries: load(paths.clone(), false, KEPT_BYTES),
        choice: Choice::Bulk,
        ..Default::default()
    };
    for path in &paths {
        std::fs::remove_file(path).expect("remove");
    }
    let world = upload_world(&mut imports);
    imports.start(&world, &Default::default(), &Default::default(), &PRICES);
    imports.poll(&egui::Context::default(), &jobs, &world, &Default::default());
    assert!(imports.current.is_some(), "the first step starts in the first frame");
}

#[test]
fn an_upload_cancelled_while_its_files_are_looked_at_ignores_the_answer() {
    let folder = Folder::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    let request = Uuid::new_v4();
    imports.check = Check::Running(request);
    for entry in &mut imports.entries {
        entry.status = Status::Preparing;
    }
    imports.cancel_remaining();
    let id = imports.entries[1].id;
    imports.checked(request, vec![(id, gone("1.png"))]);
    assert!(imports.message.is_empty());
    assert!(imports.entries.iter().all(|entry| matches!(entry.status, Status::Cancelled)));
}

#[test]
fn a_file_whose_time_alone_changed_is_still_the_rows() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut paths = folder.images(2);
    let expected = encoded(&load(paths.clone(), false, KEPT_BYTES)[1]).expect("upload");
    paths.extend(folder.material("Crate", 10));
    let mut imports = Imports {
        entries: load(paths.clone(), false, 1),
        choice: Choice::Bulk,
        ..Default::default()
    };
    for path in &paths {
        touch(path);
    }
    let textures: Vec<_> = imports.entries.iter().filter(|entry| entry.path == paths[1]).collect();
    assert!(stored(textures[0]));
    assert_eq!(encoded(textures[0]).expect("the same pixels"), expected);
    let material = imports.entries.iter().find(|entry| !entry.loose_maps.is_empty()).expect("material");
    assert!(maps(material).iter().all(Option::is_some));
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
}

#[test]
fn a_file_held_for_a_moment_is_read_once_it_is_free() {
    let folder = Folder::new();
    let paths = folder.images(2);
    let entries = load(paths.clone(), false, IMAGE);
    let Some(held) = Held::new(&paths[1]) else { return };
    let free = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    assert!(encoded(&entries[1]).is_ok());
    free.join().expect("free");
}

#[test]
fn a_held_file_fails_its_preview_and_no_row() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let paths = folder.images(2);
    let mut imports = Imports {
        entries: load(paths.clone(), false, IMAGE),
        choice: Choice::Bulk,
        ..Default::default()
    };
    let id = imports.entries[1].id;
    let error = aurora_i18n::tr!("import-file-held", file = "1.png");
    let Some(held) = Held::new(&paths[1]) else { return };
    imports.request_preview(id, &jobs, &ctx);
    settle(&mut imports, &jobs, |imports| !imports.entries[1].preview_pending);
    assert_eq!(imports.message, error);
    assert_eq!(imports.entries[1].preview_error.as_ref(), Some(&error));
    assert!(matches!(imports.entries[1].status, Status::Ready));
    assert_eq!(imports.total(&PRICES), Some(20));
    // an upload tried meanwhile sends nothing
    assert!(first_upload(&mut imports, &jobs).is_none());
    assert_eq!(imports.message, error);
    assert!(imports.entries.iter().all(|entry| matches!(entry.status, Status::Ready)));
    // free again, the row goes up as it is
    drop(held);
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
}

/// Held once the first upload is sent, past the look at every file.
#[test]
fn a_file_held_at_its_own_step_stops_the_upload_and_fails_no_row() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let images = folder.images(3);
    let materials = [folder.material("Rock", 10), folder.material("Wood", 60)].concat();
    for (paths, held) in [(images, "2.png"), (materials, "Wood_Normal_DirectX.png")] {
        let mut imports = Imports {
            entries: load(paths, false, 1),
            choice: Choice::Bulk,
            ..Default::default()
        };
        let mut sent = first_upload(&mut imports, &jobs);
        assert!(sent.is_some(), "{}", imports.message);
        let Some(program) = Held::new(&folder.0.join(held)) else { return };
        let world = upload_world(&mut imports);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while imports.busy() {
            assert!(std::time::Instant::now() < deadline, "the upload stops");
            if let Some(aurora_net::NetCommand::UploadAsset { request, upload }) = sent.take() {
                let item = aurora_net::inventory::InvItem {
                    id: Uuid::new_v4(),
                    asset_id: Uuid::new_v4(),
                    ..Default::default()
                };
                let cost = upload.expected_cost;
                imports.uploaded(request, Ok(Receipt { item, cost }));
            }
            sent = imports.poll(&egui::Context::default(), &jobs, &world, &Default::default()).pop();
            std::thread::sleep(Duration::from_millis(2));
        }
        imports.poll(&egui::Context::default(), &jobs, &world, &Default::default());
        assert_eq!(imports.message, aurora_i18n::tr!("import-file-held", file = held));
        assert!(imports.spent > 0, "what went up before it is paid for");
        assert_eq!(imports.entries.len(), 1, "the rows before it went up");
        assert!(imports.entries.iter().all(|entry| matches!(entry.status, Status::Ready)));
        assert!(imports.total(&PRICES).is_some_and(|total| total > 0), "nothing to fix");
        // the footer says it only while its row is there
        let row = imports.entries.remove(0);
        imports.poll(&egui::Context::default(), &jobs, &world, &Default::default());
        assert!(imports.message.is_empty(), "{}", imports.message);
        imports.entries.push(row);
        // free again, Upload takes it as it is
        drop(program);
        assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
    }
}

/// A row leaves the queue once it is in: the footer read "1 of 3", then
/// "1 of 2", with its bar at the start.
#[test]
fn the_upload_counts_up_while_its_rows_leave_the_queue() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        entries: load(folder.images(4), false, KEPT_BYTES),
        choice: Choice::Bulk,
        ..Default::default()
    };
    // left out of the upload, it counts for nothing
    imports.entries[3].selected = false;
    let mut sent = first_upload(&mut imports, &jobs);
    let world = upload_world(&mut imports);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut seen = Vec::new();
    while imports.busy() {
        assert!(std::time::Instant::now() < deadline, "the upload ends");
        if let Some(aurora_net::NetCommand::UploadAsset { request, upload }) = sent.take() {
            seen.push(imports.upload_progress());
            let item = aurora_net::inventory::InvItem {
                id: Uuid::new_v4(),
                asset_id: Uuid::new_v4(),
                ..Default::default()
            };
            let cost = upload.expected_cost;
            imports.uploaded(request, Ok(Receipt { item, cost }));
        }
        sent = imports.poll(&egui::Context::default(), &jobs, &world, &Default::default()).pop();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(seen, [(0, 3), (1, 3), (2, 3)], "{}", imports.message);
    // the next upload counts from its own start
    imports.entries[0].selected = true;
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
    assert_eq!(imports.upload_progress(), (0, 1));
}

#[test]
fn the_rows_cancelled_leave_the_upload_s_count() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        entries: load(folder.images(3), false, KEPT_BYTES),
        choice: Choice::Bulk,
        ..Default::default()
    };
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
    assert_eq!(imports.upload_progress(), (0, 3));
    // the one already sent is still waited for
    imports.cancel_remaining();
    assert!(imports.busy());
    assert_eq!(imports.upload_progress(), (0, 1));
}

#[test]
fn cancel_takes_back_a_step_that_is_not_sent_yet() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    for limit in [1, KEPT_BYTES] {
        for cancelled in [true, false] {
            let mut imports = Imports {
                entries: load(folder.images(2), false, limit),
                choice: Choice::Bulk,
                ..Default::default()
            };
            let world = upload_world(&mut imports);
            imports.start(&world, &Default::default(), &Default::default(), &PRICES);
            settle(&mut imports, &jobs, |imports| imports.encoding.is_some());
            let request = imports.encoding.expect("a step being encoded");
            if cancelled {
                imports.cancel_remaining();
                assert!(!imports.busy());
                assert!(imports.entries.iter().all(|entry| matches!(entry.status, Status::Cancelled)));
            }
            let _ = imports.tx.send(Worker::Encoded(request, Ok(vec![1])));
            let sent = imports.poll(&ctx, &jobs, &world, &Default::default());
            assert_eq!(sent.is_empty(), cancelled);
            // once sent, its answer is waited for
            imports.cancel_remaining();
            assert_eq!(imports.busy(), !cancelled);
        }
    }
}

#[test]
fn a_twin_lets_go_of_the_pixels_with_its_row() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let mut imports = Imports {
        entries: load(folder.images(2), false, KEPT_BYTES),
        ..Default::default()
    };
    let Some(Source::Texture(pixels)) = &imports.entries[1].source else {
        panic!("kept")
    };
    let pixels = Arc::downgrade(pixels);
    let twin = imports.ensure_twin(imports.entries[1].id).expect("twin");
    let generation = imports.entries[2].preview_generation;
    imports.release_past(Budget::of(IMAGE), &jobs);
    assert!(stored(&imports.entries[1]));
    let shown = imports.entries.iter().find(|entry| entry.id == twin).expect("twin");
    assert!(stored(shown));
    assert_eq!(shown.preview_generation, generation, "not shown again for it");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while pixels.strong_count() > 0 {
        assert!(std::time::Instant::now() < deadline, "the pixels are freed");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_batch_counts_what_the_queue_keeps_already() {
    let folder = Folder::new();
    let mut imports = Imports {
        entries: load(folder.images(3), false, KEPT_BYTES),
        ..Default::default()
    };
    imports.entries.extend(load(vec![folder.image("local.png", 200)], true, KEPT_BYTES));
    let budget = imports.batch_budget();
    assert_eq!((budget.limit, budget.kept), (KEPT_BYTES, 3 * IMAGE), "without the local preview");
    let prefs = Preferences::default();
    let second = files::load_paths_within(
        folder.images(3),
        Choice::Bulk,
        prefs.texture(),
        30,
        &prefs,
        false,
        [true; 5],
        Budget::of(4 * IMAGE).after(budget.kept),
    );
    assert_eq!(second.iter().map(stored).collect::<Vec<_>>(), [false, true, true]);
}

#[test]
fn previews_decode_one_row_at_a_time() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let mut paths = folder.images(3);
    paths.extend(folder.material("Crate", 10));
    let mut imports = Imports {
        entries: load(paths, false, 1),
        ..Default::default()
    };
    let textures: Vec<usize> = (0..imports.entries.len())
        .filter(|index| imports.entries[*index].loose_maps.is_empty())
        .collect();
    let waiting = textures[1];
    let id = imports.entries[waiting].id;
    // another row is being read
    let source = imports.entries[textures[2]].source.clone().expect("source");
    let turn = imports.preview_turn(&source, &ctx).expect("the first");
    imports.request_preview(id, &jobs, &ctx);
    assert!(!imports.entries[waiting].preview_pending, "asked again later");
    // a row that keeps its pixels does not wait for it
    let kept = load(vec![folder.image("kept.png", 9)], false, KEPT_BYTES).remove(0);
    let kept_id = kept.id;
    imports.entries.push(kept);
    imports.request_preview(kept_id, &jobs, &ctx);
    assert!(imports.entries.last().expect("row").preview_pending);
    drop(turn);
    imports.request_preview(id, &jobs, &ctx);
    assert!(imports.entries[waiting].preview_pending);
    settle(&mut imports, &jobs, |imports| imports.entries[waiting].preview.is_some());
    assert!(imports.preview_turn(&source, &ctx).is_some(), "given back");
}

/// Whether the window asks for its picture again, as `App` does each frame.
fn asked_again(entry: &Entry) -> bool {
    entry.preview_error.is_none() && (!entry.preview_pending || entry.preview_job_generation != entry.preview_generation)
}

#[test]
fn a_setting_changed_while_a_released_row_is_read_is_shown_after_it() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let avatars = Arc::new(crate::scene::avatar::AvatarLibrary::load());
    let mut paths = folder.images(2);
    paths.extend(folder.material("Crate", 10));
    let mut imports = Imports {
        entries: load(paths, false, KEPT_BYTES),
        ..Default::default()
    };
    for entry in &mut imports.entries {
        assert!(entry.store_pixels().is_some());
    }
    let texture = imports.entries.iter().position(stored).expect("texture");
    let material = imports
        .entries
        .iter()
        .position(|entry| !entry.loose_maps.is_empty())
        .expect("material");
    for index in [texture, material] {
        let id = imports.entries[index].id;
        let ask = |imports: &mut Imports| {
            if index == texture {
                imports.request_preview(id, &jobs, &ctx);
            } else {
                imports.request_model(id, &jobs, &ctx, avatars.clone());
            }
        };
        ask(&mut imports);
        assert!(imports.entries[index].preview_pending);
        assert!(!asked_again(&imports.entries[index]));
        // its own read is still under way
        let turn = imports.reading.clone();
        imports.entries[index].preview_generation += 1;
        let generation = imports.entries[index].preview_generation;
        ask(&mut imports);
        assert_ne!(imports.entries[index].preview_job_generation, generation, "it waits");
        assert!(asked_again(&imports.entries[index]));
        drop(turn);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            assert!(std::time::Instant::now() < deadline, "shown");
            let _ = imports.poll(&ctx, &jobs, &crate::world::World::new(avatars.clone()), &Default::default());
            let entry = &imports.entries[index];
            let shown = if index == texture {
                entry.preview.is_some()
            } else {
                entry.model.is_some() && entry.model_generation == Some(generation)
            };
            if shown {
                break;
            }
            if asked_again(entry) {
                ask(&mut imports);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(imports.entries[index].preview_job_generation, generation);
    }
}

#[test]
fn a_buffer_larger_than_its_pixels_is_counted_whole() {
    let mut data = Vec::with_capacity(2 * IMAGE);
    data.resize(IMAGE, 0);
    let image = DecodedImage {
        width: 32,
        height: 32,
        components: 4,
        data,
        discard: 0,
    };
    assert!(Source::Texture(Arc::new(image)).retained_bytes() >= 2 * IMAGE);
}

#[cfg(unix)]
fn link(to: &std::path::Path, at: &std::path::Path) -> bool {
    std::os::unix::fs::symlink(to, at).is_ok()
}
/// False where Windows does not let this account make links.
#[cfg(windows)]
fn link(to: &std::path::Path, at: &std::path::Path) -> bool {
    if to.is_dir() {
        std::os::windows::fs::symlink_dir(to, at).is_ok()
    } else {
        std::os::windows::fs::symlink_file(to, at).is_ok()
    }
}

/// A picked folder whose rows all let go of their pixels but the first: two
/// images, one of them in a folder of its own, and two materials.
fn scanned(folder: &Folder) -> (PathBuf, Vec<Entry>) {
    let picked = folder.0.join("Kit");
    let mut maps = folder.material("Crate", 10);
    maps.extend(folder.material("Rock", 60));
    for (part, files) in [
        ("", vec![folder.image("1.png", 1)]),
        ("Inner", vec![folder.image("2.png", 2)]),
        ("Maps", maps),
    ] {
        let at = picked.join(part);
        std::fs::create_dir_all(&at).expect("folder");
        for file in files {
            std::fs::rename(&file, at.join(file.file_name().expect("name"))).expect("move");
        }
    }
    let prefs = Preferences::default();
    let entries = files::load_folder_within(&picked, &prefs, prefs.texture(), 30, Budget::of(1));
    (picked, entries)
}

fn read_again(entry: &Entry) -> Result<(), Unread> {
    let mut source = entry.source.as_ref().map(try_on::detached).expect("source");
    assert!(source.lets_go(), "{}", entry.name);
    source.load_pixels()
}

#[test]
fn a_link_put_in_a_scanned_folder_is_not_followed() {
    let (folder, elsewhere) = (Folder::new(), Folder::new());
    let (picked, entries) = scanned(&folder);
    let row = |name: &str| entries.iter().find(|entry| entry.path.ends_with(name)).expect("row");
    // the same files, moved away and linked to: their pixels cannot tell
    for (moved, name, link_changed) in [
        ("1.png", "1.png", "1.png"),
        ("Inner", "Inner/2.png", "2.png"),
        ("Maps/Rock_Metallic.png", "Maps/Rock_BaseColor.png", "Rock_Metallic.png"),
    ] {
        read_again(row(name)).expect("its own files");
        let (at, to) = (picked.join(moved), elsewhere.0.join(link_changed));
        std::fs::rename(&at, &to).expect("move");
        if !link(&to, &at) {
            return;
        }
        assert_eq!(read_again(row(name)).expect_err("a link").to_string(), file_changed(link_changed));
    }
}

#[test]
fn a_link_the_user_picked_is_followed() {
    let (folder, elsewhere) = (Folder::new(), Folder::new());
    let file = elsewhere.image("1.png", 20);
    let at = folder.0.join("1.png");
    if !link(&file, &at) {
        return;
    }
    let entries = load(vec![folder.image("0.png", 0), at], false, 1);
    read_again(&entries[1]).expect("the file it leads to");
    // and so is a whole folder behind one
    let (picked, _) = scanned(&folder);
    let root = elsewhere.0.join("Linked");
    if !link(&picked, &root) {
        return;
    }
    let prefs = Preferences::default();
    let entries = files::load_folder_within(&root, &prefs, prefs.texture(), 30, Budget::of(1));
    let inner = entries.iter().find(|entry| entry.path.ends_with("Inner/2.png")).expect("row");
    read_again(inner).expect("its own file");
}

#[test]
fn a_row_loaded_again_through_a_link_is_what_reload_found() {
    let (folder, elsewhere) = (Folder::new(), Folder::new());
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let (picked, entries) = scanned(&folder);
    let mut imports = Imports {
        entries,
        ..Default::default()
    };
    let at = picked.join("1.png");
    let to = elsewhere.0.join("1.png");
    std::fs::rename(&at, &to).expect("move");
    if !link(&to, &at) {
        return;
    }
    let index = imports.entries.iter().position(|entry| entry.path == at).expect("row");
    assert!(imports.reload(imports.entries[index].id, &jobs, &egui::Context::default()));
    settle(&mut imports, &jobs, |imports| !imports.entries[index].reloading);
    imports.release_past(Budget::of(1), &jobs);
    read_again(&imports.entries[index]).expect("the file it leads to");
}

#[test]
fn a_file_no_step_reads_does_not_stop_the_upload() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    // two materials of the same base colour, which goes up once
    let mut paths = folder.material("Crate", 10);
    paths.extend(folder.material("Rock", 60));
    folder.map("Rock_BaseColor.png", 10);
    let texture = folder.images(1).remove(0);
    let mut entries = load(paths.clone(), false, 1);
    assert!(
        entries
            .iter_mut()
            .all(|entry| entry.source.as_ref().is_some_and(Source::lets_go) || entry.store_pixels().is_some())
    );
    let mut left_out = load(vec![texture.clone()], false, KEPT_BYTES);
    assert!(left_out[0].store_pixels().is_some());
    // not ticked, and being loaded again when Upload is pressed
    left_out[0].selected = false;
    left_out[0].reloading = true;
    left_out[0].status = Status::Preparing;
    entries.extend(left_out);
    let mut imports = Imports {
        entries,
        choice: Choice::Bulk,
        ..Default::default()
    };
    let shared = paths.iter().find(|path| path.ends_with("Rock_BaseColor.png")).expect("map");
    std::fs::remove_file(shared).expect("remove");
    std::fs::remove_file(&texture).expect("remove");
    assert!(first_upload(&mut imports, &jobs).is_some(), "{}", imports.message);
}

#[test]
fn a_file_taken_between_two_opens_is_tried_again() {
    let folder = Folder::new();
    let mut paths = folder.images(2);
    paths.extend(folder.material("Crate", 10));
    paths.extend(folder.material("Rock", 60));
    let entries = load(paths.clone(), false, 1);
    let texture = match &entries.iter().find(|entry| entry.path == paths[1]).expect("row").source {
        Some(Source::Stored(_, stored)) => stored.clone(),
        _ => panic!("kept"),
    };
    let map = entries.iter().find_map(|entry| entry.source.as_ref()?.stored().pop()).expect("map");
    for (stored, path) in [(texture, &paths[1]), (map, &paths[11])] {
        stored.open().expect("free");
        let Some(held) = Held::new(path) else { return };
        assert_eq!(stored.decode().err(), Some(Unread::Held(vec![path.clone()])));
        drop(held);
        // given back before it could be told
        let mut tries = 0;
        let read = patiently(&mut WAITS.iter(), || {
            tries += 1;
            if tries == 1 {
                Err(Unread::Failed("cannot be opened".into()))
            } else {
                stored.decode()
            }
        });
        assert!(read.is_ok() && tries == 2);
    }
}

#[test]
fn try_it_on_that_works_takes_its_earlier_error_back() {
    let folder = Folder::new();
    let (jobs, _results) = crate::scene::jobs::Jobs::new();
    let ctx = egui::Context::default();
    let paths = folder.images(2);
    let mut imports = Imports {
        entries: load(paths.clone(), false, 1),
        ..Default::default()
    };
    let twin = imports.ensure_twin(imports.entries[1].id).expect("twin");
    let error = aurora_i18n::tr!("import-file-held", file = "1.png");
    let Some(held) = Held::new(&paths[1]) else { return };
    imports.publish_local(twin, &jobs, &ctx, None);
    settle(&mut imports, &jobs, |imports| imports.message_preview.is_some());
    assert_eq!(imports.message, error);
    let shown = |imports: &Imports| {
        imports
            .entries
            .iter()
            .find(|entry| entry.id == twin)
            .expect("twin")
            .preview_error
            .clone()
    };
    assert_eq!(shown(&imports), Some(error));
    drop(held);
    imports.publish_local(twin, &jobs, &ctx, None);
    settle(&mut imports, &jobs, |imports| !imports.local_uploads.is_empty());
    assert_eq!(shown(&imports), None);
    assert!(imports.message.is_empty(), "{}", imports.message);
    assert!(imports.message_preview.is_none());
}
