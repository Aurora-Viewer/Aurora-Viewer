//! The demo's stand-in for a Fitted Mesh body with a Bento head
//! (`AURORA_DEMO_ADVANCED_DEFORM=fitted|face`): the system avatar's head,
//! upper and lower body as one rigged mesh, its faces showing the bakes
//! (Bake on Mesh, so the system parts hide), weighted the way such bodies
//! are: the body partly to its collision volumes, the head partly to the
//! face bones. Without it the demo's system avatar, which follows neither,
//! cannot show what the Fitted Mesh and face sliders do.

use super::catalog::is_collision_volume;
use crate::{scene::avatar::AvatarLibrary, shape_editor::demo::MeshAsset, world::World};
use aurora_assets::import_mesh::{self as codec, encode};
use glam::{Mat4, Vec3};
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

pub const ASSET: Uuid = Uuid::from_u128(0xA0E0_5A9E_0000_0000_0000_0000_0000_00B1);
const ITEM: Uuid = Uuid::from_u128(0xA0E0_5A9E_0000_0000_0000_0000_0000_00B2);
/// The share of a bone's weight its collision volumes take on the body.
const FITTED_SHARE: f32 = 0.75;
/// The share the face bones take on the head, and their reach (m).
const FACE_SHARE: f32 = 0.9;
const FACE_REACH: f32 = 0.015;

/// A vertex's influences, the four strongest, summing to one.
fn top_four(mut influences: Vec<(usize, f32)>) -> ([u16; 4], [f32; 4]) {
    influences.sort_by(|a, b| b.1.total_cmp(&a.1));
    influences.truncate(4);
    let total: f32 = influences.iter().map(|(_, w)| w).sum::<f32>().max(1e-6);
    let mut joints = [0u16; 4];
    let mut weights = [0.0; 4];
    for (slot, (j, w)) in influences.into_iter().enumerate() {
        joints[slot] = j as u16;
        weights[slot] = w / total;
    }
    (joints, weights)
}

/// The demo body's model, joint indices into its own skin list. Not
/// `fitted`: a classic mesh body, bound to the main bones only (no
/// collision volumes, no face bones), that some Advanced sliders cannot
/// move.
pub fn model(library: &AvatarLibrary, fitted: bool) -> Result<codec::Model, String> {
    let rig = &library.rig;
    let world_pos = |j: usize| rig.default_world_inv[j].inverse().w_axis.truncate();
    let face_root = *rig.names.get("mFaceRoot").ok_or("missing mFaceRoot")?;
    let under_face = |mut j: usize| loop {
        if j == face_root {
            return true;
        }
        match rig.parent[j] {
            Some(p) => j = p,
            None => return false,
        }
    };
    let face: Vec<usize> = (0..rig.len()).filter(|&j| under_face(j)).collect();
    let mut volumes: HashMap<usize, Vec<usize>> = HashMap::new();
    for j in 0..rig.len() {
        if is_collision_volume(&rig.canonical_names[j])
            && let Some(p) = rig.parent[j]
        {
            volumes.entry(p).or_default().push(j);
        }
    }
    // rig index â†’ skin slot
    let mut slots: Vec<usize> = Vec::new();
    let mut slot = |j: usize| match slots.iter().position(|s| *s == j) {
        Some(i) => i,
        None => {
            slots.push(j);
            slots.len() - 1
        }
    };
    let mut faces = Vec::new();
    for (index, name) in ["head", "upper", "lower"].into_iter().enumerate() {
        let part = library
            .parts
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("missing {name} part"))?;
        let mut vertices = Vec::with_capacity(part.vertices.len());
        for (i, vertex) in part.vertices.iter().enumerate() {
            let position = Vec3::from_array(vertex.pos);
            let normal = Vec3::new(vertex.normal[0] as f32, vertex.normal[1] as f32, vertex.normal[2] as f32).normalize_or(Vec3::Z);
            let mut influences: Vec<(usize, f32)> = Vec::new();
            let skin = part.skin.get(i).ok_or("part skin")?;
            for (j, w) in skin.joints.iter().zip(skin.weights) {
                let (j, mut w) = (usize::from(*j), f32::from(w) / 65535.0);
                if w <= 0.0 {
                    continue;
                }
                if !fitted {
                    // bound as it is
                } else if name == "head" && rig.canonical_names[j] == "mHead" {
                    let reach: Vec<(usize, f32)> = face
                        .iter()
                        .map(|&f| (f, (-(position.distance(world_pos(f)) / FACE_REACH).powi(2)).exp()))
                        .filter(|(_, g)| *g > 0.01)
                        .collect();
                    let sum: f32 = reach.iter().map(|(_, g)| g).sum();
                    if sum > 0.0 {
                        let share = FACE_SHARE * sum.min(1.0);
                        influences.extend(reach.iter().map(|(f, g)| (*f, w * share * g / sum)));
                        w *= 1.0 - share;
                    }
                } else if name != "head"
                    && let Some(children) = volumes.get(&j)
                {
                    let scores: Vec<f32> = children
                        .iter()
                        .map(|&v| 1.0 / (position.distance_squared(world_pos(v)) + 0.0004))
                        .collect();
                    let sum: f32 = scores.iter().sum();
                    influences.extend(children.iter().zip(&scores).map(|(v, s)| (*v, w * FITTED_SHARE * s / sum)));
                    w *= 1.0 - FITTED_SHARE;
                }
                influences.push((j, w));
            }
            let (joints, weights) = top_four(influences);
            vertices.push(codec::Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                // system library UVs are top-left, mesh assets bottom-left
                uv: [vertex.uv[0], 1.0 - vertex.uv[1]],
                joints: joints.map(|j| slot(usize::from(j)) as u16),
                weights,
            });
        }
        faces.push(codec::Face {
            vertices,
            indices: part.indices.iter().map(|i| u32::from(*i)).collect(),
            material: index,
        });
    }
    if slots.len() > super::engine::MAX_JOINTS {
        return Err(format!("{} joints", slots.len()));
    }
    Ok(codec::Model {
        name: "advanced-deformation-demo-body".into(),
        submodel: 0,
        faces,
        skin: Some(codec::Skin {
            names: slots.iter().map(|j| rig.canonical_names[*j].clone()).collect(),
            inverse_bind: slots.iter().map(|j| rig.default_world_inv[*j]).collect(),
            alternate_bind: Vec::new(),
            bind_shape: Mat4::IDENTITY,
            pelvis_offset: 0.0,
        }),
        center: Vec3::ZERO,
        size: Vec3::ONE,
    })
}

/// Built on a worker: compression and decoding never run in a frame.
pub fn asset(library: &AvatarLibrary, fitted: bool) -> Result<MeshAsset, String> {
    let model = model(library, fitted)?;
    let data = encode::asset(
        &[None, None, None, Some(model)],
        None,
        &Default::default(),
        encode::Options {
            skin: true,
            ..Default::default()
        },
    )
    .map_err(|error| error.to_string())?;
    let header = aurora_assets::parse_mesh_header(&data).map_err(|error| error.to_string())?;
    let skin = header
        .skin
        .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
        .map(aurora_assets::decode_skin)
        .transpose()
        .map_err(|error| error.to_string())?
        .map(Arc::new);
    Ok(MeshAsset {
        data: Arc::new(data),
        header,
        skin,
    })
}

/// The worn attachment: faces 0, 1, 2 show the head, upper and lower bakes.
pub fn object(world: &World) -> Option<aurora_net::objects::ObjectUpdate> {
    let mut object = crate::shape_editor::demo::attachment(world, ITEM, ASSET)?;
    let bake = |name: &str| crate::scene::avatar::BAKES.iter().find(|b| b.1 == name).map(|b| b.2);
    let mut texture = aurora_prim::TextureEntry::default();
    for (face, name) in texture.faces.iter_mut().zip(["head", "upper", "lower"]) {
        face.texture = bake(name)?;
        face.color = crate::shape_editor::demo::TINT;
    }
    object.texture_entry = Some(Arc::new(texture));
    Some(object)
}
