// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/lldaeloader.cpp, llprimitive/lldaeloader.h,
//   llprimitive/llgltfmaterial.cpp, llprimitive/llgltfmaterial.h,
//   newview/lllocalbitmaps.cpp, newview/llmaterialeditor.cpp,
//   newview/llmaterialeditor.h, newview/lltexturectrl.cpp,
//   newview/llviewermenufile.cpp
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, configurable LOD suffixes)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Native file selection and validated loading, off the frame thread.

use super::stored::Budget;
use super::*;
use aurora_assets::{
    AssetError, import_animation,
    import_gltf::{Document, Image},
    import_sound,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Component, Path},
};

mod dropped;
mod folder;
pub(crate) mod lods;
mod loose_material;
pub(super) mod texture_names;
pub use dropped::Dropped;
pub(super) use folder::load as load_folder;
pub(super) use folder::load_within as load_folder_within;

enum Selection {
    Files(Option<Choice>),
    Folder,
    Paths(Vec<PathBuf>),
}

thread_local! {
    /// The files read on this thread while `recording` runs, each stamped
    /// just before its read.
    static READS: std::cell::RefCell<Option<local::Stamp>> = const { std::cell::RefCell::new(None) };
}

/// Runs `reads` and gives the stamp of every file it read through this
/// module's readers (the file itself and what it reads in turn: textures,
/// glTF buffers), each taken just before that file was opened: the
/// version read, even when it is replaced before the read ends. Nested
/// recordings also count for the one around them.
pub(super) fn recording<T>(reads: impl FnOnce() -> T) -> (T, local::Stamp) {
    /// Puts the recording around back, a panic of `reads` included, so
    /// that the thread's later reads are not kept.
    struct Restore(Option<Option<local::Stamp>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(outer) = self.0.take() {
                READS.with(|stamps| stamps.replace(outer));
            }
        }
    }
    let mut restore = Restore(Some(READS.with(|stamps| stamps.replace(Some(Vec::new())))));
    let result = reads();
    let outer = restore.0.take().unwrap_or_default();
    let stamps = READS.with(|stamps| stamps.replace(outer)).unwrap_or_default();
    READS.with(|outer| {
        if let Some(outer) = outer.borrow_mut().as_mut() {
            for (path, stamp) in &stamps {
                if !outer.iter().any(|(seen, _)| seen == path) {
                    outer.push((path.clone(), *stamp));
                }
            }
        }
    });
    (result, stamps)
}

/// The name `canonicalize` gives a missing file once it is there: the links on
/// its way followed (at most `links`), the folders not there yet taken as
/// plain ones, a prefix on Windows.
fn once_there(path: &Path, links: u8) -> Option<PathBuf> {
    let (folder, mut found) = path.ancestors().find_map(|folder| Some((folder, folder.canonicalize().ok()?)))?;
    for part in path.strip_prefix(folder).ok()?.components() {
        match part {
            Component::ParentDir => {
                found.pop();
            }
            Component::Normal(name) => {
                let named = found.join(name);
                found = match named.read_link() {
                    Ok(target) if links > 0 => once_there(&found.join(target), links - 1)?,
                    _ => named,
                };
            }
            _ => {}
        }
    }
    Some(found)
}

/// Keeps `path` as not there, for the recording under way: another file is
/// read in its place, or none. Also under the name it has once it is there.
fn note_missing(path: &Path) {
    READS.with(|stamps| {
        // (the disk is asked for a recording only: `watch_paths` comes here
        // from the frame loop too)
        if let Some(stamps) = stamps.borrow_mut().as_mut() {
            for path in once_there(path, 8).into_iter().chain([path.to_owned()]) {
                if !stamps.iter().any(|(seen, _)| *seen == path) {
                    stamps.push((path, None));
                }
            }
        }
    });
}

/// Stamps `path` before it is opened, for the recording under way; the
/// first read of a file is the one kept.
fn note_read(path: &Path) {
    READS.with(|stamps| {
        if let Some(stamps) = stamps.borrow_mut().as_mut()
            && !stamps.iter().any(|(seen, _)| seen == path)
        {
            stamps.extend(local::stamp(&[path.to_owned()]));
        }
    });
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>, AssetError> {
    if path.extension().is_some_and(|e| {
        ["png", "jpg", "jpeg", "bmp", "tga", "j2c", "j2k", "jp2"]
            .iter()
            .any(|ext| e.eq_ignore_ascii_case(ext))
    }) {
        return read_image(path);
    }
    if path
        .extension()
        .is_some_and(|e| ["dae", "gltf", "glb"].iter().any(|ext| e.eq_ignore_ascii_case(ext)))
    {
        return read_mesh(path);
    }
    let extension = path.extension();
    let wav = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    let mp3 = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"));
    let (limit, size_error) = if wav {
        let limit = import_sound::MAX_SOUND_FILE_BYTES;
        (limit, AssetError::WavFileSize { limit })
    } else if mp3 {
        (import_sound::MAX_SOUND_FILE_BYTES, AssetError::TooLarge("sound file"))
    } else {
        (256 * 1024 * 1024, AssetError::TooLarge("import file"))
    };
    note_read(path);
    let file = File::open(path).map_err(|_| AssetError::invalid("file cannot be opened"))?;
    if (wav || mp3) && file.metadata().is_ok_and(|metadata| metadata.len() > limit) {
        return Err(size_error);
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AssetError::invalid("file read failed"))?;
    if bytes.len() as u64 > limit {
        return Err(size_error);
    }
    Ok(bytes)
}

fn read_image(path: &Path) -> Result<Vec<u8>, AssetError> {
    // A large uncompressed local source is still a valid 1K/2K upload.
    // Reserve fallibly, including when the file grows while being read;
    // format and pixel-layout validation belongs to import_texture::decode.
    note_read(path);
    let mut file = File::open(path).map_err(|_| AssetError::invalid("file cannot be opened"))?;
    let size = file
        .metadata()
        .ok()
        .and_then(|metadata| usize::try_from(metadata.len()).ok())
        .ok_or_else(|| AssetError::invalid("image file size cannot be read"))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| AssetError::invalid("not enough memory to read image file"))?;
    let mut block = [0_u8; 64 * 1024];
    loop {
        let length = file.read(&mut block).map_err(|_| AssetError::invalid("file read failed"))?;
        if length == 0 {
            return Ok(bytes);
        }
        bytes
            .try_reserve(length)
            .map_err(|_| AssetError::invalid("not enough memory to read image file"))?;
        bytes.extend_from_slice(&block[..length]);
    }
}

fn read_mesh(path: &Path) -> Result<Vec<u8>, AssetError> {
    read_document(path, false)
}

fn read_document(path: &Path, external: bool) -> Result<Vec<u8>, AssetError> {
    note_read(path);
    let mut file = File::open(path).map_err(|_| AssetError::invalid("file cannot be opened"))?;
    let size = file
        .metadata()
        .ok()
        .and_then(|m| usize::try_from(m.len()).ok())
        .ok_or(AssetError::TooLarge("mesh file"))?;
    if external {
        aurora_assets::import_gltf::check_external_size(size as u64)?;
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| AssetError::TooLarge("mesh file memory"))?;
    if external {
        // Check before allocation and after reading: a source can grow meanwhile.
        file.take(aurora_assets::import_gltf::MAX_EXTERNAL_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| AssetError::invalid("file read failed"))?;
        aurora_assets::import_gltf::check_external_size(bytes.len() as u64)?;
    } else {
        file.read_to_end(&mut bytes).map_err(|_| AssetError::invalid("file read failed"))?;
    }
    Ok(bytes)
}

/// A material made of loose map files, read again from them (Reload, a
/// saved local preview): the maps that still make one material, with their
/// packing and conversions, as when they were first chosen.
pub(super) fn loose_material_again(paths: &[PathBuf], options: import_texture::Options) -> Result<Entry, String> {
    loose_material_slots(paths, options, [true; 4])
}

/// `loose_material_again` reading only the `wanted` slots from the group:
/// a saved material's own maps (`persistence::Map::Source`).
pub(super) fn loose_material_slots(paths: &[PathBuf], options: import_texture::Options, wanted: [bool; 4]) -> Result<Entry, String> {
    let group = loose_material::group(paths)
        .into_iter()
        .next()
        .ok_or_else(|| aurora_i18n::tr!("import-reload-material-count").to_string())?;
    loose_material::build_slots(&group, options, wanted).map_err(load_error)
}

/// The files the map of one slot is made from, among a group's `paths`.
pub(super) fn loose_material_files(paths: &[PathBuf], slot: usize) -> Vec<PathBuf> {
    loose_material::group(paths)
        .first()
        .map(|group| group.slot_paths(slot))
        .unwrap_or_default()
}

pub(super) fn load_error(error: AssetError) -> String {
    match error {
        AssetError::GltfResourceSize { bytes, limit } => aurora_i18n::tr!("import-gltf-resource-limit", bytes = bytes, limit = limit),
        AssetError::WavFileSize { limit } => aurora_i18n::tr!("import-wav-file-size-limit", limit = limit / (1024 * 1024)),
        error => error.to_string(),
    }
}

fn decode_uri(uri: &str) -> Result<String, AssetError> {
    // glTF URI percent escapes are bytes, then UTF-8; '+' remains a literal.
    let mut decoded = Vec::new();
    let mut bytes = uri.bytes();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let a = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| AssetError::invalid("resource URI escape"))?;
            let b = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| AssetError::invalid("resource URI escape"))?;
            (a * 16 + b) as u8
        } else {
            byte
        });
    }
    String::from_utf8(decoded).map_err(|_| AssetError::invalid("resource URI encoding"))
}
fn relative_path(root: &Path, uri: &str) -> Result<PathBuf, AssetError> {
    let decoded = decode_uri(uri)?;
    if decoded.contains(':') || decoded.starts_with(['/', '\\']) {
        return Err(AssetError::invalid("resource must be a relative file"));
    }
    let target = root
        .join(decoded)
        .canonicalize()
        .map_err(|_| AssetError::invalid("glTF resource not found"))?;
    Ok(target)
}
fn relative(root: &Path, uri: &str) -> Result<Vec<u8>, AssetError> {
    read_document(&relative_path(root, uri)?, true)
}
fn collada_image_path(root: &Path, uri: &str) -> Result<PathBuf, AssetError> {
    collada_image(root, uri).map(|(path, _)| path)
}
/// The path a Collada texture names, before any file is looked for: a full
/// one, or one from the .dae's folder; with its URI less the "file:" part.
fn collada_named(uri: &str) -> Result<(PathBuf, &str), AssetError> {
    // LLDAELoader accepts both relative texture paths and exporter file URIs.
    // Only local files are resolved; remote/UNC resources never trigger I/O.
    // cdom::uriToNativePath: "file:///home/me/tex.png" is /home/me/tex.png,
    // "file:///C:/tex.png" is C:/tex.png on Windows.
    let raw = match uri.strip_prefix("file:") {
        Some(rest) => {
            // (a host's name has no case: "file://LOCALHOST/tex.png")
            let path = rest
                .split_at_checked("//localhost".len())
                .and_then(|(host, path)| host.eq_ignore_ascii_case("//localhost").then_some(path))
                .or_else(|| rest.strip_prefix("//"))
                .filter(|path| path.starts_with('/'))
                .unwrap_or(rest);
            if cfg!(windows) {
                path.strip_prefix('/').unwrap_or(path)
            } else {
                path
            }
        }
        None => uri,
    };
    let decoded = decode_uri(raw)?;
    let rooted = decoded.starts_with('/');
    if decoded.starts_with("//") || decoded.starts_with('\\') || cfg!(windows) && rooted || decoded.contains("://") {
        return Err(AssetError::invalid("texture resource must be a local file"));
    }
    Ok((PathBuf::from(decoded), raw))
}
/// The file of a Collada texture and, when it is the one beside the .dae
/// taken for a "file:" URI's own, missing path, that path.
fn collada_image(root: &Path, uri: &str) -> Result<(PathBuf, Option<PathBuf>), AssetError> {
    let (path, raw) = collada_named(uri)?;
    if !path.is_absolute() {
        let found = relative_path(root, raw);
        if found.is_err() {
            note_missing(&root.join(path));
        }
        return Ok((found?, None));
    }
    match path.canonicalize() {
        Ok(found) => Ok((found, None)),
        // "file:///tex.png" for a file beside the .dae; a plain "/tex.png"
        // is that file only, never another one of the same name
        // (missing at this read: once there, whatever its date, it is noticed)
        Err(_) if uri.starts_with("file:") => {
            note_missing(&path);
            let Ok(found) = relative_path(root, raw.trim_start_matches('/')) else {
                note_missing(&beside(root, &path));
                return Err(AssetError::invalid("texture resource not found"));
            };
            Ok((found, Some(path)))
        }
        Err(_) => {
            note_missing(&path);
            Err(AssetError::invalid("texture resource not found"))
        }
    }
}
/// Where the file beside the .dae is, for a "file:" URI's full path.
fn beside(root: &Path, path: &Path) -> PathBuf {
    root.join(path.strip_prefix("/").unwrap_or(path))
}
/// The files a Collada texture is watched at: the one read, with the full path
/// it stands in for, or every path it is looked for at while nothing is there
/// (deleted, then a refresh: the mesh is loaded again once it is back).
fn collada_watched(root: &Path, uri: &str) -> Vec<PathBuf> {
    match collada_image(root, uri) {
        Ok((path, missing)) => std::iter::once(path).chain(missing).collect(),
        Err(_) => {
            let Ok((path, _)) = collada_named(uri) else {
                return Vec::new();
            };
            let beside = uri.starts_with("file:").then(|| beside(root, &path));
            std::iter::once(root.join(&path)).chain(beside).collect()
        }
    }
}
fn dependencies(doc: &Document, root: &Path, path: &Path) -> Vec<PathBuf> {
    let mut paths = vec![path.to_owned()];
    for key in ["buffers", "images"] {
        for value in doc.json[key].as_array().into_iter().flatten() {
            if let Some(uri) = value["uri"].as_str()
                && !uri.starts_with("data:")
                && Uuid::parse_str(uri).is_err()
                && let Ok(path) = relative_path(root, uri)
            {
                paths.push(path);
            }
        }
    }
    paths
}

pub(super) fn local_image(pixels: DecodedImage, name: String) -> LocalImage {
    let mut hash = Sha256::new();
    hash.update(pixels.width.to_le_bytes());
    hash.update(pixels.height.to_le_bytes());
    hash.update([pixels.components]);
    hash.update(&pixels.data);
    let digest = hash.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    LocalImage {
        path: None,
        key: Uuid::from_bytes(id),
        empty_alpha: import_texture::empty_alpha(&pixels),
        pixels: Arc::new(pixels),
        asset: None,
        name,
        from_group: false,
        stored: None,
    }
}
pub(super) fn mesh_scene(
    path: &Path,
    data: &[u8],
    assume_meters: bool,
    document: Option<Document>,
    model_limit: u32,
) -> Result<(aurora_assets::import_mesh::Scene, HashMap<usize, LocalImage>), AssetError> {
    let root = path
        .parent()
        .ok_or_else(|| AssetError::invalid("mesh directory"))?
        .canonicalize()
        .map_err(|_| AssetError::invalid("mesh directory"))?;
    let skeleton = aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml())?;
    let mut images = HashMap::new();
    let scene = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dae")) {
        let mut scene = aurora_assets::import_mesh::collada::parse_with_options(data, &skeleton, assume_meters, model_limit)?;
        let used_images: HashSet<_> = scene
            .used_materials()
            .into_iter()
            .filter_map(|i| scene.materials.get(i))
            .flat_map(|m| m.images.into_iter().flatten())
            .collect();
        for (index, uri) in &scene.image_uris {
            if !used_images.contains(index) {
                continue;
            }
            match collada_image_path(&root, uri)
                .and_then(|path| read(&path))
                .and_then(|bytes| import_texture::decode_map(&bytes))
            {
                Ok(pixels) => {
                    images.insert(*index, local_image(pixels, uri.clone()));
                }
                Err(error) => scene.warnings.push(error.to_string()),
            }
        }
        scene
    } else {
        let doc = match document {
            Some(doc) => doc,
            None => Document::parse_mesh(data, |uri| relative(&root, uri))?,
        };
        let mut scene = aurora_assets::import_mesh::gltf::parse_with_options(&doc, &skeleton, model_limit)?;
        for key in ["buffers", "images"] {
            for resource in doc.json[key].as_array().into_iter().flatten() {
                if let Some(uri) = resource["uri"].as_str()
                    && !uri.starts_with("data:")
                    && Uuid::parse_str(uri).is_err()
                {
                    scene.source_uris.push(uri.into());
                }
            }
        }
        for index in scene.used_materials() {
            let material = &scene.materials[index];
            for index in material.images.iter().flatten() {
                if !images.contains_key(index) {
                    let result = doc.image(*index, |uri| relative(&root, uri)).and_then(|image| match image {
                        Image::Bytes(bytes) => import_texture::decode_map(&bytes),
                        Image::Existing(_) => Err(AssetError::invalid("existing mesh texture")),
                    });
                    match result {
                        Ok(pixels) => {
                            images.insert(*index, local_image(pixels, format!("{}_{}", material.name, index + 1)));
                        }
                        Err(error) => scene.warnings.push(error.to_string()),
                    }
                }
            }
        }
        scene
    };
    Ok((scene, images))
}

/// Reads a file into its entries, on a worker, each with the stamps of the
/// files it was made from (`Entry::read_stamp`): the file itself as it was
/// before its read, the files found while reading it as they are just after.
/// A local preview's watch starts from them.
pub(super) fn load(
    path: &Path,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
) -> Result<Vec<Entry>, AssetError> {
    let started = std::time::SystemTime::now();
    // every file read, as it was just before its read
    let (entries, before) = recording(|| load_read(path, choice, options, sound_limit, prefs, local));
    let mut entries = entries?;
    let mut first: Option<Arc<Preferences>> = None;
    for entry in &mut entries {
        stamp_read(entry, &before, started);
        // what Reset settings loads a mesh with again, a local preview's too:
        // added to the upload, its copy is reset as the row it becomes
        if matches!(entry.source, Some(Source::Mesh(_))) {
            entry.loaded_with = Some(first.get_or_insert_with(|| Arc::new(prefs.clone())).clone());
        }
    }
    Ok(entries)
}

/// Sets `entry.read_stamp` over the files it reads now: the ones `before`
/// has as stamped before their read (`recording`), the others (read
/// elsewhere) as `local::stamp_since` the read `started` (off the frame
/// loop), takes the hash of a texture's pixels with them, and
/// rebuilds its watch, if it has one, from them.
pub(super) fn stamp_read(entry: &mut Entry, before: &local::Stamp, started: std::time::SystemTime) {
    let mut paths = watch_paths(entry);
    if let Some(watch) = &entry.watch {
        paths.extend(watch.paths.iter().cloned());
    }
    paths.sort();
    paths.dedup();
    let later: Vec<PathBuf> = paths
        .iter()
        .filter(|path| !before.iter().any(|(seen, _)| seen == *path))
        .cloned()
        .collect();
    entry.read_stamp = before.iter().cloned().chain(local::stamp_since(&later, started)).collect();
    entry.take_fingerprint();
    if let Some(watch) = entry.watch.take() {
        let mut fresh = local::Watch::new(watch.paths, &entry.read_stamp);
        fresh.failures = watch.failures;
        fresh.auto = watch.auto;
        entry.watch = Some(fresh);
    }
}

fn load_read(
    path: &Path,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
) -> Result<Vec<Entry>, AssetError> {
    let data = read(path)?;
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let matches_choice = match choice {
        Choice::Texture => matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "tga" | "j2c" | "j2k" | "jp2"),
        Choice::Sound => matches!(extension.as_str(), "wav" | "mp3"),
        Choice::Animation => matches!(extension.as_str(), "bvh" | "anim"),
        Choice::Material => matches!(extension.as_str(), "gltf" | "glb"),
        Choice::Mesh => matches!(extension.as_str(), "dae" | "gltf" | "glb"),
        Choice::Bulk => matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "tga" | "j2c" | "j2k" | "jp2" | "wav" | "mp3" | "bvh" | "anim" | "dae" | "gltf" | "glb"
        ),
        Choice::Local => matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "tga" | "j2c" | "j2k" | "jp2" | "dae" | "gltf" | "glb"
        ),
    };
    if !matches_choice {
        return Err(AssetError::Unsupported("file type for this import window".into()));
    }
    // Local and batch glTF files are classified by content. The dedicated
    // material tab can still extract materials from a document with meshes.
    let mut document = if matches!(choice, Choice::Local | Choice::Bulk) && matches!(extension.as_str(), "gltf" | "glb") {
        let root = path
            .parent()
            .ok_or_else(|| AssetError::invalid("asset directory"))?
            .canonicalize()
            .map_err(|_| AssetError::invalid("asset directory"))?;
        Some(Document::parse_mesh(&data, |uri| relative(&root, uri))?)
    } else {
        None
    };
    let detected_mesh = matches!(choice, Choice::Local | Choice::Bulk)
        && (extension == "dae"
            || document.as_ref().is_some_and(|doc| {
                doc.json
                    .get("meshes")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|meshes| !meshes.is_empty())
            }));
    let source = match extension.as_str() {
        "dae" | "gltf" | "glb" if choice == Choice::Mesh || detected_mesh => {
            let (scene, images) = mesh_scene(
                path,
                &data,
                local && prefs.local_assume_meters,
                document.take(),
                prefs.mesh_model_limit,
            )?;
            let mut draft = mesh::Draft::new(scene, images);
            draft.lod_suffixes = prefs.mesh_suffixes.clone();
            draft.upload_timeout = prefs.mesh_upload_timeout;
            draft.lods[3].path = Some(path.to_owned());
            draft.options.skin &= prefs.mesh_auto_weights;
            draft.preview_weights &= prefs.mesh_auto_preview_weights && draft.options.skin;
            if prefs.mesh_reliable_default {
                for lod in &mut draft.lods[..3] {
                    lod.source = mesh::LodSource::Reliable;
                }
            }
            for (level, candidate) in lods::candidates(path, prefs) {
                if candidate.is_file() {
                    match read(&candidate)
                        .and_then(|data| mesh_scene(&candidate, &data, local && prefs.local_assume_meters, None, prefs.mesh_model_limit))
                    {
                        Ok((scene, _)) => {
                            if level < 4 {
                                draft.lods[level].file = Some(Arc::new(scene));
                                draft.lods[level].path = Some(candidate);
                                draft.lods[level].source = mesh::LodSource::File;
                            } else {
                                draft.physics_file = Some(Arc::new(scene));
                                draft.physics_path = Some(candidate);
                                draft.options.physics_source = 5;
                            }
                        }
                        Err(error) => Arc::make_mut(&mut draft.scene).warnings.push(error.to_string()),
                    }
                }
            }
            Source::Mesh(Box::new(draft))
        }
        "png" | "jpg" | "jpeg" | "bmp" | "tga" | "j2c" | "j2k" | "jp2" => Source::Texture(Arc::new(import_texture::decode(&data)?)),
        "wav" => Source::Sound(Arc::new(import_sound::decode_wav(&data, sound::SOURCE_LIMIT)?)),
        "mp3" => {
            let (mono, source_channels) =
                aurora_audio::decode_mp3_for_upload(data, sound::SOURCE_LIMIT).map_err(|error| AssetError::invalid(error.to_string()))?;
            Source::Sound(Arc::new(import_sound::Sound {
                mono,
                source_channels,
                source_bits: None,
            }))
        }
        "anim" => {
            let (animation, bytes) = aurora_assets::prepare_animation_upload(&data)?;
            Source::Animation {
                animation: Arc::new(animation),
                bytes: Arc::new(bytes),
                bvh: None,
            }
        }
        "bvh" => {
            let skeleton = aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml())?;
            let bvh = import_animation::parse_bvh(&data, &skeleton)?;
            Source::Animation {
                bytes: Arc::new(Vec::new()),
                bvh: Some(BvhInfo {
                    frame_time: bvh.frame_time,
                }),
                animation: Arc::new(bvh.animation),
            }
        }
        "gltf" | "glb" if choice != Choice::Mesh => {
            let root = path
                .parent()
                .ok_or_else(|| AssetError::invalid("material directory"))?
                .canonicalize()
                .map_err(|_| AssetError::invalid("material directory"))?;
            let doc = match document {
                Some(doc) => doc,
                None => Document::parse(&data, |uri| relative(&root, uri))?,
            };
            let mut cache = HashMap::<usize, LocalImage>::new();
            let mut entries = Vec::new();
            for (index, material) in doc.materials()?.into_iter().enumerate() {
                let mut value = material.value;
                // LLGLTFMaterial::sanitizeAssetMaterial: texture transforms
                // belong to face overrides, not imported inventory materials.
                value.transforms = [aurora_assets::TextureTransform::default(); 4];
                let mut images: [Option<LocalImage>; 4] = std::array::from_fn(|_| None);
                for (slot, index) in material.images.into_iter().enumerate() {
                    if let Some(index) = index {
                        let image = if let Some(image) = cache.get(&index) {
                            image.clone()
                        } else {
                            match doc.image(index, |uri| relative(&root, uri))? {
                                Image::Existing(_) => return Err(AssetError::invalid("unexpected existing image")),
                                Image::Bytes(bytes) => {
                                    let pixels = Arc::new(import_texture::decode_map(&bytes)?);
                                    let mut hash = Sha256::new();
                                    hash.update(pixels.width.to_le_bytes());
                                    hash.update(pixels.height.to_le_bytes());
                                    hash.update([pixels.components]);
                                    hash.update(&pixels.data);
                                    let digest = hash.finalize();
                                    let mut id = [0u8; 16];
                                    id.copy_from_slice(&digest[..16]);
                                    let image = LocalImage {
                                        path: None,
                                        key: Uuid::from_bytes(id),
                                        empty_alpha: import_texture::empty_alpha(&pixels),
                                        // Named per slot below.
                                        name: String::new(),
                                        pixels,
                                        asset: None,
                                        from_group: false,
                                        stored: None,
                                    };
                                    cache.insert(index, image.clone());
                                    image
                                }
                            }
                        };
                        let mut image = image;
                        image.name = texture_names::texture_name(&texture_names::image_label(&doc, index), texture_names::SLOT_TYPES[slot]);
                        if choice == Choice::Local {
                            let mut hash = Sha256::new();
                            hash.update(path.as_os_str().to_string_lossy().as_bytes());
                            hash.update(index.to_le_bytes());
                            let digest = hash.finalize();
                            let mut id = [0u8; 16];
                            id.copy_from_slice(&digest[..16]);
                            image.key = Uuid::from_bytes(id);
                        }
                        images[slot] = Some(image);
                    }
                }
                for slot in [1, 3] {
                    if let Some(image) = &mut images[slot]
                        && image.pixels.components == 4
                    {
                        *image = local_image(aurora_assets::import_material::rgb(&image.pixels)?, image.name.clone());
                    }
                }
                let occlusion = if let Some(occlusion) = material.occlusion.filter(|i| Some(*i) != material.images[2]) {
                    match doc.image(occlusion, |uri| relative(&root, uri))? {
                        Image::Bytes(bytes) => Some(import_texture::decode_map(&bytes)?),
                        Image::Existing(_) => {
                            return Err(AssetError::Unsupported(
                                "separate occlusion asset must be a local image for packing".into(),
                            ));
                        }
                    }
                } else {
                    None
                };
                if let Some(packed) = aurora_assets::import_material::orm(
                    images[2].as_ref().map(|i| i.pixels.as_ref()),
                    occlusion.as_ref(),
                    material.occlusion.is_some(),
                )? {
                    // An occlusion map alone keeps the Legacy Viewer's default
                    // metallic-roughness name (MATERIAL_METALLIC_DEFAULT_NAME).
                    let name = images[2]
                        .as_ref()
                        .map(|i| i.name.clone())
                        .unwrap_or_else(|| texture_names::SLOT_TYPES[2].to_owned());
                    images[2] = Some(local_image(packed, name));
                }
                if choice == Choice::Local {
                    for (slot, image) in images.iter_mut().enumerate() {
                        if let Some(image) = image {
                            let mut hash = Sha256::new();
                            hash.update(path.as_os_str().to_string_lossy().as_bytes());
                            hash.update(material.images[slot].unwrap_or(usize::MAX).to_le_bytes());
                            hash.update([if slot == 0 {
                                0
                            } else if slot == 2 {
                                2
                            } else {
                                1
                            }]);
                            if slot == 2 {
                                hash.update(material.occlusion.unwrap_or(usize::MAX).to_le_bytes());
                            }
                            let digest = hash.finalize();
                            let mut id = [0u8; 16];
                            id.copy_from_slice(&digest[..16]);
                            image.key = Uuid::from_bytes(id);
                        }
                    }
                }
                let mut entry = Entry::new(
                    path.to_owned(),
                    Ok(Source::Material {
                        value,
                        images: Box::new(images),
                    }),
                    options,
                );
                entry.name = crate::text_validation::generated_name(
                    &format!("{} ({})", path.file_stem().unwrap_or_default().to_string_lossy(), material.name),
                    63,
                );
                entry.material_index = index;
                // Keep every material checked, as do_bulk_upload does for
                // each model material (indra/newview/llviewermenufile.cpp).
                entry.local = choice == Choice::Local;
                // kept for a queued row too: its refresh watches its maps
                entry.dependencies = dependencies(&doc, &root, path);
                if entry.local {
                    entry.watch = Some(local::Watch::new(entry.dependencies.clone(), &Vec::new()));
                }
                entries.push(entry);
            }
            if entries.is_empty() {
                return Err(AssetError::invalid("document has no material"));
            }
            return Ok(entries);
        }
        _ => return Err(AssetError::Unsupported(format!("import format {extension}"))),
    };
    let mut entry = Entry::new(path.to_owned(), Ok(source), options);
    if matches!(&entry.source, Some(Source::Sound(sound)) if sound.duration() > sound_limit as f32) {
        entry.sound.options.segment = Some(sound_limit as f32);
    }
    entry.local = choice == Choice::Local;
    if entry.local {
        entry.watch = Some(local::Watch::new(vec![path.to_owned()], &Vec::new()));
    }
    Ok(vec![entry])
}

/// Paid mixed-file imports use the type choices captured when Add files opens.
/// A typed picker (a toolbar's typed button) and local previews retain their
/// dedicated loaders.
fn load_selected(
    path: &Path,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
    filters: [bool; 5],
) -> Result<Vec<Entry>, AssetError> {
    if choice != Choice::Bulk
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gltf") || ext.eq_ignore_ascii_case("glb"))
    {
        return load(path, choice, options, sound_limit, prefs, local);
    }
    match (filters[3], filters[4]) {
        (false, false) => Ok(Vec::new()),
        (true, false) => load(path, Choice::Material, options, sound_limit, prefs, local),
        (false, true) => load(path, Choice::Mesh, options, sound_limit, prefs, local),
        (true, true) => {
            let mut entries = load(path, Choice::Bulk, options, sound_limit, prefs, local)?;
            // The mesh decoder appends a fallback beyond declared materials.
            if entries
                .iter()
                .any(|entry| matches!(&entry.source, Some(Source::Mesh(draft)) if draft.scene.materials.len() > 1))
            {
                match load(path, Choice::Material, options, sound_limit, prefs, local) {
                    Ok(materials) => entries.extend(materials),
                    Err(error) => entries.push(Entry::new(path.to_owned(), Err(error.to_string()), options)),
                }
            }
            Ok(entries)
        }
    }
}

/// Makes entries local previews, each watching every file it reads, from
/// the stamps of their read (`Entry::read_stamp`): nothing is asked of the
/// disk, so a reply applied on the frame loop may call it.
pub(super) fn localize(entries: &mut [Entry], prefs: &Preferences) {
    for entry in entries {
        entry.local = true;
        entry.local_assume_meters = prefs.local_assume_meters;
        // Some loaders already know source dependencies that are not retained
        // on decoded image data (notably glTF material map URIs). Keep those
        // watches when the entry is made local.
        let mut paths = entry.watch.take().map_or_else(|| vec![entry.path.clone()], |watch| watch.paths);
        if matches!(entry.source, Some(Source::Mesh(_))) {
            entry.local_live = prefs.local_mesh_auto_reload;
        }
        paths.extend(watch_paths(entry));
        entry.watch = Some(super::local::Watch::new(paths, &entry.read_stamp));
    }
}

/// A row whose source changed (a level or collision file replaced, Refresh
/// turned on again) watches the files it reads now, if it is watched at
/// all: the files it already watched keep their stamps, so a save made
/// before is still noticed, and one read again with another stamp has none
/// (`local::merge`); a new file takes the stamp in `read`, taken before its
/// read, or none (`local::Watch::baseline`); a file it no longer reads is
/// left out.
pub fn rewatch(entry: &mut Entry, read: &local::Stamp) {
    if let Some(old) = entry.watch.take() {
        let kept = local::merge(&old.stamp, read);
        let mut watch = local::Watch::new(watch_paths(entry), &kept);
        watch.failures = old.failures;
        watch.auto = old.auto;
        entry.watch = Some(watch);
    }
}

/// Every file a row's preview is made from: its own, the files its source
/// reads (`Entry::dependencies`), its meshes' textures, its level and
/// collision files, its material's map files and a loose material's group
/// files. What a refresh watches, for
/// a local preview and for a row of the queue alike.
pub fn watch_paths(entry: &Entry) -> Vec<PathBuf> {
    let mut paths = vec![entry.path.clone()];
    paths.extend(entry.dependencies.iter().cloned());
    // a loose material's group: the files its packed maps are made from
    // (a packed map has no file of its own)
    paths.extend(entry.loose_maps.iter().cloned());
    if let Some(Source::Mesh(draft)) = &entry.source {
        paths.extend(mesh_dependencies(&entry.path, &draft.scene));
        for lod in &draft.lods {
            if let Some(path) = &lod.path {
                paths.extend(
                    lod.file
                        .as_ref()
                        .map_or_else(|| vec![path.clone()], |scene| mesh_dependencies(path, scene)),
                );
            }
        }
        if let Some(path) = &draft.physics_path {
            paths.extend(
                draft
                    .physics_file
                    .as_ref()
                    .map_or_else(|| vec![path.clone()], |scene| mesh_dependencies(path, scene)),
            );
        }
    } else if let Some(Source::Material { images, .. }) = &entry.source {
        paths.extend(images.iter().flatten().filter_map(|image| image.path.clone()));
    }
    paths.sort();
    paths.dedup();
    paths
}

fn mesh_dependencies(path: &Path, scene: &aurora_assets::import_mesh::Scene) -> Vec<PathBuf> {
    let mut paths = vec![path.to_owned()];
    if let Some(root) = path.parent() {
        paths.extend(
            scene
                .source_uris
                .iter()
                .chain(scene.image_uris.values())
                .flat_map(|uri| collada_watched(root, uri)),
        );
    }
    paths
}

pub(super) fn encode(source: &Source, options: import_texture::Options, sound_options: sound::Options) -> Result<Vec<u8>, stored::Unread> {
    let texture =
        |pixels: &DecodedImage| import_texture::prepare(pixels, options).and_then(|image| import_texture::encode(&image, options));
    let result = match source {
        Source::Texture(pixels) => texture(pixels),
        Source::Stored(_, stored) => texture(&*stored.read()?),
        Source::Sound(sound) => return Ok(sound_options.render(sound)?.encode().map_err(|error| error.to_string())?),
        Source::Animation { bytes, animation, bvh } => {
            if bvh.is_some() {
                import_animation::encode(animation)
            } else {
                aurora_assets::rewrite_animation_upload(bytes, animation)
            }
        }
        Source::Material { value, .. } => value.encode_asset(),
        Source::Mesh(_) => Err(AssetError::invalid("mesh upload requires a fee quote")),
    };
    result.map_err(|e| e.to_string().into())
}

impl Imports {
    /// One texture linked to an inventory material map. Upload remains in the
    /// normal inspector, including its price confirmation and retries.
    pub(crate) fn choose_material_map_upload(
        &mut self,
        _jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        options: import_texture::Options,
    ) -> Option<Uuid> {
        if self.pending_files.is_some() || self.busy() {
            return None;
        }
        let request = Uuid::new_v4();
        let entry_id = Uuid::new_v4();
        self.pending_files = Some(request);
        let cancellation = file_picker::Cancellation::default();
        self.pending_picker = Some(file_picker::Pending {
            owner: Some(Choice::Bulk),
            cancellation: cancellation.clone(),
        });
        self.open(Choice::Texture);
        self.active = Some(entry_id);
        for entry in &mut self.entries {
            entry.selected = false;
        }
        let prefs = self.load_preferences.clone();
        let tx = self.tx.clone();
        let wake = ctx.clone();
        file_picker::spawn(request, tx, wake, move || {
            let mut entries = Vec::new();
            if let Some(path) = cancellation
                .select(
                    file_picker::Kind::File,
                    aurora_i18n::tr!("import-title"),
                    Choice::Texture.label(),
                    &["tga", "bmp", "jpg", "jpeg", "png", "j2c", "j2k", "jp2"],
                )
                .into_iter()
                .next()
            {
                entries = load(&path, Choice::Texture, options, 30, &prefs, false)
                    .unwrap_or_else(|reason| vec![Entry::new(path, Err(reason.to_string()), options)]);
                for entry in &mut entries {
                    entry.id = entry_id;
                }
            }
            entries
        });
        Some(entry_id)
    }
    pub fn map_file(&mut self, id: Uuid, slot: usize, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let Some(request) = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.begin_map_file_request(slot))
        else {
            return;
        };
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            let result = if let Some(path) = rfd::FileDialog::new()
                .set_title(aurora_i18n::tr!("import-choose-files"))
                .add_filter(
                    aurora_i18n::tr!("import-texture"),
                    &["png", "jpg", "jpeg", "tga", "bmp", "j2c", "j2k", "jp2"],
                )
                .pick_file()
            {
                // the file as it is read: a save during the read is noticed
                let seen = local::stamp(std::slice::from_ref(&path));
                let result = read(&path)
                    .and_then(|data| import_texture::decode_map(&data))
                    .map(|pixels| {
                        let mut image = local_image(pixels, path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
                        image.path = Some(path);
                        Some(image)
                    })
                    .map_err(|e| e.to_string());
                (result, seen)
            } else {
                (Ok(None), Vec::new())
            };
            let (result, seen) = result;
            let _ = tx.send(Worker::Map(id, request, slot, result, seen));
            wake.request_repaint();
        });
    }
    pub fn mesh_file(&mut self, id: Uuid, level: usize, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let meters = self.load_preferences.local_assume_meters && self.entries.iter().any(|e| e.id == id && e.local);
        let model_limit = self.load_preferences.mesh_model_limit;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        let requests = self.file_requests.clone();
        jobs.execute(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(aurora_i18n::tr!("import-choose-files"))
                .add_filter(aurora_i18n::tr!("import-mesh"), &["dae", "gltf", "glb"])
                .pick_file()
            {
                // numbered once chosen: a picker left open, or closed
                // without a file, holds back no other request
                let request = requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let _ = tx.send(Worker::FileAsked(id, level, request));
                // the file and those it reads in turn (textures, buffers)
                // as they were just before their read: a save during the
                // read is noticed; one found but not read here, as it was
                // since the read began
                let started = std::time::SystemTime::now();
                let (result, seen) = recording(|| read(&path).and_then(|data| mesh_scene(&path, &data, meters, None, model_limit)));
                let result = result
                    .map(|(scene, images)| {
                        let found: Vec<PathBuf> = mesh_dependencies(&path, &scene)
                            .into_iter()
                            .filter(|found| *found != path && !seen.iter().any(|(read, _)| read == found))
                            .collect();
                        let seen = local::merge(&seen, &local::stamp_since(&found, started));
                        (Arc::new(scene), images, path, seen)
                    })
                    .map_err(|e| e.to_string());
                let _ = tx.send(Worker::MeshFile(id, level, request, result));
                wake.request_repaint();
            }
        });
    }
    /// Loads the file saved as My preset for draft `id`. The file shown
    /// stays for the preview, but My preset is no longer it until this one
    /// loads (its price is asked again), and an earlier request's reply is
    /// left; a file no longer there loads nothing (`Worker::PresetMissing`).
    pub fn mesh_file_path(&mut self, id: Uuid, path: PathBuf, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let request = self.file_requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
            && let Some(Source::Mesh(draft)) = &mut entry.source
        {
            // what is priced changes, the shape shown does not until the
            // file loads (which prepares it again)
            draft.physics_preset = false;
            draft.file_asked[mesh::Draft::file_slot(8)] = request;
            draft.invalidate_quote();
        }
        let meters = self.load_preferences.local_assume_meters && self.entries.iter().any(|e| e.id == id && e.local);
        let model_limit = self.load_preferences.mesh_model_limit;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            // whether it is there is asked here, off the frame loop: a
            // folder on a network share can take seconds to answer
            if !path.is_file() {
                let _ = tx.send(Worker::PresetMissing(id, request));
                wake.request_repaint();
                return;
            }
            // the file and those it reads, as they were just before their read
            let (result, seen) = recording(|| read(&path).and_then(|data| mesh_scene(&path, &data, meters, None, model_limit)));
            let result = result
                .map(|(scene, images)| (Arc::new(scene), images, path, seen))
                .map_err(|e| e.to_string());
            let _ = tx.send(Worker::MeshFile(id, 8, request, result));
            wake.request_repaint();
        });
    }
    /// Whether a reload started. Local previews never join an upload, so a
    /// running one does not hold their reload back (see choose_local_files).
    pub fn reload(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) -> bool {
        self.load_again(id, jobs, ctx, true)
    }
    /// Reset settings: a mesh of the queue loaded again from its file with
    /// the settings of its first load (the load preferences it was first
    /// loaded with, `Entry::loaded_with`), its chosen files and edits
    /// dropped, and a file asked for before the reset left when it comes
    /// back (a local preview keeps what it remembers, as before).
    pub fn reset(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) -> bool {
        self.load_again(id, jobs, ctx, false)
    }
    /// `keep`: a row of the queue keeps its chosen files and settings
    /// (Reload, Refresh), or not (Reset settings).
    fn load_again(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, keep: bool) -> bool {
        let busy = self.busy();
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && !e.reloading && !e.from_live && (e.local || !busy))
        else {
            return false;
        };
        entry.material_map_requests = [None; 4];
        entry.reloading = true;
        entry.status = Status::Preparing;
        // the files watched, stamped on the worker just before they are
        // read again: never on the frame loop
        let watched = entry.watch.as_ref().map(|watch| watch.paths.clone()).unwrap_or_default();
        let path = entry.path.clone();
        let remembered = entry.local.then(|| persistence::Asset::capture(entry));
        // a mesh of the queue keeps its chosen level and collision files and
        // its settings, as a local preview does (persistence::Asset)
        let chosen = (keep && !entry.local).then(|| persistence::MeshChoices::capture(entry)).flatten();
        let loose_chosen = (keep && !entry.local).then(|| persistence::LooseChoices::capture(entry)).flatten();
        // a glTF material of the queue keeps the map files chosen for it
        let material_chosen = (keep && !entry.local)
            .then(|| persistence::MaterialChoices::capture(entry))
            .flatten();
        let options = entry.options;
        let sound_limit = self.sound_limit;
        // Reset loads a mesh of the queue with the preferences of its first
        // load, Reload with today's
        let prefs = match &entry.loaded_with {
            Some(first) if !keep && !entry.local => (**first).clone(),
            _ => self.load_preferences.clone(),
        };
        if !keep && !entry.local {
            // the file replies asked so far are for the draft being reset;
            // its cards wait for the reset (an edit would be lost with it)
            let cutoff = self.file_requests.load(std::sync::atomic::Ordering::Relaxed);
            self.reset_cutoffs.insert(id, cutoff);
            entry.resetting = true;
        }
        let local = entry.local;
        let loose = entry.loose_maps.clone();
        let choice = if entry.local && matches!(entry.source, Some(Source::Mesh(_))) {
            Choice::Mesh
        } else if entry.local {
            Choice::Local
        } else {
            Choice::of(entry).unwrap_or(self.choice)
        };
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            let started = std::time::SystemTime::now();
            let mut before = watched;
            if !before.contains(&path) {
                before.push(path.clone());
            }
            let before = local::stamp(&before);
            // a local preview read from its file (not one restored from what
            // it remembers) watches every file it reads (`localize`)
            let fresh_local = local && remembered.is_none() && loose.is_empty();
            let (result, read) = recording(|| {
                if let Some(remembered) = remembered {
                    remembered.restore(&prefs).map(|entry| vec![entry])
                } else if !loose.is_empty() {
                    // its path is only the base colour: the whole group again
                    let again = match &loose_chosen {
                        Some(chosen) => loose_material_slots(&loose, options, chosen.wanted()).and_then(|mut entry| {
                            chosen.apply(&mut entry)?;
                            Ok(entry)
                        }),
                        None => loose_material_again(&loose, options),
                    };
                    again.map(|entry| vec![entry])
                } else {
                    load(&path, choice, options, sound_limit, &prefs, local)
                        .map_err(load_error)
                        .and_then(|mut entries| {
                            if let Some(chosen) = &chosen
                                && let [entry] = entries.as_mut_slice()
                            {
                                chosen.apply(entry, false, &prefs)?;
                            }
                            if let Some(chosen) = &material_chosen {
                                chosen.apply(&mut entries)?;
                            }
                            Ok(entries)
                        })
                }
            });
            // what each entry was made from, as it was before this read: a
            // file watched that changed before its own read is held in two
            // versions (`local::merge`)
            let before = local::merge(&before, &read);
            let result = result.map(|mut entries| {
                for entry in &mut entries {
                    stamp_read(entry, &before, started);
                }
                if fresh_local {
                    localize(&mut entries, &prefs);
                }
                entries
            });
            let _ = tx.send(Worker::Reloaded(id, result));
            wake.request_repaint();
        });
        true
    }
    pub fn choose_files(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options) {
        if !self.busy() {
            self.load_files(
                jobs,
                ctx,
                options,
                self.choice,
                self.choice == Choice::Local,
                Selection::Files(Some(Choice::Bulk)),
            );
        }
    }

    pub fn choose_type_files(
        &mut self,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        options: import_texture::Options,
        choice: Choice,
    ) {
        if self.busy() {
            return;
        }
        self.load_files(jobs, ctx, options, choice, choice == Choice::Local, Selection::Files(Some(choice)));
    }
    pub fn choose_folder(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options) {
        if self.busy() || self.pending_files.is_some() {
            return;
        }
        self.select_type(Choice::Bulk);
        self.load_files(jobs, ctx, options, Choice::Bulk, false, Selection::Folder);
    }
    /// The texture picker's Local tab "Add" (LLFloaterTexturePicker::onBtnAdd,
    /// indra/newview/lltexturectrl.cpp): images, or the materials of glTF
    /// files, kept as local previews. Local entries never join an upload, so
    /// a running one does not hold them back.
    pub fn choose_local_files(
        &mut self,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        options: import_texture::Options,
        materials: bool,
    ) {
        if self.pending_files.is_some() {
            return;
        }
        let choice = if materials { Choice::Material } else { Choice::Texture };
        self.load_files(jobs, ctx, options, choice, true, Selection::Files(None));
        self.picker_files = true;
    }
    /// The Local tab's "Upload" (onBtnUpload): the importer opens on the
    /// file's type and loads it again as an ordinary upload; the local
    /// preview stays.
    pub fn upload_local(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id && e.local) else {
            return;
        };
        let choice = match entry.source {
            Some(Source::Texture(_) | Source::Stored(..)) => Choice::Texture,
            Some(Source::Material { .. }) => Choice::Material,
            _ => return,
        };
        let path = entry.path.clone();
        self.open(choice);
        if !self.busy() {
            self.load_files(jobs, ctx, options, choice, false, Selection::Paths(vec![path]));
        }
    }
    /// Loads `paths`, or the files chosen in a dialog filtered on `choice`.
    fn load_files(
        &mut self,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        options: import_texture::Options,
        choice: Choice,
        local: bool,
        selection: Selection,
    ) {
        if self.pending_files.is_some() {
            return;
        }
        let request = Uuid::new_v4();
        self.pending_files = Some(request);
        self.picker_files = false;
        self.pending_file_choice = Some(if local { Choice::Local } else { choice });
        let native = !matches!(selection, Selection::Paths(_));
        let cancellation = file_picker::Cancellation::default();
        if native {
            self.pending_picker = Some(file_picker::Pending {
                owner: match selection {
                    Selection::Files(owner) => owner,
                    _ => Some(Choice::Bulk),
                },
                cancellation: cancellation.clone(),
            });
        }
        let sound_limit = self.sound_limit;
        let prefs = self.load_preferences.clone();
        let filters = self.type_filters;
        let budget = self.batch_budget();
        let tx = self.tx.clone();
        let wake = ctx.clone();
        let work = move || {
            let paths = match selection {
                Selection::Paths(paths) => paths,
                Selection::Folder => cancellation.select(file_picker::Kind::Folder, aurora_i18n::tr!("import-choose-folder"), "", &[]),
                Selection::Files(_) => {
                    let filter: &[&str] = match choice {
                        Choice::Texture => &["tga", "bmp", "jpg", "jpeg", "png", "j2c", "j2k", "jp2"],
                        Choice::Sound => &["wav", "mp3"],
                        Choice::Animation => &["bvh", "anim"],
                        Choice::Material => &["gltf", "glb"],
                        Choice::Mesh => &["dae", "gltf", "glb"],
                        Choice::Bulk => &[
                            "tga", "bmp", "jpg", "jpeg", "png", "j2c", "j2k", "jp2", "wav", "mp3", "bvh", "anim", "dae", "gltf", "glb",
                        ],
                        Choice::Local => &["tga", "bmp", "jpg", "jpeg", "png", "j2c", "j2k", "jp2", "dae", "gltf", "glb"],
                    };
                    cancellation.select(file_picker::Kind::Files, aurora_i18n::tr!("import-title"), choice.label(), filter)
                }
            };
            if paths.len() == 1 && paths[0].is_dir() {
                return load_folder_within(&paths[0], &prefs, options, sound_limit, budget);
            }
            load_mixed(paths, choice, options, sound_limit, &prefs, local, filters, budget)
        };
        if native {
            file_picker::spawn(request, tx, wake, work);
        } else {
            jobs.execute(move || file_picker::complete(request, tx, wake, work));
        }
    }
}

/// Files and folders dragged from the system together: the files load as
/// the picker's would, each folder as a folder import under its own name.
fn load_mixed(
    paths: Vec<PathBuf>,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
    filters: [bool; 5],
    budget: Budget,
) -> Vec<Entry> {
    let (folders, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.is_dir());
    // one budget for the whole drop: each folder gets what the rows loaded
    // before it leave
    let base = budget.after_rows(&[]);
    let mut entries = load_paths_within(paths, choice, options, sound_limit, prefs, local, filters, budget);
    for folder in &folders {
        let more = load_folder_within(folder, prefs, options, sound_limit, base.after_rows(&entries));
        entries.extend(more);
    }
    entries
}

/// Two folders of the same name (`a/Textures`, `b/Textures`), dropped or
/// picked together or one after the other, are two roots: the later one is
/// renamed `Textures (2)`, so each keeps its own inventory folder and rename
/// control instead of sharing one. Names compare as the inventory writes
/// them (`folder_name`: ASCII, 63 bytes), so two long or accented names that
/// end the same there are told apart too; the same folder loaded again
/// keeps its root. `also` are inventory folder names already in use by no
/// folder of the load (a root the user renamed, the loose files' folder).
/// The `(n)` name keeps the folder's own text, cut so the number survives
/// the inventory's 63 bytes.
pub(super) fn unique_roots(existing: &[Entry], also: &[String], loaded: &mut [Entry]) {
    use aurora_net::inventory::operations::folder_name;
    use std::collections::HashMap;
    // inventory name -> folder it came from, and folder -> its root
    let mut taken: HashMap<String, Option<PathBuf>> = HashMap::new();
    let mut kept: HashMap<PathBuf, String> = HashMap::new();
    for entry in existing {
        if let Some(root) = entry.source_folders.first() {
            taken.entry(folder_name(root)).or_insert_with(|| root_dir(entry));
            if let Some(dir) = root_dir(entry) {
                kept.entry(dir).or_insert_with(|| root.clone());
            }
        }
    }
    for name in also {
        taken.entry(folder_name(name)).or_insert(None);
    }
    let mut renamed: HashMap<(String, Option<PathBuf>), String> = HashMap::new();
    for entry in loaded.iter_mut() {
        let Some(root) = entry.source_folders.first().cloned() else {
            continue;
        };
        let dir = root_dir(entry);
        let key = (root.clone(), dir.clone());
        if let Some(name) = renamed.get(&key) {
            entry.source_folders[0].clone_from(name);
            continue;
        }
        let name = match dir.as_ref().and_then(|dir| kept.get(dir)) {
            Some(name) => name.clone(),
            None => {
                let free = |candidate: &str| taken.get(&folder_name(candidate)).is_none_or(|from| *from == dir);
                let name = if free(&root) {
                    root.clone()
                } else {
                    (2..)
                        .map(|n| {
                            // the inventory writes one character per byte
                            let suffix = format!(" ({n})");
                            let room = 63usize.saturating_sub(suffix.len());
                            let mut cut = String::new();
                            for c in root.trim().chars() {
                                if cut.len() + c.len_utf8() > room {
                                    break;
                                }
                                cut.push(c);
                            }
                            format!("{}{suffix}", cut.trim_end())
                        })
                        .find(|candidate| free(candidate))
                        .unwrap_or_else(|| root.clone())
                };
                taken.insert(folder_name(&name), dir.clone());
                if let Some(dir) = &dir {
                    kept.insert(dir.clone(), name.clone());
                }
                name
            }
        };
        entry.source_folders[0].clone_from(&name);
        renamed.insert(key, name);
    }
}

/// The folder on disk a row's root stands for: `source_folders` are the
/// folders between it and the row's file (`folder::load_within`).
fn root_dir(entry: &Entry) -> Option<PathBuf> {
    entry.path.ancestors().nth(entry.source_folders.len()).map(Path::to_path_buf)
}

/// do_bulk_upload / LLMaterialEditor::loadMaterial: accept all materials in
/// each selected document. A decoded-memory budget must not reject valid files
/// after their images have already been allocated (#4211): past it, rows let go
/// of pixels they can decode again (`stored`).
#[cfg(test)]
pub(super) fn load_paths(
    paths: Vec<PathBuf>,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
    filters: [bool; 5],
) -> Vec<Entry> {
    load_paths_within(paths, choice, options, sound_limit, prefs, local, filters, Budget::default())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load_paths_within(
    paths: Vec<PathBuf>,
    choice: Choice,
    options: import_texture::Options,
    sound_limit: u32,
    prefs: &Preferences,
    local: bool,
    filters: [bool; 5],
    mut budget: Budget,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    // several map images of one material dropped or chosen together, while
    // materials are among the types asked for: with Textures alone, the
    // maps stay textures
    let material = Imports::type_index(Choice::Material).is_some_and(|index| filters[index]);
    let paths = if choice == Choice::Bulk && !local && paths.len() > 1 && material {
        let (materials, consumed) = loose_material::extract_within(&paths, None, options, &mut budget);
        entries.extend(materials.into_iter().map(|(_, entry)| entry));
        paths.into_iter().filter(|path| !consumed.contains(path)).collect()
    } else {
        paths
    };
    for path in paths {
        match load_selected(&path, choice, options, sound_limit, prefs, local, filters) {
            Ok(mut loaded) => {
                // each file's pixels go before the next one is decoded
                if !local {
                    for entry in &mut loaded {
                        budget.admit(entry);
                    }
                }
                entries.append(&mut loaded);
            }
            Err(error) => entries.push(Entry::new(path, Err(load_error(error)), options)),
        }
    }
    if local {
        localize(&mut entries, prefs);
    }
    log_loaded(&entries);
    entries
}

fn log_loaded(entries: &[Entry]) {
    let bytes: usize = entries
        .iter()
        .filter_map(|entry| entry.source.as_ref())
        .map(Source::retained_bytes)
        .sum();
    log::info!("import sources loaded: {} assets, {} decoded bytes kept", entries.len(), bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_uncompressed_image_over_256_mib_loads_and_resizes_before_upload() {
        use std::io::Write;
        let files = Files::new();
        let path = files.0.join("large.TGA");
        let mut header = [0_u8; 18];
        header[2] = 2;
        header[12..14].copy_from_slice(&8192_u16.to_le_bytes());
        header[14..16].copy_from_slice(&8192_u16.to_le_bytes());
        header[16] = 32;
        header[17] = 0x28;
        let mut file = File::create(&path).expect("large image fixture");
        file.write_all(&header).expect("TGA header");
        file.set_len(18 + 8192 * 8192 * 4).expect("zero-filled RGBA pixels");
        drop(file);
        let prefs = Preferences::default();
        let entries = load(&path, Choice::Texture, prefs.texture(), 30, &prefs, false).expect("large file import");
        let Some(Source::Texture(source)) = &entries[0].source else {
            panic!("texture source")
        };
        assert_eq!((source.width, source.height, source.components), (8192, 8192, 4));
        let options = import_texture::Options {
            max_width: 1024,
            max_height: 1024,
            ..Default::default()
        };
        let pixels = import_texture::prepare(source, options).expect("resize large source");
        assert_eq!((pixels.width, pixels.height, pixels.components), (1024, 1024, 4));
        assert!(pixels.data.iter().all(|&value| value == 0));
    }

    #[test]
    fn material_file_and_folder_imports_keep_more_than_256_files_and_512_entries() {
        let root = std::env::temp_dir().join(format!("aurora-material-batch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let paths: Vec<_> = (0..257)
            .map(|index| {
                let path = root.join(format!("material-{index}.gltf"));
                std::fs::write(&path, br#"{"asset":{"version":"2.0"},"materials":[{},{},{}]}"#).unwrap();
                path
            })
            .collect();
        let prefs = Preferences::default();
        let entries = load_paths(paths.clone(), Choice::Material, prefs.texture(), 30, &prefs, false, [true; 5]);
        assert_eq!(entries.len(), 771);
        assert!(entries.iter().all(|entry| matches!(entry.source, Some(Source::Material { .. }))));
        assert!(entries.iter().all(|entry| entry.selected));
        let material_only = load_paths(
            paths,
            Choice::Bulk,
            prefs.texture(),
            30,
            &prefs,
            false,
            [false, false, false, true, false],
        );
        assert_eq!(material_only.len(), entries.len());
        assert!(material_only.iter().all(|entry| entry.selected));
        let folder = load_folder(&root, &prefs, prefs.texture(), 30);
        assert_eq!(folder.len(), entries.len());
        assert!(folder.iter().all(|entry| matches!(entry.source, Some(Source::Material { .. }))));
        assert!(folder.iter().all(|entry| entry.selected));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn oversized_external_resource_is_rejected_before_reading_with_measured_size() {
        let path = std::env::temp_dir().join(format!("aurora-gltf-external-{}.bin", Uuid::new_v4()));
        let bytes = aurora_assets::import_gltf::MAX_EXTERNAL_BYTES + 1;
        // A sparse file exercises the metadata guard without a multi-GiB allocation.
        let file = File::create(&path).unwrap();
        file.set_len(bytes).unwrap();
        drop(file);
        let error = read_document(&path, true).unwrap_err();
        assert!(matches!(
            error,
            AssetError::GltfResourceSize {
                bytes: 2147483648,
                limit: 2147483647
            }
        ));
        assert_eq!(
            load_error(error),
            aurora_i18n::tr!(
                "import-gltf-resource-limit",
                bytes = bytes,
                limit = aurora_assets::import_gltf::MAX_EXTERNAL_BYTES
            )
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "loads the large local material fixture named by AURORA_DEMO_IMPORT_FILE"]
    fn large_material_fixture_passes_the_ordinary_file_import() {
        let path = PathBuf::from(std::env::var_os("AURORA_DEMO_IMPORT_FILE").expect("local material fixture"));
        let prefs = Preferences::default();
        let started = std::time::Instant::now();
        let entries = load_paths(vec![path], Choice::Material, prefs.texture(), 30, &prefs, false, [true; 5]);
        assert!(
            entries.iter().all(|entry| matches!(entry.source, Some(Source::Material { .. }))),
            "every material loaded"
        );
        assert!(entries.iter().all(|entry| entry.selected), "every imported material checked");
        let bytes: usize = entries
            .iter()
            .filter_map(|entry| entry.source.as_ref())
            .map(Source::retained_bytes)
            .sum();
        assert!(bytes > 1024 * 1024 * 1024, "fixture must exercise the former decoded-pixel cap");
        eprintln!(
            "Loaded {} materials, {} decoded bytes in {:.2}s",
            entries.len(),
            bytes,
            started.elapsed().as_secs_f64()
        );
    }

    #[test]
    fn add_files_gltf_respects_material_and_mesh_choices_and_explicit_windows() {
        let root = std::env::temp_dir().join(format!("aurora-file-types-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("preview.glb");
        std::fs::write(&path, include_bytes!("../../../../assets/models/aurora-3d.glb")).unwrap();
        let prefs = Preferences::default();
        for (material, mesh) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut filters = [true; 5];
            filters[3] = material;
            filters[4] = mesh;
            let entries = load_selected(&path, Choice::Bulk, prefs.texture(), 30, &prefs, false, filters).unwrap();
            assert_eq!(
                entries.iter().any(|entry| matches!(entry.source, Some(Source::Material { .. }))),
                material
            );
            assert_eq!(entries.iter().any(|entry| matches!(entry.source, Some(Source::Mesh(_)))), mesh);
            assert!(entries.iter().all(|entry| entry.source.is_some()));
        }
        for choice in [Choice::Material, Choice::Mesh] {
            let entries = load_selected(&path, choice, prefs.texture(), 30, &prefs, false, [false; 5]).unwrap();
            assert!(!entries.is_empty());
            assert!(entries.iter().all(|entry| Imports::type_choice(entry) == choice));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn batch_loads_collada_and_detects_glb_meshes_without_changing_material_extraction() {
        let root = std::env::temp_dir().join(format!("aurora-batch-{}", Uuid::new_v4()));
        super::super::demo::fixtures(&root).expect("fixtures");
        let model = root.join("aurora-3d.glb");
        std::fs::write(&model, include_bytes!("../../../../assets/models/aurora-3d.glb")).expect("GLB fixture");
        let prefs = Preferences::default();
        for (path, kind) in [
            (root.join("mesh-demo.dae"), Kind::Mesh),
            (model.clone(), Kind::Mesh),
            (root.join("material-demo.gltf"), Kind::Material),
            (root.join("texture-demo.png"), Kind::Texture),
        ] {
            let entries = load(&path, Choice::Bulk, prefs.texture(), 30, &prefs, false).expect("batch file");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].source.as_ref().expect("source").kind(), kind);
            assert!(Choice::Bulk.accepts(&entries[0]));
        }
        let entries = load(&model, Choice::Material, prefs.texture(), 30, &prefs, false).expect("extract material");
        assert!(matches!(entries[0].source, Some(Source::Material { .. })));
        assert!(load(&root.join("animation-demo.bvh"), Choice::Bulk, prefs.texture(), 30, &prefs, false).is_ok());
        std::fs::remove_dir_all(root).expect("remove own fixtures");
    }

    #[test]
    #[ignore = "requires AURORA_IMPORT_TEST_DIR local asset fixtures"]
    fn local_asset_directory_loads_and_prepares_supported_files() {
        let root = PathBuf::from(std::env::var_os("AURORA_IMPORT_TEST_DIR").expect("fixture directory"));
        let prefs = Preferences {
            mesh_suffixes: ["lowest".into(), "low".into(), "medium".into(), "high".into(), "physics".into()],
            ..Default::default()
        };
        let mut counts = [0usize; 4];
        let mut errors = Vec::new();
        let mut paths = Vec::new();
        for dir in [root.clone(), root.join("meshes"), root.join("textures")] {
            if dir.is_dir() {
                paths.extend(std::fs::read_dir(dir).expect("directory").map(|e| e.expect("entry").path()));
            }
        }
        paths.sort();
        for path in paths {
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            let choice = match ext.as_str() {
                "dae" if path.file_stem().is_some_and(|s| s.to_string_lossy().ends_with("_high")) => Choice::Mesh,
                "png" | "jpg" | "jpeg" | "bmp" | "tga" | "j2c" | "j2k" | "jp2" => Choice::Texture,
                "wav" | "mp3" => Choice::Sound,
                "bvh" | "anim" => Choice::Animation,
                "gltf" | "glb" => Choice::Material,
                _ => continue,
            };
            let result = load(&path, choice, prefs.texture(), 30, &prefs, false).map_err(|e| e.to_string());
            let result = result.and_then(|entries| {
                for entry in entries {
                    let source = entry.source.as_ref().ok_or("missing source")?;
                    if let Source::Mesh(draft) = source {
                        if !draft.scene.warnings.is_empty() {
                            return Err(format!("mesh warnings: {:?}", draft.scene.warnings));
                        }
                        let prepared = mesh::prepare(draft).map_err(|e| e.to_string())?;
                        let triangles: Vec<_> = (0..4)
                            .map(|level| {
                                prepared
                                    .lods
                                    .iter()
                                    .filter_map(|m| m[level].as_ref())
                                    .map(|m| m.triangles())
                                    .sum::<usize>()
                            })
                            .collect();
                        for (level, lod) in draft.lods.iter().enumerate().take(3) {
                            if let Some(file) = &lod.file {
                                assert_eq!(triangles[level], file.models.iter().map(|m| m.triangles()).sum::<usize>());
                            }
                        }
                        mesh::request(
                            draft,
                            &prepared,
                            Uuid::new_v4(),
                            Uuid::new_v4(),
                            "Fixture",
                            "",
                            Permissions::default(),
                            prefs.texture(),
                        )
                        .map_err(|e| e.to_string())?;
                        counts[0] += 1;
                    } else {
                        let data = encode(source, entry.options, entry.sound.options)?;
                        assert!(!data.is_empty());
                        let index = match source {
                            Source::Texture(_) => 1,
                            Source::Sound(_) => 2,
                            Source::Animation { animation, bvh, .. } => {
                                if bvh.is_none() {
                                    assert!(
                                        data == read(&entry.path).expect("original bytes"),
                                        "native animation bytes were altered"
                                    );
                                }
                                let rig = crate::scene::anim::Rig::new(
                                    &aurora_assets::Skeleton::parse(crate::scene::avatar::AvatarLibrary::skeleton_xml()).expect("skeleton"),
                                );
                                let bound = Arc::new(crate::scene::anim::BoundAnim::bind(animation.as_ref().clone(), &rig));
                                assert!(bound.joints.iter().any(Option::is_some), "no recognized animation joints");
                                let mut player = super::super::animation::Player::default();
                                player.bound = Some(bound);
                                player.seek(animation.duration * 0.5);
                                player.tick(entry.id, &rig, &mut crate::scene::anim::AnimStreamer::new(PathBuf::new()), None);
                                assert!(player.pose.expect("sampled pose").iter().flatten().flatten().all(|v| v.is_finite()));
                                3
                            }
                            _ => 3,
                        };
                        counts[index] += 1;
                    }
                }
                Ok(())
            });
            if let Err(error) = result {
                // Local fixture traces intentionally omit personal names/paths.
                errors.push(format!(
                    "fixture {} ({ext}): {error}",
                    counts.iter().sum::<usize>() + errors.len() + 1
                ));
            }
        }
        println!(
            "Loaded: {} meshes, {} textures, {} sounds, {} animations/materials",
            counts[0], counts[1], counts[2], counts[3]
        );
        assert!(errors.is_empty(), "{}", errors.join("\n"));
        assert!(counts.iter().sum::<usize>() > 0, "no supported fixture files");
    }

    struct Files(PathBuf);
    impl Files {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aurora-import-files-{}", Uuid::new_v4()));
            super::super::demo::fixtures(&root).expect("fixtures");
            Self(root)
        }
        fn load(&self, name: &str, choice: Choice) -> Vec<Entry> {
            load(
                &self.0.join(name),
                choice,
                Default::default(),
                30,
                &Preferences::default(),
                choice == Choice::Local,
            )
            .expect("load")
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            // Only this test's freshly created UUID directory is removed.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn files_and_folders_dropped_together_share_one_budget() {
        let files = Files::new();
        let prefs = Preferences::default();
        let mut paths = vec![files.0.join("texture-demo.png")];
        for name in ["first", "second"] {
            let folder = files.0.join(name);
            std::fs::create_dir(&folder).expect("folder");
            std::fs::copy(files.0.join("texture-demo.png"), folder.join("inner.png")).expect("copy");
            paths.push(folder);
        }
        // room for the first image alone: the folders' images count it
        let entries = load_mixed(paths, Choice::Bulk, Default::default(), 30, &prefs, false, [true; 5], Budget::of(1));
        assert_eq!(entries.len(), 3);
        assert!(matches!(entries[0].source, Some(Source::Texture(_))));
        for entry in &entries[1..] {
            assert!(matches!(entry.source, Some(Source::Stored(..))), "{}", entry.name);
        }
    }

    #[test]
    fn files_and_folders_dropped_together_each_load() {
        let files = Files::new();
        let folder = files.0.join("dropped-folder");
        std::fs::create_dir(&folder).expect("folder");
        std::fs::copy(files.0.join("sound-demo.wav"), folder.join("inner.wav")).expect("copy");
        let prefs = Preferences::default();
        let paths = vec![files.0.join("texture-demo.png"), folder.clone(), files.0.join("notes.txt")];
        let entries = load_mixed(
            paths,
            Choice::Bulk,
            Default::default(),
            30,
            &prefs,
            false,
            [true; 5],
            Budget::default(),
        );
        assert!(matches!(entries[0].source, Some(Source::Texture(_))));
        // a file the importer cannot read shows its error in the queue
        assert!(entries[1].source.is_none());
        let inner = entries.iter().find(|e| e.path == folder.join("inner.wav")).expect("folder file");
        assert!(matches!(inner.source, Some(Source::Sound(_))));
        assert_eq!(inner.source_folders, ["dropped-folder"]);
    }

    #[test]
    fn dropped_folders_of_the_same_name_keep_their_own_roots() {
        let files = Files::new();
        let mut paths = Vec::new();
        for parent in ["a", "b"] {
            let folder = files.0.join(parent).join("Textures");
            std::fs::create_dir_all(&folder).expect("folder");
            std::fs::copy(files.0.join("texture-demo.png"), folder.join("inner.png")).expect("copy");
            paths.push(folder);
        }
        let prefs = Preferences::default();
        let mut entries = load_mixed(
            paths,
            Choice::Bulk,
            Default::default(),
            30,
            &prefs,
            false,
            [true; 5],
            Budget::default(),
        );
        unique_roots(&[], &[], &mut entries);
        let roots: Vec<_> = entries.iter().map(|entry| entry.source_folders[0].as_str()).collect();
        assert_eq!(roots, ["Textures", "Textures (2)"]);
    }

    fn root(path: &str, root: &str) -> Entry {
        let mut entry = Entry::new(PathBuf::from(path).join("inner.png"), Err("test".into()), Default::default());
        entry.source_folders = vec![root.into()];
        entry
    }

    #[test]
    fn a_folder_loaded_after_another_of_the_same_name_keeps_its_own_root() {
        let existing = [root("a/Textures", "Textures")];
        let mut loaded = [root("b/Textures", "Textures"), root("b/Textures", "Textures")];
        unique_roots(&existing, &[], &mut loaded);
        assert!(loaded.iter().all(|entry| entry.source_folders[0] == "Textures (2)"));
        // the same folder again keeps its root
        let mut again = [root("a/Textures", "Textures")];
        unique_roots(&existing, &[], &mut again);
        assert_eq!(again[0].source_folders[0], "Textures");
        // one already called so moves on
        let mut more = [root("c/Textures (2)", "Textures (2)"), root("d/Textures", "Textures")];
        unique_roots(
            &[root("a/Textures", "Textures"), root("b/Textures", "Textures (2)")],
            &[],
            &mut more,
        );
        assert_eq!(more[0].source_folders[0], "Textures (2) (2)");
        assert_eq!(more[1].source_folders[0], "Textures (3)");
    }

    #[test]
    fn long_or_accented_folder_names_stay_apart_in_the_inventory() {
        use aurora_net::inventory::operations::folder_name;
        let long = "x".repeat(70);
        let existing = [root("a/long", &long), root("a/accent", "Texturé")];
        let mut loaded = [root("b/long", &long), root("b/accent", "Texturè")];
        unique_roots(&existing, &[], &mut loaded);
        let names: Vec<_> = existing
            .iter()
            .chain(&loaded)
            .map(|entry| folder_name(&entry.source_folders[0]))
            .collect();
        assert_eq!(names[0].len(), 63);
        assert_ne!(names[0], names[2]);
        assert_ne!(names[1], names[3]);
        assert!(names[2].len() <= 63 && names[2].ends_with(" (2)"));
    }

    #[test]
    fn folders_named_in_other_scripts_keep_their_text() {
        // the inventory writes both as blanks, so they compare as one name
        let existing = [root("a/textures", "纹理")];
        let mut loaded = [root("b/models", "模型")];
        unique_roots(&existing, &[], &mut loaded);
        assert_eq!(loaded[0].source_folders[0], "模型 (2)");
    }

    #[test]
    fn a_folder_named_like_a_renamed_root_keeps_its_own() {
        let existing = [root("a/Textures", "Textures")];
        let mut loaded = [root("b/Sounds", "Sounds")];
        unique_roots(&existing, &["Sounds".into()], &mut loaded);
        assert_eq!(loaded[0].source_folders[0], "Sounds (2)");
    }

    #[test]
    fn local_picker_detects_textures_materials_collada_and_gltf_meshes_together() {
        let files = Files::new();
        assert!(matches!(
            files.load("texture-demo.png", Choice::Local)[0].source,
            Some(Source::Texture(_))
        ));
        assert!(matches!(
            files.load("material-demo.gltf", Choice::Local)[0].source,
            Some(Source::Material { .. })
        ));
        assert!(matches!(
            files.load("mesh-demo.dae", Choice::Local)[0].source,
            Some(Source::Mesh(_))
        ));
        let points: [f32; 9] = [0., 0., 0., 1., 0., 0., 0., 1., 1.];
        let bytes: Vec<_> = points.into_iter().flat_map(f32::to_le_bytes).collect();
        std::fs::write(files.0.join("mesh.bin"), &bytes).expect("buffer");
        let json = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"uri": "mesh.bin", "byteLength": bytes.len()}],
            "bufferViews": [{"buffer": 0, "byteLength": bytes.len()}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "nodes": [{"mesh": 0}], "scenes": [{"nodes": [0]}], "scene": 0
        });
        std::fs::write(files.0.join("mesh.gltf"), json.to_string()).expect("document");
        let mut entries = files.load("mesh.gltf", Choice::Local);
        localize(&mut entries, &Preferences::default());
        let Some(Source::Mesh(draft)) = &entries[0].source else {
            panic!("glTF mesh, not a material")
        };
        assert_eq!(draft.scene.models[0].triangles(), 1);
        assert!(
            entries[0]
                .watch
                .as_ref()
                .expect("watch")
                .paths
                .contains(&files.0.join("mesh.bin").canonicalize().expect("path"))
        );
    }
    #[test]
    fn local_textures_and_materials_watch_their_source_files() {
        let files = Files::new();
        let path = files.0.join("texture-demo.png");
        let mut entries = load(&path, Choice::Texture, Default::default(), 30, &Preferences::default(), true).expect("local texture");
        localize(&mut entries, &Preferences::default());

        let entry = &entries[0];
        assert!(entry.local);
        assert!(entry.local_live);
        let watch = entry.watch.as_ref().expect("local texture file watch");
        assert_eq!(watch.paths.as_slice(), std::slice::from_ref(&path));
        let before = watch.stamp.clone();

        image::save_buffer(&path, &[180u8; 16 * 16 * 4], 16, 16, image::ColorType::Rgba8).expect("change source image");
        assert_ne!(before, super::super::local::stamp(&watch.paths));

        let material_path = files.0.join("material-demo.gltf");
        let mut materials = files.load("material-demo.gltf", Choice::Local);
        localize(&mut materials, &Preferences::default());
        let entry = &materials[0];
        assert!(matches!(entry.source, Some(Source::Material { .. })));
        let watch = entry.watch.as_ref().expect("local material file watch");
        assert!(watch.paths.contains(&material_path));
        let map_path = files.0.join("texture-demo.png").canonicalize().expect("map path");
        assert!(
            watch.paths.contains(&map_path),
            "watched paths: {:?}; expected map: {map_path:?}",
            watch.paths
        );
    }
    /// LLLocalBitmap::updateSelf: an export caught half written keeps the
    /// last good texture and is retried, a change seen while a reload runs
    /// is not lost, and the same entry is updated in place.
    #[test]
    fn local_texture_reloads_retry_a_half_written_export_and_never_skip_a_change() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let path = files.0.join("texture-demo.png");
        let mut entries = load(&path, Choice::Texture, Default::default(), 30, &Preferences::default(), true).expect("local texture");
        localize(&mut entries, &Preferences::default());
        let id = entries[0].id;
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        let width = |imports: &Imports| match &imports.entries[0].source {
            Some(Source::Texture(image)) => image.width,
            _ => panic!("texture source"),
        };
        let original = width(&imports);
        let watch = |imports: &mut Imports| {
            let paths = imports.entries[0].watch.as_ref().expect("watch").paths.clone();
            imports
                .tx
                .send(Worker::Watch(id, super::super::local::stamp(&paths)))
                .expect("send");
            imports.poll(&ctx, &jobs, &world, &Default::default());
            for _ in 0..1000 {
                if !imports.entries[0].reloading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                imports.poll(&ctx, &jobs, &world, &Default::default());
            }
            assert!(!imports.entries[0].reloading, "reload finishes");
        };

        // A change noticed while a reload is running stays unseen until the
        // next check, instead of being taken as loaded.
        image::save_buffer(&path, &[90u8; 8 * 8 * 4], 8, 8, image::ColorType::Rgba8).expect("export");
        let before = imports.entries[0].watch.as_ref().expect("watch").stamp.clone();
        imports.entries[0].reloading = true;
        let paths = imports.entries[0].watch.as_ref().expect("watch").paths.clone();
        imports
            .tx
            .send(Worker::Watch(id, super::super::local::stamp(&paths)))
            .expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(imports.entries[0].watch.as_ref().expect("watch").stamp, before);
        imports.entries[0].reloading = false;
        watch(&mut imports);
        assert_eq!(width(&imports), 8, "the next check loads the export");
        assert_eq!(imports.entries.len(), 1);
        assert_eq!(imports.entries[0].id, id, "updated in place");

        // Half written: the last good texture stays, without an error, and
        // the unchanged file is tried again at each check.
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n").expect("partial export");
        for attempt in 1..=super::super::local::RELOAD_RETRIES {
            watch(&mut imports);
            assert_eq!(width(&imports), 8);
            assert!(matches!(imports.entries[0].status, Status::Ready), "attempt {attempt}");
            assert_eq!(imports.entries[0].watch.as_ref().expect("watch").failures, attempt);
        }
        // Once finished, the export loads into the same entry.
        image::save_buffer(&path, &[200u8; 4 * 4 * 4], 4, 4, image::ColorType::Rgba8).expect("export");
        watch(&mut imports);
        assert_eq!(width(&imports), 4);
        assert_eq!(imports.entries[0].watch.as_ref().expect("watch").failures, 0);
        assert_ne!(original, 4);

        // A file that stays unreadable shows its error once the retries are
        // spent, and is not reloaded again until it changes.
        std::fs::write(&path, b"broken").expect("broken export");
        for _ in 0..=super::super::local::RELOAD_RETRIES {
            watch(&mut imports);
        }
        assert!(matches!(imports.entries[0].status, Status::Error(_)));
        assert_eq!(width(&imports), 4, "the face keeps the last good texture");
        let watched = imports.entries[0].watch.as_ref().expect("watch");
        assert_eq!(
            watched.stamp,
            super::super::local::stamp(&watched.paths),
            "given up until the next change"
        );
    }
    /// A press on Reload answers at once: a broken file shows its error
    /// without the watch's quiet retries, and a good one is not loaded a
    /// second time by the next check.
    #[test]
    fn a_manual_reload_shows_a_broken_file_at_once_and_is_not_repeated_by_the_watch() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let path = files.0.join("texture-demo.png");
        let mut entries = load(&path, Choice::Texture, Default::default(), 30, &Preferences::default(), true).expect("local texture");
        localize(&mut entries, &Preferences::default());
        let id = entries[0].id;
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        let settle = |imports: &mut Imports| {
            imports.poll(&ctx, &jobs, &world, &Default::default());
            for _ in 0..1000 {
                if !imports.entries[0].reloading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                imports.poll(&ctx, &jobs, &world, &Default::default());
            }
            assert!(!imports.entries[0].reloading, "reload finishes");
        };

        // A changed export, reloaded by hand: the next check finds nothing new.
        image::save_buffer(&path, &[90u8; 8 * 8 * 4], 8, 8, image::ColorType::Rgba8).expect("export");
        assert!(imports.reload(id, &jobs, &ctx), "manual reload starts");
        settle(&mut imports);
        assert!(matches!(imports.entries[0].status, Status::Ready));
        let paths = imports.entries[0].watch.as_ref().expect("watch").paths.clone();
        imports
            .tx
            .send(Worker::Watch(id, super::super::local::stamp(&paths)))
            .expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert!(!imports.entries[0].reloading, "the watch does not load the same file again");

        // A broken file, reloaded by hand: its error shows on the first press.
        std::fs::write(&path, b"broken").expect("broken export");
        assert!(imports.reload(id, &jobs, &ctx), "manual reload starts");
        settle(&mut imports);
        assert!(matches!(imports.entries[0].status, Status::Error(_)), "the error shows at once");
        assert_eq!(imports.entries[0].watch.as_ref().expect("watch").failures, 0, "no quiet retry");
    }
    /// A mesh of the queue reloaded (Reload, or Refresh noticing a save)
    /// keeps the level and collision files chosen for it, under File and
    /// under My preset, and its settings, as a local preview does.
    #[test]
    fn a_reloaded_queued_mesh_keeps_its_chosen_level_and_collision_files() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let custom = files.0.join("custom-low.dae");
        std::fs::copy(files.0.join("mesh-demo.dae"), &custom).expect("a level file of any name");
        for preset in [false, true] {
            let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
            let id = entries[0].id;
            let Some(Source::Mesh(draft)) = &mut entries[0].source else {
                panic!("mesh")
            };
            let scene = draft.scene.clone();
            draft.lods[1].source = mesh::LodSource::File;
            draft.lods[1].path = Some(custom.clone());
            draft.lods[1].file = Some(scene.clone());
            draft.lods[0].triangles = 1;
            // kept from a smaller High file: over the limit of this one
            draft.options.scale = draft.dimensions_and_limit().1 * 2.0;
            draft.physics_file = Some(scene);
            draft.physics_path = Some(custom.clone());
            draft.options.physics_source = if preset { 8 } else { 5 };
            draft.physics_preset = preset;
            let mut imports = Imports {
                entries,
                ..Default::default()
            };
            assert!(imports.reload(id, &jobs, &ctx), "reload starts");
            imports.poll(&ctx, &jobs, &world, &Default::default());
            for _ in 0..1000 {
                if !imports.entries[0].reloading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                imports.poll(&ctx, &jobs, &world, &Default::default());
            }
            assert!(matches!(imports.entries[0].status, Status::Ready), "reloaded");
            let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
                panic!("mesh")
            };
            assert_eq!(draft.lods[1].source, mesh::LodSource::File);
            assert_eq!(draft.lods[1].path.as_ref(), Some(&custom));
            assert!(draft.lods[1].file.is_some(), "the chosen level file read again");
            assert_eq!(draft.lods[0].triangles, 1, "the settings kept");
            assert_eq!(draft.physics_path.as_ref(), Some(&custom));
            assert!(draft.physics_file.is_some(), "the collision file read again");
            assert_eq!(draft.options.physics_source, if preset { 8 } else { 5 });
            assert_eq!(draft.physics_preset, preset);
            assert!(draft.inspector.lod_avatars.contains_key(&1), "the level file's own joints");
            assert!(
                draft.options.scale <= draft.dimensions_and_limit().1,
                "a scale within the new limit"
            );
        }
    }

    /// Reset settings loads a mesh of the queue as its first load did: its
    /// chosen level file and edits dropped. Reload keeps a collision file
    /// the chosen shape does not use only if it can be read: gone, the
    /// reload still succeeds; the file the shape uses must load.
    #[test]
    fn reset_drops_a_queued_mesh_s_choices_and_reload_skips_an_unused_collision_file() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let custom = files.0.join("custom-low.dae");
        std::fs::copy(files.0.join("mesh-demo.dae"), &custom).expect("a level file of any name");
        let gone = files.0.join("gone-hull.dae");
        let wait = |imports: &mut Imports| {
            imports.poll(&ctx, &jobs, &world, &Default::default());
            for _ in 0..1000 {
                if !imports.entries[0].reloading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                imports.poll(&ctx, &jobs, &world, &Default::default());
            }
        };
        for reset in [false, true] {
            let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
            let id = entries[0].id;
            let Some(Source::Mesh(draft)) = &mut entries[0].source else {
                panic!("mesh")
            };
            let first = draft.options.clone();
            draft.lods[1].source = mesh::LodSource::File;
            draft.lods[1].path = Some(custom.clone());
            draft.lods[1].file = Some(draft.scene.clone());
            draft.options.scale = first.scale * 0.5;
            // a collision file chosen once, the shape since set to a box
            draft.physics_path = Some(gone.clone());
            draft.options.physics_source = 4;
            let mut imports = Imports {
                entries,
                ..Default::default()
            };
            let started = if reset {
                imports.reset(id, &jobs, &ctx)
            } else {
                imports.reload(id, &jobs, &ctx)
            };
            assert!(started, "it starts");
            wait(&mut imports);
            assert!(matches!(imports.entries[0].status, Status::Ready), "reloaded");
            let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
                panic!("mesh")
            };
            assert!(draft.physics_file.is_none(), "the unused file not loaded");
            if reset {
                assert_ne!(draft.lods[1].source, mesh::LodSource::File, "the chosen file dropped");
                assert_eq!(draft.options.scale, first.scale, "the first load's settings");
            } else {
                assert_eq!(draft.lods[1].source, mesh::LodSource::File, "the chosen file kept");
                assert_eq!(draft.options.scale, first.scale * 0.5, "the edits kept");
                assert_eq!(draft.options.physics_source, 4, "the shape kept");
            }
        }
        // the shape is that file: a reload that cannot read it is an error
        let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
        let id = entries[0].id;
        let Some(Source::Mesh(draft)) = &mut entries[0].source else {
            panic!("mesh")
        };
        draft.physics_path = Some(gone.clone());
        draft.options.physics_source = 5;
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        assert!(imports.reload(id, &jobs, &ctx), "it starts");
        wait(&mut imports);
        assert!(matches!(imports.entries[0].status, Status::Error(_)), "the file it uses is missing");
    }

    /// Reset settings loads a mesh of the queue with the preferences of its
    /// first load, not today's: a Low file found under the first load's
    /// endings is found again. A level file asked for before the reset and
    /// still on its way is left by the draft the reset installs; one asked
    /// after it applies.
    #[test]
    fn reset_takes_the_first_load_preferences_and_leaves_the_files_asked_before() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        std::fs::copy(files.0.join("mesh-demo.dae"), files.0.join("mesh-demo_LOD1.dae")).expect("a Low file beside it");
        let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
        let id = entries[0].id;
        let Some(Source::Mesh(draft)) = &mut entries[0].source else {
            panic!("mesh")
        };
        assert_eq!(draft.lods[1].source, mesh::LodSource::File, "found under the first endings");
        let scene = draft.scene.clone();
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        // Low's ending emptied in Preferences since: no longer looked for
        imports.load_preferences.mesh_suffixes[1] = String::new();
        // a Medium file asked for before the reset, still on its way
        let early = imports.file_requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
            draft.file_asked[mesh::Draft::file_slot(2)] = early;
        }
        assert!(imports.reset(id, &jobs, &ctx), "it starts");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        for _ in 0..1000 {
            if !imports.entries[0].reloading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            imports.poll(&ctx, &jobs, &world, &Default::default());
        }
        let medium = |imports: &Imports| match &imports.entries[0].source {
            Some(Source::Mesh(draft)) => (draft.lods[1].source, draft.lods[2].path.clone()),
            _ => panic!("mesh"),
        };
        assert_eq!(medium(&imports).0, mesh::LodSource::File, "the first load's endings");
        let other = files.0.join("mesh-demo-collision.dae");
        let reply = |request: u64| Worker::MeshFile(id, 2, request, Ok((scene.clone(), Default::default(), other.clone(), Vec::new())));
        imports.tx.send(reply(early)).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_ne!(medium(&imports).1.as_ref(), Some(&other), "asked before the reset: left");
        let late = imports.file_requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        imports.tx.send(reply(late)).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(medium(&imports).1.as_ref(), Some(&other), "asked after it: applied");
    }

    /// Reload fits a saved triangle target under a level file that shrank
    /// since, as choosing that file caps it; and a saved collision file
    /// that is gone, for a shape that does not use it, is forgotten with
    /// the file found beside the High one, so File asks for one again.
    #[test]
    fn reload_fits_saved_targets_and_forgets_the_found_collision_file_with_the_lost_one() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        std::fs::copy(files.0.join("mesh-demo-collision.dae"), files.0.join("mesh-demo_PHYS.dae")).expect("a collision file beside it");
        let medium = files.0.join("custom-medium.dae");
        std::fs::copy(files.0.join("mesh-demo.dae"), &medium).expect("a Medium file");
        let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
        let id = entries[0].id;
        let Some(Source::Mesh(draft)) = &mut entries[0].source else {
            panic!("mesh")
        };
        assert!(draft.physics_path.is_some(), "the collision file found beside it");
        draft.lods[2].source = mesh::LodSource::File;
        draft.lods[2].path = Some(medium.clone());
        draft.lods[2].file = Some(draft.scene.clone());
        draft.lods[1].source = mesh::LodSource::Legacy;
        draft.lods[1].error_mode = false;
        draft.lods[1].triangles = 100;
        // a collision file chosen once, lost since, the shape a box
        draft.physics_path = Some(files.0.join("gone-hull.dae"));
        draft.options.physics_source = 4;
        // the Medium file saved smaller meanwhile: the 12 triangles of a cube
        std::fs::copy(files.0.join("mesh-demo-collision.dae"), &medium).expect("saved smaller");
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        assert!(imports.reload(id, &jobs, &ctx), "it starts");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        for _ in 0..1000 {
            if !imports.entries[0].reloading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            imports.poll(&ctx, &jobs, &world, &Default::default());
        }
        assert!(matches!(imports.entries[0].status, Status::Ready), "reloaded");
        let Some(Source::Mesh(draft)) = &imports.entries[0].source else {
            panic!("mesh")
        };
        assert!(draft.lods[1].triangles <= 12, "under the Medium file: {}", draft.lods[1].triangles);
        assert!(draft.physics_path.is_none(), "no collision file left for File");
        assert!(draft.physics_file.is_none());
    }

    /// A stamp describes a read: a level file chosen keeps the stamp taken
    /// before its read, so a save during the read is loaded again; a file a
    /// reload reads for the first time has no stamp of its read and is
    /// loaded again, even when its save kept an older time; a file watched
    /// before keeps its stamp.
    #[test]
    fn a_file_new_to_the_watch_takes_the_stamp_of_its_read_or_none() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let high = files.0.join("mesh-demo.dae");
        let mut entries = files.load("mesh-demo.dae", Choice::Mesh);
        entries[0].local_live = true;
        entries[0].watch = Some(local::Watch::stamped(vec![high.clone()]));
        let before = entries[0].watch.as_ref().expect("watched").stamp[0].1;
        let id = entries[0].id;
        let Some(Source::Mesh(draft)) = &entries[0].source else {
            panic!("mesh")
        };
        let scene = draft.scene.clone();
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        let stamp_of = |imports: &Imports, path: &PathBuf| {
            let watch = imports.entries[0].watch.as_ref().expect("watched");
            watch.stamp.iter().find(|(watched, _)| watched == path).map(|(_, value)| *value)
        };
        // a level file saved again while it was read
        let low = files.0.join("custom-low.dae");
        std::fs::copy(&high, &low).expect("the file as read");
        let read = local::stamp(std::slice::from_ref(&low));
        std::fs::write(&low, b"saved during the read").expect("saved during the read");
        imports
            .tx
            .send(Worker::MeshFile(
                id,
                1,
                1,
                Ok((scene.clone(), Default::default(), low.clone(), read.clone())),
            ))
            .expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(stamp_of(&imports, &low), Some(read[0].1), "the stamp of its read");
        assert_ne!(read, local::stamp(std::slice::from_ref(&low)), "so the save is noticed");
        assert_eq!(stamp_of(&imports, &high), Some(before), "kept");
        // a reload whose source reads a file for the first time
        let started = std::time::SystemTime::now();
        let mut reloaded = files.load("mesh-demo.dae", Choice::Mesh).remove(0);
        let map = files.0.join("map.png");
        std::fs::copy(files.0.join("texture-demo.png"), &map).expect("a new map");
        reloaded.dependencies = vec![map.clone()];
        // as the reload's worker stamps it: the files watched then before
        // the read, the map found while reading after it (saved just now:
        // perhaps during the read)
        stamp_read(&mut reloaded, &local::stamp(std::slice::from_ref(&high)), started);
        imports.tx.send(Worker::Reloaded(id, Ok(vec![reloaded]))).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(stamp_of(&imports, &map), Some(None), "loaded again at the next check");
        assert_eq!(stamp_of(&imports, &high), Some(before), "kept");
    }
    /// A file found while reading stands for the version read only if it
    /// was saved well before the read began; one saved since may have
    /// changed during the read and has no stamp. Two reads of one file with
    /// different stamps leave it with none.
    #[test]
    fn a_file_found_while_reading_has_a_stamp_only_if_saved_before_the_read() {
        let files = Files::new();
        let old = files.0.join("old.png");
        let fresh = files.0.join("fresh.png");
        std::fs::copy(files.0.join("texture-demo.png"), &old).expect("old");
        std::fs::copy(files.0.join("texture-demo.png"), &fresh).expect("fresh");
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .and_then(|file| file.set_modified(hour_ago))
            .expect("saved an hour ago");
        let started = std::time::SystemTime::now();
        let stamps = local::stamp_since(&[old.clone(), fresh.clone()], started);
        assert!(stamps[0].1.is_some(), "saved before the read: the version read");
        assert_eq!(stamps[1].1, None, "saved just now: loaded again");
        let at = |seconds| Some((std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds), 1));
        let merged = local::merge(
            &vec![(old.clone(), at(1)), (fresh.clone(), at(2))],
            &vec![(old.clone(), at(5)), (fresh.clone(), at(2))],
        );
        assert_eq!(
            merged,
            vec![(old.clone(), None), (fresh.clone(), at(2))],
            "two versions: none; the same: kept"
        );
        let mut watch = Some(local::Watch::new(vec![old.clone()], &vec![(old.clone(), at(9))]));
        let mut read_stamp = Vec::new();
        local::Watch::add(&mut watch, &mut read_stamp, old.clone(), &vec![(old.clone(), at(1))]);
        assert_eq!(
            watch.expect("watched").stamp,
            vec![(old.clone(), None)],
            "a map read in another version than the watch's"
        );
        assert_eq!(read_stamp, vec![(old, at(1))]);
    }

    /// While Reset settings runs, a file asked before it is left, even one
    /// that comes back before it ends (it would have moved the row to its
    /// path); the files chosen since apply to the draft it installs, before
    /// or after it ends, and a collision file brings its shape, its failure
    /// included. Another shape chosen meanwhile leaves the file behind.
    #[test]
    fn files_chosen_during_a_reset_apply_to_the_draft_it_installs() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let other = files.0.join("mesh-demo-collision.dae");
        // (the collision reply comes after the reset, the shape the old
        // draft has when it ends) → (the collision path, the shape after)
        let cases = [
            ((false, Ok(()), 5), (Some(other.clone()), 5)),
            ((true, Ok(()), 5), (Some(other.clone()), 5)),
            ((true, Ok(()), 8), (Some(other.clone()), 8)),
            ((true, Err("unreadable".to_owned()), 5), (None, 5)),
            ((true, Ok(()), -1), (None, -1)),
        ];
        for ((late, outcome, shape), (collision, shape_after)) in cases {
            let entries = files.load("mesh-demo.dae", Choice::Mesh);
            let id = entries[0].id;
            let Some(Source::Mesh(draft)) = &entries[0].source else {
                panic!("mesh")
            };
            let scene = draft.scene.clone();
            let mut imports = Imports {
                entries,
                ..Default::default()
            };
            let before = imports.entries[0].path.clone();
            // files were asked before the reset: the last one is its cutoff
            imports.file_requests.store(10, std::sync::atomic::Ordering::Relaxed);
            let cutoff = imports.file_requests.load(std::sync::atomic::Ordering::Relaxed);
            imports.reset_cutoffs.insert(id, cutoff);
            imports.entries[0].resetting = true;
            imports.entries[0].reloading = true;
            // the shape chosen before the picker opened
            if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
                draft.options.physics_source = shape;
            }
            let reply = |level: usize, request: u64, outcome: &Result<(), String>| {
                Worker::MeshFile(
                    id,
                    level,
                    request,
                    outcome
                        .clone()
                        .map(|()| (scene.clone(), Default::default(), other.clone(), Vec::new())),
                )
            };
            let level = if shape == 8 { 8 } else { 4 };
            // what the picker sends once each file is chosen, before its
            // reply (`mesh_file`; My preset's is numbered on the frame)
            imports.tx.send(Worker::FileAsked(id, 2, cutoff + 1)).expect("send");
            if level == 8 {
                if let Some(Source::Mesh(draft)) = &mut imports.entries[0].source {
                    draft.file_asked[4] = cutoff + 2;
                }
            } else {
                imports.tx.send(Worker::FileAsked(id, level, cutoff + 2)).expect("send");
            }
            // a High file asked before the reset, back while it runs
            imports.tx.send(reply(3, cutoff, &Ok(()))).expect("send");
            imports.tx.send(reply(2, cutoff + 1, &Ok(()))).expect("send");
            if !late {
                imports.tx.send(reply(level, cutoff + 2, &outcome)).expect("send");
            }
            imports.poll(&ctx, &jobs, &world, &Default::default());
            let draft = |imports: &Imports| match &imports.entries[0].source {
                Some(Source::Mesh(draft)) => (draft.lods[2].path.clone(), draft.physics_path.clone(), draft.options.physics_source),
                _ => panic!("mesh"),
            };
            assert_eq!(imports.entries[0].path, before, "the High file asked before left");
            assert_ne!(draft(&imports).0.as_ref(), Some(&other), "held for the new draft");
            let reset = files.load("mesh-demo.dae", Choice::Mesh).remove(0);
            imports.tx.send(Worker::Reloaded(id, Ok(vec![reset]))).expect("send");
            imports.poll(&ctx, &jobs, &world, &Default::default());
            if late {
                imports.tx.send(reply(level, cutoff + 2, &outcome)).expect("send");
            }
            imports.poll(&ctx, &jobs, &world, &Default::default());
            let (medium, physics, shape_now) = draft(&imports);
            let case = format!("late {late}, {outcome:?}, shape {shape}");
            assert_eq!(imports.entries[0].path, before, "{case}: the reset's own file");
            assert_eq!(medium.as_ref(), Some(&other), "{case}: the Medium file chosen meanwhile");
            assert_eq!(
                (physics, shape_now),
                (collision, shape_after),
                "{case}: the collision file and its shape"
            );
            if outcome.is_err() {
                assert_eq!(imports.message, "unreadable", "{case}: its failure is reported");
            }
            assert!(!imports.entries[0].resetting && imports.after_reset.is_empty(), "{case}");
        }
    }

    /// A failed reset keeps the row's draft, and a file asked before it
    /// stays left when it comes back after the failure: the row keeps its
    /// path, as when the reply comes while the reset runs.
    #[test]
    fn a_file_asked_before_a_failed_reset_stays_left() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let entries = files.load("mesh-demo.dae", Choice::Mesh);
        let id = entries[0].id;
        let Some(Source::Mesh(draft)) = &entries[0].source else {
            panic!("mesh")
        };
        let scene = draft.scene.clone();
        let mut imports = Imports {
            entries,
            ..Default::default()
        };
        let before = imports.entries[0].path.clone();
        imports.file_requests.store(10, std::sync::atomic::Ordering::Relaxed);
        imports.reset_cutoffs.insert(id, 10);
        imports.entries[0].resetting = true;
        imports.entries[0].reloading = true;
        imports.tx.send(Worker::Reloaded(id, Err("unreadable".into()))).expect("send");
        let other = files.0.join("mesh-demo-collision.dae");
        imports
            .tx
            .send(Worker::MeshFile(id, 3, 10, Ok((scene, Default::default(), other, Vec::new()))))
            .expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert!(matches!(imports.entries[0].source, Some(Source::Mesh(_))), "the draft kept");
        assert_eq!(imports.entries[0].path, before, "the High file asked before the reset left");
    }

    /// Reset settings loads with the preferences of the row's first good
    /// load: a row whose first load failed takes those of the Reload that
    /// repaired it, and a row loaded before keeps its own.
    #[test]
    fn a_row_repaired_by_reload_keeps_the_preferences_of_that_load() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let mut imports = Imports {
            entries: files.load("mesh-demo.dae", Choice::Mesh),
            ..Default::default()
        };
        let id = imports.entries[0].id;
        let first = Arc::new(Preferences {
            mesh_model_limit: 7,
            ..Default::default()
        });
        let repaired = |limit: u32| {
            let mut reloaded = files.load("mesh-demo.dae", Choice::Mesh).remove(0);
            reloaded.loaded_with = Some(Arc::new(Preferences {
                mesh_model_limit: limit,
                ..Default::default()
            }));
            reloaded
        };
        // the first load failed: no preferences yet
        imports.entries[0].loaded_with = None;
        imports.tx.send(Worker::Reloaded(id, Ok(vec![repaired(9)]))).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        let limit = |imports: &Imports| imports.entries[0].loaded_with.as_ref().map(|prefs| prefs.mesh_model_limit);
        assert_eq!(limit(&imports), Some(9), "the repairing load's");
        imports.entries[0].loaded_with = Some(first);
        imports.tx.send(Worker::Reloaded(id, Ok(vec![repaired(11)]))).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert_eq!(limit(&imports), Some(7), "a row loaded before keeps its first load's");
    }

    /// A file read while loading has the stamp taken just before it was
    /// opened: a replacement during the read is noticed at the next check,
    /// even one with an older time, and a buffer saved just before the load
    /// is not loaded again for nothing.
    #[test]
    fn a_file_read_while_loading_has_the_stamp_taken_before_its_read() {
        let files = Files::new();
        let buffer = files.0.join("mesh.bin");
        let points: [f32; 9] = [0., 0., 0., 1., 0., 0., 0., 1., 1.];
        let bytes: Vec<_> = points.into_iter().flat_map(f32::to_le_bytes).collect();
        std::fs::write(&buffer, &bytes).expect("buffer");
        let json = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"uri": "mesh.bin", "byteLength": bytes.len()}],
            "bufferViews": [{"buffer": 0, "byteLength": bytes.len()}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "nodes": [{"mesh": 0}], "scenes": [{"nodes": [0]}], "scene": 0
        });
        std::fs::write(files.0.join("mesh.gltf"), json.to_string()).expect("document");
        let buffer = buffer.canonicalize().expect("path");
        // saved just now: the stamp after the read could not stand for it
        let entries = files.load("mesh.gltf", Choice::Mesh);
        let stamp = entries[0]
            .read_stamp
            .iter()
            .find(|(path, _)| *path == buffer)
            .map(|(_, stamp)| *stamp);
        assert_eq!(
            stamp,
            Some(local::stamp(std::slice::from_ref(&buffer))[0].1),
            "{:?}",
            entries[0].read_stamp
        );
        assert!(stamp.flatten().is_some(), "the buffer's own stamp");
        // replaced while it is read, by a file with an older time
        let (_, read) = recording(|| {
            let data = read(&buffer).expect("read");
            std::fs::write(&buffer, [0_u8; 3]).expect("replace");
            let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
            std::fs::File::options()
                .write(true)
                .open(&buffer)
                .and_then(|file| file.set_modified(old))
                .expect("time");
            data
        });
        assert_ne!(
            read,
            local::stamp(std::slice::from_ref(&buffer)),
            "the version read, not its replacement"
        );
    }

    /// A loose material of the queue: Refresh watches the files its packed
    /// maps are made from, and a reload builds again only the slots its
    /// group still fills: a map cleared or set to an asset stays so.
    #[test]
    fn a_reloaded_loose_material_keeps_the_maps_chosen_for_it() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let base = files.0.join("Chair_BaseColor.png");
        std::fs::copy(files.0.join("texture-demo.png"), &base).expect("base colour");
        let normal = files.0.join("Chair_Normal.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 255]))
            .save(&normal)
            .expect("normal");
        let roughness = files.0.join("Chair_Roughness.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([90; 3]))
            .save(&roughness)
            .expect("roughness");
        let mut entry =
            loose_material_again(&[base.clone(), normal.clone(), roughness.clone()], Default::default()).expect("loose material");
        assert!(!entry.loose_maps.is_empty(), "a loose material");
        let watched = watch_paths(&entry);
        assert!(watched.contains(&roughness), "the files its packed maps are made from");
        let asset = Uuid::from_u128(7);
        let Some(Source::Material { value, images }) = &mut entry.source else {
            panic!("material")
        };
        assert!(images[1].is_some() && images[2].is_some(), "normal and packed maps from the group");
        // the normal map cleared, the packed map set to an asset
        images[1] = None;
        maps::set(value, 1, None);
        images[2] = None;
        maps::set(value, 2, Some(asset));
        // a group file no slot uses any more is not read: gone, the reload
        // still succeeds
        std::fs::remove_file(&normal).expect("normal removed");
        let id = entry.id;
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        assert!(imports.reload(id, &jobs, &ctx), "reload starts");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        for _ in 0..1000 {
            if !imports.entries[0].reloading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            imports.poll(&ctx, &jobs, &world, &Default::default());
        }
        assert!(matches!(imports.entries[0].status, Status::Ready), "reloaded");
        let Some(Source::Material { value, images }) = &imports.entries[0].source else {
            panic!("material")
        };
        assert!(images[0].is_some(), "the base colour built again");
        assert!(
            images[1].is_none() && maps::ids(value)[1].is_none(),
            "the cleared normal map stays cleared"
        );
        assert!(images[2].is_none(), "no packed map over the asset");
        assert_eq!(maps::ids(value)[2], Some(asset), "the asset stays");
    }

    /// A glTF material of the queue keeps a map file chosen for a slot
    /// across a reload, read again as it is now, and still watched; the
    /// slots its document fills stay the document's.
    #[test]
    fn a_reloaded_gltf_material_keeps_the_map_file_chosen_for_it() {
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let files = Files::new();
        let custom = files.0.join("custom-roughness.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([90; 3]))
            .save(&custom)
            .expect("custom map");
        let mut entry = files.load("material-demo.gltf", Choice::Material).remove(0);
        assert!(entry.loose_maps.is_empty(), "a document's material");
        let Some(Source::Material { value, images }) = &mut entry.source else {
            panic!("material")
        };
        let document: Vec<bool> = images.iter().map(Option::is_some).collect();
        let slot = 2;
        images[slot] = Some(persistence_chosen(&custom));
        maps::set(value, slot, None);
        assert!(watch_paths(&entry).contains(&custom));
        // saved again since: read again as it is now
        image::RgbImage::from_pixel(16, 16, image::Rgb([40; 3]))
            .save(&custom)
            .expect("custom map saved");
        let id = entry.id;
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        assert!(imports.reload(id, &jobs, &ctx), "reload starts");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        for _ in 0..1000 {
            if !imports.entries[0].reloading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            imports.poll(&ctx, &jobs, &world, &Default::default());
        }
        assert!(matches!(imports.entries[0].status, Status::Ready), "reloaded");
        let Some(Source::Material { images, .. }) = &imports.entries[0].source else {
            panic!("material")
        };
        let image = images[slot].as_ref().expect("the chosen map kept");
        assert_eq!(
            (image.path.as_ref(), image.pixels.width),
            (Some(&custom), 16),
            "read again as saved"
        );
        for (other, there) in document.iter().enumerate().filter(|(other, _)| *other != slot) {
            assert_eq!(images[other].is_some(), *there, "slot {other}: the document's");
        }
        assert!(watch_paths(&imports.entries[0]).contains(&custom), "still watched");
    }

    /// A map file chosen for a slot, as the map picker makes it.
    fn persistence_chosen(path: &Path) -> LocalImage {
        let pixels = import_texture::decode_map(&read(path).expect("read")).expect("decode");
        let mut image = local_image(pixels, "custom".into());
        image.path = Some(path.to_owned());
        image
    }

    #[test]
    fn long_wav_sources_enable_bounded_splitting_instead_of_uploading_an_oversized_asset() {
        let files = Files::new();
        let mut wav = std::fs::read(files.0.join("sound-demo.wav")).expect("WAV fixture");
        wav.resize(import_sound::MAX_SOUND_FILE_BYTES as usize, 0);
        let length = (wav.len() - 44) as u32;
        let frames = length as usize / 4;
        wav[4..8].copy_from_slice(&(length + 36).to_le_bytes());
        wav[40..44].copy_from_slice(&length.to_le_bytes());
        std::fs::write(files.0.join("long.wav"), wav).expect("long fixture");
        let entries = files.load("long.wav", Choice::Sound);
        let entry = &entries[0];
        let Some(Source::Sound(source)) = &entry.source else {
            panic!("sound")
        };
        assert_eq!(source.mono.len(), frames);
        assert_eq!(entry.sound.options.segment, Some(30.0));
        assert_eq!(entry.sound.options.pieces(source).expect("pieces"), 7);
        assert!(entry.sound.options.importable(source, 30));
        assert!(!sound::Options::default().importable(source, 30));
        assert_eq!(
            sound::Options {
                piece: Some(6),
                ..entry.sound.options
            }
            .range(source)
            .expect("last piece"),
            180 * 44100..frames
        );
    }

    #[test]
    fn upload_mp3_uses_the_sound_editor_and_vorbis_upload_path() {
        let files = Files::new();
        // Silent MPEG-1 Layer III mono at 44.1 kHz. The 1,200 frames put
        // this file just over the 30-second Second Life upload limit.
        let mut frame = [0; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);
        std::fs::write(files.0.join("long.MP3"), frame.repeat(1200)).expect("MP3 fixture");
        for choice in [Choice::Sound, Choice::Bulk] {
            let entries = files.load("long.MP3", choice);
            let entry = &entries[0];
            let Some(Source::Sound(source)) = &entry.source else {
                panic!("sound")
            };
            assert_eq!(source.source_channels, 1);
            assert_eq!(source.source_bits, None);
            assert_eq!(entry.sound.options.segment, Some(30.0));
            assert_eq!(entry.sound.options.pieces(source).expect("pieces"), 2);
            let first = sound::Options {
                piece: Some(0),
                ..entry.sound.options
            };
            assert_eq!(first.duration(source), 30.0);
            let bytes = encode(entry.source.as_ref().unwrap(), Default::default(), first).expect("Vorbis upload");
            assert!(bytes.starts_with(b"OggS"));
        }
    }
    #[test]
    fn oversized_wav_import_reports_the_source_size_limit() {
        let files = Files::new();
        let path = files.0.join("oversized.WAV");
        File::create(&path)
            .expect("WAV fixture")
            .set_len(import_sound::MAX_SOUND_FILE_BYTES + 1)
            .expect("oversized WAV");
        let prefs = Preferences::default();
        let entries = load_paths(vec![path], Choice::Sound, prefs.texture(), 30, &prefs, false, [true; 5]);
        assert!(matches!(
            &entries[0].status,
            Status::Error(message) if message == &aurora_i18n::tr!("import-wav-file-size-limit", limit = 32)
        ));
    }
    #[test]
    fn disk_files_follow_filters_codecs_and_mesh_reload() {
        let files = Files::new();
        assert!(matches!(
            files.load("texture-demo.png", Choice::Texture)[0].source,
            Some(Source::Texture(_))
        ));
        let rgba = image::RgbaImage::from_fn(4, 4, |x, y| image::Rgba([(x * 60) as u8, (y * 50) as u8, 30, (y * 70) as u8]));
        let mut tga = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba.clone())
            .write_to(&mut tga, image::ImageFormat::Tga)
            .expect("TGA fixture");
        std::fs::write(files.0.join("texture-demo.TGA"), tga.into_inner()).expect("write TGA");
        for choice in [Choice::Texture, Choice::Bulk, Choice::Local] {
            let entry = files.load("texture-demo.TGA", choice).remove(0);
            let Some(Source::Texture(pixels)) = &entry.source else {
                panic!("TGA texture in {choice:?}")
            };
            assert_eq!((pixels.width, pixels.height, pixels.components), (4, 4, 4));
            assert_eq!(pixels.data, rgba.as_raw().as_slice());
            let bytes = encode(entry.source.as_ref().expect("texture"), entry.options, entry.sound.options).expect("encode TGA upload");
            assert_eq!(aurora_assets::decode_j2k(&bytes, 0).expect("decode TGA upload"), **pixels);
        }
        assert!(matches!(
            files.load("sound-demo.wav", Choice::Sound)[0].source,
            Some(Source::Sound(_))
        ));
        assert!(matches!(
            files.load("animation-demo.bvh", Choice::Animation)[0].source,
            Some(Source::Animation { bvh: Some(_), .. })
        ));
        let native = files.load("animation-demo.anim", Choice::Bulk).remove(0);
        assert_eq!(
            encode(native.source.as_ref().expect("animation"), native.options, native.sound.options).expect("encode"),
            read(&native.path).expect("bytes")
        );
        let Some(Source::Animation { bytes, animation, bvh }) = native.source.as_ref() else {
            panic!("native animation")
        };
        let mut edited = animation.as_ref().clone();
        edited.base_priority = 6;
        edited.looping = false;
        let edited_source = Source::Animation {
            bytes: bytes.clone(),
            animation: Arc::new(edited),
            bvh: *bvh,
        };
        let uploaded = encode(&edited_source, native.options, native.sound.options).expect("encode edited animation");
        let uploaded_animation = aurora_assets::parse_animation_upload(&uploaded).expect("parse edited upload");
        assert_eq!(uploaded_animation.base_priority, 6);
        assert!(!uploaded_animation.looping);
        let mut motion = animation.joints.clone();
        for (joint, priority) in motion
            .iter_mut()
            .zip(aurora_assets::native_joint_priorities(bytes, 6).expect("joint priorities"))
        {
            joint.priority = priority;
        }
        assert!(motion.iter().all(|joint| joint.priority == 6), "the joints follow the priority");
        assert_eq!(uploaded_animation.joints, motion, "editing upload options preserves the motion");
        assert!(
            load(
                &files.0.join("animation-demo.bvh"),
                Choice::Bulk,
                Default::default(),
                30,
                &Preferences::default(),
                false
            )
            .is_ok()
        );
        assert!(
            load(
                &files.0.join("mesh-demo.dae"),
                Choice::Bulk,
                Default::default(),
                30,
                &Preferences::default(),
                false
            )
            .is_ok()
        );
        let mut mesh = files.load("mesh-demo.dae", Choice::Mesh);
        localize(&mut mesh, &Preferences::default());
        let Some(Source::Mesh(draft)) = &mesh[0].source else {
            panic!("mesh")
        };
        assert_eq!(draft.scene.models[0].triangles(), 12);
        assert_eq!(draft.lods[3].path.as_ref(), Some(&mesh[0].path));
        assert!(!mesh[0].local_live);
        assert_eq!(mesh[0].watch.as_ref().expect("watch").paths, [mesh[0].path.clone()]);
    }
    #[test]
    fn material_dependency_changes_reload_pixels_with_stable_local_ids() {
        let files = Files::new();
        let before = files.load("material-demo.gltf", Choice::Local).remove(0);
        let watch = before.watch.as_ref().expect("watch");
        assert!(
            watch
                .paths
                .contains(&files.0.join("texture-demo.png").canonicalize().expect("path"))
        );
        let Some(Source::Material { images: original, .. }) = before.source else {
            panic!("material")
        };
        image::save_buffer(
            files.0.join("texture-demo.png"),
            &[180u8; 16 * 16 * 4],
            16,
            16,
            image::ColorType::Rgba8,
        )
        .expect("image");
        assert_ne!(watch.stamp, super::super::local::stamp(&watch.paths));
        let after = files.load("material-demo.gltf", Choice::Local).remove(0);
        let Some(Source::Material { images: updated, .. }) = after.source else {
            panic!("material")
        };
        let (a, b) = (original[0].as_ref().expect("map"), updated[0].as_ref().expect("map"));
        assert_eq!(a.key, b.key);
        assert_eq!(b.pixels.width, 16);
        assert_ne!(a.pixels.data, b.pixels.data);
        std::fs::remove_file(files.0.join("texture-demo.png")).expect("remove fixture");
        assert!(
            load(
                &files.0.join("material-demo.gltf"),
                Choice::Local,
                Default::default(),
                30,
                &Preferences::default(),
                true
            )
            .is_err()
        );
    }
    /// A texture taken beside the .dae for its missing own path: that one,
    /// back while the file is still loading and with an old date, is noticed.
    #[cfg(unix)]
    #[test]
    fn a_texture_back_during_the_load_is_noticed_whatever_its_date() {
        let files = Files::new();
        let root = files.0.canonicalize().expect("root");
        // (its folder reached through a link too)
        std::fs::create_dir(root.join("maps")).expect("folder");
        std::os::unix::fs::symlink(root.join("maps"), root.join("link")).expect("link");
        for folder in ["maps", "link"] {
            let own = root.join(folder).join("back.png");
            let beside = root.join(own.strip_prefix("/").expect("absolute"));
            std::fs::create_dir_all(beside.parent().expect("parent")).expect("folders");
            std::fs::copy(root.join("texture-demo.png"), &beside).expect("beside");
            let uri = format!("file://{}", own.display());
            let started = std::time::SystemTime::now();
            let (read, before) = recording(|| collada_image_path(&root, &uri).and_then(|path| read(&path).map(|_| path)));
            assert_eq!(read.expect("the one beside"), beside);
            std::fs::copy(&beside, &own).expect("back");
            std::fs::File::options()
                .write(true)
                .open(&own)
                .and_then(|file| file.set_modified(started - std::time::Duration::from_secs(3600)))
                .expect("saved an hour ago");
            let mut entry = files.load("mesh-demo.dae", Choice::Mesh).remove(0);
            let now = collada_image_path(&root, &uri).expect("its own");
            assert_ne!(now, beside);
            entry.dependencies = vec![now.clone()];
            stamp_read(&mut entry, &before, started);
            let watch = super::super::local::Watch::new(vec![now.clone()], &entry.read_stamp);
            assert_eq!(watch.stamp, vec![(now, None)], "loaded again at the next check");
            std::fs::remove_file(&own).expect("gone again");
        }
    }
    /// A texture deleted, the mesh refreshed meanwhile without it: it stays
    /// watched, and is noticed once back, whatever its date.
    #[test]
    fn a_missing_collada_texture_stays_watched_until_it_is_back() {
        let files = Files::new();
        let root = files.0.canonicalize().expect("root");
        let own = root.join("own.png");
        let dae = root.join("mesh.dae");
        let full = own.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
        let link = format!("file://{}{full}", if cfg!(windows) { "/" } else { "" });
        // (by a folder that is not there yet either, and by a link to it)
        let by_folder = "new/../own.png".to_owned();
        #[cfg(unix)]
        std::os::unix::fs::symlink("own.png", root.join("link.png")).expect("link");
        #[cfg(unix)]
        let by_link = Some("link.png".to_owned());
        #[cfg(not(unix))]
        let by_link = None;
        for uri in ["own.png".to_owned(), full, link, by_folder].into_iter().chain(by_link) {
            let scene = aurora_assets::import_mesh::Scene {
                source_uris: vec![uri.clone()],
                ..Default::default()
            };
            let (read, before) = recording(|| collada_image_path(&root, &uri));
            assert!(read.is_err(), "{uri}: the error is shown");
            let watch = super::super::local::Watch::new(mesh_dependencies(&dae, &scene), &before);
            assert!(watch.paths.len() > 1, "{uri}: {:?}", watch.paths);
            assert!(
                before.iter().any(|(path, stamp)| *path == own && stamp.is_none()),
                "{uri}: {before:?}"
            );
            // (the one beside the .dae, which a "file:" URI may also mean)
            #[cfg(unix)]
            if uri.starts_with("file:") {
                let beside = root.join(own.strip_prefix("/").expect("full path"));
                std::fs::create_dir_all(beside.parent().expect("folder")).expect("folders");
                std::fs::copy(root.join("texture-demo.png"), &beside).expect("beside");
                assert_ne!(watch.stamp, super::super::local::stamp(&watch.paths), "{uri}: loaded again");
                std::fs::remove_file(&beside).expect("gone again");
            }
            assert_eq!(watch.stamp, super::super::local::stamp(&watch.paths), "{uri}: nothing to load yet");
            std::fs::create_dir(root.join("new")).expect("folder");
            std::fs::copy(root.join("texture-demo.png"), &own).expect("back");
            assert_eq!(collada_image_path(&root, &uri).expect("back"), own, "{uri}");
            std::fs::File::options()
                .write(true)
                .open(&own)
                .and_then(|file| file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)))
                .expect("saved an hour ago");
            assert_ne!(watch.stamp, super::super::local::stamp(&watch.paths), "{uri}: loaded again");
            std::fs::remove_file(&own).expect("gone again");
            std::fs::remove_dir(root.join("new")).expect("gone again");
        }
    }
    /// The same on Linux and macOS, where the root's slash belongs to the path.
    #[cfg(unix)]
    #[test]
    fn collada_resolves_absolute_texture_paths() {
        let files = Files::new();
        let path = files.0.join("texture-demo.png").canonicalize().expect("path");
        // the .dae is elsewhere
        let elsewhere = files.0.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).expect("folder");
        let absolute = path.to_string_lossy().into_owned();
        for uri in [
            absolute.clone(),
            format!("file://{absolute}"),
            format!("file://localhost{absolute}"),
            format!("file://LocalHost{absolute}"),
            format!("file:{absolute}"),
        ] {
            assert_eq!(collada_image_path(&elsewhere, &uri).expect("absolute path"), path, "{uri}");
        }
        assert_eq!(
            collada_image(&files.0, "file:///texture-demo.png").expect("beside the .dae"),
            (path.clone(), Some(PathBuf::from("/texture-demo.png")))
        );
        assert!(
            collada_image_path(&files.0, "/texture-demo.png").is_err(),
            "another file than the one named"
        );
        // both are watched
        let scene = aurora_assets::import_mesh::Scene {
            source_uris: vec!["file:///texture-demo.png".into(), "/texture-demo.png".into()],
            ..Default::default()
        };
        let dae = files.0.join("mesh.dae");
        assert_eq!(
            mesh_dependencies(&dae, &scene),
            // (the second URI's own file, not there)
            [
                dae.clone(),
                path,
                PathBuf::from("/texture-demo.png"),
                PathBuf::from("/texture-demo.png")
            ]
        );
        for uri in [
            "https://example.invalid/image.png",
            "file://server/share/image.png",
            "file://localhost.example/image.png",
            "file://LOCALHOST.example/image.png",
            "file:////server/share/image.png",
            "//server/share/image.png",
            r"\\server\share\image.png",
        ] {
            assert!(collada_image_path(&files.0, uri).is_err(), "{uri}");
        }
    }
    #[cfg(windows)]
    #[test]
    fn collada_resolves_local_exporter_file_uris_and_rejects_remote_resources() {
        let files = Files::new();
        let path = files.0.join("texture-demo.png").canonicalize().expect("path");
        let without_prefix = path.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
        assert_eq!(
            collada_image_path(&files.0, &format!("file:///{without_prefix}")).expect("file URI"),
            path
        );
        for uri in [
            "https://example.invalid/image.png",
            "file://server/share/image.png",
            r"\\server\share\image.png",
        ] {
            assert!(collada_image_path(&files.0, uri).is_err());
        }
        assert!(relative_path(&files.0, &without_prefix).is_err());
        assert_eq!(decode_uri("carte%20%C3%A9t%C3%A9+1.png").expect("UTF-8"), "carte été+1.png");
    }
}
