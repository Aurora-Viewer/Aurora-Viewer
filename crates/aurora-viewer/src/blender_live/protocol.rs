// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llselectmgr.cpp, newview/llselectmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/vjlocalmesh.cpp
//     Copyright (C) 2022, Vaalith Jinn
//     Authors: Vaalith Jinn
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Bounded, versioned rest-mesh snapshots. No file paths or simulator assets
//! are accepted. Skinning uses the normal local mesh pipeline (VJLocalMeshObject,
//! indra/newview/vjlocalmesh.cpp); the live transport is an Aurora extension.

use aurora_assets::import_mesh::{self, Instance, Model, Scene, Skin, Vertex, encode};
use glam::{Mat4, Vec3};
use serde::Deserialize;
use std::{collections::HashSet, sync::Arc};
use uuid::Uuid;
#[path = "appearance.rs"]
mod appearance;
pub use super::geometry::PackedGeometry;
pub use appearance::{CachedImage, Image, Material, PreparedImage, STAGING_BUSY};

pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_DECODED_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_OBJECTS: usize = 32;
pub(super) const MAX_CORNERS: usize = 600_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub protocol: u32,
    pub revision: u64,
    pub meshes: Vec<Mesh>,
    #[serde(default)]
    pub images: Vec<Image>,
    /// Blender's export warnings, per object (feature `object-warnings`).
    #[serde(default)]
    pub warnings: Vec<WireWarning>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireWarning {
    #[serde(default)]
    pub source_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub reason: String,
}

/// At most this many warnings are kept; Blender sends one per object.
pub const MAX_WARNINGS: usize = 64;
const MAX_WARNING_TEXT: usize = 512;

/// What Blender says about one of its objects: the card shows it, or a row
/// for an object that is not in the revision. `reason` is Blender's own
/// message, untranslated (it names a node, an image, a limit…).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectWarning {
    pub source: Option<Uuid>,
    pub name: String,
    pub kind: WarningKind,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningKind {
    /// Its textures could not be read: it syncs in its plain colour.
    Textures,
    /// It is not in this revision: an export error, or over the transfer limit.
    NotSent,
}

/// The warnings worth showing: a known kind, bounded text without control
/// characters. A warning is information only, so a bad one is dropped
/// instead of refusing the snapshot; a later plug-in's new kinds are skipped.
fn object_warnings(wire: Vec<WireWarning>) -> Vec<ObjectWarning> {
    let clean = |text: &str| -> String {
        text.chars()
            .take(MAX_WARNING_TEXT)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .trim()
            .to_owned()
    };
    wire.into_iter()
        .take(MAX_WARNINGS)
        .filter_map(|warning| {
            let kind = match warning.kind.as_str() {
                "textures" => WarningKind::Textures,
                "not-sent" => WarningKind::NotSent,
                _ => return None,
            };
            let name = clean(&warning.name);
            (!name.is_empty()).then(|| ObjectWarning {
                source: warning.source_id,
                name,
                kind,
                reason: clean(&warning.reason),
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mesh {
    pub name: String,
    #[serde(default)]
    pub source_id: Option<Uuid>,
    #[serde(default)]
    pub link: Option<Link>,
    /// `lod-inputs`: 16 hex digits, a hash of what the add-on prepares the
    /// source's lower levels from (`PreparedSource::import_digest`).
    #[serde(default)]
    pub lod_inputs: Option<String>,
    pub joints: Vec<String>,
    /// Column-major inverse binds in metres, in SL's Z-up coordinate frame.
    pub inverse_bind: Vec<[f32; 16]>,
    pub faces: Vec<Surface>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub color: [f32; 4],
    #[serde(default)]
    pub material: Option<Material>,
    #[serde(default)]
    pub vertices: Vec<Corner>,
    #[serde(default)]
    pub indices: Vec<u32>,
    #[serde(default)]
    pub packed: Option<PackedGeometry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Corner {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

#[derive(Clone)]
pub struct Prepared {
    pub revision: u64,
    /// The connection it came over (`Shared::session`): Blender numbers
    /// revisions within one connection.
    pub session: u64,
    pub meshes: Vec<PreparedMesh>,
    pub triangles: usize,
    pub images: Vec<PreparedImage>,
    pub sources: Vec<PreparedSource>,
    pub warnings: Vec<ObjectWarning>,
}

#[derive(Clone)]
pub struct PreparedSource {
    pub id: Uuid,
    pub name: String,
    pub link: Option<Link>,
    /// Immutable import input, shared with a draft when Upload is selected.
    pub scene: Arc<Scene>,
    /// A hash of what Blender sent for this source (its encoded batches,
    /// colours, materials and texture ids, name and link), made on the
    /// transport thread: the window tells which object a revision changed
    /// (`Live::changed`).
    pub digest: u64,
    /// What Blender prepares the source's lower levels from (each level's
    /// settings, the mesh it takes and that mesh's edits), hashed by the
    /// add-on: not part of the geometry, so not of `digest` either.
    pub lod_inputs: Option<u64>,
}

/// Static object origins in the same baked coordinate frame as the vertices.
/// Parentage is flattened to one root, matching LLSelectMgr's linkset family.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub parent: Uuid,
    pub offset: [f32; 3],
}
impl PreparedSource {
    /// The digest the import window follows (`Imports::report_streamed`):
    /// the geometry's, and what the lower levels are prepared from, so a
    /// change to a level alone asks Blender for the levels again without
    /// touching the preview or its thumbnail.
    pub fn import_digest(&self) -> u64 {
        use std::hash::BuildHasher;
        self.lod_inputs.map_or(self.digest, |inputs| {
            foldhash::fast::FixedState::with_seed(0).hash_one((self.digest, inputs))
        })
    }
    pub fn rigged(&self) -> bool {
        self.scene.models.iter().any(|model| model.skin.is_some())
    }
}

#[derive(Clone)]
pub struct PreparedMesh {
    pub id: Uuid,
    pub source: Uuid,
    pub name: String,
    pub data: Arc<Vec<u8>>,
    pub header: aurora_assets::MeshHeader,
    pub skin: Option<Arc<aurora_assets::SkinInfo>>,
    /// All render batches of a source share the same normalization bounds.
    pub size: Vec3,
    pub center: Vec3,
    pub colors: Vec<[f32; 4]>,
    pub materials: Vec<Option<(Uuid, aurora_assets::material::PbrMaterial)>>,
}

/// Hashes every value of a surface's material into a source's digest.
/// Destructured in full: a field added to `PbrMaterial` fails to build here
/// until it is hashed too.
fn hash_material(material: Option<&aurora_assets::material::PbrMaterial>, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    let Some(aurora_assets::material::PbrMaterial {
        base_color_factor,
        base_color_texture,
        metallic_factor,
        roughness_factor,
        metallic_roughness_texture,
        normal_texture,
        emissive_factor,
        emissive_texture,
        alpha_mode,
        alpha_cutoff,
        double_sided,
        transforms,
    }) = material
    else {
        false.hash(hasher);
        return;
    };
    true.hash(hasher);
    base_color_factor.map(f32::to_bits).hash(hasher);
    [metallic_factor, roughness_factor, alpha_cutoff].map(|f| f.to_bits()).hash(hasher);
    emissive_factor.map(f32::to_bits).hash(hasher);
    [base_color_texture, normal_texture, metallic_roughness_texture, emissive_texture].hash(hasher);
    (*alpha_mode as u8).hash(hasher);
    double_sided.hash(hasher);
    for transform in transforms {
        let aurora_assets::material::TextureTransform { offset, scale, rotation } = transform;
        offset.map(f32::to_bits).hash(hasher);
        scale.map(f32::to_bits).hash(hasher);
        rotation.to_bits().hash(hasher);
    }
}

pub fn prepare(bytes: &[u8], supported: &HashSet<String>) -> Result<Prepared, String> {
    prepare_staged(bytes, supported, None, &Default::default())
}

pub fn prepare_staged(
    bytes: &[u8],
    supported: &HashSet<String>,
    pool: Option<&aurora_render::StagingPool>,
    cache: &std::collections::HashMap<Uuid, CachedImage>,
) -> Result<Prepared, String> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(aurora_i18n::tr!("blender-live-invalid-size").into());
    }
    let decoded;
    let bytes = if let Some(compressed) = bytes.strip_prefix(b"ZLIB") {
        decoded = inflate(compressed, MAX_DECODED_BYTES)?;
        decoded.as_slice()
    } else {
        bytes
    };
    let snapshot: Snapshot = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    prepare_snapshot(snapshot, supported, pool, cache)
}

/// The JSON of a LODS frame: as sent, or inflated when it starts with
/// "ZLIB" (the "compressed-lods" feature), bounded like a compressed
/// snapshot.
pub(super) fn lods_body(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    match bytes.strip_prefix(b"ZLIB") {
        Some(compressed) => inflate(compressed, MAX_DECODED_BYTES).map(std::borrow::Cow::Owned),
        None => Ok(std::borrow::Cow::Borrowed(bytes)),
    }
}

pub(super) fn inflate(bytes: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    use flate2::{Decompress, FlushDecompress, Status};
    let invalid = || aurora_i18n::tr!("blender-live-invalid-compression").to_owned();
    let mut decoder = Decompress::new(true);
    let mut decoded = Vec::new();
    let mut chunk = [0; 64 * 1024];
    loop {
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let status = decoder
            .decompress(&bytes[before_in as usize..], &mut chunk, FlushDecompress::Finish)
            .map_err(|_| invalid())?;
        let count = (decoder.total_out() - before_out) as usize;
        if count > limit.saturating_sub(decoded.len()) {
            return Err(aurora_i18n::tr!("blender-live-invalid-size").into());
        }
        decoded.extend_from_slice(&chunk[..count]);
        if status == Status::StreamEnd {
            return if decoder.total_in() as usize == bytes.len() {
                Ok(decoded)
            } else {
                Err(invalid())
            };
        }
        if decoder.total_in() == before_in && count == 0 {
            return Err(invalid());
        }
    }
}

pub(super) fn prepare_snapshot(
    snapshot: Snapshot,
    supported: &HashSet<String>,
    pool: Option<&aurora_render::StagingPool>,
    cache: &std::collections::HashMap<Uuid, CachedImage>,
) -> Result<Prepared, String> {
    if snapshot.protocol != VERSION || snapshot.meshes.len() > MAX_OBJECTS {
        return Err(aurora_i18n::tr!("blender-live-invalid-protocol").into());
    }
    let images = appearance::images(snapshot.images, pool, cache)?;
    let warnings = object_warnings(snapshot.warnings);
    let mut total = 0usize;
    let mut total_indices = 0usize;
    let mut meshes = Vec::new();
    let mut triangles = 0;
    let mut sources = Vec::new();
    let mut source_ids = HashSet::new();
    let mut occurrences = std::collections::HashMap::<String, u32>::new();
    for mesh in snapshot.meshes {
        if mesh.name.len() > 256 || mesh.name.chars().any(char::is_control) {
            return Err(aurora_i18n::tr!("blender-live-invalid-name").into());
        }
        // Older add-ons identify an object by name. Occurrences keep even
        // ambiguous legacy names separate; new add-ons also survive renaming.
        let occurrence = occurrences.entry(mesh.name.clone()).or_default();
        let source = mesh.source_id.unwrap_or_else(|| {
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            hash.update(b"Aurora Blender Live source v1");
            hash.update(occurrence.to_le_bytes());
            hash.update(mesh.name.as_bytes());
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&hash.finalize()[..16]);
            Uuid::from_bytes(bytes)
        });
        *occurrence += 1;
        if source.is_nil() || !source_ids.insert(source) {
            return Err(aurora_i18n::tr!("blender-live-invalid-source").into());
        }
        let lod_inputs = match &mesh.lod_inputs {
            None => None,
            Some(text) if mesh.source_id.is_some() && text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit()) => {
                u64::from_str_radix(text, 16).ok()
            }
            Some(_) => return Err(aurora_i18n::tr!("blender-live-invalid-source").into()),
        };
        let mut scene = Scene::default();
        let count = mesh.joints.len();
        if count > 110 || count != mesh.inverse_bind.len() {
            return Err(aurora_i18n::tr!("blender-live-invalid-joints").into());
        }
        let mut names = HashSet::new();
        for name in &mesh.joints {
            if !supported.contains(name) || !names.insert(name) {
                return Err(aurora_i18n::tr!("blender-live-unknown-joint", joint = name.as_str()));
            }
        }
        let inverse_bind: Vec<_> = mesh.inverse_bind.iter().map(Mat4::from_cols_array).collect();
        if inverse_bind.iter().any(|m| {
            !m.is_finite()
                || !m.determinant().is_finite()
                || m.determinant().abs() < 1e-12
                || m.x_axis.w != 0.0
                || m.y_axis.w != 0.0
                || m.z_axis.w != 0.0
                || m.w_axis.w != 1.0
        }) {
            return Err(aurora_i18n::tr!("blender-live-invalid-bind").into());
        }
        if mesh.faces.is_empty() || mesh.faces.len() > 32 {
            return Err(aurora_i18n::tr!("blender-live-invalid-surfaces").into());
        }
        let mut faces = Vec::new();
        let mut colors = Vec::new();
        let mut materials = Vec::new();
        for mut surface in mesh.faces {
            if let Some(packed) = surface.packed.take() {
                if !surface.vertices.is_empty() || !surface.indices.is_empty() {
                    return Err(aurora_i18n::tr!("blender-live-invalid-packed").into());
                }
                (surface.vertices, surface.indices) = packed.decode()?;
            }
            total = total.saturating_add(surface.vertices.len());
            total_indices = total_indices.saturating_add(surface.indices.len());
            if total > MAX_CORNERS || total_indices > MAX_CORNERS * 3 {
                return Err(aurora_i18n::tr!("blender-live-invalid-geometry").into());
            }
            if surface.vertices.is_empty()
                || surface.indices.is_empty()
                || surface.color.iter().any(|f| !f.is_finite() || !(0.0..=1.0).contains(f))
            {
                return Err(aurora_i18n::tr!("blender-live-invalid-color").into());
            }
            let mut vertices = Vec::with_capacity(surface.vertices.len());
            for v in surface.vertices {
                let sum: f32 = v.weights.iter().sum();
                let invalid_skin = if count == 0 {
                    v.weights != [0.0; 4] || v.joints != [0; 4]
                } else {
                    sum <= 0.000001 || v.joints.iter().any(|j| *j as usize >= count)
                };
                if !sum.is_finite()
                    || invalid_skin
                    || v.weights.iter().any(|w| *w < 0.0)
                    || !Vec3::from_array(v.normal).is_finite()
                    || Vec3::from_array(v.normal).length_squared() < 1e-12
                {
                    return Err(aurora_i18n::tr!("blender-live-invalid-weights").into());
                }
                vertices.push(Vertex {
                    position: v.position,
                    normal: Vec3::from_array(v.normal).normalize_or_zero().to_array(),
                    uv: v.uv,
                    joints: v.joints.map(u16::from),
                    weights: if count == 0 {
                        [0.0; 4]
                    } else {
                        v.weights.map(|weight| weight / sum)
                    },
                });
            }
            let material = colors.len();
            colors.push(surface.color);
            let value = surface.material.map(|value| value.prepare(surface.color, &images)).transpose()?;
            let pbr = value.clone().unwrap_or_else(|| aurora_assets::material::PbrMaterial {
                base_color_factor: surface.color,
                ..Default::default()
            });
            let textures = [
                pbr.base_color_texture,
                pbr.normal_texture,
                pbr.metallic_roughness_texture,
                pbr.emissive_texture,
            ];
            scene.materials.push(import_mesh::Material {
                name: format!("{} {}", mesh.name, material + 1),
                images: textures.map(|id| id.and_then(|id| images.iter().position(|image| image.id == id))),
                value: pbr,
            });
            materials.push(value);
            faces.extend(import_mesh::split_face(vertices, surface.indices, material).map_err(|e| e.to_string())?);
        }
        // Split materials and 16-bit vertex batches instead of truncating them.
        let (center, size) = import_mesh::normalization(&faces).map_err(|e| e.to_string())?;
        for (part, chunk) in faces.chunks(8).enumerate() {
            let mut model = Model {
                name: mesh.name.clone(),
                submodel: part as u32,
                faces: chunk.to_vec(),
                skin: (count != 0).then(|| Skin {
                    names: mesh.joints.clone(),
                    inverse_bind: inverse_bind.clone(),
                    alternate_bind: Vec::new(),
                    bind_shape: Mat4::IDENTITY,
                    pelvis_offset: 0.0,
                }),
                center: Vec3::ZERO,
                size: Vec3::ONE,
            };
            model.normalize_to(center, size).map_err(|e| e.to_string())?;
            triangles += model.triangles();
            scene.instances.push(Instance {
                model: scene.models.len(),
                transform: Mat4::from_scale_rotation_translation(size, glam::Quat::IDENTITY, center),
                name: mesh.name.clone(),
                materials: model.faces.iter().map(|face| face.material).collect(),
            });
            scene.normalized_bounds.insert(scene.models.len(), model.normalized_bounds());
            scene.models.push(model.clone());
            let colors = chunk.iter().map(|face| colors[face.material]).collect();
            let materials = chunk
                .iter()
                .map(|face| materials[face.material].clone().map(|value| (Uuid::new_v4(), value)))
                .collect();
            let data = encode::asset(
                &[None, None, None, Some(model)],
                None,
                &import_mesh::process::Physics::default(),
                encode::Options {
                    skin: count != 0,
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
            let header = aurora_assets::parse_mesh_header(&data).map_err(|e| e.to_string())?;
            let skin = if count == 0 {
                None
            } else {
                let bytes = header
                    .skin
                    .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
                    .ok_or("Missing prepared skin")?;
                Some(Arc::new(aurora_assets::decode_skin(bytes).map_err(|_| "Invalid prepared skin")?))
            };
            meshes.push(PreparedMesh {
                id: Uuid::new_v4(),
                source,
                name: mesh.name.clone(),
                data: Arc::new(data),
                header,
                skin,
                size,
                center,
                colors,
                materials,
            });
        }
        sources.push(PreparedSource {
            id: source,
            name: mesh.name,
            link: mesh.link,
            scene: Arc::new(scene),
            digest: 0,
            lod_inputs,
        });
    }
    for source in &mut sources {
        use std::hash::{BuildHasher, Hash, Hasher};
        let mut hasher = foldhash::fast::FixedState::with_seed(0).build_hasher();
        source.name.hash(&mut hasher);
        if let Some(link) = source.link {
            link.parent.hash(&mut hasher);
            link.offset.map(f32::to_bits).hash(&mut hasher);
        }
        for mesh in meshes.iter().filter(|mesh| mesh.source == source.id) {
            mesh.data.hash(&mut hasher);
            for color in &mesh.colors {
                color.map(f32::to_bits).hash(&mut hasher);
            }
            // A repaint changes only an image id (a content hash) and a
            // factor change only the material, so both are hashed; the
            // material's own uuid is new on every snapshot and is left out.
            for material in &mesh.materials {
                hash_material(material.as_ref().map(|(_, value)| value), &mut hasher);
            }
        }
        source.digest = hasher.finish();
    }
    for source in &sources {
        if let Some(link) = source.link
            && (source.rigged()
                || link.parent == source.id
                || !Vec3::from_array(link.offset).is_finite()
                || Vec3::from_array(link.offset).abs().max_element() > 65536.0
                || !sources
                    .iter()
                    .any(|parent| parent.id == link.parent && parent.link.is_none() && !parent.rigged()))
        {
            return Err(aurora_i18n::tr!("blender-live-invalid-link").into());
        }
    }
    // Parents are installed before children independently of Blender list order.
    sources.sort_by_key(|source| source.link.is_some());
    meshes.sort_by_key(|mesh| sources.iter().position(|source| source.id == mesh.source));
    Ok(Prepared {
        revision: snapshot.revision,
        session: 0,
        meshes,
        triangles,
        images,
        sources,
        warnings,
    })
}
