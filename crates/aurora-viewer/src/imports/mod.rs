// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbvhpreview.cpp, newview/llfloaterimagepreview.cpp,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   newview/lllocalbitmaps.cpp, newview/llmaterialeditor.cpp,
//   newview/llviewermenufile.cpp; and the Alchemy viewer's
//   newview/llmaterialeditor.cpp (https://github.com/AlchemyViewer/Alchemy)
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Asset import controller. Firestorm reference: llviewermenufile.cpp,
//! llfloaterimagepreview.cpp, llfloaterbvhpreview.cpp, llmaterialeditor.cpp.
//! Pure codecs live in aurora-assets; filesystem work and conversion are
//! scheduled on the scene's low-priority workers, never the frame thread.

pub mod animation;
pub mod animation_model;
mod attachments;
mod automatic;
pub mod checks;
pub mod demo;
mod file_picker;
pub mod files;
pub mod folders;
pub mod land_impact;
mod live;
pub mod local;
pub mod maps;
pub mod mesh;
pub mod permissions;
pub mod persistence;
pub mod preview;
pub mod quick;
pub mod sound;
mod stage;
mod stored;
#[cfg(test)]
pub(crate) mod tests;
pub mod try_on;
pub mod ui;
pub mod windows;

use aurora_assets::{Animation, DecodedImage, PbrMaterial, import_sound::Sound, import_texture};
use aurora_net::inventory::upload::{Error, Kind, Permissions, Prices, Receipt, Request};
use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Texture,
    Sound,
    Animation,
    Material,
    Mesh,
    Bulk,
    Local,
}
impl Choice {
    /// The loader an entry is read again with: its own type's (a row of
    /// the queue keeps its type whatever category is shown), else the one
    /// it was loaded with.
    pub fn of(entry: &Entry) -> Option<Self> {
        match entry.source.as_ref().map(Source::kind) {
            Some(Kind::Texture) => Some(Self::Texture),
            Some(Kind::Sound) => Some(Self::Sound),
            Some(Kind::Animation) => Some(Self::Animation),
            Some(Kind::Material) => Some(Self::Material),
            Some(Kind::Mesh) => Some(Self::Mesh),
            Some(_) | None => entry.load_choice,
        }
    }
    pub fn accepts(self, entry: &Entry) -> bool {
        if self == Self::Local {
            return entry.local;
        }
        if entry.local {
            return false;
        }
        match entry.source.as_ref().map(Source::kind) {
            Some(kind) => {
                self == Choice::Bulk
                    || matches!(
                        (self, kind),
                        (Choice::Texture, Kind::Texture)
                            | (Choice::Sound, Kind::Sound)
                            | (Choice::Animation, Kind::Animation)
                            | (Choice::Material, Kind::Material)
                            | (Choice::Mesh, Kind::Mesh)
                    )
            }
            None => self == Self::Bulk || entry.load_choice == Some(self),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Texture => aurora_i18n::tr!("import-texture"),
            Self::Sound => aurora_i18n::tr!("import-sound"),
            Self::Animation => aurora_i18n::tr!("import-animation"),
            Self::Material => aurora_i18n::tr!("import-material"),
            Self::Mesh => aurora_i18n::tr!("import-mesh"),
            Self::Bulk => aurora_i18n::tr!("import-bulk"),
            Self::Local => aurora_i18n::tr!("import-local"),
        }
    }
}

/// An individual file may override the shared image limit in either direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageSizeLimit {
    #[default]
    Default,
    Size1024,
    Size2048,
    /// An Aurora addition (the import window's size tiles): smaller than
    /// any of the Second Life viewer's choices, never larger.
    Size512,
}
impl ImageSizeLimit {
    pub fn maximum(self, limit_texture_size: bool) -> u32 {
        match self {
            Self::Default if limit_texture_size => 1024,
            Self::Default | Self::Size2048 => 2048,
            Self::Size1024 => 1024,
            Self::Size512 => 512,
        }
    }
}

/// What wears a rigged mesh in its preview's Weights view (human request,
/// 2026-12-21): our own avatar in what it wears, the standard body, or the
/// skeleton alone (the rig preview, as before).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MeshBody {
    #[default]
    Own,
    Standard,
    Skeleton,
}

/// What the body of a rigged mesh's Weights view does (human request,
/// 2026-12-21): a still T-pose or A-pose, made by this viewer, or a move,
/// played from the Aurora AO's list for that state (the animation its list
/// is on now) and offered only where it has one, the AO on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MeshPose {
    TPose,
    /// The default: the same for everyone, whatever their AO has (human
    /// request, 2026-12-22).
    #[default]
    APose,
    Standing,
    Walking,
    Running,
    Sitting,
    Flying,
}

impl MeshPose {
    pub const ALL: [Self; 7] = [
        Self::TPose,
        Self::APose,
        Self::Standing,
        Self::Walking,
        Self::Running,
        Self::Sitting,
        Self::Flying,
    ];
    /// The moves, in `AoMoves`' order.
    pub const MOVES: [crate::ao::State; 5] = [
        crate::ao::State::Standing,
        crate::ao::State::Walking,
        crate::ao::State::Running,
        crate::ao::State::Sitting,
        crate::ao::State::Flying,
    ];

    /// The AO state of a move; None for the still poses.
    pub fn state(self) -> Option<crate::ao::State> {
        match self {
            Self::TPose | Self::APose => None,
            Self::Standing => Some(Self::MOVES[0]),
            Self::Walking => Some(Self::MOVES[1]),
            Self::Running => Some(Self::MOVES[2]),
            Self::Sitting => Some(Self::MOVES[3]),
            Self::Flying => Some(Self::MOVES[4]),
        }
    }

    /// Whether it can be shown: a still pose always, a move once our AO has
    /// an animation for it (human request, 2026-12-22).
    pub fn usable(self, ao: &AoMoves) -> bool {
        self.state().is_none() || ao.of(self).is_some()
    }

    /// The pose shown for this choice: the T-pose stands in for a move our AO
    /// has nothing for. The choice itself is kept.
    pub fn shown(self, ao: &AoMoves) -> Self {
        if self.usable(ao) { self } else { Self::TPose }
    }

    /// The animations it plays: the still poses' own, or our AO's for the
    /// move (all of an entry that plays several together, and its layers').
    pub fn animations(self, ao: &AoMoves) -> Vec<Uuid> {
        match self.shown(ao) {
            Self::APose => vec![mesh::preview::A_POSE],
            pose => ao.of(pose).map_or_else(|| vec![mesh::preview::T_POSE], <[Uuid]>::to_vec),
        }
    }
}

/// What the Aurora AO's set has for the mesh preview's moves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AoMoves {
    /// In `MeshPose::MOVES`' order; empty: nothing usable for that move.
    pub animations: [Vec<Uuid>; 5],
    pub folders: AoFolders,
}

/// How far the AO's folders are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AoFolders {
    #[default]
    Loading,
    Failed,
    Read,
}

impl AoMoves {
    fn of(&self, pose: MeshPose) -> Option<&[Uuid]> {
        let state = pose.state()?;
        let index = MeshPose::MOVES.iter().position(|s| *s == state)?;
        Some(self.animations[index].as_slice()).filter(|a| !a.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Shared by texture uploads, material maps and mesh images. Keep the
    /// serialized name so an existing explicit 1K choice survives the change.
    pub limit_texture_size: bool,
    pub lossless_small: bool,
    pub next_modify: bool,
    pub next_copy: bool,
    pub next_transfer: bool,
    pub share_group: bool,
    pub everyone_copy: bool,
    pub permissions_by_type: permissions::ByType,
    pub show_payment: bool,
    /// The toolbar's quick import sends free images at 2048 × 2048 without
    /// asking the size (human request, 2026-11-25; off by default).
    pub quick_free_full_size: bool,
    /// "Import textures" opens the image preview (`quick::Ask::Preview`)
    /// before every upload, free ones too (human request, 2026-12-03; off by
    /// default, the maintainers' choice: off, free images go up at once).
    pub quick_preview: bool,
    /// The import window's preview column; hidden, the window is narrower
    /// (human request, 2026-12-05; shown by default).
    pub show_preview: bool,
    /// Files come from the floating import bar: the import window has no
    /// Add files and Folder buttons (Preferences › Build, human request,
    /// 2026-12-05; off by default).
    pub use_import_bar: bool,
    pub use_default_folders: bool,
    pub include_source_folder: bool,
    pub batch_folder: Uuid,
    pub folder_layout: Option<folders::Layout>,
    /// Preview in-world: our avatar in the world plays the animation being
    /// imported too, in this viewer only (forced on while the preview column
    /// is hidden).
    pub preview_on_avatar: bool,
    /// The animation preview shows our own avatar, in what it wears (human
    /// request, 2026-12-05; on by default). Off, the chosen model (Standard
    /// or a saved one).
    pub animation_own_avatar: bool,
    #[serde(deserialize_with = "animation_model::deserialize_local_models")]
    pub animation_models: Vec<animation_model::Saved>,
    pub animation_model_last: Option<Uuid>,
    /// What wears a rigged mesh in the Weights view (our own avatar by
    /// default, as the animation preview; the standard body stands in while
    /// we are not in the world).
    pub mesh_preview_body: MeshBody,
    /// What that body does (T-pose, A-pose or a move).
    pub mesh_preview_pose: MeshPose,
    pub mesh_auto_weights: bool,
    pub mesh_auto_preview_weights: bool,
    pub mesh_reliable_default: bool,
    pub mesh_model_limit: u32,
    pub mesh_upload_timeout: u32,
    pub mesh_suffixes: [String; 5],
    pub mesh_physics_preset: String,
    pub local_assume_meters: bool,
    pub local_mesh_auto_reload: bool,
    pub local_reload_seconds: f32,
    pub preview_background: Option<[f32; 4]>,
    pub preview_edges: Option<[f32; 4]>,
    pub preview_physics_fill: Option<[f32; 4]>,
    pub preview_physics_edges: Option<[f32; 4]>,
    pub preview_degenerate_fill: Option<[f32; 4]>,
    pub preview_degenerate_edges: Option<[f32; 4]>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            limit_texture_size: false,
            lossless_small: true,
            next_modify: false,
            next_copy: false,
            next_transfer: true,
            share_group: false,
            everyone_copy: false,
            permissions_by_type: Default::default(),
            show_payment: true,
            quick_free_full_size: false,
            quick_preview: false,
            show_preview: true,
            use_import_bar: false,
            use_default_folders: true,
            include_source_folder: true,
            batch_folder: Uuid::nil(),
            folder_layout: None,
            preview_on_avatar: false,
            animation_own_avatar: true,
            animation_models: Vec::new(),
            animation_model_last: None,
            mesh_preview_body: MeshBody::Own,
            mesh_preview_pose: MeshPose::APose,
            mesh_auto_weights: true,
            mesh_auto_preview_weights: true,
            mesh_reliable_default: false,
            mesh_model_limit: aurora_assets::import_mesh::DEFAULT_MODEL_LIMIT,
            mesh_upload_timeout: 600,
            mesh_suffixes: ["LOD0".into(), "LOD1".into(), "LOD2".into(), String::new(), "PHYS".into()],
            mesh_physics_preset: String::new(),
            local_assume_meters: false,
            local_mesh_auto_reload: false,
            local_reload_seconds: 3.0,
            preview_background: None,
            preview_edges: None,
            preview_physics_fill: None,
            preview_physics_edges: None,
            preview_degenerate_fill: None,
            preview_degenerate_edges: None,
        }
    }
}
impl Preferences {
    /// Whether the import window shows its preview column
    /// (`AURORA_DEMO_IMPORT_PREVIEW=0` hides it in a demo).
    pub fn preview_column(&self, demo: bool) -> bool {
        self.show_preview && !(demo && std::env::var("AURORA_DEMO_IMPORT_PREVIEW").is_ok_and(|w| w.trim() == "0"))
    }

    /// Whether our avatar in the world plays the previewed animation: the
    /// user's choice, and always while the preview column is hidden (nothing
    /// else then shows it; human decision, 2026-12-05).
    pub fn preview_in_world(&self, demo: bool) -> bool {
        self.preview_on_avatar || !self.preview_column(demo)
    }

    pub fn texture(&self) -> import_texture::Options {
        let maximum = ImageSizeLimit::Default.maximum(self.limit_texture_size);
        import_texture::Options {
            max_width: maximum,
            max_height: maximum,
            lossless_small: self.lossless_small,
            strip_alpha: true,
            ..Default::default()
        }
    }
    pub fn permissions(&self) -> Permissions {
        use aurora_net::build::perm;
        Permissions {
            next_owner: perm::MOVE
                | if self.next_modify { perm::MODIFY } else { 0 }
                | if self.next_copy { perm::COPY } else { 0 }
                | if self.next_transfer || !self.next_copy { perm::TRANSFER } else { 0 },
            group: if self.share_group {
                perm::COPY | perm::MOVE | perm::MODIFY
            } else {
                0
            },
            everyone: if self.everyone_copy { perm::COPY } else { 0 },
        }
    }
}

#[derive(Clone)]
pub struct LocalImage {
    pub path: Option<PathBuf>,
    pub key: Uuid,
    pub name: String,
    pub pixels: Arc<DecodedImage>,
    pub asset: Option<Uuid>,
    pub empty_alpha: bool,
    /// One of a loose material's own maps, as its group built it (packed or
    /// converted): saved as the group's, never as a raw file.
    pub from_group: bool,
    /// Set once the row let go of the map's pixels (`stored`): `pixels` then
    /// has its size and channels only, and `loaded` decodes it again.
    pub stored: Option<Arc<stored::Stored>>,
}
impl LocalImage {
    /// The local preview texture this image becomes once prepared with
    /// `options` (`import_texture::prepare`): its size, its alpha kept or
    /// stripped, its kind. Rows that prepare it alike share one texture; a
    /// row limited otherwise has its own, never drawing over the other's.
    pub fn local_key(&self, options: import_texture::Options) -> Uuid {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(self.key.as_bytes());
        hash.update(b"local-texture");
        let (w, h) = import_texture::dimensions(self.pixels.width, self.pixels.height, options);
        hash.update(w.to_le_bytes());
        hash.update(h.to_le_bytes());
        hash.update([
            u8::from(self.pixels.components == 3 || (options.strip_alpha && self.empty_alpha)),
            options.content as u8,
        ]);
        let digest = hash.finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        Uuid::from_bytes(bytes)
    }
    fn upload_key(&self, options: import_texture::Options) -> Uuid {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(self.key.as_bytes());
        let (w, h) = import_texture::dimensions(self.pixels.width, self.pixels.height, options);
        hash.update(w.to_le_bytes());
        hash.update(h.to_le_bytes());
        hash.update([
            u8::from(import_texture::lossless(w, h, options)),
            u8::from(options.strip_alpha && self.empty_alpha),
            options.content as u8,
        ]);
        let digest = hash.finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        Uuid::from_bytes(bytes)
    }
}
#[derive(Clone)]
pub enum Source {
    Texture(Arc<DecodedImage>),
    /// A texture whose pixels are decoded again from its file when they are
    /// needed (`stored`): its size and channels, with no pixels.
    Stored(Arc<DecodedImage>, Arc<stored::Stored>),
    Sound(Arc<Sound>),
    Animation {
        bytes: Arc<Vec<u8>>,
        animation: Arc<Animation>,
        bvh: Option<BvhInfo>,
    },
    Material {
        value: PbrMaterial,
        images: Box<[Option<LocalImage>; 4]>,
    },
    Mesh(Box<mesh::Draft>),
}
#[derive(Clone, Copy)]
pub struct BvhInfo {
    pub frame_time: f32,
}
impl Source {
    /// Conservative size of retained input: the buffers of the images, not
    /// their pixels alone. Shared maps may be counted twice.
    pub fn retained_bytes(&self) -> usize {
        let model = |model: &aurora_assets::import_mesh::Model| {
            model
                .faces
                .iter()
                .map(|f| f.vertices.len() * std::mem::size_of::<aurora_assets::import_mesh::Vertex>() + f.indices.len() * 4)
                .sum::<usize>()
        };
        match self {
            Self::Texture(image) | Self::Stored(image, _) => image.data.capacity(),
            Self::Sound(sound) => sound.mono.len() * 4,
            Self::Animation { bytes, animation, .. } => {
                bytes.len()
                    + animation
                        .joints
                        .iter()
                        .map(|j| {
                            j.rot_keys.len() * std::mem::size_of::<aurora_assets::anim::RotKey>()
                                + j.pos_keys.len() * std::mem::size_of::<aurora_assets::anim::PosKey>()
                        })
                        .sum::<usize>()
            }
            Self::Material { images, .. } => images.iter().flatten().map(|i| i.pixels.data.capacity()).sum(),
            Self::Mesh(draft) => {
                draft.scene.models.iter().map(model).sum::<usize>()
                    + draft.images.values().map(|i| i.pixels.data.capacity()).sum::<usize>()
                    + draft
                        .lods
                        .iter()
                        .filter_map(|l| l.file.as_ref())
                        .map(|s| s.models.iter().map(model).sum::<usize>())
                        .sum::<usize>()
                    + draft.physics_file.as_ref().map_or(0, |s| s.models.iter().map(model).sum::<usize>())
            }
        }
    }
    pub fn kind(&self) -> Kind {
        match self {
            Self::Texture(_) | Self::Stored(..) => Kind::Texture,
            Self::Sound(_) => Kind::Sound,
            Self::Animation { .. } => Kind::Animation,
            Self::Material { .. } => Kind::Material,
            Self::Mesh(_) => Kind::Mesh,
        }
    }
    pub fn dimensions(&self, options: import_texture::Options) -> (u32, u32) {
        match self {
            Self::Texture(image) | Self::Stored(image, _) => import_texture::dimensions(image.width, image.height, options),
            _ => (0, 0),
        }
    }
}

pub struct Entry {
    pub load_choice: Option<Choice>,
    pub id: Uuid,
    pub path: PathBuf,
    pub from_live: bool,
    /// The LiveMesh object a row came from, and the digest of what Blender
    /// sent for it when its levels were prepared: the row follows the object
    /// until the price confirmation appears (`live::Follow`).
    pub live_source: Option<Uuid>,
    pub live_digest: u64,
    /// Follow Blender: on by default; off, later changes stay out.
    pub live_follow: bool,
    pub name: String,
    pub description: String,
    pub folder: Uuid,
    /// Relative disk folders and the editable inventory path (including the selected root).
    pub source_folders: Vec<String>,
    pub upload_path: Option<Vec<String>>,
    pub selected: bool,
    /// Why its files could not be read again (`stored`), found while the
    /// upload under way still had its step to come.
    unreadable: Option<String>,
    /// The tick a failed step took: `restore_draft` gives it back.
    pub reselect: bool,
    /// What an upload of the row said when it could not tell whether the item
    /// is in the inventory: `restore_draft` keeps it, and it stays with the
    /// row until it is in, whatever the footer says meanwhile.
    pub unsure: Option<String>,
    pub source: Option<Source>,
    pub options: import_texture::Options,
    pub image_size_limit: ImageSizeLimit,
    pub preview: Option<egui::TextureHandle>,
    /// A texture's alpha channel as a grey picture, for the preview's Alpha
    /// view; None when the image has no alpha channel.
    pub preview_alpha: Option<egui::TextureHandle>,
    /// The texture preview's view: as uploaded, tiled, or its alpha.
    pub texture_view: usize,
    /// Its answers to "Checked for you": left as they are, or fixed.
    pub checks: checks::Tracker,
    pub preview_generation: u64,
    pub model_generation: Option<u64>,
    pub preview_not_before: Option<std::time::Instant>,
    pub preview_pending: bool,
    pub reloading: bool,
    pub preview_job_generation: u64,
    pub preview_error: Option<String>,
    pub model: Option<Arc<aurora_render::preview::Model>>,
    pub view: aurora_render::preview::View,
    pub material_shape: preview::MaterialShape,
    pub material_previews: [Option<(Uuid, egui::TextureHandle)>; 4],
    pub material_large_previews: [Option<(Uuid, u64, egui::TextureHandle)>; 4],
    pub material_large_pending: [bool; 4],
    /// The enlarged maps that could not be made, by the map and the preview
    /// generation asked for: not asked for again until one of them changes or
    /// the loupe is opened again.
    pub material_large_failed: [Option<(Uuid, u64)>; 4],
    material_map_requests: [Option<Uuid>; 4],
    pub texture_target: usize,
    pub player: animation::Player,
    pub animation_model: animation_model::Selection,
    pub mesh_player: mesh::preview::Player,
    pub sound: sound::Editor,
    pub local: bool,
    pub local_pending: bool,
    pub local_published: bool,
    pub local_generation: u64,
    pub local_failed_generation: Option<u64>,
    /// What was being prepared for the world was out of date once ready (the
    /// row or its preview changed meanwhile): it is prepared again, a first
    /// Try it on included.
    pub local_again: bool,
    /// The generation being prepared (`local_pending`).
    pub local_job_generation: u64,
    pub local_slots: HashMap<Uuid, u32>,
    pub local_mesh_ids: Vec<Uuid>,
    /// A local mesh's faces' two looks (`local::UPLOAD_LOOK`, `FULL_LOOK`):
    /// a local material each per material of the scene, by its index, then
    /// a plain one for a face without a material.
    pub local_mesh_materials: Vec<Option<[Uuid; 2]>>,
    /// Which look a tried mesh shows: the file's whole materials (true) or
    /// what the mesh upload keeps (human request, 2026-12-04). A twin takes
    /// its row's.
    pub full_look: bool,
    pub local_model: usize,
    pub local_use_scale: bool,
    pub local_scene: bool,
    pub local_scene_size: Option<glam::Vec3>,
    pub watch: Option<local::Watch>,
    /// The files its source was made from as they were read (taken on the
    /// worker, the row's own file before its read): what a watch built on
    /// the frame loop starts from, so a save made since is still noticed
    /// and no file is asked about there (`local::Watch::new`).
    pub read_stamp: local::Stamp,
    /// The hash of a texture's pixels as the worker read them (`stored`).
    fingerprint: Option<stored::Fingerprint>,
    /// The load preferences a mesh of the queue was first loaded with
    /// (level file endings, model limit, weights, Reliable): what Reset
    /// settings loads it with again, whatever they are now.
    pub loaded_with: Option<Arc<Preferences>>,
    /// Reset settings is loading this mesh again: its cards wait, since the
    /// draft they edit is about to be replaced.
    pub resetting: bool,
    /// The other files its source reads (a glTF material's maps and
    /// buffers): watched with it once a refresh is asked (`files::watch_paths`).
    pub dependencies: Vec<std::path::PathBuf>,
    pub material_index: usize,
    pub empty_alpha: bool,
    pub local_live: bool,
    pub local_assume_meters: bool,
    pub local_restore_active: bool,
    pub local_saved: Option<persistence::Asset>,
    /// A queue row's own local preview for Try it on (`try_on`): the row it
    /// shows, hidden from the queue. None for every row of the queue.
    pub twin_of: Option<Uuid>,
    /// A twin that was a local preview of its own before "Add to the
    /// upload" (`stage`): it goes back to "Only in your viewer" when its row
    /// leaves the queue, instead of leaving with it.
    pub staged: bool,
    /// The map files a material was made of (`files::loose_material`): its
    /// own path is only its base colour, so Reload and a saved local preview
    /// build it again from these. Empty for every other row.
    pub loose_maps: Vec<PathBuf>,
    /// The folder the user picked, for a row found in it: the scan leaves out
    /// links (`folders::discover`), so its files read again are no links
    /// either. None for files picked one by one, links or not, and for a row
    /// loaded again, which is whatever Reload found.
    pub scanned: Option<Arc<Path>>,
    /// The row's `preview_generation` this twin last took its source from.
    pub twin_synced: u64,
    pub status: Status,
}
#[derive(Clone)]
pub enum Status {
    Ready,
    Error(String),
    Preparing,
    Uploading,
    Done(Uuid),
    Cancelled,
}
impl Entry {
    /// A step of the row's upload failed (encoding, the upload itself, a map
    /// it needs). The row leaves the selection: a selected row with an error
    /// holds the price and the upload of the whole queue (`total`), the
    /// files added later included, which is meant for a file to fix, not
    /// for an answer of the server. do_bulk_upload (llviewermenufile.cpp)
    /// sends each file as its own request, so one failure never holds the
    /// others. `restore_draft` gives the tick back.
    fn failed(&mut self, reason: String) {
        self.status = Status::Error(reason);
        self.reselect |= std::mem::take(&mut self.selected);
    }
    /// Keep the cached preparation options and preview revisions in step with
    /// the effective limit; the original pixels remain available, decoded
    /// again if the row let go of them (`stored`).
    pub fn sync_image_size(&mut self, limit_texture_size: bool) -> bool {
        if !matches!(
            self.source,
            Some(Source::Texture(_) | Source::Stored(..) | Source::Material { .. } | Source::Mesh(_))
        ) {
            return false;
        }
        let maximum = self.image_size_limit.maximum(limit_texture_size);
        if (self.options.max_width, self.options.max_height) == (maximum, maximum) {
            return false;
        }
        self.options.max_width = maximum;
        self.options.max_height = maximum;
        // Unlike the 3D model cache, 2D previews have no generation alongside
        // their handle: clearing it schedules the replacement automatically.
        self.preview = None;
        self.preview_alpha = None;
        if let Some(Source::Mesh(draft)) = &mut self.source
            && (draft.options.textures || draft.pending.is_some())
        {
            // Fee preparation shares the preview generation even when texture
            // upload is off. Retire that work before its replies become stale.
            draft.invalidate_quote();
        }
        self.invalidate_preview();
        true
    }

    /// Its local look is to be prepared (again) for the world: one already
    /// there, coming back or dropped on the way and out of date, or an image
    /// or a material, selectable before its first application (a mesh's
    /// resources load on demand).
    pub fn wants_local(&self) -> bool {
        (self.local_published
            || self.local_restore_active
            || self.local_again
            || (self.local && matches!(self.source, Some(Source::Texture(_) | Source::Stored(..) | Source::Material { .. }))))
            && self.source.is_some()
            && !self.local_pending
            && (!self.local_published || self.local_generation != self.preview_generation)
            && self.local_failed_generation != Some(self.preview_generation)
    }

    /// What was prepared for `generation` came out of date: prepared again,
    /// unless a newer one is already on its way.
    pub fn local_outdated(&mut self, generation: u64) {
        if self.local_job_generation == generation {
            self.local_pending = false;
            self.local_again = true;
        }
    }

    pub fn invalidate_preview(&mut self) -> Option<String> {
        self.preview_generation += 1;
        // Keep the last model on screen while a worker prepares its replacement.
        self.preview_not_before = Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
        self.preview_error.take()
    }

    pub fn new(path: PathBuf, source: Result<Source, String>, options: import_texture::Options) -> Self {
        Self::with_cached_alpha(path, source, options, None)
    }

    pub(super) fn with_cached_alpha(
        path: PathBuf,
        source: Result<Source, String>,
        options: import_texture::Options,
        empty_alpha: Option<bool>,
    ) -> Self {
        let (source, status) = match source {
            Ok(source) => (Some(source), Status::Ready),
            Err(error) => (None, Status::Error(error)),
        };
        let local_scene = matches!(&source, Some(Source::Mesh(draft)) if local::scene::supported(draft));
        Self {
            id: Uuid::new_v4(),
            load_choice: None,
            name: crate::text_validation::generated_name(&path.file_stem().unwrap_or_default().to_string_lossy(), 63),
            path,
            from_live: false,
            live_source: None,
            live_digest: 0,
            live_follow: true,
            description: String::new(),
            folder: Uuid::nil(),
            source_folders: Vec::new(),
            upload_path: None,
            selected: source.is_some(),
            unreadable: None,
            reselect: false,
            unsure: None,
            empty_alpha: empty_alpha
                .unwrap_or_else(|| matches!(&source,Some(Source::Texture(image)) if import_texture::empty_alpha(image))),
            sound: sound::Editor::new(source.as_ref()),
            source,
            options,
            image_size_limit: ImageSizeLimit::Default,
            preview: None,
            preview_alpha: None,
            texture_view: 0,
            checks: Default::default(),
            preview_generation: 0,
            model_generation: None,
            preview_not_before: None,
            preview_pending: false,
            reloading: false,
            preview_job_generation: 0,
            preview_error: None,
            model: None,
            view: Default::default(),
            material_shape: Default::default(),
            material_previews: std::array::from_fn(|_| None),
            material_large_previews: std::array::from_fn(|_| None),
            material_large_pending: [false; 4],
            material_large_failed: [None; 4],
            material_map_requests: [None; 4],
            texture_target: 0,
            player: Default::default(),
            animation_model: Default::default(),
            mesh_player: Default::default(),
            local: false,
            local_pending: false,
            local_published: false,
            local_generation: 0,
            local_failed_generation: None,
            local_again: false,
            local_job_generation: 0,
            local_slots: HashMap::new(),
            local_mesh_ids: Vec::new(),
            local_mesh_materials: Vec::new(),
            full_look: true,
            local_model: 0,
            local_use_scale: false,
            local_scene,
            local_scene_size: None,
            watch: None,
            read_stamp: Vec::new(),
            fingerprint: None,
            loaded_with: None,
            resetting: false,
            dependencies: Vec::new(),
            material_index: 0,
            local_live: true,
            local_assume_meters: false,
            local_restore_active: false,
            local_saved: None,
            twin_of: None,
            staged: false,
            loose_maps: Vec::new(),
            scanned: None,
            twin_synced: 0,
            status,
        }
    }
}

pub(super) enum Worker {
    AnimationModel(u64, Option<Result<Arc<animation_model::Model>, String>>),
    Loaded(Uuid, Vec<Entry>),
    Reloaded(Uuid, Result<Vec<Entry>, String>),
    /// A LiveMesh row's new levels, with the digest they were asked at.
    /// A row's new levels from Blender: the row, the object, the levels,
    /// their digest, and whether a person asked for them.
    LiveUpdated(Uuid, Uuid, Box<Entry>, u64, bool),
    Encoded(Uuid, Result<Vec<u8>, stored::Unread>),
    Preview(Uuid, u64, egui::ColorImage, Option<egui::ColorImage>),
    /// A preview model made, with its floor as the worker measured it
    /// (`ui::preview_column::lowest`).
    Model(Uuid, u64, Arc<aurora_render::preview::Model>, Option<Arc<mesh::Prepared>>, f32),
    MaterialPreviews(Uuid, u64, [Option<(Uuid, egui::ColorImage)>; 4]),
    MaterialLargePreview(Uuid, u64, usize, Uuid, Option<egui::ColorImage>),
    PreviewFailed(Uuid, u64, String),
    /// The files of a row that let go of its pixels changed, are gone or
    /// cannot be opened (`stored`): found by the preview of this generation,
    /// its own or its twin's.
    Unreadable(Uuid, u64, stored::Unread),
    /// The rows of an upload whose files cannot be read again, found before
    /// its first step (`Imports::files_checked`).
    Checked(Uuid, Vec<(Uuid, stored::Unread)>),
    MeshPrepared(
        Uuid,
        Uuid,
        Result<(Arc<mesh::Prepared>, Option<aurora_net::inventory::mesh_upload::Request>), String>,
    ),
    /// A file read for a level or the physics shape: the draft, its level,
    /// the request's number (`mesh::Draft::takes_file`) and the file.
    MeshFile(
        Uuid,
        usize,
        u64,
        Result<
            (
                Arc<aurora_assets::import_mesh::Scene>,
                HashMap<usize, LocalImage>,
                PathBuf,
                local::Stamp,
            ),
            String,
        >,
    ),
    /// The file saved as My preset was not there when its load ran: the
    /// draft and the request's number. Nothing loads, as Firestorm's user
    /// preset, with no error line.
    PresetMissing(Uuid, u64),
    /// A file was chosen in the picker for a level or the collision shape:
    /// the draft, the level and the number of its request, sent before its
    /// reply, so that the draft knows it is asked (a reply to an earlier
    /// pick is then left, and a reset carries a collision file's shape).
    FileAsked(Uuid, usize, u64),
    Local(Uuid, u64, Result<local::Prepared, String>),
    Watch(Uuid, local::Stamp),
    /// A map file read for a material slot: the draft, the request, the
    /// slot, the image, and the file's stamp from before its read.
    Map(Uuid, Uuid, usize, Result<Option<LocalImage>, String>, local::Stamp),
    Remote(Uuid, LocalImage),
    Audio(Uuid, Uuid, aurora_audio::SoundClip, f32),
    /// A sound preview that could not be made: Play is free again.
    AudioFailed(Uuid, Uuid),
    Animation(Uuid, Uuid, Arc<crate::scene::anim::BoundAnim>),
}
pub enum Playback {
    Audio {
        entry: Uuid,
        clip: aurora_audio::SoundClip,
        duration: f32,
    },
}

struct Step {
    key: Uuid,
    entry: Option<Uuid>,
    kind: Kind,
    folder: Uuid,
    name: String,
    description: String,
    source: Source,
    options: import_texture::Options,
    sound_options: sound::Options,
    cost: i32,
    permissions: Permissions,
}

/// The maps of a material still to upload, with their slot (base colour,
/// normal, metallic-roughness, emissive: `files::texture_names::SLOT_TYPES`).
fn map_images(images: &[Option<LocalImage>; 4]) -> impl Iterator<Item = (usize, &LocalImage)> {
    images
        .iter()
        .enumerate()
        .filter_map(|(slot, image)| image.as_ref().filter(|image| image.asset.is_none()).map(|image| (slot, image)))
}

/// The upload options of a material's map in `slot`: what it holds, which
/// the upload is resized and encoded by, as the Alchemy viewer's
/// `LLMaterialEditor` passes it (`convertToUploadFile(normal_img,
/// EJ2CContent::Normal, …)` and `(mr_img, EJ2CContent::Data)`,
/// llmaterialeditor.cpp there): the normal map as a normal map, coded
/// lossless as every Second Life viewer uploads it (`force_lossless`); the
/// metallic-roughness map as data; base colour and emissive as colour.
fn map_options(mut options: import_texture::Options, slot: usize) -> import_texture::Options {
    options.content = match slot {
        1 => aurora_assets::j2k::TextureContent::Normal,
        2 => aurora_assets::j2k::TextureContent::Data,
        _ => aurora_assets::j2k::TextureContent::Colour,
    };
    options
}

/// The window id that keeps the quick import bar's place on the screen.
pub const LAUNCHER_WINDOW: &str = "import_launcher";

struct Estimate {
    cost: i32,
    sound_pieces: Option<usize>,
}

pub struct Imports {
    pub open: bool,
    pub launcher_open: bool,
    pub tab: ui::Tab,
    pub preview_zoom: Option<(Uuid, usize)>,
    pub mesh_permission_account: Uuid,
    pub mesh_permission_denied: bool,
    pub choice: Choice,
    pub type_filters: [bool; 5],
    pub entries: Vec<Entry>,
    pub folders: folders::Folders,
    pub active: Option<Uuid>,
    pub message: String,
    /// The entry whose failed preview wrote `message`, and that message: the
    /// next preview of that entry takes it away, since its settings changed.
    pub message_preview: Option<(Uuid, String)>,
    /// The entry whose price could not be had, which wrote `message`, and
    /// that message: it goes when that entry's price is asked again.
    pub message_quote: Option<(Uuid, String)>,
    pub confirm: bool,
    /// Whether the window showed at the end of the last frame: a close by
    /// its button or Ctrl+U (`toggle_window`) happens outside the window's
    /// frame, and the app still owes it its closing work.
    pub shown_last_frame: bool,
    pub pending_files: Option<Uuid>,
    pending_picker: Option<file_picker::Pending>,
    pending_file_choice: Option<Choice>,
    /// The pending files come from the texture picker's Local tab.
    pub picker_files: bool,
    pub(super) tx: Sender<Worker>,
    rx: Receiver<Worker>,
    /// Numbers the file requests of every draft (`Worker::MeshFile`).
    file_requests: Arc<std::sync::atomic::AtomicU64>,
    /// For each row being reset (Reset settings), the last file request
    /// numbered when the reset started: a reply to one of those, still on
    /// its way, is dropped by the draft the reset installs.
    reset_cutoffs: HashMap<Uuid, u64>,
    /// Level and collision file replies asked after a reset started and
    /// back before it ended: applied to the draft the reset installs.
    after_reset: Vec<Worker>,
    queue: VecDeque<Step>,
    /// Whether the files of the queue's rows were looked at (`stored`).
    check: stored::Check,
    /// Held by the preview that decodes a row's files again (`stored::Turn`).
    reading: Arc<()>,
    current: Option<(Uuid, Step)>,
    /// The current step while a worker reads and encodes it: not sent yet.
    encoding: Option<Uuid>,
    pending_confirmed: Option<automatic::Confirmed>,
    /// The toolbar's quick import under way (`quick`).
    pub quick: Option<quick::Quick>,
    /// The entries an upload is for, when not all the selected ones
    /// (a quick import's).
    only: Option<Vec<Uuid>>,
    uploaded: HashMap<Uuid, Receipt>,
    pub play_request: Option<Uuid>,
    /// The row `play_request` was made for: while its bind runs the row's
    /// player does not hold the request yet, and Stop still cancels it.
    pub play_owner: Option<Uuid>,
    pub sound_playing: Option<Uuid>,
    pub playback: Vec<Playback>,
    pub local_uploads: Vec<local::Prepared>,
    pub sound_limit: u32,
    pub map_picker: crate::ui::texture_picker::TexturePicker,
    pub map_target: Option<(Uuid, usize)>,
    map_before: Option<(Option<Uuid>, Option<LocalImage>)>,
    pub pending_remote: HashSet<Uuid>,
    pub demo_started: bool,
    /// The price of every upload in a test of the window (`demo_prices`).
    #[cfg(test)]
    pub(crate) test_price: Option<i32>,
    pub demo_mode: String,
    /// `AURORA_DEMO_IMPORTS=drop`: set once the background job has written
    /// the files the demo drops (demo.rs), so the drop never takes a file
    /// still being written
    pub demo_drop_ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// the frame the demo's drag started on, once its files were ready
    pub demo_drop_from: Option<u64>,
    /// The demo's synthetic events sent so far: a frame may run the
    /// interface twice, each event goes once.
    pub demo_drop_sent: u8,
    pub demo_local_applied: bool,
    /// `AURORA_DEMO_IMPORTS=live`: a streamed object was added.
    pub demo_live_added: bool,
    pub demo_upload_started: bool,
    /// `bulk-failed` has answered its one failure.
    pub demo_upload_failed: bool,
    /// `bulk-slow`: the upload its server has not answered yet, and when it
    /// was sent.
    pub demo_slow_upload: Option<(std::time::Instant, Uuid, Request)>,
    /// `bulk-mesh-refused` has answered its one refused price.
    pub demo_price_refused: bool,
    pub demo_animation_positioned: bool,
    pub own_avatar_preview: Option<Uuid>,
    /// The animation preview's stage of our own outfit (Inspect's 3D view,
    /// posed by the import copy, world/ao_preview.rs).
    pub own_stage: crate::ui::object_stage::StageUi,
    /// The animation whose preview drew `own_stage` this frame: the app
    /// keeps the copy and the stage only then (taken each frame).
    pub own_stage_wanted: Option<Uuid>,
    /// Our avatar is in the world: the own stage can be made (else the
    /// chosen model stands in). Set by the app each frame.
    pub own_stage_possible: bool,
    /// The Aurora AO's animation for each of `MeshPose::MOVES`, the one its
    /// list is on now (set by the app each frame).
    pub ao_moves: AoMoves,
    /// The animation the own stage's copy put in the scene's store.
    pub own_stage_bound: Option<Uuid>,
    /// The preview fills the window beside the queue, the settings column
    /// set aside (its expand button, Esc back; human request, 2026-12-21).
    /// Not kept between sessions.
    pub preview_expanded: bool,
    /// The layer the window was last drawn on (`takes_escape`).
    pub window_layer: Option<egui::LayerId>,
    pub animation_model_cache: HashMap<Uuid, std::sync::Weak<animation_model::Model>>,
    animation_model_selection: animation_model::Selection,
    pub animation_models_dirty: bool,
    pub load_preferences: Preferences,
    pub spent: i32,
    /// The rows the last Upload took, less those cancelled since
    /// (`upload_progress`).
    batch: usize,
    pub discarded_quotes: Vec<Uuid>,
    pub local_targets: HashMap<Uuid, local::Target>,
    pub local_appearance_targets: HashMap<(Uuid, Option<u8>), crate::world::objects::LocalAppearance>,
    pub retired_local_slots: Vec<(Uuid, u32)>,
    pub local_rez: Option<local::Rez>,
    /// Preview anchors sent and then dropped, and the prims that answered
    /// them: never taken by a later placement.
    pub anchors_dropped: Vec<local::Unclaimed>,
    /// A preview placement refused because an earlier prim could still come
    /// there (`BuildTool::late_unsure_near`): when and where, for the click
    /// that confirms it.
    pub anchor_confirm: Option<(std::time::Instant, glam::Vec3)>,
    /// The world frame's origin the anchors' places above are in
    /// (`crate::build::follow_origin`).
    pub anchor_frame: Option<(u32, u32)>,
    pub anchors_claimed: HashSet<Uuid>,
    pub persistence: persistence::State,
    pub local_status: ui::local_status::State,
    /// Files dragged onto a window from the system (`files::Dropped`).
    dropped: files::Dropped,
    /// The files that could not be read, shown beside the window's upload
    /// under way and left out of it (`start`), whichever load they came
    /// from: they leave with it once it is over, if it uploaded anything. A
    /// toolbar quick import records none, and a row reloading is not one.
    left_out: Vec<Uuid>,
    /// The upload under way retired rows (`poll`).
    retire_unreadable: bool,
    /// What the build selection offers Try it on, set by the app each frame.
    pub try_context: try_on::Context,
    /// The toolbar's local preview asked for files: the window asks for
    /// them as local previews when it is next drawn.
    pub pick_local: bool,
    /// The objects LiveMesh streams and the levels asked of Blender.
    pub live: live::Follow,
}
impl Default for Imports {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            open: false,
            launcher_open: false,
            tab: Default::default(),
            preview_zoom: None,
            mesh_permission_account: Uuid::nil(),
            mesh_permission_denied: false,
            choice: Choice::Bulk,
            type_filters: [true; 5],
            entries: Vec::new(),
            folders: Default::default(),
            active: None,
            message: String::new(),
            message_preview: None,
            message_quote: None,
            confirm: false,
            shown_last_frame: false,
            pending_files: None,
            pending_picker: None,
            pending_file_choice: None,
            picker_files: false,
            tx,
            rx,
            file_requests: Default::default(),
            reset_cutoffs: HashMap::new(),
            after_reset: Vec::new(),
            queue: VecDeque::new(),
            check: Default::default(),
            reading: Default::default(),
            current: None,
            encoding: None,
            pending_confirmed: None,
            quick: None,
            only: None,
            uploaded: HashMap::new(),
            play_request: None,
            play_owner: None,
            sound_playing: None,
            playback: Vec::new(),
            local_uploads: Vec::new(),
            sound_limit: 30,
            map_picker: Default::default(),
            map_target: None,
            map_before: None,
            pending_remote: HashSet::new(),
            demo_started: false,
            #[cfg(test)]
            test_price: None,
            demo_mode: String::new(),
            demo_drop_ready: Default::default(),
            demo_drop_from: None,
            demo_drop_sent: 0,
            demo_local_applied: false,
            demo_live_added: false,
            demo_upload_started: false,
            demo_upload_failed: false,
            demo_slow_upload: None,
            demo_price_refused: false,
            demo_animation_positioned: false,
            own_avatar_preview: None,
            own_stage: Default::default(),
            own_stage_wanted: None,
            own_stage_possible: false,
            ao_moves: AoMoves::default(),
            own_stage_bound: None,
            preview_expanded: false,
            window_layer: None,
            animation_model_cache: HashMap::new(),
            animation_model_selection: Default::default(),
            animation_models_dirty: false,
            load_preferences: Default::default(),
            spent: 0,
            batch: 0,
            discarded_quotes: Vec::new(),
            local_targets: HashMap::new(),
            local_appearance_targets: HashMap::new(),
            retired_local_slots: Vec::new(),
            local_rez: None,
            anchors_dropped: Vec::new(),
            anchor_confirm: None,
            anchor_frame: None,
            anchors_claimed: HashSet::new(),
            persistence: Default::default(),
            local_status: Default::default(),
            dropped: Default::default(),
            left_out: Vec::new(),
            retire_unreadable: false,
            try_context: Default::default(),
            pick_local: false,
            live: Default::default(),
        }
    }
}
impl Imports {
    /// Stage a locally authored, already validated native file in the ordinary
    /// inspector. Upload/payment still follows the existing explicit action.
    pub fn authored_animation(
        &mut self,
        world: &crate::world::World,
        prefs: &crate::ui::inventory::InventoryPreferences,
        name: String,
        bytes: Arc<Vec<u8>>,
        animation: Arc<Animation>,
    ) {
        let mut entry = Entry::new(
            PathBuf::from(format!("{name}.anim")),
            Ok(Source::Animation {
                bytes,
                animation,
                bvh: None,
            }),
            self.load_preferences.texture(),
        );
        entry.folder = Self::default_folder(world, prefs, Kind::Animation);
        self.active = Some(entry.id);
        self.entries.push(entry);
        self.open(Choice::Animation);
    }
    /// Import (Build › Import, its shortcut, the toolbar's "Import"): the
    /// import window. The quick import bar it could open is the import
    /// floating block now, with its own Ctrl+U (human request, 2026-11-25).
    /// With `with_bar` (files come from the floating bar, Preferences ›
    /// Build), the bar comes with it, the window having no Add files of its
    /// own: an empty queue shows or hides the bar alone, and with items the
    /// bar follows the window, shown while it is open and hidden when it
    /// closes (human request, round 14 grid test).
    pub fn toggle_import(&mut self, ctx: &egui::Context, with_bar: bool) {
        if !with_bar {
            self.toggle_window(ctx);
            return;
        }
        if self.entries.is_empty() && !self.open {
            self.toggle_bar(ctx);
            return;
        }
        self.toggle_window(ctx);
        if self.open {
            crate::ui::widgets::open_floater(ctx, ui::launcher::WINDOW, &mut self.launcher_open);
        } else {
            self.launcher_open = false;
        }
    }

    /// The import block's button and its shortcut (Ctrl+U by default,
    /// `ui::toolbar::drawers::ensure_import_bar`). With the window's own Add
    /// files, the window alone, the bar of type buttons put away (human
    /// request, 2026-11-29: files are dropped on the window or added from
    /// its buttons); with files coming from the floating bar, as Import
    /// ([`Self::toggle_import`]): the bar alone for an empty queue, the
    /// window and the bar with items (human request, round 14 grid test).
    pub fn import_block_pressed(&mut self, ctx: &egui::Context, with_bar: bool) {
        if !with_bar {
            self.launcher_open = false;
        }
        self.toggle_import(ctx, with_bar);
    }

    /// The import floating block, shown or hidden (its button, its Ctrl+U).
    pub fn toggle_bar(&mut self, ctx: &egui::Context) {
        crate::ui::widgets::toggle_floater(ctx, ui::launcher::WINDOW, &mut self.launcher_open);
    }

    /// The quick import bar's Folder and the toolbar's "Advanced import": the
    /// import window on its batch, for files of every type. True when files
    /// or a folder may be chosen now (nothing being read, sent or waiting for
    /// a confirmation): Advanced import then opens the chooser of every type.
    pub fn open_folder_import(&mut self, ctx: &egui::Context) -> bool {
        let free = !self.busy() && self.pending_files.is_none() && !self.confirm;
        if free {
            self.select_folder_batch();
        }
        self.open_window(ctx);
        free
    }

    /// The window's batch of every type, without opening the window.
    pub(in crate::imports) fn select_folder_batch(&mut self) {
        self.select_type(Choice::Bulk);
        self.type_filters = [true; 5];
        self.tab = ui::Tab::Batch;
    }

    /// "Advanced import" (the toolbar, the import menu): every type at once,
    /// as Firestorm's File › Upload › Bulk (LLFileUploadBulk,
    /// llviewermenufile.cpp: FFLOAD_ALL, several files): the window on every
    /// type and its file chooser, which the floating bar's setting leaves the
    /// window without (human request, round 14 grid test).
    pub fn advanced_import(&mut self, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, options: import_texture::Options) {
        if self.open_folder_import(ctx) {
            self.choose_type_files(jobs, ctx, options, Choice::Bulk);
        }
    }

    /// The quick import bar's Settings: the import window on its
    /// permissions and options.
    pub fn open_import_settings(&mut self, ctx: &egui::Context) {
        self.tab = ui::Tab::Permissions;
        self.open_window(ctx);
    }

    /// What closing the window ends, however it closes (title bar, Esc, its
    /// button, Ctrl+U). The window's own pickers are cancelled: its Add
    /// files, its typed buttons, a material map's upload. A quick import's
    /// picker (the toolbar's typed button) does not belong to the window,
    /// nor does the texture picker's Local tab's (no owner). The paid
    /// confirmation lives in the footer: closing is Not now, as the old
    /// dialog could not be left open behind it (a waiting confirmation holds
    /// Live rows, Add to the upload and folders).
    pub fn window_closed(&mut self) {
        self.preview_expanded = false;
        let quick = self.quick.as_ref().is_some_and(|quick| self.pending_files == Some(quick.request()));
        if !quick && let Some(owner) = self.pending_picker.as_ref().and_then(|picker| picker.owner) {
            self.cancel_file_picker(owner);
        }
        self.confirm = false;
        // a preview ready to be placed is not placed by a click once the
        // window is gone; one already sent is still awaited
        if self
            .local_rez
            .as_ref()
            .is_some_and(|rez| matches!(rez.anchor, Some(local::Anchor::Armed)))
        {
            self.local_rez = None;
        }
    }

    /// Escape sets the expanded preview back, and does nothing else: the
    /// window is the one in front, with nothing over it (a menu, a dialog, a
    /// text being typed). The app asks too, so that the key does not also
    /// put the world's camera back.
    pub fn takes_escape(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.preview_expanded
            && !ctx.text_edit_focused()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer()).is_none()
            && self.window_layer.is_some()
            && ctx.top_layer_id() == self.window_layer
    }

    /// Open the queue without requesting a native file picker.
    pub fn toggle_window(&mut self, ctx: &egui::Context) {
        if self.open {
            crate::ui::widgets::toggle_floater(ctx, ui::WINDOW, &mut self.open);
        } else {
            self.open_window(ctx);
        }
        self.reconcile_active();
    }

    pub fn open_window(&mut self, ctx: &egui::Context) {
        crate::ui::widgets::open_floater(ctx, ui::WINDOW, &mut self.open);
        self.reconcile_active();
    }

    pub fn demo_mesh_request(&self) -> Option<Request> {
        let step = &self.current.as_ref()?.1;
        (step.kind == Kind::Mesh).then(|| Request {
            kind: Kind::Mesh,
            folder: step.folder,
            name: step.name.clone(),
            description: step.description.clone(),
            permissions: step.permissions,
            expected_cost: step.cost,
            data: vec![1],
        })
    }
    pub fn busy(&self) -> bool {
        self.pending_confirmed.is_some() || self.current.is_some() || !self.queue.is_empty() || self.folders.busy()
    }
    /// How far the upload is: the rows gone through, sent or refused, and
    /// the rows it took. A row leaves the queue as soon as it is in
    /// (`poll`), so those still to go are counted, never those sent.
    pub fn upload_progress(&self) -> (usize, usize) {
        if self.current.is_none() && self.queue.is_empty() {
            // its folders are made first: nothing has left yet
            let takes = |confirmed: &automatic::Confirmed| self.entries.iter().filter(|e| confirmed.takes(e)).count();
            return (0, self.pending_confirmed.as_ref().map_or(0, takes));
        }
        // (a local preview read again meanwhile is no row of the upload)
        let left = |e: &&Entry| !e.reloading && matches!(e.status, Status::Preparing | Status::Uploading);
        let left = self.entries.iter().filter(left).count();
        let all = self.batch.max(left);
        (all - left, all)
    }
    pub fn open(&mut self, choice: Choice) {
        self.open = true;
        self.select_type(choice);
    }

    /// External editors may request a type; all paid assets share one queue.
    pub fn select_type(&mut self, choice: Choice) {
        self.choice = if choice == Choice::Local { Choice::Local } else { Choice::Bulk };
        if let Some(index) = Self::type_index(choice) {
            self.type_filters[index] = true;
        }
        self.reconcile_active();
    }

    pub fn type_choice(entry: &Entry) -> Choice {
        match entry.source.as_ref().map(Source::kind) {
            Some(Kind::Texture | Kind::Snapshot) => Choice::Texture,
            Some(Kind::Sound) => Choice::Sound,
            Some(Kind::Animation) => Choice::Animation,
            Some(Kind::Material) => Choice::Material,
            Some(Kind::Mesh) => Choice::Mesh,
            None => Choice::Bulk,
        }
    }

    pub fn type_index(choice: Choice) -> Option<usize> {
        match choice {
            Choice::Texture => Some(0),
            Choice::Sound => Some(1),
            Choice::Animation => Some(2),
            Choice::Material => Some(3),
            Choice::Mesh => Some(4),
            _ => None,
        }
    }

    /// The rows shown. The import window's one queue lists the local
    /// previews of their own beside the uploads (human design, 2026-12-04;
    /// they used to have a category of their own); a row's Try it on twin
    /// is never listed (`try_on`).
    pub fn visible_indices(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (self.in_queue(e) && Self::type_index(Self::type_choice(e)).is_none_or(|i| self.type_filters[i])).then_some(i)
            })
            .collect()
    }

    /// A row of the queue, whether the category strip shows it or not, local
    /// previews included (one queue, human design of 2026-12-04).
    pub fn in_queue(&self, entry: &Entry) -> bool {
        Imports::listed(entry)
            && if self.choice == Choice::Local {
                entry.local
            } else {
                self.choice.accepts(entry) || (self.choice == Choice::Bulk && entry.local)
            }
    }

    /// What Clear queue takes: every upload row, unchecked and filtered-out
    /// ones included, never a local preview. Removing a local preview takes
    /// it off the objects and the avatar that show it, so it leaves by its
    /// own row's menu or the texture picker's Local tab, as before.
    pub fn cleared_by_clear(&self, entry: &Entry) -> bool {
        self.in_queue(entry) && !entry.local
    }

    pub fn reconcile_active(&mut self) {
        let rows = self.visible_indices();
        if self.active.is_none_or(|id| !rows.iter().any(|&i| self.entries[i].id == id)) {
            self.active = rows.first().map(|&i| self.entries[i].id);
        }
    }
    pub fn options(&self, entry: &Entry) -> import_texture::Options {
        let mut options = entry.options;
        let maximum = entry.image_size_limit.maximum(self.load_preferences.limit_texture_size);
        options.max_width = maximum;
        options.max_height = maximum;
        options
    }

    pub fn sync_image_limits(&mut self, prefs: &Preferences) {
        self.load_preferences.limit_texture_size = prefs.limit_texture_size;
        for entry in &mut self.entries {
            entry.sync_image_size(prefs.limit_texture_size);
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                self.discarded_quotes.append(&mut draft.discarded_quotes);
            }
        }
    }
    // LLInventoryModel::findUserDefinedCategoryUUIDForType (llinventorymodel.cpp):
    // a user lock keeps the folder in place; it does not redirect uploads (#1981).
    pub(crate) fn default_folder(world: &crate::world::World, prefs: &crate::ui::inventory::InventoryPreferences, kind: Kind) -> Uuid {
        use crate::world::inventory::actions;
        let folder = prefs.upload_folders[kind.folder_slot()];
        if actions::destination(&world.inventory, folder) {
            return folder;
        }
        actions::system(&world.inventory, kind.asset_type()).unwrap_or(world.inventory.root)
    }
    /// The demo server's upload prices. `texture-free` and the quick imports'
    /// `quick-texture…-free` play an account whose benefits make every upload
    /// free (L$0).
    pub fn demo_prices(&self) -> Prices {
        let free = self.demo_mode == "texture-free" || (self.demo_mode.starts_with("quick-texture") && self.demo_mode.ends_with("-free"));
        let (price, large) = if free { (0, 0) } else { (10, 40) };
        #[cfg(test)]
        let (price, large) = self.test_price.map_or((price, large), |cost| (cost, cost));
        Prices {
            texture: Some(price),
            large_texture: Some(large),
            sound: Some(price),
            animation: Some(price),
        }
    }
    pub fn total(&self, prices: &Prices) -> Option<i32> {
        self.estimate(prices).map(|estimate| estimate.cost)
    }

    fn estimate(&self, prices: &Prices) -> Option<Estimate> {
        // a checked draft that failed, or that is being read again (a save
        // its watch noticed): no price until it settles, so Pay never
        // leaves it out
        if self
            .entries
            .iter()
            .any(|e| self.choice.accepts(e) && e.selected && (matches!(e.status, Status::Error(_)) || e.reloading))
        {
            return None;
        }
        let mut total: i32 = 0;
        let mut sound_pieces = 0_usize;
        let mut splitting_sounds = false;
        let mut images = HashSet::new();
        for entry in self
            .entries
            .iter()
            .filter(|e| self.choice.accepts(e) && e.selected && matches!(e.status, Status::Ready))
        {
            let source = entry.source.as_ref()?;
            let options = self.options(entry);
            let count = if let Source::Sound(sound) = source {
                if !entry.sound.options.importable(sound, self.sound_limit) {
                    return None;
                }
                let pending = entry.sound.pending(sound).ok()?;
                sound_pieces = sound_pieces.checked_add(pending)?;
                splitting_sounds |= entry.sound.options.segment.is_some();
                i32::try_from(pending).ok()?
            } else {
                1
            };
            total = total.checked_add(count.checked_mul(match source {
                Source::Mesh(draft) => draft.quote.as_ref()?.cost,
                _ => prices.cost(source.kind(), source.dimensions(options))?,
            })?)?;
            if let Source::Material { images: textures, .. } = source {
                for (slot, image) in map_images(textures) {
                    let options = map_options(options, slot);
                    let key = image.upload_key(options);
                    if images.insert(key) && !self.uploaded.contains_key(&key) {
                        total = total.checked_add(prices.cost(
                            Kind::Texture,
                            import_texture::dimensions(image.pixels.width, image.pixels.height, options),
                        )?)?;
                    }
                }
            }
        }
        Some(Estimate {
            cost: total,
            sound_pieces: splitting_sounds.then_some(sound_pieces),
        })
    }
    pub fn has_shared_textures(&self) -> bool {
        let mut images = HashSet::new();
        self.entries
            .iter()
            .filter(|entry| self.choice.accepts(entry) && entry.selected && matches!(entry.status, Status::Ready))
            .any(|entry| {
                let Some(Source::Material { images: textures, .. }) = &entry.source else {
                    return false;
                };
                let options = self.options(entry);
                map_images(textures).any(|(slot, image)| {
                    let key = image.upload_key(map_options(options, slot));
                    !images.insert(key) || self.uploaded.contains_key(&key)
                })
            })
    }

    pub fn start(
        &mut self,
        world: &crate::world::World,
        prefs: &crate::ui::inventory::InventoryPreferences,
        permission_prefs: &Preferences,
        prices: &Prices,
    ) {
        self.start_leaving(world, prefs, permission_prefs, prices, None);
    }

    /// `start`, for an upload confirmed earlier: `left_out` holds the rows it
    /// could not read when it was confirmed.
    fn start_leaving(
        &mut self,
        world: &crate::world::World,
        prefs: &crate::ui::inventory::InventoryPreferences,
        permission_prefs: &Preferences,
        prices: &Prices,
        left_out: Option<Vec<Uuid>>,
    ) {
        if self.busy() {
            return;
        }
        if !self.folder_plan_ready(world) {
            self.message = aurora_i18n::tr!("import-invalid-request").into();
            return;
        }
        let Some(total) = self.total(prices) else {
            self.message = aurora_i18n::tr!("import-price-unavailable").into();
            return;
        };
        if total > 0 && world.balance.is_none_or(|balance| balance < total) {
            self.message = aurora_i18n::tr!("import-insufficient-balance").into();
            return;
        }
        if self
            .entries
            .iter()
            .filter(|e| self.choice.accepts(e) && e.selected && matches!(e.status, Status::Ready))
            .any(|entry| {
                entry.name.trim().is_empty()
                    || entry.name.len() > 63
                    || entry.description.len() > 127
                    || entry.name.contains('\0')
                    || entry.description.contains('\0')
                    || !crate::text_validation::Policy::PrintableNoPipe.accepts(&entry.name)
                    || !crate::text_validation::Policy::PrintableNoPipe.accepts(&entry.description)
                    || !crate::world::inventory::actions::destination(&world.inventory, entry.folder)
            })
        {
            self.message = aurora_i18n::tr!("import-invalid-request").into();
            return;
        }
        let mut images = HashSet::new();
        for entry in self
            .entries
            .iter()
            .filter(|e| self.choice.accepts(e) && e.selected && matches!(e.status, Status::Ready))
        {
            let Some(source) = &entry.source else {
                continue;
            };
            let options = self.options(entry);
            if let Source::Material { images: textures, .. } = source {
                for (slot, image) in map_images(textures) {
                    let options = map_options(options, slot);
                    let key = image.upload_key(options);
                    if images.insert(key) && !self.uploaded.contains_key(&key) {
                        self.queue.push_back(Step {
                            key,
                            entry: None,
                            kind: Kind::Texture,
                            folder: if self.folders.active() || !permission_prefs.use_default_folders {
                                entry.folder
                            } else {
                                Self::default_folder(world, prefs, Kind::Texture)
                            },
                            name: files::texture_names::upload_name(&entry.name, &image.name),
                            description: String::new(),
                            source: match &image.stored {
                                Some(stored) => Source::Stored(image.pixels.clone(), stored.clone()),
                                None => Source::Texture(image.pixels.clone()),
                            },
                            options,
                            sound_options: Default::default(),
                            cost: prices
                                .cost(
                                    Kind::Texture,
                                    import_texture::dimensions(image.pixels.width, image.pixels.height, options),
                                )
                                .unwrap_or(0),
                            permissions: permission_prefs.permissions_for(Kind::Texture),
                        });
                    }
                }
            }
            let count = if let Source::Sound(sound) = source {
                entry.sound.options.pieces(sound).unwrap_or(1)
            } else {
                1
            };
            for index in 0..count {
                let split = matches!(source, Source::Sound(_)) && entry.sound.options.segment.is_some();
                if split && entry.sound.completed_options == entry.sound.options && entry.sound.completed.contains(&index) {
                    continue;
                }
                let sound_options = sound::Options {
                    piece: split.then_some(index),
                    ..entry.sound.options
                };
                self.queue.push_back(Step {
                    key: if split { Uuid::new_v4() } else { entry.id },
                    entry: Some(entry.id),
                    kind: source.kind(),
                    folder: entry.folder,
                    name: if split {
                        sound::piece_name(&entry.name, index)
                    } else {
                        entry.name.clone()
                    },
                    description: entry.description.clone(),
                    source: source.clone(),
                    options,
                    sound_options,
                    cost: match source {
                        Source::Mesh(draft) => draft.quote.as_ref().map(|q| q.cost).unwrap_or(0),
                        _ => prices.cost(source.kind(), source.dimensions(options)).unwrap_or(0),
                    },
                    permissions: permission_prefs.permissions_for(source.kind()),
                });
            }
        }
        self.batch = 0;
        for entry in &mut self.entries {
            if self.choice.accepts(entry) && entry.selected && matches!(entry.status, Status::Ready) {
                self.batch += 1;
                entry.status = Status::Preparing;
                entry.unreadable = None;
                if entry.sound.completed_options != entry.sound.options {
                    entry.sound.completed.clear();
                    entry.sound.completed_options = entry.sound.options;
                }
            }
        }
        // the window's own upload (a quick import has `only`): the files it
        // could not read leave with it (`poll`)
        self.retire_unreadable = false;
        self.left_out = match left_out {
            Some(ids) => ids,
            None if self.only.is_none() => self.unreadable_rows(),
            None => Vec::new(),
        };
        self.check = stored::Check::Due;
        self.confirm = false;
        self.spent = 0;
        self.message.clear();
    }
    /// The rows of the window that could not be read: an upload of the
    /// window leaves them out. A row reloading may still read: its result,
    /// even a failure, stays to be seen.
    pub(super) fn unreadable_rows(&self) -> Vec<Uuid> {
        self.entries
            .iter()
            .filter(|entry| entry.source.is_none() && !entry.local && !entry.reloading && self.choice.accepts(entry))
            .map(|entry| entry.id)
            .collect()
    }
    pub fn cancel_remaining(&mut self) {
        self.pending_confirmed = None;
        self.folders.cancel();
        self.queue.clear();
        self.check = stored::Check::Done;
        // not sent yet, so not paid for: its worker's answer finds no step
        let encoding = self.encoding.take();
        self.current.take_if(|(request, _)| Some(*request) == encoding);
        for entry in &mut self.entries {
            if matches!(entry.status, Status::Preparing) {
                self.batch = self.batch.saturating_sub(1);
                entry.status = entry.unreadable.take().map_or(Status::Cancelled, Status::Error);
            }
        }
        // An in-flight paid upload runs to its confirmed result. Cancelling a
        // future step never discards the current server acknowledgement.
    }
    /// Takes back what the row's last failed preview said in the footer, if
    /// it still says it.
    fn clear_preview_message(&mut self, id: Uuid) {
        if let Some((_, error)) = self.message_preview.take_if(|(from, _)| *from == id)
            && error == self.message
        {
            self.message.clear();
        }
    }
    /// The same for what the row's last price request said.
    fn clear_quote_message(&mut self, id: Uuid) {
        if let Some((_, error)) = self.message_quote.take_if(|(from, _)| *from == id)
            && error == self.message
        {
            self.message.clear();
        }
    }
    pub fn restore_draft(&mut self, id: Uuid) {
        if self.busy() {
            return;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.source.is_some() && matches!(e.status, Status::Error(_)))
        {
            if let Some(Source::Mesh(draft)) = &mut entry.source {
                draft.invalidate_quote();
            }
            entry.status = Status::Ready;
            entry.selected |= std::mem::take(&mut entry.reselect);
            entry.preview_error = None;
            entry.preview_pending = false;
            entry.preview_generation += 1;
            if matches!(entry.source, Some(Source::Stored(..))) {
                // previewed again, so that a file still not the one imported
                // fails the row again
                entry.preview = None;
                entry.preview_alpha = None;
            }
            self.clear_preview_message(id);
        }
        // Keep the outcome/verification warning visible (`Entry::unsure`).
        // Restoring editing never sends a request; a new paid upload requires
        // confirmation.
    }
    pub fn uploaded(&mut self, request: Uuid, result: Result<Receipt, Error>) -> Option<aurora_net::inventory::InvItem> {
        if self.current.as_ref().is_none_or(|(id, _)| *id != request) {
            return None;
        }
        let (_, step) = self.current.take()?;
        match result {
            Ok(receipt) => {
                self.spent = self.spent.saturating_add(receipt.cost);
                let item = receipt.item.clone();
                if let Some(entry) = step.entry.and_then(|id| self.entries.iter_mut().find(|e| e.id == id)) {
                    if let Some(index) = step.sound_options.piece {
                        entry.sound.completed.insert(index);
                    }
                    entry.status = if self.queue.iter().any(|pending| pending.entry == Some(entry.id)) {
                        Status::Preparing
                    } else {
                        entry.unsure = None;
                        Status::Done(item.id)
                    };
                }
                self.uploaded.insert(step.key, receipt);
                Some(item)
            }
            Err(error) => {
                let unsure = matches!(error, Error::Unknown | Error::Uncertain(_) | Error::Verification);
                let reason = ui::error(error);
                if unsure {
                    let rows = self.rows_of(&step);
                    for entry in self.entries.iter_mut().filter(|e| rows.contains(&e.id)) {
                        entry.unsure = Some(reason.clone());
                    }
                }
                self.step_failed(&step, reason);
                None
            }
        }
    }
    pub(crate) fn uploading_entry(&self, request: Uuid) -> Option<Uuid> {
        self.current
            .as_ref()
            .filter(|(id, _)| *id == request)
            .and_then(|(_, step)| step.entry)
    }
    /// One entry's own fee, for its queue row: a mesh's quoted cost (None
    /// until calculated), the pieces of a cut sound, a material's maps not
    /// uploaded yet. Shared maps are counted once only in `total`.
    pub fn entry_cost(&self, entry: &Entry, prices: &Prices) -> Option<i32> {
        let source = entry.source.as_ref()?;
        let options = self.options(entry);
        let count = if let Source::Sound(sound) = source {
            i32::try_from(entry.sound.pending(sound).ok()?).ok()?
        } else {
            1
        };
        let mut cost = count.checked_mul(match source {
            Source::Mesh(draft) => draft.quote.as_ref()?.cost,
            _ => prices.cost(source.kind(), source.dimensions(options))?,
        })?;
        if let Source::Material { images, .. } = source {
            for (slot, image) in map_images(images) {
                // the key `start` keeps the receipt under
                let options = map_options(options, slot);
                if !self.uploaded.contains_key(&image.upload_key(options)) {
                    let size = import_texture::dimensions(image.pixels.width, image.pixels.height, options);
                    cost = cost.checked_add(prices.cost(Kind::Texture, size)?)?;
                }
            }
        }
        Some(cost)
    }
    fn fail(&mut self, entry: Option<Uuid>, reason: String) {
        if let Some(entry) = entry.and_then(|id| self.entries.iter_mut().find(|e| e.id == id)) {
            entry.failed(reason.clone());
        }
        self.message = reason;
        self.cancel_remaining();
    }
    /// A step that could not be encoded or uploaded. do_bulk_upload
    /// (llviewermenufile.cpp) saves each material on its own, so a free
    /// material or free map that fails only fails the materials that need it;
    /// a paid step stops the batch.
    fn step_failed(&mut self, step: &Step, reason: String) {
        let material_map = step.kind == Kind::Texture && step.entry.is_none();
        let continues = step.cost == 0 && (step.kind == Kind::Material || material_map);
        if material_map || continues {
            self.fail_material_batch_step(step, reason.clone());
        }
        if !continues {
            self.fail(step.entry, reason);
        }
    }
    /// The current step's encoded asset: its upload command, or the step fails
    /// like an upload refusal (a free map or material fails alone).
    fn encoded(&mut self, result: Result<Vec<u8>, String>) -> Option<aurora_net::NetCommand> {
        match result {
            Ok(data) => {
                let (request, step) = self.current.as_ref()?;
                if let Some(entry) = step.entry.and_then(|id| self.entries.iter_mut().find(|e| e.id == id)) {
                    entry.status = Status::Uploading;
                }
                Some(aurora_net::NetCommand::UploadAsset {
                    request: *request,
                    upload: Request {
                        kind: step.kind,
                        folder: step.folder,
                        name: step.name.clone(),
                        description: step.description.clone(),
                        expected_cost: step.cost,
                        permissions: step.permissions,
                        data,
                    },
                })
            }
            Err(error) => {
                let (_, step) = self.current.take()?;
                log::warn!("import: {} could not be encoded: {error}", step.name);
                self.step_failed(&step, error);
                None
            }
        }
    }
    /// The rows that a step uploads for: its own, or every material still
    /// waiting for the map.
    fn rows_of(&self, step: &Step) -> Vec<Uuid> {
        if let Some(entry) = step.entry {
            vec![entry]
        } else if step.kind == Kind::Texture {
            self.entries
                .iter()
                .filter_map(|entry| {
                    if !matches!(entry.status, Status::Preparing) {
                        return None;
                    }
                    // The same effective image limit as the map's step in `start`.
                    let options = self.options(entry);
                    let needs_the_map = matches!(
                        &entry.source,
                        Some(Source::Material { images, .. })
                            if map_images(images).any(|(slot, image)| image.upload_key(map_options(options, slot)) == step.key)
                    );
                    needs_the_map.then_some(entry.id)
                })
                .collect()
        } else {
            Vec::new()
        }
    }
    fn fail_material_batch_step(&mut self, step: &Step, reason: String) {
        let failed = self.rows_of(step);
        for entry in &mut self.entries {
            if failed.contains(&entry.id) {
                entry.failed(reason.clone());
            }
        }
        self.queue
            .retain(|pending| !pending.entry.is_some_and(|entry| failed.contains(&entry)));
        self.message = reason;
    }
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        jobs: &crate::scene::jobs::Jobs,
        world: &crate::world::World,
        prefs: &crate::ui::inventory::InventoryPreferences,
    ) -> Vec<aurora_net::NetCommand> {
        let mut commands = Vec::new();
        self.sync_folder_plan(world);
        if let Some(command) = self.next_import_folder(world) {
            commands.push(command);
        }
        // Retire only acknowledged uploads. Local previews and drafts that
        // failed, were cancelled or were not selected remain available.
        for index in (0..self.entries.len()).rev() {
            if !self.entries[index].local && matches!(self.entries[index].status, Status::Done(_)) {
                jobs.discard(self.entries.remove(index));
                self.retire_unreadable = true;
            }
        }
        // a file that could not be read (an unsupported type dropped with the
        // others) can never upload: it leaves with the upload it was left out
        // of once that is over and sent something, never while the rest of
        // it is still going (its row says why it was left out until then).
        // A toolbar quick import's upload, and a row the user reloads, leave
        // them. A reloading row shows Preparing (`load_again`): its own
        // reload is not the upload.
        let uploading = self
            .entries
            .iter()
            .any(|entry| !entry.reloading && matches!(entry.status, Status::Preparing | Status::Uploading));
        if !self.left_out.is_empty() && !self.busy() && !uploading {
            let left_out: HashSet<Uuid> = std::mem::take(&mut self.left_out).into_iter().collect();
            if std::mem::take(&mut self.retire_unreadable) {
                for index in (0..self.entries.len()).rev() {
                    let entry = &self.entries[index];
                    if left_out.contains(&entry.id) && entry.source.is_none() && !entry.local && !entry.reloading {
                        jobs.discard(self.entries.remove(index));
                    }
                }
            }
        }
        // a file that could not be read at all (an unsupported type) has
        // nothing to upload: it never stays checked, so it never holds back
        // the price and the upload of the rest of the batch (`estimate`)
        for entry in self.entries.iter_mut().filter(|entry| entry.source.is_none()) {
            entry.selected = false;
        }
        if self.active.is_some_and(|id| self.entries.iter().all(|entry| entry.id != id)) {
            self.active = self.entries.iter().find(|entry| self.choice.accepts(entry)).map(|entry| entry.id);
        }
        // the footer says nothing of a row taken out by any way
        if let Some((id, _)) = self.message_preview
            && self.entries.iter().all(|entry| entry.id != id)
        {
            self.clear_preview_message(id);
        }
        if let Some((id, _)) = self.message_quote
            && self.entries.iter().all(|entry| entry.id != id)
        {
            self.clear_quote_message(id);
        }
        // animations bound with a timing changed meanwhile, bound again below
        let mut rebind = Vec::new();
        while let Ok(worker) = self.rx.try_recv() {
            match worker {
                Worker::Loaded(request, mut entries) if self.pending_files == Some(request) => {
                    self.pending_files = None;
                    self.pending_picker = None;
                    let loaded_choice = self.pending_file_choice.take();
                    let batch_folder = Self::batch_folder(world, self.load_preferences.batch_folder);
                    for entry in &mut entries {
                        if entry.source.is_none() {
                            entry.load_choice = loaded_choice;
                        }
                        // A file loaded asynchronously follows the latest shared
                        // limit, unless it already carries an explicit override.
                        entry.sync_image_size(self.load_preferences.limit_texture_size);
                        if let Some(source) = &entry.source {
                            entry.folder = if self.folders.active() || self.load_preferences.use_default_folders {
                                Self::default_folder(world, prefs, source.kind())
                            } else {
                                batch_folder
                            };
                        }
                    }
                    if let Some(entry) = entries.iter().find(|e| e.from_live && self.choice.accepts(e)) {
                        self.active = Some(entry.id);
                    }
                    if self.active.is_none() {
                        self.active = entries.iter().find(|e| self.choice.accepts(e)).map(|e| e.id);
                    }
                    // The texture picker has no room for a file's error: its
                    // local previews are shown in the importer, with the reason.
                    let failed = std::mem::take(&mut self.picker_files)
                        .then(|| entries.iter().find(|e| matches!(e.status, Status::Error(_))).map(|e| e.id))
                        .flatten();
                    // a folder of the same name as one already here keeps its own root
                    let sources = self.source_roots();
                    self.folders.roots.keep_sources(&sources);
                    files::unique_roots(&self.entries, &self.folders.roots.names_in_use(), &mut entries);
                    self.quick_loaded(request, &entries);
                    self.entries.extend(entries);
                    self.release_pixels(jobs);
                    self.sync_folder_plan(world);
                    demo::apply_quotes(ctx, &mut self.entries);
                    if let Some(id) = failed {
                        self.open(Choice::Local);
                        self.active = Some(id);
                    }
                }
                Worker::LiveUpdated(id, source, updated, digest, explicit) => {
                    self.live.applying.remove(&source);
                    let held = self.entries.iter().find(|e| e.id == id).is_some_and(|e| self.live_held(e));
                    // Import in the LiveMesh window takes them even when
                    // the row does not follow on its own; never a row now
                    // detached from that object
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && !held
                        && entry.live_source == Some(source)
                        && (entry.live_follow || explicit)
                    {
                        live::follow(entry, *updated, digest, &mut self.discarded_quotes, jobs);
                    } else {
                        // left: what these levels were read from is no
                        // longer awaited for the row, nor held unverified
                        self.live.awaiting.remove(&source);
                        self.live.unverified.remove(&source);
                    }
                }
                Worker::Reloaded(id, result) => {
                    let cutoff = self.reset_cutoffs.remove(&id);
                    // the files chosen during the reset, for the new draft
                    let (replay, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.after_reset)
                        .into_iter()
                        .partition(|reply| matches!(reply, Worker::MeshFile(row, ..) if *row == id));
                    self.after_reset = kept;
                    // a row reloaded while a price is being confirmed or an
                    // upload goes on stays unchecked: the amount the user is
                    // asked to pay, or already approved, never grows by itself
                    let may_check = !self.confirm && !self.busy();
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                        entry.resetting = false;
                        entry.reloading = false;
                        // the files asked before the reset stay left, on the
                        // draft it installs and on the one kept when it fails
                        if let Some(cutoff) = cutoff
                            && let Some(Source::Mesh(draft)) = &mut entry.source
                        {
                            for done in &mut draft.file_done {
                                *done = (*done).max(cutoff);
                            }
                        }
                        // a reload the watch started (not the Reload button)
                        let auto = entry.watch.as_mut().is_some_and(|watch| std::mem::take(&mut watch.auto));
                        match result {
                            Ok(mut loaded) if entry.material_index < loaded.len() || (loaded.len() == 1 && loaded[0].id == id) => {
                                let index = if loaded.len() == 1 && loaded[0].id == id {
                                    0
                                } else {
                                    entry.material_index
                                };
                                let mut updated = loaded.remove(index);
                                // the file requests the old draft numbered go
                                // on in the new one: a reply it would have
                                // dropped stays dropped, and after a reset so
                                // does every reply asked before it
                                let mut counters = None;
                                let mut shape = None;
                                if let Some(Source::Mesh(draft)) = &mut entry.source {
                                    draft.invalidate_quote();
                                    self.discarded_quotes.append(&mut draft.discarded_quotes);
                                    counters = Some((draft.file_asked, draft.file_done));
                                    // a collision file chosen during the reset
                                    // brings its shape to the new draft (it has
                                    // the default one), whether its reply came
                                    // already, comes later or fails; another
                                    // shape chosen since leaves it behind
                                    let slot = mesh::Draft::file_slot(4);
                                    if cutoff.is_some_and(|cutoff| draft.file_asked[slot] > cutoff)
                                        && matches!(draft.options.physics_source, 5 | 8)
                                    {
                                        shape = Some(draft.options.physics_source);
                                    }
                                }
                                if let Some(Source::Mesh(draft)) = &mut updated.source {
                                    if let Some((asked, done)) = counters {
                                        for slot in 0..asked.len() {
                                            draft.file_asked[slot] = draft.file_asked[slot].max(asked[slot]);
                                            draft.file_done[slot] = draft.file_done[slot].max(done[slot]);
                                        }
                                    }
                                    if let Some(cutoff) = cutoff {
                                        for done in &mut draft.file_done {
                                            *done = (*done).max(cutoff);
                                        }
                                    }
                                    if let Some(shape) = shape {
                                        draft.options.physics_source = shape;
                                    }
                                }
                                // a row whose first load failed was never
                                // checked (Imports::poll): its first good
                                // load joins the next upload, as a fresh row
                                // would, unless one is being confirmed or runs
                                if may_check && entry.source.is_none() && !entry.local {
                                    entry.selected = true;
                                }
                                // its automatic folder was planned without a
                                // type ("Other" by type): plan it again, a
                                // folder the user chose stays
                                if entry.source.is_none()
                                    && entry.upload_path == Some(self.folders.roots.layout_path(entry, self.folders.layout))
                                {
                                    entry.upload_path = None;
                                }
                                jobs.discard(entry.source.take());
                                entry.source = updated.source.take();
                                // a row whose first load failed takes the
                                // preferences of its first good one for
                                // Reset settings; a row loaded before keeps
                                // its own
                                if entry.loaded_with.is_none() {
                                    entry.loaded_with = updated.loaded_with.take();
                                }
                                entry.material_map_requests = [None; 4];
                                entry.sound = std::mem::take(&mut updated.sound);
                                entry.status = Status::Ready;
                                entry.preview = None;
                                entry.preview_generation += 1;
                                entry.preview_pending = false;
                                entry.preview_error = None;
                                entry.model = None;
                                entry.player = Default::default();
                                entry.empty_alpha = updated.empty_alpha;
                                // the files the source reads now (a map
                                // renamed in the document)
                                entry.dependencies = std::mem::take(&mut updated.dependencies);
                                // what it was made from, stamped on the
                                // worker before the read
                                entry.read_stamp = std::mem::take(&mut updated.read_stamp);
                                entry.fingerprint = updated.fingerprint.take();
                                entry.scanned = None;
                                let old = entry.watch.take();
                                // A watched reload keeps the stamp it noticed,
                                // a manual one the stamp taken before its
                                // files were read: never one taken after,
                                // which would hide a save made meanwhile. A
                                // file found while reading has a stamp only
                                // if saved well before the read
                                // (`local::stamp_since`), else the next check
                                // loads it again. Nothing is asked of the disk
                                // here.
                                let kept = match &old {
                                    Some(watch) if auto => watch.stamp.clone(),
                                    _ => entry.read_stamp.clone(),
                                };
                                // an ordinary row's loader gives no watch:
                                // Refresh keeps one, over the files the
                                // reloaded source reads
                                let paths = files::watch_paths(entry);
                                entry.watch = updated.watch.take().or_else(|| old.map(|_| local::Watch::new(paths, &kept)));
                                if let Some(watch) = &mut entry.watch {
                                    watch.baseline(&kept);
                                }
                                entry.sync_image_size(self.load_preferences.limit_texture_size);
                            }
                            Ok(_) => entry.status = Status::Error(aurora_i18n::tr!("import-reload-material-count").into()),
                            // A file still being written fails to read or
                            // decode: the local preview keeps its last good
                            // version and tries again at the next check
                            // (LLLocalBitmap::updateSelf), and only shows the
                            // error once the retries are spent. A press on
                            // Reload shows its error at once.
                            Err(_)
                                if auto
                                    && entry.local_live
                                    && entry.source.is_some()
                                    && entry.watch.as_mut().is_some_and(local::Watch::failed) =>
                            {
                                entry.status = Status::Ready;
                            }
                            Err(error) => entry.status = Status::Error(error),
                        }
                    }
                    if matches!(
                        self.entries.iter().find(|entry| entry.id == id),
                        Some(Entry { status: Status::Ready, .. })
                    ) {
                        self.clear_preview_message(id);
                    }
                    self.release_pixels(jobs);
                    for reply in replay {
                        let _ = self.tx.send(reply);
                    }
                }
                Worker::Encoded(request, result) if self.current.as_ref().is_some_and(|(id, _)| *id == request) => {
                    self.encoding = None;
                    match result {
                        Err(error @ stored::Unread::Held(_)) => self.held(&error),
                        result => commands.extend(self.encoded(result.map_err(String::from))),
                    }
                }
                Worker::Preview(id, generation, pixels, alpha) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) {
                        entry.preview_pending = false;
                        entry.preview = Some(ctx.load_texture(format!("import_{id}"), pixels, egui::TextureOptions::LINEAR));
                        entry.preview_alpha =
                            alpha.map(|alpha| ctx.load_texture(format!("import_alpha_{id}"), alpha, egui::TextureOptions::LINEAR));
                    }
                }
                Worker::MaterialPreviews(id, generation, previews) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) {
                        for (slot, preview) in previews.into_iter().enumerate() {
                            entry.material_previews[slot] = preview.map(|(key, pixels)| {
                                if let Some((old_key, handle)) = &entry.material_previews[slot]
                                    && *old_key == key
                                {
                                    let mut handle = handle.clone();
                                    handle.set(pixels, egui::TextureOptions::LINEAR);
                                    (key, handle)
                                } else {
                                    (
                                        key,
                                        ctx.load_texture(format!("import_{id}_map_{slot}"), pixels, egui::TextureOptions::LINEAR),
                                    )
                                }
                            });
                        }
                    }
                }
                Worker::MaterialLargePreview(id, generation, slot, key, pixels) => {
                    if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                        entry.material_large_pending[slot] = false;
                        if pixels.is_none() {
                            entry.material_large_failed[slot] = Some((key, generation));
                        }
                        if self.preview_zoom == Some((id, slot))
                            && entry.preview_generation == generation
                            && matches!(&entry.source, Some(Source::Material { images, .. }) if images[slot].as_ref().is_some_and(|image| image.key == key))
                            && let Some(pixels) = pixels
                        {
                            entry.material_large_previews[slot] = Some((
                                key,
                                generation,
                                ctx.load_texture(format!("import_{id}_large_map_{slot}"), pixels, egui::TextureOptions::LINEAR),
                            ));
                        } else {
                            jobs.discard(pixels);
                        }
                    } else {
                        jobs.discard(pixels);
                    }
                }
                Worker::AnimationModel(generation, result) => {
                    self.complete_animation_model(generation, result);
                }
                Worker::Model(id, generation, model, prepared, floor) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) {
                        ui::remember_floor(ctx, &model, floor);
                        entry.preview_pending = false;
                        entry.model = Some(model);
                        entry.model_generation = Some(generation);
                        entry.preview_not_before = None;
                        if let Some(Source::Mesh(draft)) = &mut entry.source
                            && draft.prepared.is_none()
                        {
                            if let Some(prepared) = &prepared {
                                draft.inspector.prepared(prepared);
                            }
                            draft.prepared = prepared;
                        }
                    }
                }
                Worker::Unreadable(id, generation, error) => self.unreadable(id, generation, error),
                Worker::Checked(request, failed) => self.checked(request, failed),
                Worker::PreviewFailed(id, generation, error) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && e.preview_generation == generation) {
                        entry.preview_pending = false;
                        entry.preview_not_before = None;
                        if let Some(Source::Mesh(draft)) = &mut entry.source {
                            draft.inspector.push(&error, true);
                        }
                        entry.preview_error = Some(error.clone());
                        self.message_preview = Some((id, error.clone()));
                        self.message = error;
                    }
                }
                Worker::Local(id, generation, result) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                        if generation == entry.preview_generation {
                            match result {
                                Ok(prepared) => {
                                    self.local_uploads.push(prepared);
                                    self.read_at_last(id);
                                }
                                Err(error) => {
                                    entry.local_pending = false;
                                    entry.local_failed_generation = Some(generation);
                                    self.message = error;
                                }
                            }
                        } else {
                            entry.local_outdated(generation);
                        }
                    }
                }
                Worker::Watch(id, stamp) => {
                    let mut changed = false;
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && let Some(watch) = &mut entry.watch
                    {
                        watch.pending = false;
                        // Refresh automatically turned off while the check
                        // ran: nothing reloads (Reload still does)
                        changed = entry.local_live
                            && (stamp != watch.stamp || (entry.source.is_none() && stamp.iter().all(|(_, value)| value.is_some())));
                    }
                    // A change whose reload cannot start now (one already
                    // running) stays unseen and is noticed again at the next
                    // check, instead of being lost.
                    if changed
                        && self.reload(id, jobs, ctx)
                        && let Some(watch) = self.entries.iter_mut().find(|e| e.id == id).and_then(|e| e.watch.as_mut())
                    {
                        // An empty stamp is a retry of a failed reload; any
                        // other is a new change, with its own retries.
                        if !watch.stamp.is_empty() {
                            watch.failures = 0;
                        }
                        watch.stamp = stamp;
                        watch.auto = true;
                    }
                }
                Worker::Remote(asset, image) => self.cached_map(asset, image),
                Worker::Map(id, request, slot, result, read) => {
                    if let Some(entry) = self
                        .entries
                        .iter_mut()
                        .find(|entry| entry.id == id && entry.material_map_requests.get(slot).copied().flatten() == Some(request))
                    {
                        entry.material_map_requests[slot] = None;
                        entry.sync_image_size(self.load_preferences.limit_texture_size);
                        let Some(Source::Material { value, images }) = &mut entry.source else {
                            continue;
                        };
                        match result {
                            Ok(Some(image)) => {
                                if let Some(path) = &image.path {
                                    // a row of the queue keeps what it read,
                                    // for Refresh turned on later
                                    if entry.local || entry.watch.is_some() {
                                        local::Watch::add(&mut entry.watch, &mut entry.read_stamp, path.clone(), &read);
                                    } else {
                                        entry.read_stamp = local::merge(&read, &entry.read_stamp);
                                    }
                                }
                                images[slot] = Some(image);
                                maps::set(value, slot, None);
                                entry.preview_generation += 1;
                                entry.model = None;
                                entry.preview_error = None;
                            }
                            Ok(None) => {}
                            Err(error) => self.message = error,
                        }
                    }
                }
                Worker::MeshPrepared(id, request, result) => {
                    // the request alone says the reply is still wanted: every
                    // change to what is sent retires it (invalidate_quote),
                    // while a change of view only (a level, the physics or
                    // weights shown) starts a new preview generation and
                    // must not leave the fee asking for ever (round 14 grid
                    // test: the land impact stayed on "Asking")
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && let Some(Source::Mesh(draft)) = &mut entry.source
                        && draft.pending == Some(request)
                    {
                        log::info!(
                            "import fee: {} prepared ({request}): {}",
                            entry.name,
                            match &result {
                                Ok((_, Some(_))) => "sent to Second Life",
                                Ok((_, None)) => "degenerate triangles, not sent",
                                Err(_) => "failed",
                            }
                        );
                        match result {
                            Ok((prepared, upload)) => {
                                draft.inspector.prepared(&prepared);
                                draft.prepared = Some(prepared);
                                entry.model = None;
                                if let Some(upload) = upload {
                                    commands.push(aurora_net::NetCommand::QuoteMesh { request, upload });
                                } else {
                                    draft.pending = None;
                                }
                            }
                            Err(error) => {
                                draft.pending = None;
                                draft.inspector.push(&error, true);
                                draft.quote_error = Some(error.clone());
                                self.message_quote = Some((id, error.clone()));
                                self.message = error;
                            }
                        }
                    }
                }
                Worker::MeshFile(id, level, request, result) => {
                    // while a reset runs, a file asked before it is left (it
                    // would change the draft about to be replaced, its path
                    // included) and one asked since waits for the draft it
                    // installs
                    if let Some(cutoff) = self.reset_cutoffs.get(&id).copied() {
                        if request > cutoff {
                            self.after_reset.push(Worker::MeshFile(id, level, request, result));
                        } else {
                            log::info!("import: a file asked before Reset settings dropped");
                        }
                        continue;
                    }
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && let Some(Source::Mesh(draft)) = &mut entry.source
                    {
                        if !draft.takes_file(level, request) {
                            // a newer file was asked for or came back first
                            log::info!("import: an earlier file's reply dropped, a newer one was asked");
                            continue;
                        }
                        match result {
                            // another collision shape chosen while the file
                            // loaded (Hull meanwhile): the late file is left,
                            // and so is its failure, which is about a shape
                            // no longer used
                            _ if level >= 4 && draft.options.physics_source != if level == 8 { 8 } else { 5 } => {
                                log::info!("import: collision file reply dropped, another shape is chosen now");
                            }
                            Ok((scene, images, path, read)) => {
                                draft.invalidate();
                                if level == 3 {
                                    let triangles = scene.models.iter().map(aurora_assets::import_mesh::Model::triangles).sum::<usize>();
                                    let targets = mesh::default_lod_targets(triangles, mesh::minimum_lod_triangles(&scene));
                                    for (i, lod) in draft.lods.iter_mut().enumerate() {
                                        if lod.file.as_ref().is_some_and(|file| file.models.len() != scene.models.len()) {
                                            lod.file = None;
                                            lod.path = None;
                                            lod.source = mesh::LodSource::Legacy;
                                        }
                                        lod.triangles = targets[i];
                                    }
                                    draft.lods[3].file = None;
                                    draft.lods[3].path = Some(path.clone());
                                    draft.lods[3].source = mesh::LodSource::File;
                                    draft.inspector.avatar = Arc::new(mesh::inspector::Avatar::new(&scene));
                                    draft.scene = scene;
                                    draft.clamp_scale();
                                    draft.images = images;
                                    entry.path = path;
                                    entry.from_live = false;
                                    // a file of the person's own for High: the row
                                    // leaves its Blender object, so a stream or a
                                    // reply already on its way never puts the
                                    // object back over the file
                                    entry.live_source = None;
                                    entry.live_follow = false;
                                } else if level < 4 {
                                    draft
                                        .inspector
                                        .lod_avatars
                                        .insert(level, Arc::new(mesh::inspector::Avatar::new(&scene)));
                                    draft.lods[level].file = Some(scene);
                                    draft.lods[level].path = Some(path);
                                    draft.lods[level].source = mesh::LodSource::File;
                                    // its file's triangles are a ceiling for
                                    // the levels under it
                                    draft.fit_lod_targets();
                                } else {
                                    draft.physics_file = Some(scene);
                                    draft.physics_path = Some(path);
                                    draft.physics_preset = level == 8;
                                    draft.options.physics_source = if level == 8 { 8 } else { 5 };
                                }
                                if let Some(error) = entry.invalidate_preview()
                                    && self.message == error
                                {
                                    self.message.clear();
                                }
                                // the new file as it was before its read, and
                                // the files it reads in turn; one the row also
                                // read with another stamp is held in two
                                // versions (`local::merge`)
                                entry.read_stamp = local::merge(&entry.read_stamp, &read);
                                if entry.local {
                                    let live = entry.local_live;
                                    let kept = entry.watch.as_ref().map(|watch| watch.stamp.clone());
                                    files::localize(std::slice::from_mut(entry), &self.load_preferences);
                                    entry.local_live = live;
                                    // the files watched before keep their
                                    // stamps, the new one the stamp taken
                                    // before its read
                                    if let (Some(watch), Some(kept)) = (&mut entry.watch, kept) {
                                        watch.baseline(&local::merge(&kept, &read));
                                    }
                                } else {
                                    // a queued row's Refresh watches the new file too
                                    files::rewatch(entry, &read);
                                }
                            }
                            Err(error) => {
                                // a preset that did not load: My preset has
                                // no file of its own
                                if level == 8 {
                                    draft.physics_preset = false;
                                }
                                self.message = error;
                            }
                        }
                    }
                }
                Worker::FileAsked(id, level, request) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && let Some(Source::Mesh(draft)) = &mut entry.source
                    {
                        let slot = mesh::Draft::file_slot(level);
                        draft.file_asked[slot] = draft.file_asked[slot].max(request);
                    }
                }
                Worker::PresetMissing(id, request) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                        && let Some(Source::Mesh(draft)) = &mut entry.source
                        && draft.takes_file(8, request)
                    {
                        // the file kept (one loaded before) is not My
                        // preset's: it was retired when the load was asked
                        log::info!("import: no file saved as My preset to load");
                        draft.physics_preset = false;
                    }
                }
                Worker::Audio(request, entry, clip, duration) if self.play_request == Some(request) => {
                    self.playback.push(Playback::Audio { entry, clip, duration })
                }
                Worker::AudioFailed(request, id) if self.play_request == Some(request) => {
                    self.play_request = None;
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                        entry.sound.preparing = false;
                    }
                }
                // bound with a timing the row no longer has (a loop end or a
                // ramp dragged while the bind ran): bound again with the
                // timing it has now, never played with the old one
                Worker::Animation(request, id, animation)
                    if self.play_request == Some(request)
                        && self.entries.iter().any(|e| {
                            e.id == id
                                && matches!(&e.source, Some(Source::Animation { animation: now, .. })
                                    if animation::metadata(now) != animation::metadata(&animation.anim))
                        }) =>
                {
                    rebind.push(id);
                }
                Worker::Animation(request, id, animation) if self.play_request == Some(request) => {
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                        entry.player.request = Some(request);
                        entry.player.bound = Some(animation);
                        let at = entry.player.resume_at.take().unwrap_or(0.0);
                        entry.player.seek(at);
                        entry.player.playing = true;
                    }
                }
                // Closing a picker retires its request immediately. A decode
                // already in progress may still finish; release it off-frame.
                Worker::Loaded(_, entries) => jobs.discard(entries),
                _ => {}
            }
        }
        for id in rebind {
            self.play(id, jobs, ctx, world.avatar_lib.rig.clone());
        }
        self.restore_animation_model(jobs, ctx, world.avatar_lib.clone());
        self.sync_animation_models();
        if self.current.is_none()
            && self.files_checked(jobs, ctx)
            && let Some(mut step) = self.queue.pop_front()
        {
            if let Source::Mesh(draft) = &step.source {
                if let Some(quote) = &draft.quote {
                    let request = Uuid::new_v4();
                    commands.push(aurora_net::NetCommand::UploadMesh {
                        request,
                        token: quote.token,
                    });
                    if let Some(entry) = step.entry.and_then(|id| self.entries.iter_mut().find(|e| e.id == id)) {
                        entry.status = Status::Uploading;
                    }
                    self.current = Some((request, step));
                } else {
                    self.fail(step.entry, aurora_i18n::tr!("import-price-unavailable").into());
                }
                return commands;
            }
            if let Source::Material { value, images } = &mut step.source {
                let mut ids = [
                    value.base_color_texture,
                    value.normal_texture,
                    value.metallic_roughness_texture,
                    value.emissive_texture,
                ];
                for (slot, image) in images.iter().enumerate() {
                    if let Some(image) = image
                        && image.asset.is_none()
                    {
                        let Some(receipt) = self.uploaded.get(&image.upload_key(map_options(step.options, slot))) else {
                            let reason = aurora_i18n::tr!("import-unverified").into();
                            if step.cost == 0 {
                                self.fail_material_batch_step(&step, reason);
                            } else {
                                self.fail(step.entry, reason);
                            }
                            return commands;
                        };
                        ids[slot] = Some(receipt.item.asset_id);
                    }
                }
                value.base_color_texture = ids[0];
                value.normal_texture = ids[1];
                value.metallic_roughness_texture = ids[2];
                value.emissive_texture = ids[3];
            }
            let source = step.source.clone();
            let options = step.options;
            let sound_options = step.sound_options;
            let request = Uuid::new_v4();
            let tx = self.tx.clone();
            let wake = ctx.clone();
            jobs.execute(move || {
                let result = files::encode(&source, options, sound_options);
                let _ = tx.send(Worker::Encoded(request, result));
                wake.request_repaint();
            });
            self.encoding = Some(request);
            self.current = Some((request, step));
        }
        commands
    }
    pub fn request_preview(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id) else {
            return;
        };
        let Some(source @ (Source::Texture(_) | Source::Stored(..))) = &entry.source else {
            return;
        };
        let turn = self.preview_turn(source, ctx);
        let source = match source {
            Source::Stored(_, stored) => Err(stored.clone()),
            Source::Texture(pixels) => Ok(pixels.clone()),
            _ => return,
        };
        let options = self.options(entry);
        let tx = self.tx.clone();
        let wake = ctx.clone();
        let generation = entry.preview_generation;
        let entry = self.entries.iter_mut().find(|e| e.id == id).expect("entry exists");
        entry.preview_error = None;
        let Some(turn) = turn else {
            // the window asks again for a row with no preview
            entry.preview = None;
            entry.preview_alpha = None;
            return;
        };
        entry.preview_pending = true;
        entry.preview_job_generation = generation;
        self.clear_preview_message(id);
        jobs.execute(move || {
            let reply = match source.or_else(|stored| stored.read()) {
                Err(error) => Worker::Unreadable(id, generation, error),
                Ok(pixels) => match import_texture::prepare(&pixels, options) {
                    Err(error) => Worker::PreviewFailed(id, generation, error.to_string()),
                    Ok(image) => {
                        let size = [image.width as usize, image.height as usize];
                        let rgba = crate::scene::jobs::to_rgba(image.components, &image.data, size[0] * size[1]);
                        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                        let alpha = matches!(image.components, 2 | 4).then(|| alpha_picture(size, &rgba));
                        Worker::Preview(id, generation, pixels, alpha)
                    }
                },
            };
            drop(turn);
            let _ = tx.send(reply);
            wake.request_repaint();
        });
    }
    pub fn play(&mut self, id: Uuid, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context, rig: Arc<crate::scene::anim::Rig>) {
        let Some(source) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.source.clone()) else {
            return;
        };
        let request = Uuid::new_v4();
        // the piece shown, or the whole part kept
        let sound_options = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| match &source {
                Source::Sound(sound) => entry.sound.preview_options(sound),
                _ => entry.sound.options,
            })
            .unwrap_or_default();
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.player.started = true;
            entry.sound.preparing = matches!(source, Source::Sound(_));
        }
        // a row whose rebinding this request replaces starts over next time
        for entry in self.entries.iter_mut().filter(|entry| entry.id != id) {
            entry.player.resume_at = None;
        }
        self.play_request = Some(request);
        self.play_owner = Some(id);
        if let Some(entry) = self.entries.iter().find(|entry| entry.id == id)
            && let (Some(Source::Animation { animation, .. }), Some(bound)) = (&entry.source, &entry.player.bound)
            && animation::metadata(animation) == animation::metadata(&bound.anim)
        {
            let _ = self.tx.send(Worker::Animation(request, id, bound.clone()));
            ctx.request_repaint();
            return;
        }
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            match source {
                Source::Sound(sound) => match sound_options.render(&sound) {
                    Ok(preview) => {
                        let duration = preview.duration();
                        let _ = tx.send(Worker::Audio(
                            request,
                            id,
                            aurora_audio::SoundClip::from_pcm(&preview.mono, 1, sound::RATE),
                            duration,
                        ));
                    }
                    Err(error) => {
                        log::warn!("import: no sound preview: {error}");
                        let _ = tx.send(Worker::AudioFailed(request, id));
                    }
                },
                Source::Animation { animation, .. } => {
                    let _ = tx.send(Worker::Animation(
                        request,
                        id,
                        Arc::new(crate::scene::anim::BoundAnim::bind((*animation).clone(), &rig)),
                    ));
                }
                _ => {}
            }
            wake.request_repaint();
        });
    }
}

/// The alpha channel of straight RGBA pixels as an opaque grey picture:
/// white where the image is solid, black where it is clear.
fn alpha_picture(size: [usize; 2], rgba: &[u8]) -> egui::ColorImage {
    let grey: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[3]).collect();
    egui::ColorImage::from_gray(size, &grey)
}
