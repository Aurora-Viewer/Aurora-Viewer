//! AURORA_DEMO_WEAR=<folder>: our avatar wears every rigged mesh asset
//! (`.mesh`) of a folder, in name order, with the system body hidden under
//! them, as a mesh body is worn. Plain asset files are read in every build
//! (demo_source.rs). `@RRGGBB` or `@RRGGBBAA` at the end of a file's name
//! is its colour (`legs@20202890.mesh`, a sheer layer).

use super::*;
use std::path::{Path, PathBuf};

const FIRST: u32 = 9600;
const MOST: usize = 16;
const IDS: u128 = 0xDE30_3EA2_0000_4000_8000_0000_0000_0000;
/// The system body's upper, lower and skirt bakes (its head stays): the
/// demo avatar's long skirt would cover a worn body's legs.
const HIDDEN: [usize; 3] = [9, 10, 19];

fn folder() -> Option<PathBuf> {
    std::env::var_os("AURORA_DEMO_WEAR").map(PathBuf::from)
}

/// The colour a file's name gives.
fn colour(path: &Path) -> Option<[f32; 4]> {
    let hex = path.file_stem()?.to_str()?.rsplit_once('@')?.1;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let rgba = match hex.len() {
        6 => value << 8 | 0xFF,
        8 => value,
        _ => return None,
    };
    Some(rgba.to_be_bytes().map(|b| b as f32 / 255.0))
}

/// The rigged mesh of a file, in the scene's mesh cache.
fn install(path: &Path, id: Uuid, scene: &mut crate::scene::Scene) -> Result<(), String> {
    let data = super::source::read(path).map_err(|e| e.to_string())?;
    let header = aurora_assets::parse_mesh_header(&data).map_err(|e| e.to_string())?;
    let skin = header
        .skin
        .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
        .map(aurora_assets::decode_skin)
        .transpose()
        .map_err(|e| e.to_string())?
        .ok_or("no skin: not a rigged mesh")?;
    scene.meshes.insert_local(id, Arc::new(data), header, Some(Arc::new(skin)));
    Ok(())
}

fn worn(local: u32, mesh: Uuid, wearer: u32, rgba: [f32; 4]) -> ObjectUpdate {
    let sculpt = SculptParams {
        texture: mesh,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut object = prim(
        local,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::ONE,
        aurora_prim::VolumeParams {
            sculpt: Some(sculpt),
            ..Default::default()
        },
        te(rgba, 0, false, 0.0),
        ExtraParams {
            sculpt: Some(sculpt),
            ..Default::default()
        },
        "",
    );
    object.parent_id = wearer;
    object.state = 0x10; // chest
    object
}

/// Dresses our avatar a little after the arrival.
pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64) {
    if frame != 120 {
        return;
    }
    if let Some(folder) = folder() {
        wear(world, scene, &folder);
    }
}

fn wear(world: &mut crate::world::World, scene: &mut crate::scene::Scene, folder: &Path) {
    let Some(wearer) = world
        .objects
        .index_of_uuid(&world.agent_id)
        .and_then(|i| world.objects.get(i))
        .map(|o| o.key.local_id)
    else {
        log::warn!("demo wear: no avatar of ours");
        return;
    };
    let mut files: Vec<PathBuf> = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mesh"))
            .collect(),
        Err(e) => {
            log::warn!("demo wear: {e}");
            return;
        }
    };
    files.sort();
    let mut objects = Vec::new();
    for (local, path) in (FIRST..).zip(files.iter().take(MOST)) {
        let id = Uuid::from_u128(IDS | local as u128);
        match install(path, id, scene) {
            Ok(()) => objects.push(worn(local, id, wearer, colour(path).unwrap_or([0.85, 0.65, 0.55, 1.0]))),
            Err(e) => log::warn!("demo wear: file {}: {e}", local - FIRST + 1),
        }
    }
    log::info!("demo wear: {} of {} meshes worn", objects.len(), files.len());
    if objects.is_empty() {
        return;
    }
    world.preview_bakes(HIDDEN.map(|slot| (slot, crate::scene::avatar::IMG_INVISIBLE)).into());
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_gives_its_colour() {
        assert_eq!(colour(Path::new("a/body@ff0000.mesh")), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(colour(Path::new("legs@00ff0000.mesh")), Some([0.0, 1.0, 0.0, 0.0]));
        for plain in ["body.mesh", "body@skin.mesh", "body@fff.mesh"] {
            assert_eq!(colour(Path::new(plain)), None, "{plain}");
        }
    }

    /// Our avatar in the demo's world, after the folder holding `files` is
    /// worn.
    fn dressed(files: &[(&str, &[u8])]) -> (crate::world::World, crate::scene::Scene) {
        let lib = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = crate::world::World::new(lib.clone());
        for event in super::super::events() {
            world.apply(event);
        }
        let mut scene = crate::scene::Scene::new(PathBuf::new(), lib);
        let folder = std::env::temp_dir().join(format!("aurora-demo-wear-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("folder");
        for (name, data) in files {
            std::fs::write(folder.join(name), data).expect("file");
        }
        wear(&mut world, &mut scene, &folder);
        let _ = std::fs::remove_dir_all(&folder);
        (world, scene)
    }

    fn hidden(world: &crate::world::World) -> bool {
        let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        HIDDEN
            .iter()
            .all(|&slot| world.bake_texture(me, slot) == Some(crate::scene::avatar::IMG_INVISIBLE))
    }

    /// The demo's own chain (demo_rigged_prop.rs), encoded with its skin and
    /// without: no asset of anyone's.
    #[test]
    fn rigged_meshes_are_worn_and_the_others_refused() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let (rigged, _) = super::super::rigged_prop::asset(&lib, true).expect("rigged asset");
        let (flat, _) = super::super::rigged_prop::asset(&lib, false).expect("static asset");
        let (world, scene) = dressed(&[
            ("a@20202890.mesh", &rigged),
            ("b.mesh", &flat),
            ("c.mesh", b"not a mesh"),
            ("d.txt", &rigged),
        ]);
        let mesh = |n: u32| Uuid::from_u128(IDS | (FIRST + n) as u128);
        assert!(scene.meshes.unbind(&mesh(0)).is_some(), "its skin is read");
        for refused in 1..4 {
            assert!(scene.meshes.view(&mesh(refused)).is_none(), "file {refused}");
        }
        let key = |n: u32| crate::world::objects::ObjKey {
            region: HANDLE,
            local_id: FIRST + n,
        };
        let worn: Vec<_> = (0..4).filter_map(|n| world.objects.get(world.objects.index_of(&key(n))?)).collect();
        assert_eq!(worn.len(), 1);
        let me = world.objects.index_of_uuid(&world.agent_id).and_then(|i| world.objects.get(i));
        assert_eq!(worn[0].parent_id, me.expect("our avatar").key.local_id);
        assert!(hidden(&world), "the system body is under the mesh");
    }

    #[test]
    fn nothing_to_wear_leaves_the_system_body() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let (flat, _) = super::super::rigged_prop::asset(&lib, false).expect("static asset");
        assert!(!hidden(&dressed(&[("body.mesh", &flat)]).0));
        assert!(!hidden(&dressed(&[]).0));
    }
}
