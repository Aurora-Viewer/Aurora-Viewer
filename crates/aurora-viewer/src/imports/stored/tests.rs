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
    files::encode(entry.source.as_ref().expect("source"), entry.options, Default::default())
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
        source.load_pixels().expect_err("changed"),
        aurora_i18n::tr!("import-file-changed", file = "Rock_Metallic.png")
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
