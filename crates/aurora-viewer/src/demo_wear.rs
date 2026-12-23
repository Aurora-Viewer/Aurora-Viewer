//! AURORA_DEMO_WEAR=<folder>: our avatar wears every rigged mesh asset
//! (`.mesh`) of a folder, in name order, with the system body hidden under
//! them, as a mesh body is worn. The files are read and decoded on a thread
//! of their own. Plain asset files are read in every build
//! (demo_source.rs). `@RRGGBB` or `@RRGGBBAA` at the end of a file's name
//! is its colour (`legs@20202890.mesh`, a sheer layer).

use super::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;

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
    // (`from_str_radix` takes a sign too)
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let rgba = match hex.len() {
        6 => value << 8 | 0xFF,
        8 => value,
        _ => return None,
    };
    Some(rgba.to_be_bytes().map(|b| b as f32 / 255.0))
}

/// A file's rigged mesh, ready for the scene's mesh cache.
struct Piece {
    local: u32,
    data: Arc<Vec<u8>>,
    header: aurora_assets::MeshHeader,
    skin: Arc<aurora_assets::SkinInfo>,
    rgba: [f32; 4],
}

/// What the folder holds: its wearable meshes, of so many files.
struct Outfit {
    pieces: Vec<Piece>,
    files: usize,
}

fn piece(path: &Path, local: u32) -> Result<Piece, String> {
    let data = super::source::read(path).map_err(|e| e.to_string())?;
    let header = aurora_assets::parse_mesh_header(&data).map_err(|e| e.to_string())?;
    let skin = header
        .skin
        .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
        .map(aurora_assets::decode_skin)
        .transpose()
        .map_err(|e| e.to_string())?
        .ok_or("no skin: not a rigged mesh")?;
    drawable(&data, &header)?;
    Ok(Piece {
        local,
        data: Arc::new(data),
        header,
        skin: Arc::new(skin),
        rgba: colour(path).unwrap_or([0.85, 0.65, 0.55, 1.0]),
    })
}

/// Every level of detail the header names decodes, as the scene will decode
/// it, and the finest has triangles: the system body is not hidden for a
/// mesh that cannot be drawn.
fn drawable(data: &[u8], header: &aurora_assets::MeshHeader) -> Result<(), String> {
    let mut finest = 0;
    for range in header.lods.iter().flatten() {
        let section = aurora_assets::mesh::section_bytes(data, *range).ok_or("a level of detail is cut off")?;
        let faces = aurora_assets::decode_mesh_lod(section).map_err(|e| e.to_string())?;
        finest = faces.iter().map(|face| face.indices.len() / 3).sum();
    }
    if finest == 0 {
        return Err("no triangles".into());
    }
    Ok(())
}

/// The `.mesh` files of a listing, in name order, and the errors of the
/// entries that could not be read.
fn meshes(entries: impl Iterator<Item = std::io::Result<PathBuf>>) -> (Vec<PathBuf>, Vec<std::io::Error>) {
    let (mut files, mut unread) = (Vec::new(), Vec::new());
    for entry in entries {
        match entry {
            Ok(path) if path.extension().is_some_and(|e| e == "mesh") => files.push(path),
            Ok(_) => {}
            Err(e) => unread.push(e),
        }
    }
    files.sort();
    (files, unread)
}

/// The folder listed, its meshes read and decoded: away from the frame.
fn load(folder: &Path) -> Option<Outfit> {
    let entries = std::fs::read_dir(folder)
        .inspect_err(|e| log::warn!("demo wear: the folder cannot be read: {e}"))
        .ok()?;
    let (files, unread) = meshes(entries.map(|entry| entry.map(|e| e.path())));
    for e in unread {
        log::warn!("demo wear: an entry of the folder cannot be read: {e}");
    }
    let pieces = (FIRST..)
        .zip(files.iter().take(MOST))
        .filter_map(|(local, path)| {
            piece(path, local)
                .inspect_err(|e| log::warn!("demo wear: file {}: {e}", local - FIRST + 1))
                .ok()
        })
        .collect();
    Some(Outfit {
        pieces,
        files: files.len(),
    })
}

/// [`load`] on a thread of its own, once the file `saving` writes is there.
fn start(folder: PathBuf, saving: Option<JoinHandle<()>>) -> Option<Receiver<Outfit>> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("demo-wear-files".into())
        .spawn(move || {
            if let Some(saving) = saving {
                let _ = saving.join();
            }
            if let Some(outfit) = load(&folder) {
                let _ = tx.send(outfit);
            }
        })
        .inspect_err(|e| log::warn!("demo wear: files not read: {e}"))
        .ok()?;
    Some(rx)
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

/// Dresses our avatar a little after the arrival, once its meshes are read.
pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64) {
    static LOADING: Mutex<Option<Receiver<Outfit>>> = Mutex::new(None);
    if frame < 120 {
        return;
    }
    let mut loading = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if frame == 120 {
        // (app.rs calls the rigged prop's tick first: the chain it writes
        // may be for this folder)
        *loading = folder().and_then(|folder| start(folder, super::rigged_prop::saving()));
    }
    if let Some(outfit) = loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
        *loading = None;
        wear(world, scene, outfit);
    }
}

fn wear(world: &mut crate::world::World, scene: &mut crate::scene::Scene, outfit: Outfit) {
    let Some(wearer) = world
        .objects
        .index_of_uuid(&world.agent_id)
        .and_then(|i| world.objects.get(i))
        .map(|o| o.key.local_id)
    else {
        log::warn!("demo wear: no avatar of ours");
        return;
    };
    log::info!("demo wear: {} of {} meshes worn", outfit.pieces.len(), outfit.files);
    if outfit.pieces.is_empty() {
        return;
    }
    let mut objects = Vec::new();
    for piece in outfit.pieces {
        let id = Uuid::from_u128(IDS | piece.local as u128);
        scene.meshes.insert_local(id, piece.data, piece.header, Some(piece.skin));
        objects.push(worn(piece.local, id, wearer, piece.rgba));
    }
    // as our own bakes, not the wearable editor's preview, which the editor
    // replaces and clears
    world.show_local_bakes(HIDDEN.map(|slot| (slot, crate::scene::avatar::IMG_INVISIBLE)).into());
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_gives_its_colour() {
        assert_eq!(colour(Path::new("a/body@ff0000.mesh")), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(colour(Path::new("legs@00ff0000.mesh")), Some([0.0, 1.0, 0.0, 0.0]));
        for plain in [
            "body.mesh",
            "body@skin.mesh",
            "body@fff.mesh",
            "body@+ff000.mesh",
            "body@+ff00000.mesh",
        ] {
            assert_eq!(colour(Path::new(plain)), None, "{plain}");
        }
    }

    /// The demo's own chain (demo_rigged_prop.rs), encoded with its skin or
    /// without: no asset of anyone's.
    fn chain(skin: bool) -> Vec<u8> {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        super::super::rigged_prop::asset(&lib, skin).expect("asset").0
    }

    /// The chain with its header and skin as they were and its levels of
    /// detail unreadable.
    fn without_geometry() -> Vec<u8> {
        let mut data = chain(true);
        let header = aurora_assets::parse_mesh_header(&data).expect("header");
        for (at, size) in header.lods.into_iter().flatten() {
            data[at..at + size].fill(0);
        }
        data
    }

    /// The demo's world, our avatar in it.
    fn arrived() -> (crate::world::World, crate::scene::Scene) {
        let lib = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = crate::world::World::new(lib.clone());
        for event in super::super::events() {
            world.apply(event);
        }
        (world, crate::scene::Scene::new(PathBuf::new(), lib))
    }

    fn new_folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("aurora-demo-wear-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("folder");
        folder
    }

    /// [`arrived`], after the folder holding `files` is worn.
    fn dressed(files: &[(&str, &[u8])]) -> (crate::world::World, crate::scene::Scene) {
        let (mut world, mut scene) = arrived();
        let folder = new_folder();
        for (name, data) in files {
            std::fs::write(folder.join(name), data).expect("file");
        }
        wear(&mut world, &mut scene, load(&folder).expect("a folder"));
        let _ = std::fs::remove_dir_all(&folder);
        (world, scene)
    }

    fn hidden(world: &crate::world::World) -> bool {
        let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        HIDDEN
            .iter()
            .all(|&slot| world.bake_texture(me, slot) == Some(crate::scene::avatar::IMG_INVISIBLE))
    }

    /// The worn files, by their number in the folder from 0.
    fn worn_files(world: &crate::world::World) -> Vec<u32> {
        let me = world.objects.index_of_uuid(&world.agent_id).and_then(|i| world.objects.get(i));
        let me = me.expect("our avatar").key.local_id;
        let worn = |n: &u32| {
            let key = crate::world::objects::ObjKey {
                region: HANDLE,
                local_id: FIRST + n,
            };
            let object = world.objects.index_of(&key).and_then(|i| world.objects.get(i));
            object.is_some_and(|o| o.parent_id == me)
        };
        (0..MOST as u32).filter(worn).collect()
    }

    #[test]
    fn rigged_meshes_are_worn_and_the_others_refused() {
        let rigged = chain(true);
        let (world, scene) = dressed(&[
            ("a@20202890.mesh", &rigged),
            ("b.mesh", &chain(false)),
            ("c.mesh", b"not a mesh"),
            ("d.mesh", &without_geometry()),
            ("e.txt", &rigged),
        ]);
        let mesh = |n: u32| Uuid::from_u128(IDS | (FIRST + n) as u128);
        assert!(scene.meshes.unbind(&mesh(0)).is_some(), "its skin is read");
        for refused in 1..5 {
            assert!(scene.meshes.view(&mesh(refused)).is_none(), "file {refused}");
        }
        assert_eq!(worn_files(&world), [0]);
        assert!(hidden(&world), "the system body is under the mesh");
    }

    #[test]
    fn nothing_to_wear_leaves_the_system_body() {
        assert!(!hidden(&dressed(&[("body.mesh", &chain(false))]).0));
        assert!(!hidden(&dressed(&[("body.mesh", &without_geometry())]).0));
        assert!(!hidden(&dressed(&[]).0));
    }

    #[test]
    fn an_unread_entry_is_told_and_the_others_kept() {
        let refused = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (files, unread) = meshes([Ok("b.mesh".into()), Err(refused), Ok("note.txt".into()), Ok("a.mesh".into())].into_iter());
        assert_eq!(files, [PathBuf::from("a.mesh"), PathBuf::from("b.mesh")]);
        assert_eq!(unread.len(), 1);
    }

    /// The folder's file is still being written when the load starts.
    #[test]
    fn the_load_in_the_background_waits_for_the_chain_and_dresses_us() {
        let (mut world, mut scene) = arrived();
        let folder = new_folder();
        let (file, data) = (folder.join("body.mesh"), chain(true));
        let (release, released) = channel::<()>();
        let saving = std::thread::spawn(move || {
            // (the test has failed if it is gone: nothing to write)
            if released.recv().is_ok() {
                std::fs::write(file, data).expect("file");
            }
        });
        let loading = start(folder.clone(), Some(saving)).expect("a thread");
        // (time for a load that does not wait to show itself)
        let early = loading.recv_timeout(std::time::Duration::from_millis(200));
        assert!(early.is_err(), "nothing is loaded before the file is written");
        release.send(()).expect("the file is not written yet");
        let outfit = loading.recv_timeout(std::time::Duration::from_secs(60)).expect("loaded");
        let _ = std::fs::remove_dir_all(&folder);
        wear(&mut world, &mut scene, outfit);
        assert_eq!(worn_files(&world), [0]);
        assert!(hidden(&world), "the system body is under the mesh");
    }

    #[test]
    fn the_wearable_editor_closing_leaves_the_system_body_hidden() {
        let (mut world, _) = dressed(&[("body.mesh", &chain(true))]);
        let me = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        let preview = Uuid::from_u128(77);
        world.preview_bakes([(HIDDEN[0], preview)].into());
        assert_eq!(world.bake_texture(me, HIDDEN[0]), Some(preview), "the editor shows its own");
        world.preview_bakes(Default::default()); // (the editor's `cancel`)
        assert!(hidden(&world), "the mesh is still worn");
    }
}
