//! Remembered local previews. The Legacy Viewer's local bitmap/material/mesh lists
//! inspire the references and live reload; retaining the library and client-only
//! object bindings across sessions is an intentional Aurora improvement.
//! Only metadata is saved in the private profile, never source pixels/geometry.

use super::*;
use std::{
    collections::BTreeMap,
    io::Read,
    path::Path,
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "local_previews.json";
const MAX_REGISTRY: u64 = 16 * 1024 * 1024;
const APPEARANCE_LIFETIME: u64 = 7 * 24 * 60 * 60;

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[derive(Clone, Serialize, Deserialize)]
enum Map {
    Source,
    File(PathBuf),
    Asset(Uuid),
    Empty,
}
#[derive(Clone, Serialize, Deserialize)]
struct Lod {
    source: mesh::LodSource,
    path: Option<PathBuf>,
    triangles: usize,
    error: f32,
    error_mode: bool,
}
#[derive(Clone, Serialize, Deserialize)]
enum Parameters {
    Texture,
    Material {
        asset: Vec<u8>,
        maps: [Map; 4],
    },
    Mesh {
        options: mesh::Options,
        lods: [Lod; 4],
        physics: Option<PathBuf>,
        /// The physics file is My preset's (`Draft::physics_preset`); absent
        /// from saves made before it was kept, where My preset's file was
        /// the only one kept under My preset.
        #[serde(default)]
        physics_preset: Option<bool>,
        view: [bool; 6],
        lod: usize,
        explode: f32,
    },
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Asset {
    id: Uuid,
    path: PathBuf,
    name: String,
    material_index: usize,
    parameters: Option<Parameters>,
    size: [u32; 2],
    #[serde(default)]
    image_size_limit: Option<ImageSizeLimit>,
    lossless: bool,
    strip_alpha: bool,
    live: bool,
    meters: bool,
    active: bool,
    model: usize,
    use_scale: bool,
    #[serde(default)]
    scene: bool,
    texture_target: usize,
    camera: [f32; 3],
    pan: [f32; 2],
    edges: bool,
    uv: bool,
    watched: Vec<PathBuf>,
    /// A material made of loose map files: those files (`Entry::loose_maps`).
    #[serde(default)]
    loose_maps: Vec<PathBuf>,
}
impl Asset {
    pub fn capture(entry: &Entry) -> Self {
        let parameters = match &entry.source {
            Some(Source::Texture(_) | Source::Stored(..)) => Some(Parameters::Texture),
            Some(Source::Material { value, images }) => Some(Parameters::Material {
                asset: value.encode_asset().unwrap_or_default(),
                maps: std::array::from_fn(|slot| match &images[slot] {
                    Some(image) if image.asset.is_some() => Map::Asset(image.asset.expect("existing asset")),
                    // a loose material's own map: built again from its group
                    Some(image) if image.from_group => Map::Source,
                    Some(image) => image.path.as_ref().map_or(Map::Source, |path| Map::File(path.clone())),
                    None => maps::ids(value)[slot].map_or(Map::Empty, Map::Asset),
                }),
            }),
            Some(Source::Mesh(draft)) => Some(Parameters::Mesh {
                options: draft.options.clone(),
                lods: std::array::from_fn(|level| {
                    let lod = &draft.lods[level];
                    Lod {
                        source: lod.source,
                        path: lod.path.clone(),
                        triangles: lod.triangles,
                        error: lod.error,
                        error_mode: lod.error_mode,
                    }
                }),
                physics: draft.physics_path.clone(),
                physics_preset: Some(draft.physics_preset),
                view: [
                    draft.preview_physics,
                    draft.show_textures,
                    draft.preview_weights,
                    draft.show_joints,
                    draft.show_overrides,
                    entry.local_use_scale,
                ],
                lod: draft.preview_lod,
                explode: draft.explode,
            }),
            _ => entry.local_saved.as_ref().and_then(|saved| saved.parameters.clone()),
        };
        let mut watched = entry
            .watch
            .as_ref()
            .map(|watch| watch.paths.clone())
            .unwrap_or_else(|| vec![entry.path.clone()]);
        if let Some(Parameters::Material { maps, .. }) = &parameters {
            watched.extend(maps.iter().filter_map(|map| match map {
                Map::File(path) => Some(path.clone()),
                _ => None,
            }));
        }
        Self {
            id: entry.id,
            path: entry.path.clone(),
            name: entry.name.clone(),
            material_index: entry.material_index,
            parameters,
            size: [entry.options.max_width, entry.options.max_height],
            image_size_limit: Some(entry.image_size_limit),
            lossless: entry.options.lossless_small,
            strip_alpha: entry.options.strip_alpha,
            live: entry.local_live,
            meters: entry.local_assume_meters,
            active: entry.local_published || entry.local_restore_active,
            model: entry.local_model,
            use_scale: entry.local_use_scale,
            scene: entry.local_scene,
            texture_target: entry.texture_target,
            camera: [entry.view.yaw, entry.view.pitch, entry.view.distance],
            pan: entry.view.pan,
            edges: entry.view.edges,
            uv: entry.view.uv,
            watched,
            loose_maps: entry.loose_maps.clone(),
        }
    }
    fn metadata(&self, entry: &mut Entry) {
        entry.id = self.id;
        entry.name = self.name.clone();
        entry.material_index = self.material_index;
        entry.image_size_limit = self.image_size_limit();
        entry.local = true;
        entry.local_live = self.live;
        entry.local_assume_meters = self.meters;
        entry.local_restore_active = self.active;
        entry.local_model = self.model;
        entry.local_use_scale = self.use_scale;
        entry.local_scene = self.scene;
        entry.texture_target = self.texture_target.min(9);
        [entry.view.yaw, entry.view.pitch, entry.view.distance] = self.camera;
        entry.view.pan = self.pan;
        entry.view.edges = self.edges;
        entry.view.uv = self.uv;
        // kept on an entry that could not be restored too, so the next save
        // keeps how to build it again once its files are back
        entry.loose_maps.clone_from(&self.loose_maps);
        let paths = entry.watch.take().map_or_else(Vec::new, |watch| watch.paths);
        // stamped from its read (`files::stamp_read` on the worker after
        // this), never from the disk here
        entry.watch = Some(local::Watch::new(
            paths.into_iter().chain(self.watched.iter().cloned()).collect(),
            &entry.read_stamp,
        ));
        entry.local_saved = Some(self.clone());
    }
    fn image_size_limit(&self) -> ImageSizeLimit {
        self.image_size_limit.unwrap_or_else(|| {
            // Older materials used a fixed maximum rather than a user choice.
            // Texture rows did remember an individual choice: preserve it.
            if matches!(self.parameters, Some(Parameters::Texture)) {
                if self.size[0].max(self.size[1]) <= 1024 {
                    ImageSizeLimit::Size1024
                } else {
                    ImageSizeLimit::Size2048
                }
            } else {
                ImageSizeLimit::Default
            }
        })
    }
    pub fn restore(&self, prefs: &Preferences) -> Result<Entry, String> {
        let started = std::time::SystemTime::now();
        let maximum = self.image_size_limit().maximum(prefs.limit_texture_size);
        let options = import_texture::Options {
            max_width: maximum,
            max_height: maximum,
            lossless_small: self.lossless,
            strip_alpha: self.strip_alpha,
            ..Default::default()
        };
        let prefs = Preferences {
            local_assume_meters: self.meters,
            ..prefs.clone()
        };
        let choice = match self.parameters {
            Some(Parameters::Texture) => Choice::Texture,
            Some(Parameters::Material { .. }) => Choice::Material,
            Some(Parameters::Mesh { .. }) => Choice::Mesh,
            None => Choice::Local,
        };
        // a loose material's slots rebuilt from its group: its own maps
        // only, a slot given another file reads that file below, never the
        // one it replaced (perhaps gone)
        let wanted = match &self.parameters {
            Some(Parameters::Material { maps, .. }) if !self.loose_maps.is_empty() => maps.each_ref().map(|map| matches!(map, Map::Source)),
            _ => [true; 4],
        };
        // a material of loose map files: its path is only the base colour
        if wanted[0] && !self.path.is_file() {
            return Err(aurora_i18n::tr!("import-local-file-missing").into());
        }
        // every file read, the chosen ones applied over the load included,
        // as it was just before its read
        let (entry, read) = files::recording(|| -> Result<Entry, String> {
            let mut entry = if self.loose_maps.is_empty() {
                let mut loaded = files::load(&self.path, choice, options, 30, &prefs, true).map_err(files::load_error)?;
                if self.material_index >= loaded.len() {
                    return Err(aurora_i18n::tr!("import-reload-material-count").into());
                }
                loaded.remove(self.material_index)
            } else {
                files::loose_material_slots(&self.loose_maps, options, wanted)?
            };
            match (&self.parameters, &mut entry.source) {
                (Some(parameters @ Parameters::Material { .. }), Some(Source::Material { .. })) => {
                    apply_material(parameters, &mut entry)?;
                }
                (Some(parameters @ Parameters::Mesh { .. }), Some(Source::Mesh(_))) => {
                    apply_mesh(parameters, &mut entry, self.meters, prefs.mesh_model_limit)?;
                }
                _ => {}
            }
            Ok(entry)
        });
        let mut entry = entry?;
        files::localize(std::slice::from_mut(&mut entry), &prefs);
        self.metadata(&mut entry);
        // every file it watches, as it was just before its read here on
        // the worker; one read elsewhere as `stamp_read` says
        files::stamp_read(&mut entry, &read, started);
        Ok(entry)
    }
    fn unavailable(&self, message: String) -> Entry {
        let mut entry = Entry::new(
            self.path.clone(),
            Err(message),
            import_texture::Options {
                max_width: self.size[0],
                max_height: self.size[1],
                lossless_small: self.lossless,
                strip_alpha: self.strip_alpha,
                ..Default::default()
            },
        );
        self.metadata(&mut entry);
        entry
    }
}

/// A mesh's chosen level and collision files, its settings and its view, put
/// over a draft just loaded from its High file: a local preview restored or
/// reloaded, a mesh of the queue reloaded. A chosen file that cannot be read
/// is an error, as the High file's would be.
fn apply_mesh(parameters: &Parameters, entry: &mut Entry, meters: bool, model_limit: u32) -> Result<(), String> {
    let (
        Parameters::Mesh {
            options,
            lods,
            physics,
            physics_preset,
            view,
            lod,
            explode,
        },
        Some(Source::Mesh(draft)),
    ) = (parameters, &mut entry.source)
    else {
        return Ok(());
    };
    draft.options = options.clone();
    // a scale kept over a High file that grew stays within its limit, as
    // the Model card keeps the row it shows
    draft.clamp_scale();
    for (level, saved) in lods.iter().enumerate() {
        let file = if level != 3 && saved.source == mesh::LodSource::File {
            let path = saved
                .path
                .as_ref()
                .ok_or_else(|| aurora_i18n::tr!("import-local-file-missing").to_owned())?;
            let (scene, _) = files::read(path)
                .and_then(|bytes| files::mesh_scene(path, &bytes, meters, None, model_limit))
                .map_err(|error| error.to_string())?;
            let scene = Arc::new(scene);
            // its own joints in the joint panel, as when the file is chosen
            draft
                .inspector
                .lod_avatars
                .insert(level, Arc::new(mesh::inspector::Avatar::new(&scene)));
            Some(scene)
        } else {
            None
        };
        draft.lods[level] = mesh::Lod {
            source: saved.source,
            path: saved.path.clone(),
            file,
            triangles: saved.triangles,
            error: saved.error,
            error_mode: saved.error_mode,
        };
    }
    // a saved target over a level file that shrank meanwhile fits under it,
    // as choosing that file caps it; targets that still fit stay
    draft.fit_lod_targets();
    if let Some(path) = physics {
        match files::read(path).and_then(|bytes| files::mesh_scene(path, &bytes, meters, None, model_limit)) {
            Ok((scene, _)) => {
                draft.physics_file = Some(Arc::new(scene));
                draft.physics_path = Some(path.clone());
                draft.physics_preset = physics_preset.unwrap_or(options.physics_source == 8);
            }
            // the shape is the file (5) or the preset's file (8): it must load
            Err(error) if matches!(options.physics_source, 5 | 8) => return Err(error.to_string()),
            // a collision file the chosen shape does not use: unreadable, it
            // is forgotten, with any file found beside the High one while
            // loading it, so that File asks for one again
            Err(error) => {
                log::info!("import: unused collision file {} not loaded: {error}", path.display());
                draft.physics_file = None;
                draft.physics_path = None;
                draft.physics_preset = false;
            }
        }
    }
    [
        draft.preview_physics,
        draft.show_textures,
        draft.preview_weights,
        draft.show_joints,
        draft.show_overrides,
        entry.local_use_scale,
    ] = *view;
    draft.preview_lod = (*lod).min(3);
    draft.explode = *explode;
    Ok(())
}

/// A material's value and its map choices put over a material just loaded:
/// a local preview restored or reloaded, a loose material of the queue
/// reloaded. A slot built from its loose group (`Map::Source`) keeps what
/// was built; a file chosen for a slot is read as chosen; an asset id or
/// an emptied slot stays as it was set.
fn apply_material(parameters: &Parameters, entry: &mut Entry) -> Result<(), String> {
    let (Parameters::Material { asset, maps }, Some(Source::Material { value, images })) = (parameters, &mut entry.source) else {
        return Ok(());
    };
    *value = aurora_assets::parse_material_asset(asset).map_err(|error| error.to_string())?;
    for (slot, map) in maps.iter().enumerate() {
        match map {
            // a loose material's own map, built again above with
            // its packing and conversion
            Map::Source => {}
            // a file chosen for the slot, even the group's own
            // file: read as chosen
            Map::File(path) => {
                images[slot] = Some(chosen_map(path)?);
                maps::set(value, slot, None);
            }
            Map::Asset(id) => {
                images[slot] = None;
                maps::set(value, slot, Some(*id));
            }
            Map::Empty => {
                images[slot] = None;
                maps::set(value, slot, None);
            }
        }
    }
    Ok(())
}

/// What a loose material of the queue keeps across a reload (Reload, or
/// Refresh noticing a save): only the slots its group still fills are built
/// again; a map cleared, replaced by a file or by an asset stays so, and a
/// group file it no longer uses is not read (`files::loose_material_slots`).
pub(super) struct LooseChoices(Parameters);
impl LooseChoices {
    pub(super) fn capture(entry: &Entry) -> Option<Self> {
        if entry.loose_maps.is_empty() || !matches!(entry.source, Some(Source::Material { .. })) {
            return None;
        }
        Asset::capture(entry).parameters.map(Self)
    }
    /// The slots built again from the group.
    pub(super) fn wanted(&self) -> [bool; 4] {
        match &self.0 {
            Parameters::Material { maps, .. } => maps.each_ref().map(|map| matches!(map, Map::Source)),
            _ => [true; 4],
        }
    }
    pub(super) fn apply(&self, entry: &mut Entry) -> Result<(), String> {
        apply_material(&self.0, entry)
    }
}

/// A map file chosen for a material slot, read again as chosen.
fn chosen_map(path: &Path) -> Result<LocalImage, String> {
    let pixels = files::read(path)
        .and_then(|bytes| import_texture::decode_map(&bytes))
        .map_err(|error| error.to_string())?;
    let mut image = files::local_image(pixels, path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    image.path = Some(path.to_owned());
    Ok(image)
}

/// What a glTF material of the queue keeps across a reload (Reload, or
/// Refresh noticing a save of one of its files): the map files chosen for
/// its slots, read again. Its document's own maps (which have no file of
/// their own here) and its values come from the document as it is now.
pub(super) struct MaterialChoices {
    material: usize,
    files: Vec<(usize, PathBuf)>,
}
impl MaterialChoices {
    pub(super) fn capture(entry: &Entry) -> Option<Self> {
        let Some(Source::Material { images, .. }) = &entry.source else {
            return None;
        };
        if !entry.loose_maps.is_empty() {
            return None;
        }
        let files: Vec<_> = images
            .iter()
            .enumerate()
            .filter_map(|(slot, image)| {
                let image = image.as_ref().filter(|image| image.asset.is_none() && !image.from_group)?;
                Some((slot, image.path.clone()?))
            })
            .collect();
        (!files.is_empty()).then_some(Self {
            material: entry.material_index,
            files,
        })
    }
    /// Over the materials the document gives again: the row's one.
    pub(super) fn apply(&self, entries: &mut [Entry]) -> Result<(), String> {
        let index = if entries.len() == 1 { 0 } else { self.material };
        let Some(Entry {
            source: Some(Source::Material { value, images }),
            ..
        }) = entries.get_mut(index)
        else {
            return Ok(());
        };
        for (slot, path) in &self.files {
            images[*slot] = Some(chosen_map(path)?);
            maps::set(value, *slot, None);
        }
        Ok(())
    }
}

/// What a mesh of the queue keeps across a reload (Reload, or Refresh
/// noticing a save): the choices a local preview keeps (`Asset`).
pub(super) struct MeshChoices(Parameters);
impl MeshChoices {
    pub(super) fn capture(entry: &Entry) -> Option<Self> {
        matches!(entry.source, Some(Source::Mesh(_)))
            .then(|| Asset::capture(entry).parameters)
            .flatten()
            .map(Self)
    }
    pub(super) fn apply(&self, entry: &mut Entry, meters: bool, prefs: &Preferences) -> Result<(), String> {
        apply_mesh(&self.0, entry, meters, prefs.mesh_model_limit)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Profile {
    meshes: Vec<(Uuid, local::Target)>,
    #[serde(default)]
    attachments: Vec<(Uuid, super::attachments::Identity)>,
    appearances: Vec<(Uuid, Option<u8>, crate::world::objects::LocalAppearance)>,
    #[serde(default)]
    appearance_expirations: Vec<(Uuid, Option<u8>, u64)>,
}
impl Profile {
    fn expire_appearances(&mut self, now: u64) {
        let mut deadlines: HashMap<_, _> = self
            .appearance_expirations
            .drain(..)
            .map(|(object, face, deadline)| ((object, face), deadline))
            .collect();
        // Old registries have no timestamps: grant one full lifetime, then
        // persist the deadline. Reconnects and source reloads never renew it.
        self.appearances
            .retain(|(object, face, _)| *deadlines.entry((*object, *face)).or_insert(now.saturating_add(APPEARANCE_LIFETIME)) > now);
        self.appearance_expirations = self
            .appearances
            .iter()
            .map(|(object, face, _)| (*object, *face, deadlines[&(*object, *face)]))
            .collect();
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Registry {
    version: u32,
    assets: Vec<Asset>,
    profiles: BTreeMap<String, Profile>,
}
struct Restored {
    registry: Registry,
    entries: Vec<Entry>,
}

#[derive(Default)]
pub struct State {
    started: bool,
    ready: bool,
    registry: Registry,
    profile: String,
    reader: Option<Receiver<Result<Restored, ()>>>,
    receipts: Option<Receiver<bool>>,
    writer: Option<Sender<Vec<u8>>>,
    worker: Option<JoinHandle<()>>,
    last: Vec<u8>,
    observed: Option<u64>,
    next: Option<Instant>,
    pub(super) appearance_expirations: HashMap<(Uuid, Option<u8>), u64>,
    pub(super) attachments: HashMap<Uuid, super::attachments::Identity>,
    pub(super) attachment_next: Option<Instant>,
    pub(super) next_expiration: u64,
}
impl Drop for State {
    fn drop(&mut self) {
        self.finish();
    }
}
impl State {
    pub fn started(&self) -> bool {
        self.started
    }
    pub fn disable(&mut self) {
        self.started = true;
    }
    fn finish(&mut self) {
        self.writer.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn read_registry(path: &Path) -> Result<Registry, ()> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Registry {
                version: 1,
                ..Default::default()
            });
        }
        Err(_) => return Err(()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_REGISTRY + 1).read_to_end(&mut bytes).map_err(|_| ())?;
    if bytes.len() as u64 > MAX_REGISTRY {
        return Err(());
    }
    let registry: Registry = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if registry.version != 1 {
        return Err(());
    }
    let mut ids = HashSet::new();
    if registry.assets.iter().any(|asset| asset.id.is_nil() || !ids.insert(asset.id)) {
        return Err(());
    }
    Ok(registry)
}
fn write_registry(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    std::fs::write(&temporary, bytes)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(temporary);
        return Err(error);
    }
    Ok(())
}
pub fn profile(agent: Uuid, grid: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(grid.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{agent}/{digest}")
}
impl Imports {
    pub fn start_local_registry(&mut self, path: PathBuf, profile: String, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        if self.persistence.started {
            return;
        }
        self.persistence.started = true;
        self.persistence.profile = profile;
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.persistence.reader = Some(rx);
        let prefs = self.load_preferences.clone();
        let wake = ctx.clone();
        let read_path = path.clone();
        jobs.execute(move || {
            let restored = read_registry(&read_path).map(|mut registry| {
                let now = unix_now();
                for profile in registry.profiles.values_mut() {
                    profile.expire_appearances(now);
                }
                let entries = registry
                    .assets
                    .iter()
                    .map(|asset| asset.restore(&prefs).unwrap_or_else(|message| asset.unavailable(message)))
                    .collect();
                Restored { registry, entries }
            });
            let _ = tx.send(restored);
            wake.request_repaint();
        });
        let (tx, rx) = crossbeam_channel::unbounded::<Vec<u8>>();
        let (receipt, receipts) = crossbeam_channel::unbounded();
        self.persistence.receipts = Some(receipts);
        let worker = std::thread::Builder::new().name("aurora-local-previews".into()).spawn(move || {
            while let Ok(mut bytes) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    bytes = newer;
                }
                let saved = write_registry(&path, &bytes).is_ok();
                let _ = receipt.send(saved);
            }
        });
        if let Ok(worker) = worker {
            self.persistence.writer = Some(tx);
            self.persistence.worker = Some(worker);
        } else {
            self.message = aurora_i18n::tr!("import-local-save-failed").into();
        }
    }
    pub fn poll_local_registry(&mut self) {
        if let Some(receipts) = &self.persistence.receipts {
            for saved in receipts.try_iter() {
                if !saved {
                    self.persistence.last.clear();
                    self.persistence.observed = None;
                    self.persistence.next = Some(Instant::now() + Duration::from_secs(3));
                    self.message = aurora_i18n::tr!("import-local-save-failed").into();
                } else if self.message == aurora_i18n::tr!("import-local-save-failed") {
                    self.message.clear();
                }
            }
        }
        let Some(result) = self.persistence.reader.as_ref().and_then(|reader| reader.try_recv().ok()) else {
            return;
        };
        self.persistence.reader = None;
        match result {
            Ok(mut restored) => {
                self.persistence.registry = restored.registry;
                if let Some(profile) = self.persistence.registry.profiles.get(&self.persistence.profile) {
                    self.local_targets.extend(profile.meshes.iter().cloned());
                    self.persistence.attachments.extend(profile.attachments.iter().cloned());
                    self.local_appearance_targets.extend(
                        profile
                            .appearances
                            .iter()
                            .map(|(object, face, appearance)| ((*object, *face), *appearance)),
                    );
                    self.persistence.appearance_expirations.extend(
                        profile
                            .appearance_expirations
                            .iter()
                            .map(|(object, face, deadline)| ((*object, *face), *deadline)),
                    );
                    self.persistence.next_expiration = 0;
                }
                restored.entries.append(&mut self.entries);
                self.entries = restored.entries;
                for entry in &mut self.entries {
                    entry.sync_image_size(self.load_preferences.limit_texture_size);
                }
                if self.active.is_none() {
                    self.active = self.entries.iter().find(|entry| self.choice.accepts(entry)).map(|entry| entry.id);
                }
                self.persistence.ready = true;
            }
            Err(()) => {
                // Preserve an unreadable/unsupported registry; never replace it
                // with an empty list merely because restoration failed.
                self.message = aurora_i18n::tr!("import-local-library-unavailable").into();
            }
        }
    }
    /// The local previews the registry keeps: those of their own, and a
    /// queue row's twin (`try_on`) only while it shows something in the
    /// world, or when it was a local preview of its own before Add to the
    /// upload (`stage`). The queue is not kept, so a shown twin comes back as a local
    /// preview of its own, still shown; one shown on nothing would come back
    /// as a stray row.
    pub(super) fn kept_local(&self, entry: &Entry) -> bool {
        entry.local
            && (entry.twin_of.is_none()
                || entry.staged
                || self.local_targets.values().any(|target| target.entry == entry.id)
                || self
                    .local_appearance_targets
                    .values()
                    .any(|appearance| appearance.contains(entry.id)))
    }

    pub fn save_local_registry(&mut self, force: bool) {
        self.save_local_registry_at(force, unix_now());
    }
    fn save_local_registry_at(&mut self, force: bool, now: u64) {
        if !self.persistence.ready || (!force && self.persistence.next.is_some_and(|next| next > Instant::now())) {
            return;
        }
        self.persistence.next = Some(Instant::now() + Duration::from_millis(500));
        self.persistence
            .appearance_expirations
            .retain(|key, _| self.local_appearance_targets.contains_key(key));
        for key in self.local_appearance_targets.keys() {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.persistence.appearance_expirations.entry(*key) {
                entry.insert(now.saturating_add(APPEARANCE_LIFETIME));
                self.persistence.next_expiration = 0;
            }
        }
        // Hash lightweight edit revisions/metadata first: an unchanged library
        // never re-encodes material assets or allocates a JSON snapshot.
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for entry in self.entries.iter().filter(|entry| self.kept_local(entry)) {
            (
                entry.id,
                &entry.path,
                &entry.name,
                entry.preview_generation,
                (
                    entry.local_live,
                    entry.local_assume_meters,
                    entry.local_published || entry.local_restore_active,
                    entry.local_model,
                    entry.local_use_scale,
                    entry.local_scene,
                    entry.texture_target,
                ),
                (
                    entry.options.max_width,
                    entry.options.max_height,
                    entry.options.strip_alpha,
                    entry.options.lossless_small,
                    entry.image_size_limit,
                ),
            )
                .hash(&mut hash);
            [
                entry.view.yaw,
                entry.view.pitch,
                entry.view.distance,
                entry.view.pan[0],
                entry.view.pan[1],
            ]
            .map(f32::to_bits)
            .hash(&mut hash);
            (entry.view.edges, entry.view.uv).hash(&mut hash);
        }
        for (object, target) in &self.local_targets {
            (object, target.entry, target.model, target.use_scale).hash(&mut hash);
        }
        for ((object, face), appearance) in &self.local_appearance_targets {
            (object, face, appearance, self.persistence.appearance_expirations[&(*object, *face)]).hash(&mut hash);
        }
        let mut attachments: Vec<_> = self
            .persistence
            .attachments
            .iter()
            .filter(|(object, _)| self.local_appearance_targets.keys().any(|(id, _)| id == *object))
            .map(|(id, identity)| (*id, identity.clone()))
            .collect();
        attachments.sort_by_key(|(id, _)| *id);
        attachments.hash(&mut hash);
        let observed = hash.finish();
        if !force && self.persistence.observed == Some(observed) {
            return;
        }
        self.persistence.observed = Some(observed);
        let assets: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| self.kept_local(entry))
            .map(Asset::capture)
            .collect();
        let ids: HashSet<_> = assets.iter().map(|asset| asset.id).collect();
        let mut meshes: Vec<_> = self
            .local_targets
            .iter()
            .map(|(object, target)| (*object, target.clone()))
            .collect();
        meshes.sort_by_key(|(object, _)| *object);
        let mut appearances: Vec<_> = self
            .local_appearance_targets
            .iter()
            .map(|((object, face), appearance)| (*object, *face, *appearance))
            .collect();
        appearances.sort_by_key(|(object, face, _)| (*object, *face));
        let appearance_expirations = appearances
            .iter()
            .map(|(object, face, _)| (*object, *face, self.persistence.appearance_expirations[&(*object, *face)]))
            .collect();
        self.persistence.registry.assets = assets;
        self.persistence.registry.profiles.insert(
            self.persistence.profile.clone(),
            Profile {
                meshes,
                attachments,
                appearances,
                appearance_expirations,
            },
        );
        for profile in self.persistence.registry.profiles.values_mut() {
            profile.meshes.retain(|(_, target)| ids.contains(&target.entry));
            profile.appearances.retain_mut(|(_, _, appearance)| {
                if let Some(remaining) = appearance.retain(|id| ids.contains(&id)) {
                    *appearance = remaining;
                    true
                } else {
                    false
                }
            });
            profile.expire_appearances(now);
        }
        if let Ok(bytes) = serde_json::to_vec(&self.persistence.registry)
            && bytes.len() as u64 <= MAX_REGISTRY
            && bytes != self.persistence.last
            && let Some(writer) = &self.persistence.writer
            && writer.send(bytes.clone()).is_ok()
        {
            self.persistence.last = bytes;
        }
    }
    pub fn flush_local_registry(&mut self) {
        self.save_local_registry(true);
        self.persistence.finish();
    }
    pub fn registry_path() -> PathBuf {
        crate::settings::config_dir().join(FILE)
    }

    /// A new application renews only this object's addressed face. Library
    /// edits, GPU publication and reconnect restoration leave deadlines alone.
    pub fn set_local_appearance_target(
        &mut self,
        object: Uuid,
        face: Option<u8>,
        appearance: Option<crate::world::objects::LocalAppearance>,
    ) {
        let key = (object, face);
        if let Some(appearance) = appearance {
            self.local_appearance_targets.insert(key, appearance);
            self.persistence
                .appearance_expirations
                .insert(key, unix_now().saturating_add(APPEARANCE_LIFETIME));
            self.persistence.next_expiration = 0;
        } else {
            self.local_appearance_targets.remove(&key);
            self.persistence.appearance_expirations.remove(&key);
        }
    }

    pub fn expire_local_appearances(&mut self, objects: &mut crate::world::objects::ObjectStore) -> HashSet<(Uuid, Option<u8>)> {
        self.expire_local_appearances_at(objects, unix_now())
    }
    pub fn sync_local_appearance_changes(
        &mut self,
        changes: impl IntoIterator<Item = (Uuid, Option<u8>, Option<crate::world::objects::LocalAppearance>)>,
    ) {
        let mut split = HashMap::new();
        for (object, face, appearance) in changes {
            // The picker splits a whole-object application into equivalent
            // face links before editing one face. Preserve the other faces'
            // original deadlines instead of treating that split as new use.
            if face.is_none()
                && appearance.is_none()
                && let Some(original) = self.local_appearance_targets.get(&(object, None))
                && let Some(deadline) = self.persistence.appearance_expirations.get(&(object, None))
            {
                split.insert(object, (*original, *deadline));
            }
            self.set_local_appearance_target(object, face, appearance);
            if let Some((original, deadline)) = split.get(&object)
                && appearance == Some(*original)
            {
                self.persistence.appearance_expirations.insert((object, face), *deadline);
            }
        }
    }
    fn expire_local_appearances_at(&mut self, objects: &mut crate::world::objects::ObjectStore, now: u64) -> HashSet<(Uuid, Option<u8>)> {
        if self.persistence.appearance_expirations.is_empty() || now < self.persistence.next_expiration {
            return HashSet::new();
        }
        let mut expired = HashSet::new();
        self.persistence.appearance_expirations.retain(|key, deadline| {
            if *deadline <= now {
                expired.insert(*key);
                false
            } else {
                true
            }
        });
        self.persistence.next_expiration = self.persistence.appearance_expirations.values().copied().min().unwrap_or(u64::MAX);
        for (id, face) in &expired {
            self.local_appearance_targets.remove(&(*id, *face));
            if let Some(index) = objects.index_of_uuid(id)
                && let Some(object) = objects.get_mut(index)
                && object.render.local_appearance.remove(face).is_some()
            {
                object.material_dirty = true;
                object.render.needs_records = true;
            }
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A physics file loaded for File, under My preset whose own file
    /// failed, is still not My preset's once the queue is restored.
    #[test]
    fn the_preset_s_own_file_is_told_apart_after_a_restore() {
        let files = Files::new();
        let mut entry = files.entry("mesh-demo.dae");
        let path = files.0.join("mesh-demo.dae");
        if let Some(Source::Mesh(draft)) = &mut entry.source {
            draft.physics_file = Some(draft.scene.clone());
            draft.physics_path = Some(path.clone());
            draft.options.physics_source = 8;
            draft.physics_preset = false;
        }
        let saved: Asset = serde_json::from_slice(&serde_json::to_vec(&Asset::capture(&entry)).expect("save")).expect("read");
        let restored = saved.restore(&Preferences::default()).expect("restored");
        let Some(Source::Mesh(draft)) = &restored.source else {
            panic!("mesh")
        };
        assert!(draft.physics_file.is_some());
        assert!(!draft.physics_preset, "File's file, not My preset's");
    }

    /// A save made before `physics_preset` was kept, under My preset with
    /// its file: the file is My preset's, so the row can still be priced.
    #[test]
    fn an_older_save_under_my_preset_keeps_its_preset_file() {
        let files = Files::new();
        let mut entry = files.entry("mesh-demo.dae");
        let path = files.0.join("mesh-demo.dae");
        if let Some(Source::Mesh(draft)) = &mut entry.source {
            draft.physics_file = Some(draft.scene.clone());
            draft.physics_path = Some(path.clone());
            draft.options.physics_source = 8;
            draft.physics_preset = true;
        }
        let mut json: serde_json::Value = serde_json::to_value(Asset::capture(&entry)).expect("save");
        fn strip(value: &mut serde_json::Value) -> bool {
            match value {
                serde_json::Value::Object(map) => map.remove("physics_preset").is_some() || map.values_mut().any(strip),
                serde_json::Value::Array(items) => items.iter_mut().any(strip),
                _ => false,
            }
        }
        assert!(strip(&mut json), "the field is saved today");
        let saved: Asset = serde_json::from_value(json).expect("read");
        let restored = saved.restore(&Preferences::default()).expect("restored");
        let Some(Source::Mesh(draft)) = &restored.source else {
            panic!("mesh")
        };
        assert!(draft.physics_file.is_some() && draft.physics_preset, "My preset's file");
    }

    /// A loose material's own map is saved as the group's; a file chosen
    /// for a slot is saved as that file, even when it is the group's file.
    #[test]
    fn a_map_chosen_by_hand_is_saved_as_chosen_even_at_the_group_s_path() {
        let path = PathBuf::from("crate/Crate_Normal.png");
        let image = |from_group: bool| {
            let mut image = files::local_image((*crate::imports::tests::image(1, 1)).clone(), "Crate".into());
            image.path = Some(path.clone());
            image.from_group = from_group;
            image
        };
        for (from_group, source) in [(true, true), (false, false)] {
            let entry = Entry::new(
                "crate/Crate_BaseColor.png".into(),
                Ok(Source::Material {
                    value: Default::default(),
                    images: Box::new([None, Some(image(from_group)), None, None]),
                }),
                Default::default(),
            );
            let Some(Parameters::Material { maps, .. }) = Asset::capture(&entry).parameters else {
                panic!("material")
            };
            assert_eq!(matches!(maps[1], Map::Source), source);
            assert_eq!(matches!(&maps[1], Map::File(p) if *p == path), !source);
        }
    }

    #[test]
    fn local_registry_keeps_more_than_512_materials() {
        let files = Files::new();
        let entry = files.entry("material-demo.gltf");
        let template = Asset::capture(&entry);
        let registry = Registry {
            version: 1,
            assets: (0..513)
                .map(|_| {
                    let mut asset = template.clone();
                    asset.id = Uuid::new_v4();
                    asset
                })
                .collect(),
            ..Default::default()
        };
        let path = files.0.join(FILE);
        write_registry(&path, &serde_json::to_vec(&registry).unwrap()).unwrap();
        let saved = read_registry(&path).expect("large local registry");
        assert_eq!(saved.assets.len(), 513);
        assert_eq!(saved.assets[512].id, registry.assets[512].id);
    }
    struct Files(PathBuf);
    impl Files {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aurora-preview-registry-{}", Uuid::new_v4()));
            demo::fixtures(&root).expect("synthetic fixtures");
            Self(root)
        }
        fn entry(&self, name: &str) -> Entry {
            let mut entries = files::load(
                &self.0.join(name),
                Choice::Local,
                Default::default(),
                30,
                &Preferences::default(),
                true,
            )
            .expect("file");
            files::localize(&mut entries, &Preferences::default());
            entries.remove(0)
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn restored(path: PathBuf, profile: &str, jobs: &crate::scene::jobs::Jobs) -> Imports {
        let mut imports = Imports::default();
        imports.start_local_registry(path, profile.into(), jobs, &egui::Context::default());
        let deadline = Instant::now() + Duration::from_secs(10);
        while imports.persistence.reader.is_some() {
            assert!(Instant::now() < deadline, "restore worker finishes");
            imports.poll_local_registry();
            std::thread::sleep(Duration::from_millis(5));
        }
        imports
    }
    #[test]
    fn legacy_appearance_bindings_get_seven_days_once_and_expire_at_the_exact_deadline() {
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "meshes": [],
            "appearances": [[Uuid::from_u128(1), null, {"Texture": Uuid::from_u128(2)}]]
        }))
        .expect("old registry without deadlines");
        profile.expire_appearances(100);
        let deadline = 100 + APPEARANCE_LIFETIME;
        assert_eq!(profile.appearance_expirations, vec![(Uuid::from_u128(1), None, deadline)]);
        let mut profile: Profile = serde_json::from_slice(&serde_json::to_vec(&profile).expect("save")).expect("restart");
        profile.expire_appearances(deadline - 1);
        assert_eq!(profile.appearances.len(), 1);
        assert_eq!(
            profile.appearance_expirations[0].2, deadline,
            "restoration never renews the lifetime"
        );
        profile.expire_appearances(deadline);
        assert!(profile.appearances.is_empty());
        assert!(profile.appearance_expirations.is_empty());
    }

    #[test]
    fn expiration_clears_loaded_and_absent_bindings_but_keeps_newer_faces_library_and_meshes() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "account", &jobs);
        let mut texture = files.entry("texture-demo.png");
        let mut material = files.entry("material-demo.gltf");
        let mesh = files.entry("mesh-demo.dae");
        texture.local_published = true;
        material.local_published = true;
        let ids = [texture.id, material.id, mesh.id];
        imports.entries = vec![texture, material, mesh];
        let mut objects = crate::world::objects::ObjectStore::default();
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let object = update.full_id;
        let absent = Uuid::from_u128(999);
        let index = objects.upsert(0, update);
        let mut parked_update = crate::demo::action_avatar(false);
        parked_update.full_id = absent;
        parked_update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        objects.upsert(1, parked_update);
        imports.target_local(ids[0], object, &[], false);
        imports.target_local(ids[1], object, &[1], false);
        imports.target_local(ids[1], absent, &[3], false);
        imports.target_local(ids[2], object, &[], true);
        imports.apply_appearance_targets(&mut objects);
        let mut parked = objects.park_region(1, &[]);
        assert_eq!(parked.len(), 1);
        let before = objects.get(index).expect("object").te.clone();
        let now = unix_now();
        imports.persistence.appearance_expirations.insert((object, None), now);
        imports.persistence.appearance_expirations.insert((absent, Some(3)), now);
        assert!(imports.expire_local_appearances_at(&mut objects, now - 1).is_empty());
        assert_eq!(
            imports.expire_local_appearances_at(&mut objects, now),
            HashSet::from([(object, None), (absent, Some(3))])
        );
        assert_eq!(imports.local_appearance_targets.len(), 1);
        let remaining = objects.get(index).expect("object");
        assert_eq!(remaining.local_appearance(0), None);
        assert_eq!(
            remaining.local_appearance(1),
            Some(crate::world::objects::LocalAppearance::Material(ids[1]))
        );
        assert!(remaining.material_dirty && remaining.render.needs_records);
        assert!(Arc::ptr_eq(
            remaining.te.as_ref().expect("server faces"),
            before.as_ref().expect("server faces")
        ));
        assert_eq!(imports.local_targets[&object].entry, ids[2]);
        let restored_index = objects.restore(parked.remove(0)).expect("returning object");
        imports.apply_appearance_targets(&mut objects);
        assert!(
            objects
                .get(restored_index)
                .expect("returning object")
                .render
                .local_appearance
                .is_empty()
        );
        imports.flush_local_registry();
        let restarted = restored(path, "account", &jobs);
        assert_eq!(restarted.local_appearance_targets.len(), 1);
        assert_eq!(restarted.entries.len(), 3);
        assert_eq!(restarted.local_targets[&object].entry, ids[2]);
        assert!(files.0.join("texture-demo.png").is_file());
        assert!(files.0.join("material-demo.gltf").is_file());
    }

    #[test]
    fn splitting_a_whole_object_binding_keeps_unedited_faces_original_deadlines() {
        use crate::world::objects::LocalAppearance;
        let mut imports = Imports::default();
        let object = Uuid::from_u128(101);
        let original = LocalAppearance::Texture(Uuid::from_u128(102));
        let replacement = LocalAppearance::Material(Uuid::from_u128(103));
        imports.set_local_appearance_target(object, None, Some(original));
        imports.persistence.appearance_expirations.insert((object, None), 1000);
        imports.sync_local_appearance_changes([
            (object, None, None),
            (object, Some(0), Some(original)),
            (object, Some(1), Some(original)),
            (object, Some(1), Some(replacement)),
        ]);
        assert!(!imports.persistence.appearance_expirations.contains_key(&(object, None)));
        assert_eq!(imports.persistence.appearance_expirations[&(object, Some(0))], 1000);
        assert!(imports.persistence.appearance_expirations[&(object, Some(1))] >= unix_now() + APPEARANCE_LIFETIME - 1);
        assert_eq!(imports.local_appearance_targets[&(object, Some(1))], replacement);
    }

    #[test]
    fn saved_deadlines_survive_reconnect_and_library_edits_and_expired_profiles_are_pruned() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "account", &jobs);
        let texture = files.entry("texture-demo.png");
        let id = texture.id;
        imports.entries.push(texture);
        let object = Uuid::from_u128(100);
        imports.target_local(id, object, &[1, 2], false);
        let deadline = unix_now() + 100;
        imports.persistence.appearance_expirations.insert((object, Some(1)), deadline);
        imports.flush_local_registry();
        let mut restarted = restored(path.clone(), "account", &jobs);
        assert_eq!(restarted.persistence.appearance_expirations[&(object, Some(1))], deadline);
        restarted.entries[0].name = "Edited library row".into();
        restarted.save_local_registry_at(true, deadline - 1);
        assert_eq!(
            restarted.persistence.registry.profiles["account"].appearance_expirations[0].2,
            deadline
        );
        restarted.target_local(id, object, &[2], false);
        assert_eq!(restarted.persistence.appearance_expirations[&(object, Some(1))], deadline);
        assert!(restarted.persistence.appearance_expirations[&(object, Some(2))] > deadline);
        restarted
            .persistence
            .registry
            .profiles
            .insert("other".into(), restarted.persistence.registry.profiles["account"].clone());
        restarted.save_local_registry_at(true, deadline);
        assert_eq!(restarted.persistence.registry.profiles["account"].appearances.len(), 1);
        assert_eq!(restarted.persistence.registry.profiles["other"].appearances.len(), 1);
        restarted.persistence.finish();
        // Simulate another deadline passing while the viewer is closed.
        let mut saved = read_registry(&path).expect("saved registry");
        let profile = saved.profiles.get_mut("account").expect("account");
        profile
            .appearances
            .push((object, Some(3), crate::world::objects::LocalAppearance::Texture(id)));
        profile.appearance_expirations.push((object, Some(3), unix_now() - 1));
        write_registry(&path, &serde_json::to_vec(&saved).expect("registry bytes")).expect("synthetic expired registry");
        let restarted = restored(path, "account", &jobs);
        assert!(!restarted.local_appearance_targets.contains_key(&(object, Some(1))));
        assert!(restarted.local_appearance_targets.contains_key(&(object, Some(2))));
        assert!(
            !restarted.local_appearance_targets.contains_key(&(object, Some(3))),
            "expired before restoration"
        );
        assert_eq!(restarted.entries[0].name, "Edited library row");
    }

    #[test]
    fn global_appearance_removal_survives_restart_and_keeps_library_meshes_and_other_profiles() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "first", &jobs);
        let mut texture = files.entry("texture-demo.png");
        let mut material = files.entry("material-demo.gltf");
        let mesh = files.entry("mesh-demo.dae");
        texture.local_published = true;
        material.local_published = true;
        let ids = [texture.id, material.id, mesh.id];
        imports.entries = vec![texture, material, mesh];
        let mut objects = crate::world::objects::ObjectStore::default();
        let mut update = crate::demo::action_avatar(false);
        update.pcode = aurora_prim::params::LL_PCODE_VOLUME;
        let object = update.full_id;
        let index = objects.upsert(0, update);
        imports.target_local(ids[0], object, &[], false);
        imports.target_local(ids[1], Uuid::from_u128(555), &[3], false);
        imports.target_local(ids[2], object, &[], true);
        imports.apply_appearance_targets(&mut objects);
        assert_eq!(imports.appearance_status(&objects).remembered_objects, 2);
        imports.flush_local_registry();

        let mut other = restored(path.clone(), "second", &jobs);
        other.target_local(ids[0], object, &[1], false);
        other.flush_local_registry();
        let mut imports = restored(path.clone(), "first", &jobs);
        imports.clear_all_appearance_targets(&mut objects);
        assert!(objects.get(index).expect("object").render.local_appearance.is_empty());
        assert_eq!(imports.entries.len(), 3);
        assert_eq!(imports.local_targets[&object].entry, ids[2]);
        imports.flush_local_registry();
        let restarted = restored(path.clone(), "first", &jobs);
        assert!(restarted.local_appearance_targets.is_empty());
        assert_eq!(restarted.entries.len(), 3);
        assert_eq!(restarted.local_targets[&object].entry, ids[2]);
        let other = restored(path, "second", &jobs);
        assert_eq!(other.local_appearance_targets.len(), 1);
        assert!(files.0.join("texture-demo.png").is_file());
        assert!(files.0.join("material-demo.gltf").is_file());
    }

    /// A restore stamps every file it reads just before reading it, the
    /// map file chosen for a slot and applied over the load included: one
    /// saved just before the restore is the version read, and the next
    /// watch check reloads once it is replaced, even by a file with an
    /// older time.
    #[test]
    fn a_restore_stamps_the_chosen_files_it_reads_before_reading_them() {
        // A fast reload can already have finished when poll returns.
        // Complete it here and check the content instead of a transient flag.
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let files = Files::new();
        let mut entry = files.entry("material-demo.gltf");
        let custom = files.0.join("custom-roughness.png");
        image::RgbImage::from_pixel(8, 8, image::Rgb([90; 3]))
            .save(&custom)
            .expect("custom map");
        let Some(Source::Material { value, images }) = &mut entry.source else {
            panic!("material")
        };
        let pixels = import_texture::decode_map(&files::read(&custom).expect("read")).expect("decode");
        let mut image = files::local_image(pixels, "custom".into());
        image.path = Some(custom.clone());
        images[2] = Some(image);
        maps::set(value, 2, None);
        // saved just now: a stamp after the read could not stand for it
        let restored = Asset::capture(&entry).restore(&Preferences::default()).expect("restored");
        let stamp = restored
            .read_stamp
            .iter()
            .find(|(path, _)| *path == custom)
            .map(|(_, stamp)| *stamp);
        let now = local::stamp(std::slice::from_ref(&custom))[0].1;
        assert!(now.is_some());
        assert_eq!(stamp, Some(now), "the chosen map's own stamp: {:?}", restored.read_stamp);
        assert_eq!(
            restored
                .watch
                .as_ref()
                .map(|watch| watch.stamp.iter().any(|(path, kept)| *path == custom && *kept == now)),
            Some(true)
        );
        // the next watch checks, through the watch answer's own handler:
        // nothing changed, nothing reloads; the map replaced by a file with
        // an older time, it reloads
        let ctx = egui::Context::default();
        let (jobs, _results) = crate::scene::jobs::Jobs::new();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = restored.id;
        let paths = restored.watch.as_ref().expect("watched").paths.clone();
        let mut imports = Imports {
            entries: vec![restored],
            ..Default::default()
        };
        imports.entries[0].local_live = true;
        let generation = imports.entries[0].preview_generation;
        imports.tx.send(Worker::Watch(id, local::stamp(&paths))).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        assert!(!imports.entries[0].reloading, "nothing changed");
        assert_eq!(imports.entries[0].preview_generation, generation);
        image::RgbImage::from_pixel(4, 4, image::Rgb([10; 3]))
            .save(&custom)
            .expect("replaced");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&custom)
            .and_then(|file| file.set_modified(old))
            .expect("time");
        imports.tx.send(Worker::Watch(id, local::stamp(&paths))).expect("send");
        imports.poll(&ctx, &jobs, &world, &Default::default());
        let entry = &imports.entries[0];
        assert!(!entry.reloading);
        let Some(Source::Material { images, .. }) = &entry.source else {
            panic!("expected the reloaded material")
        };
        let pixels = &images[2].as_ref().expect("reloaded roughness").pixels;
        assert_eq!((pixels.width, pixels.height), (4, 4), "the replacement, older in time, reloads");
        let replacement = local::stamp(std::slice::from_ref(&custom));
        assert!(entry.watch.as_ref().expect("watched").stamp.contains(&replacement[0]));
    }

    #[test]
    fn saved_material_local_maps_resolve_to_the_same_files_after_restart() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let account = profile(Uuid::from_u128(10), "grid-one");
        let mut imports = restored(path.clone(), &account, &jobs);
        for slot in 0..4 {
            let name = format!("saved-map-{slot}.png");
            image::save_buffer(files.0.join(&name), &[20 + slot as u8, 40, 80, 255], 1, 1, image::ColorType::Rgba8).expect("map file");
            let mut entry = files.entry(&name);
            entry.local_published = true;
            imports.entries.push(entry);
        }
        let ids: Vec<_> = imports.entries.iter().map(|entry| entry.id).collect();
        let material = PbrMaterial {
            base_color_texture: Some(ids[0]),
            normal_texture: Some(ids[1]),
            metallic_roughness_texture: Some(ids[2]),
            emissive_texture: Some(ids[3]),
            ..Default::default()
        };
        let saved = material.encode_asset().expect("saved inventory material");
        imports.flush_local_registry();
        drop(imports);
        let restarted = restored(path, &account, &jobs);
        let saved = aurora_assets::parse_material_asset(&saved).expect("reopened material");
        for (slot, id) in maps::ids(&saved).into_iter().enumerate() {
            let entry = restarted
                .entries
                .iter()
                .find(|entry| Some(entry.id) == id)
                .expect("restored local ID");
            let Some(Source::Texture(pixels)) = &entry.source else {
                panic!("restored texture")
            };
            assert_eq!(pixels.data[0], 20 + slot as u8);
            assert!(entry.local_restore_active, "publish the same local ID after login");
        }
        image::save_buffer(files.0.join("saved-map-0.png"), &[200, 40, 80, 255], 1, 1, image::ColorType::Rgba8).expect("edit map");
        let reloaded = Asset::capture(&restarted.entries[0])
            .restore(&Preferences::default())
            .expect("reload file");
        assert_eq!(Some(reloaded.id), saved.base_color_texture);
        let Some(Source::Texture(pixels)) = reloaded.source else {
            panic!("reloaded texture")
        };
        assert_eq!(pixels.data[0], 200, "file edits keep the material's texture ID");
    }

    #[test]
    fn saved_image_overrides_survive_restoration_and_defaults_follow_current_preferences() {
        let files = Files::new();
        for path in ["texture-demo.png", "material-demo.gltf"] {
            for choice in [ImageSizeLimit::Default, ImageSizeLimit::Size1024, ImageSizeLimit::Size2048] {
                let mut entry = files.entry(path);
                entry.image_size_limit = choice;
                entry.sync_image_size(false);
                let bytes = serde_json::to_vec(&Asset::capture(&entry)).expect("save image override");
                let saved: Asset = serde_json::from_slice(&bytes).expect("read image override");
                for shared in [true, false] {
                    let prefs = Preferences {
                        limit_texture_size: shared,
                        ..Default::default()
                    };
                    let restored = saved.restore(&prefs).expect("restore original file");
                    let maximum = choice.maximum(shared);
                    assert_eq!(restored.image_size_limit, choice);
                    assert_eq!((restored.options.max_width, restored.options.max_height), (maximum, maximum));
                    assert_eq!(restored.id, entry.id);
                    let unavailable = saved.unavailable("Temporarily missing".into());
                    assert_eq!(unavailable.image_size_limit, choice, "a missing source retains its future override");
                }
            }
        }
    }

    #[test]
    fn legacy_saved_textures_keep_their_choice_and_materials_take_the_shared_limit() {
        let files = Files::new();
        for path in ["texture-demo.png", "material-demo.gltf"] {
            for old_size in [1024, 2048] {
                let entry = files.entry(path);
                let mut json = serde_json::to_value(Asset::capture(&entry)).expect("old saved entry");
                json.as_object_mut().expect("object").remove("image_size_limit");
                json["size"] = serde_json::json!([old_size, old_size]);
                let saved: Asset = serde_json::from_value(json).expect("read old format");
                for shared in [true, false] {
                    let prefs = Preferences {
                        limit_texture_size: shared,
                        ..Default::default()
                    };
                    let restored = saved.restore(&prefs).expect("restore old entry");
                    let expected = if path.ends_with(".png") {
                        if old_size == 1024 {
                            ImageSizeLimit::Size1024
                        } else {
                            ImageSizeLimit::Size2048
                        }
                    } else {
                        ImageSizeLimit::Default
                    };
                    assert_eq!(restored.image_size_limit, expected);
                    assert_eq!(restored.options.max_width, expected.maximum(shared));
                }
            }
        }
    }

    #[test]
    fn restart_preserves_all_types_settings_and_bindings_and_removal_never_deletes_sources() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let account = profile(Uuid::from_u128(10), "grid-one");
        let other_grid = profile(Uuid::from_u128(10), "grid-two");
        let mut imports = restored(path.clone(), &account, &jobs);
        let mut texture = files.entry("texture-demo.png");
        texture.name = "Remembered image".into();
        texture.image_size_limit = ImageSizeLimit::Size1024;
        texture.sync_image_size(false);
        texture.options.strip_alpha = false;
        texture.local_live = false;
        texture.local_published = true;
        texture.view.yaw = 0.7;
        texture.texture_target = 7;
        let mut material = files.entry("material-demo.gltf");
        let Some(Source::Material { value, images }) = &mut material.source else {
            panic!("material")
        };
        value.base_color_factor = [0.1, 0.2, 0.3, 1.0];
        value.roughness_factor = 0.8;
        let custom = files.0.join("custom.png");
        image::save_buffer(&custom, &[90; 4 * 4 * 4], 4, 4, image::ColorType::Rgba8).expect("custom map");
        let mut map = files::local_image(
            import_texture::decode_map(&files::read(&custom).expect("bytes")).expect("image"),
            "custom".into(),
        );
        map.path = Some(custom.clone());
        images[0] = Some(map);
        material.local_published = true;
        material.image_size_limit = ImageSizeLimit::Size1024;
        material.sync_image_size(false);
        let mut mesh = files.entry("mesh-demo.dae");
        mesh.local_published = true;
        mesh.local_use_scale = true;
        let Some(Source::Mesh(draft)) = &mut mesh.source else {
            panic!("mesh")
        };
        draft.options.scale = 0.75;
        draft.lods[1].error = 0.037;
        draft.lods[1].error_mode = true;
        draft.preview_lod = 1;
        let ids = [texture.id, material.id, mesh.id];
        imports.entries = vec![texture, material, mesh];
        let object = Uuid::from_u128(100);
        imports.target_local(ids[0], object, &[], false);
        imports.target_local(ids[1], object, &[1], false);
        imports.target_local(ids[2], object, &[], true);
        assert!(imports.persistence.ready, "registry ready");
        assert!(imports.persistence.writer.is_some(), "writer started: {}", imports.message);
        imports.flush_local_registry();
        serde_json::to_vec(&imports.persistence.registry).expect("registry serializes");
        assert!(!imports.persistence.last.is_empty(), "save queued");
        assert!(
            std::fs::metadata(&path).expect("registry").len() < 16_384,
            "metadata, not image/mesh bytes"
        );
        let mut restarted = restored(path.clone(), &account, &jobs);
        assert_eq!(restarted.entries.iter().map(|entry| entry.id).collect::<Vec<_>>(), ids);
        assert!(
            restarted
                .entries
                .iter()
                .all(|entry| entry.local_restore_active && !entry.local_published)
        );
        assert_eq!(restarted.entries[0].name, "Remembered image");
        assert_eq!(restarted.entries[0].options.max_width, 1024);
        assert_eq!(restarted.entries[0].image_size_limit, ImageSizeLimit::Size1024);
        assert!(!restarted.entries[0].options.strip_alpha && !restarted.entries[0].local_live);
        assert_eq!(restarted.entries[0].view.yaw, 0.7);
        assert_eq!(restarted.entries[0].texture_target, 7);
        let Some(Source::Material { value, images }) = &restarted.entries[1].source else {
            panic!("restored material")
        };
        assert_eq!(value.base_color_factor, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(value.roughness_factor, 0.8);
        assert_eq!(images[0].as_ref().expect("custom map").path.as_ref(), Some(&custom));
        assert!(restarted.entries[1].watch.as_ref().expect("watch").paths.contains(&custom));
        assert_eq!(
            (restarted.entries[1].options.max_width, restarted.entries[1].options.max_height),
            (1024, 1024),
            "a saved material's explicit 1K choice survives a restart"
        );
        assert_eq!(restarted.entries[1].image_size_limit, ImageSizeLimit::Size1024);
        let Some(Source::Mesh(draft)) = &restarted.entries[2].source else {
            panic!("restored mesh")
        };
        assert_eq!(draft.options.scale, 0.75);
        assert_eq!(draft.lods[1].error, 0.037);
        assert!(draft.lods[1].error_mode);
        assert_eq!(draft.preview_lod, 1);
        assert!(restarted.entries[2].local_scene, "remember the complete-file choice");
        assert!(restarted.local_targets[&object].scene, "restore the complete-file binding");
        assert_eq!(restarted.local_targets[&object].entry, ids[2]);
        assert_eq!(restarted.local_appearance_targets[&(object, Some(1))].entry(), ids[1]);
        let other = restored(path.clone(), &other_grid, &jobs);
        assert_eq!(other.entries.len(), 3, "library shared across accounts/grids");
        assert!(
            other.local_targets.is_empty() && other.local_appearance_targets.is_empty(),
            "bindings isolated by grid"
        );
        // Deleting a library row removes saved bindings in every profile.
        restarted.entries.retain(|entry| entry.id != ids[2]);
        restarted.flush_local_registry();
        let restarted = restored(path.clone(), &account, &jobs);
        assert_eq!(restarted.entries.len(), 2);
        assert!(restarted.local_targets.is_empty());
        assert!(files.0.join("mesh-demo.dae").is_file(), "original source is untouched");
    }
    #[test]
    fn missing_sources_remain_saved_and_can_recover_with_their_original_id_and_settings() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "account", &jobs);
        let mut entry = files.entry("mesh-demo.dae");
        entry.local_published = true;
        let Some(Source::Mesh(draft)) = &mut entry.source else {
            panic!("mesh")
        };
        draft.options.scale = 0.4;
        let id = entry.id;
        imports.entries.push(entry);
        imports.flush_local_registry();
        std::fs::remove_file(files.0.join("mesh-demo.dae")).expect("remove test fixture");
        let mut missing = restored(path.clone(), "account", &jobs);
        assert_eq!(missing.entries.len(), 1);
        assert!(matches!(missing.entries[0].status, Status::Error(_)));
        assert!(missing.entries[0].source.is_none());
        missing.flush_local_registry();
        assert_eq!(read_registry(&path).expect("saved missing row").assets.len(), 1);
        std::fs::write(files.0.join("mesh-demo.dae"), demo::DAE).expect("source returns");
        let recovered = restored(path, "account", &jobs);
        assert_eq!(recovered.entries[0].id, id);
        assert!(recovered.entries[0].local_restore_active);
        let Some(Source::Mesh(draft)) = &recovered.entries[0].source else {
            panic!("mesh recovered")
        };
        assert_eq!(draft.options.scale, 0.4);
    }
    #[test]
    fn unreadable_registry_is_never_overwritten_and_profile_keys_contain_no_grid_url() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let original = b"{unsupported format";
        std::fs::write(&path, original).expect("registry");
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "account", &jobs);
        imports.entries.push(files.entry("texture-demo.png"));
        imports.flush_local_registry();
        assert_eq!(std::fs::read(path).expect("original registry"), original);
        let key = profile(Uuid::from_u128(10), "https://grid.example/login");
        assert!(!key.contains("https") && !key.contains("grid.example"));
        assert_ne!(key, profile(Uuid::from_u128(11), "https://grid.example/login"));
    }

    #[test]
    fn creator_attachment_bindings_survive_restart_and_new_object_ids() {
        let files = Files::new();
        let path = files.0.join(FILE);
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut imports = restored(path.clone(), "account", &jobs);
        let entry = files.entry("texture-demo.png");
        let texture = entry.id;
        imports.entries.push(entry);
        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        for event in crate::demo::events().into_iter().chain(crate::demo::worn::events()) {
            world.apply(event);
        }
        let root = world.worn_attachment(&crate::demo::worn::item_id()).unwrap();
        let family = crate::build::family(&world, root);
        let ids: Vec<_> = family.iter().map(|i| world.objects.get(*i).unwrap().full_id).collect();
        for id in &ids {
            imports.target_local(texture, *id, &[0], false);
        }
        imports.sync_attachment_targets(&world);
        let deadlines = imports.persistence.appearance_expirations.clone();
        assert_eq!(imports.persistence.attachments.len(), 2);
        imports.flush_local_registry();
        let mut restarted = restored(path, "account", &jobs);
        restarted.entries[0].local_published = true;
        for i in family {
            world.objects.remove_idx(i);
        }
        let aurora_net::NetEvent::ObjectUpdates { handle, mut objects } = crate::demo::worn::events().remove(0) else {
            panic!("objects")
        };
        let new_root = objects[0].local_id + 100;
        for (n, object) in objects.iter_mut().enumerate() {
            object.local_id += 100;
            object.full_id = Uuid::from_u128(0xabcdef00 + n as u128);
            if n != 0 {
                object.parent_id = new_root;
            }
        }
        let new_ids: Vec<_> = objects.iter().map(|o| o.full_id).collect();
        objects.reverse(); // Network arrival order must not determine the part.
        world.apply(aurora_net::NetEvent::ObjectUpdates { handle, objects });
        restarted.sync_attachment_targets(&world);
        restarted.apply_appearance_targets(&mut world.objects);
        for (old, new) in ids.iter().zip(&new_ids) {
            assert!(!restarted.local_appearance_targets.contains_key(&(*old, Some(0))));
            assert_eq!(
                restarted.local_appearance_targets[&(*new, Some(0))],
                crate::world::objects::LocalAppearance::Texture(texture)
            );
            assert_eq!(
                restarted.persistence.appearance_expirations[&(*new, Some(0))],
                deadlines[&(*old, Some(0))]
            );
            let object = world.objects.get(world.objects.index_of_uuid(new).unwrap()).unwrap();
            assert_eq!(
                object.local_texture(0, crate::world::objects::LocalTextureSlot::Diffuse),
                Some(texture)
            );
            assert_ne!(object.te.as_ref().unwrap().face(0).texture, texture);
        }
    }

    #[test]
    fn creator_local_file_retries_after_transient_failure_without_timestamp_change() {
        let files = Files::new();
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let ctx = egui::Context::default();
        let world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut entry = files.entry("texture-demo.png");
        let id = entry.id;
        let stamp = entry.watch.as_ref().unwrap().stamp.clone();
        entry.source = None;
        entry.status = Status::Error("Temporary file access failure".into());
        let mut imports = Imports {
            entries: vec![entry],
            ..Default::default()
        };
        imports.tx.send(Worker::Watch(id, stamp)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while imports.entries[0].source.is_none() && Instant::now() < deadline {
            imports.poll(&ctx, &jobs, &world, &Default::default());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(imports.entries[0].source, Some(Source::Texture(_))));
        assert_eq!(imports.entries[0].id, id);
        assert!(imports.entries[0].local);
    }

    /// A saved loose material whose maps are missing comes back unavailable
    /// with its list of maps, so the next save keeps it and it can be built
    /// again once the files are back.
    #[test]
    fn a_loose_material_that_cannot_be_restored_keeps_its_maps() {
        let maps = vec![PathBuf::from("gone/Crate_BaseColor.png"), PathBuf::from("gone/Crate_Normal.png")];
        let mut entry = Entry::new(maps[0].clone(), Err("missing".into()), Default::default());
        entry.local = true;
        entry.loose_maps = maps.clone();
        let saved = Asset::capture(&entry);
        assert!(saved.restore(&Preferences::default()).is_err());
        let unavailable = saved.unavailable("missing".into());
        assert_eq!(unavailable.loose_maps, maps);
        assert_eq!(Asset::capture(&unavailable).loose_maps, maps, "the next save keeps them");
    }
}
