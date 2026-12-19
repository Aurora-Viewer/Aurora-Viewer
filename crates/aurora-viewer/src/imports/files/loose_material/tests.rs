use super::*;

#[test]
fn map_names_give_their_base_and_role() {
    let cases = [
        ("Dress_BaseColor", "Dress", Role::Base),
        ("Dress_Base_Color", "Dress", Role::Base),
        ("Spring dress-albedo", "Spring dress", Role::Base),
        ("Dress_Normal", "Dress", Role::Normal(false)),
        ("Dress_normal_directx", "Dress", Role::Normal(true)),
        ("Dress_NormalGL", "Dress", Role::Normal(false)),
        ("Dress.ORM", "Dress", Role::Orm),
        ("Wood_ARM", "Wood", Role::Orm),
        ("Wood_Roughness", "Wood", Role::Roughness),
        ("Wood metalness", "Wood", Role::Metallic),
        ("Wood_AO", "Wood", Role::Occlusion),
        ("Wood_ambient_occlusion", "Wood", Role::Occlusion),
        ("Lamp_Emissive", "Lamp", Role::Emissive),
    ];
    for (stem, base, role) in cases {
        assert_eq!(classify(stem), Some((base.to_owned(), role)), "{stem}");
    }
}

#[test]
fn only_a_whole_word_at_the_end_counts() {
    for stem in ["Carpet", "Pharm", "Normal", "_Normal", "Dress", "Dress_BaseColor_v2", "Lambo"] {
        assert_eq!(classify(stem), None, "{stem}");
    }
}

#[test]
fn a_material_needs_a_base_colour_and_another_map_of_the_same_folder() {
    let paths: Vec<PathBuf> = [
        "kit/Dress_BaseColor.png",
        "kit/Dress_Normal.png",
        "kit/Dress_ORM.png",
        "kit/Dress.dae",
        "kit/Wall_Diffuse.png",
        "other/Dress_Roughness.png",
        "kit/Readme_Normal.txt",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let groups = group(&paths);
    assert_eq!(
        groups.len(),
        1,
        "Wall has a base colour alone, other/ is another folder: {groups:?}"
    );
    assert_eq!(groups[0].name, "Dress");
    assert_eq!(groups[0].maps.len(), 3);
    assert!(groups[0].paths().all(|path| path.starts_with("kit")));
}

#[test]
fn the_first_map_of_each_role_wins() {
    let paths: Vec<PathBuf> = ["Rock_Albedo.png", "Rock_BaseColor.png", "Rock_Normal_DX.png", "Rock_Normal.png"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let groups = group(&paths);
    assert_eq!(
        groups[0].maps,
        vec![
            (Role::Base, PathBuf::from("Rock_Albedo.png")),
            (Role::Normal(true), PathBuf::from("Rock_Normal_DX.png")),
        ]
    );
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aurora-loose-material-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        Self(root)
    }
    fn grey(&self, name: &str, value: u8) -> PathBuf {
        let path = self.0.join(name);
        image::GrayImage::from_pixel(4, 4, image::Luma([value])).save(&path).expect("map");
        path
    }
    fn rgb(&self, name: &str, value: [u8; 3]) -> PathBuf {
        let path = self.0.join(name);
        image::RgbImage::from_pixel(4, 4, image::Rgb(value)).save(&path).expect("map");
        path
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        // only this test's own UUID folder
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn separate_maps_become_one_material_with_a_packed_orm_and_an_opengl_normal() {
    let folder = Folder::new();
    let paths = vec![
        folder.rgb("Crate_BaseColor.png", [200, 120, 60]),
        folder.rgb("Crate_Normal_DirectX.png", [128, 40, 255]),
        folder.grey("Crate_Roughness.png", 90),
        folder.grey("Crate_Metallic.png", 30),
        folder.grey("Crate_AO.png", 70),
        folder.rgb("Sign.png", [1, 2, 3]),
    ];
    let options = Preferences::default().texture();
    let (materials, consumed) = extract(&paths, options);
    assert_eq!(materials.len(), 1);
    assert_eq!(consumed.len(), 5, "the sign stays a texture");
    assert!(!consumed.contains(&paths[5]));
    let entry = &materials[0].1;
    assert_eq!(entry.name, "Crate");
    let Some(Source::Material { value, images }) = &entry.source else {
        panic!("material")
    };
    assert_eq!(value.metallic_factor, 1.0);
    assert_eq!(value.emissive_factor, [0.0; 3], "no emissive map");
    let normal = images[1].as_ref().expect("normal");
    assert_eq!(&normal.pixels.data[..3], &[128, 215, 255], "green flipped");
    let orm = images[2].as_ref().expect("orm");
    assert_eq!(&orm.pixels.data[..3], &[70, 90, 30]);
    assert_eq!(orm.name, "Crate (Metallic Roughness)");
    // already named after its type: kept as it is (getImageNameFromUri)
    assert_eq!(images[0].as_ref().expect("base").name, "Crate_BaseColor");
    assert!(images[3].is_none());
}

#[test]
fn a_material_without_a_metallic_roughness_map_is_not_metal() {
    let folder = Folder::new();
    let paths = vec![
        folder.rgb("Silk_BaseColor.png", [10, 20, 30]),
        folder.rgb("Silk_Normal.png", [128, 128, 255]),
    ];
    let (materials, _) = extract(&paths, Preferences::default().texture());
    let Some(Source::Material { value, images }) = &materials[0].1.source else {
        panic!("material")
    };
    assert_eq!(value.metallic_factor, 0.0);
    assert!(images[2].is_none());
}

#[test]
fn a_material_that_cannot_be_read_gives_its_files_back() {
    let folder = Folder::new();
    let base = folder.rgb("Broken_BaseColor.png", [1, 1, 1]);
    let normal = folder.0.join("Broken_Normal.png");
    std::fs::write(&normal, b"not an image").expect("file");
    let (materials, consumed) = extract(&[base, normal], Preferences::default().texture());
    assert!(materials.is_empty());
    assert!(consumed.is_empty(), "both load as textures, and the broken one shows its error");
}

/// Its path is only the base colour: Reload and a saved local preview build
/// the material again from every map, packed and converted as at first.
#[test]
fn a_loose_material_is_built_again_from_its_maps_on_reload_and_restore() {
    let folder = Folder::new();
    let paths = vec![
        folder.rgb("Crate_BaseColor.png", [200, 120, 60]),
        folder.rgb("Crate_Normal_DirectX.png", [128, 40, 255]),
        folder.grey("Crate_Roughness.png", 90),
        folder.grey("Crate_Metallic.png", 30),
        folder.grey("Crate_AO.png", 70),
    ];
    let options = Preferences::default().texture();
    let (mut materials, _) = extract(&paths, options);
    let entry = materials.pop().expect("material").1;
    let mut kept = entry.loose_maps.clone();
    kept.sort();
    let mut all = paths.clone();
    all.sort();
    assert_eq!(kept, all);
    let check = |entry: &Entry, how: &str| {
        let Some(Source::Material { images, .. }) = &entry.source else {
            panic!("{how}: a material, not a texture")
        };
        assert_eq!(&images[1].as_ref().expect("normal").pixels.data[..3], &[128, 215, 255], "{how}");
        assert_eq!(&images[2].as_ref().expect("orm").pixels.data[..3], &[70, 90, 30], "{how}");
    };
    // Reload (a row of the queue)
    check(
        &super::super::loose_material_again(&entry.loose_maps, options).expect("reload"),
        "reload",
    );
    // a local preview saved and restored at the next session
    let saved = crate::imports::persistence::Asset::capture(&entry);
    let restored = saved.restore(&Preferences::default()).expect("restore");
    check(&restored, "restore");
    assert_eq!(restored.loose_maps.len(), 5);
}

/// A metallic-roughness map is no ORM: its red channel is not occlusion.
/// A separate occlusion map goes into the packed map whichever it is, and a
/// separate roughness or metallic map a packed map already gives stays a
/// texture of its own.
#[test]
fn a_packed_map_takes_a_separate_occlusion_and_leaves_what_it_already_gives() {
    assert_eq!(classify("Rock_Metallic_Roughness"), Some(("Rock".into(), Role::MetallicRoughness)));
    let options = Preferences::default().texture();
    let orm_of = |paths: &[PathBuf]| {
        let (materials, consumed) = extract(paths, options);
        let Some(Source::Material { images, .. }) = &materials[0].1.source else {
            panic!("material")
        };
        (images[2].as_ref().expect("orm").pixels.data[..3].to_vec(), consumed)
    };
    let folder = Folder::new();
    let base = folder.rgb("Rock_BaseColor.png", [10, 20, 30]);
    // metallic-roughness alone: no occlusion
    let mr = folder.rgb("Rock_Metallic_Roughness.png", [0, 90, 30]);
    assert_eq!(orm_of(&[base.clone(), mr.clone()]).0, vec![255, 90, 30]);
    // with a separate occlusion map: its red, and the file is used
    let ao = folder.grey("Rock_AO.png", 70);
    let (orm, consumed) = orm_of(&[base.clone(), mr, ao.clone()]);
    assert_eq!(orm, vec![70, 90, 30]);
    assert!(consumed.contains(&ao));
    // an ORM keeps its own red without one, and takes the separate one
    let other = Folder::new();
    let base = other.rgb("Wall_BaseColor.png", [10, 20, 30]);
    let packed = other.rgb("Wall_ORM.png", [40, 90, 30]);
    assert_eq!(orm_of(&[base.clone(), packed.clone()]).0, vec![40, 90, 30]);
    let ao = other.grey("Wall_AO.png", 70);
    let rough = other.grey("Wall_Roughness.png", 200);
    let (orm, consumed) = orm_of(&[base, packed, ao.clone(), rough.clone()]);
    assert_eq!(orm, vec![70, 90, 30], "the ORM's roughness, not the separate one");
    assert!(consumed.contains(&ao));
    assert!(!consumed.contains(&rough), "the separate roughness loads as a texture");
}

/// With only Textures asked for (the texture toolbar's chooser), map files
/// chosen together stay textures.
#[test]
fn maps_chosen_for_textures_alone_stay_textures() {
    let folder = Folder::new();
    let paths = vec![
        folder.rgb("Rock_BaseColor.png", [10, 20, 30]),
        folder.rgb("Rock_Normal.png", [128, 128, 255]),
    ];
    let prefs = Preferences::default();
    let load = |filters| super::super::load_paths(paths.clone(), Choice::Bulk, prefs.texture(), 30, &prefs, false, filters);
    let textures = load([true, false, false, false, false]);
    assert_eq!(textures.len(), 2);
    assert!(textures.iter().all(|entry| matches!(entry.source, Some(Source::Texture(_)))));
    let everything = load([true; 5]);
    assert_eq!(everything.len(), 1);
    assert!(matches!(everything[0].source, Some(Source::Material { .. })));
}

/// A saved loose material whose normal was given another file: restored
/// with that file, its own maps rebuilt, even once the normal it replaced
/// (or the base colour, once replaced too) is gone.
#[test]
fn a_restored_loose_material_never_reads_a_map_it_replaced() {
    let folder = Folder::new();
    let base = folder.rgb("Crate_BaseColor.png", [200, 120, 60]);
    let normal = folder.rgb("Crate_Normal.png", [128, 128, 255]);
    let roughness = folder.grey("Crate_Roughness.png", 90);
    let chosen = folder.rgb("Chosen_Normal.png", [100, 150, 250]);
    let options = Preferences::default().texture();
    let (mut materials, _) = extract(&[base.clone(), normal.clone(), roughness], options);
    let mut entry = materials.pop().expect("material").1;
    let Some(Source::Material { images, .. }) = &mut entry.source else {
        panic!("material")
    };
    let pixels = import_texture::decode_map(&std::fs::read(&chosen).expect("chosen")).expect("decoded");
    let mut image = super::super::local_image(pixels, "Chosen_Normal".into());
    image.path = Some(chosen.clone());
    images[1] = Some(image);
    let saved = crate::imports::persistence::Asset::capture(&entry);
    std::fs::remove_file(&normal).expect("the replaced normal removed");
    let restored = saved
        .restore(&Preferences::default())
        .expect("restored without the replaced normal");
    let Some(Source::Material { images, .. }) = &restored.source else {
        panic!("material")
    };
    assert_eq!(images[1].as_ref().and_then(|image| image.path.as_ref()), Some(&chosen));
    assert_eq!(&images[1].as_ref().expect("normal").pixels.data[..3], &[100, 150, 250]);
    assert!(
        images[0].as_ref().is_some_and(|image| image.from_group),
        "the base rebuilt from the group"
    );
    assert!(images[2].as_ref().is_some_and(|image| image.from_group), "the packed map too");
}
