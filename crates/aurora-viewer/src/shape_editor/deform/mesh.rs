// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llprimitive/llmodel.cpp, llprimitive/llmodel.h,
//   newview/llmeshrepository.cpp, newview/llmeshrepository.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The deformer mesh: an invisible rigged mesh whose skin carries the joint
//! position overrides (`alt_inverse_bind_matrix`, LLMeshSkinInfo as
//! LLModel::writeModel writes it), encoded by Aurora's mesh importer
//! (`aurora_assets::import_mesh::encode`) and sent through the regular mesh
//! upload (NewFileAgentInventory, LLMeshUploadThread::wholeModelToLLSD).
//!
//! The local preview reads the overrides back out of the encoded asset with
//! the same decoder as any worn mesh (`aurora_assets::decode_skin`), so the
//! preview can only ever show what the uploaded asset carries.

use super::engine::Resolved;
use crate::scene::anim::Rig;
use aurora_assets::{
    AssetError, SkinInfo,
    import_mesh::{Face, Model, Skin, Vertex, encode, process},
};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::inventory::{mesh_upload, upload::Permissions};
use glam::{Mat4, Vec3};
use std::sync::Arc;

/// Edge of the invisible cluster the triangles sit in (m). One centimetre:
/// the smallest prim size, and the smallest download weight.
const CLUSTER: f32 = 0.01;
/// MeshUploadTimeOut's default (Firestorm settings.xml).
const UPLOAD_TIMEOUT_SECS: u32 = 600;

/// The deformer's model: one tiny triangle per overridden joint, fully
/// weighted to it, inside a 1 cm cluster at the pelvis (inside the body).
/// Each listed joint thus carries a weight, for every uploader and viewer.
pub fn model(rig: &Rig, resolved: &Resolved) -> Result<Model, AssetError> {
    if resolved.joints.is_empty() {
        return Err(AssetError::invalid("a deformer needs at least one joint"));
    }
    if resolved.joints.len() > super::engine::MAX_JOINTS {
        return Err(AssetError::TooLarge("deformer joints"));
    }
    let pelvis = rig.default_world_inv[rig.pelvis].inverse().w_axis.truncate();
    let mut names = Vec::new();
    let mut inverse_bind = Vec::new();
    let mut alternate_bind = Vec::new();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let count = resolved.joints.len() as f32;
    for (slot, (joint, position)) in resolved.joints.iter().enumerate() {
        if !position.is_finite() {
            return Err(AssetError::invalid("non-finite joint override"));
        }
        names.push(rig.canonical_names[*joint].clone());
        let inverse = rig.default_world_inv[*joint];
        inverse_bind.push(inverse);
        // LLDAELoader: the alternate bind is the inverse bind with the
        // joint's local position as its translation
        let mut alternate = inverse;
        alternate.w_axis = position.extend(1.0);
        alternate_bind.push(alternate);
        // a fan of thin triangles across the cluster, so none is degenerate
        let t = slot as f32 / count.max(1.0);
        let h = CLUSTER * 0.5;
        let corners = [
            Vec3::new(-h, -h + t * CLUSTER, -h),
            Vec3::new(h, -h + t * CLUSTER, -h),
            Vec3::new(0.0, -h + t * CLUSTER, h),
        ];
        let base = vertices.len() as u32;
        for corner in corners {
            vertices.push(Vertex {
                position: (pelvis + corner).to_array(),
                normal: [0.0, -1.0, 0.0],
                uv: [0.0, 0.0],
                joints: [slot as u16, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            });
        }
        indices.extend([base, base + 1, base + 2]);
    }
    let mut model = Model {
        name: "Aurora Body Deformer".into(),
        submodel: 0,
        faces: vec![Face {
            vertices,
            indices,
            material: 0,
        }],
        skin: Some(Skin {
            names,
            inverse_bind,
            alternate_bind,
            bind_shape: Mat4::IDENTITY,
            pelvis_offset: 0.0,
        }),
        center: Vec3::ZERO,
        size: Vec3::ONE,
    };
    model.normalize()?;
    Ok(model)
}

/// The encoder options: skin and joint positions, scale *not* locked (a
/// locked scale would drop the shape's bone scales of the moved joints).
fn options() -> encode::Options {
    encode::Options {
        skin: true,
        joints: true,
        lock_scale: false,
        pelvis_offset: 0.0,
        secondary: None,
    }
}

fn lods(model: &Model) -> [Option<Model>; 4] {
    [Some(model.clone()), Some(model.clone()), Some(model.clone()), Some(model.clone())]
}

/// The asset for the local preview (fast compression).
pub fn local_asset(model: &Model) -> Result<Vec<u8>, AssetError> {
    let hull = process::Physics {
        base: Some(process::base_hull(model)?),
        hulls: Vec::new(),
    };
    encode::asset(&lods(model), None, &hull, options())
}

/// The skin any viewer reads from the asset (LLMeshRepository's decoder).
pub fn read_skin(asset: &[u8]) -> Result<SkinInfo, AssetError> {
    let header = aurora_assets::parse_mesh_header(asset)?;
    let range = header.skin.ok_or_else(|| AssetError::invalid("deformer without a skin"))?;
    let section = aurora_assets::mesh::section_bytes(asset, range).ok_or(AssetError::Truncated("deformer skin"))?;
    aurora_assets::decode_skin(section)
}

/// The joints a mesh moves (an override past the viewers' threshold), by
/// identity only: what conflict detection may know of another creator's
/// mesh. Its offsets are not returned.
pub fn overridden_joints(rig: &Rig, skin: &SkinInfo) -> Vec<usize> {
    overrides_of(rig, skin).into_iter().map(|(joint, _)| joint).collect()
}

/// The overrides a viewer applies for this skin (`JointOverrides::add`'s
/// reading): joint index and local position, past the viewers' threshold.
/// Read only for our own deformer: the one just built (`validate`) or a
/// worn one this account made (`Store::verified`), never another
/// creator's mesh (`overridden_joints` is what that may give).
pub fn overrides_of(rig: &Rig, skin: &SkinInfo) -> Vec<(usize, Vec3)> {
    if skin.alt_inverse_bind.len() != skin.joint_names.len() {
        return Vec::new();
    }
    skin.joint_names
        .iter()
        .zip(&skin.alt_inverse_bind)
        .filter_map(|(name, matrix)| {
            let joint = *rig.names.get(name)?;
            let position = matrix.w_axis.truncate();
            (position.is_finite() && position.distance(rig.local_pos[joint]) > super::engine::VIEWER_THRESHOLD).then_some((joint, position))
        })
        .collect()
}

/// Everything checked before an upload: the skin decodes, every override
/// the engine wants is in it (and nothing else), the joint list fits.
pub fn validate(rig: &Rig, resolved: &Resolved, asset: &[u8]) -> Result<Arc<SkinInfo>, AssetError> {
    let skin = read_skin(asset)?;
    if skin.joint_names.len() > super::engine::MAX_JOINTS || skin.lock_scale_if_joint_position {
        return Err(AssetError::invalid("deformer skin"));
    }
    let read = overrides_of(rig, &skin);
    if read.len() != resolved.joints.len() {
        return Err(AssetError::invalid("deformer overrides lost in encoding"));
    }
    for ((a, pa), (b, pb)) in read.iter().zip(&resolved.joints) {
        if a != b || pa.distance(*pb) > 0.000_01 {
            return Err(AssetError::invalid("deformer override changed in encoding"));
        }
    }
    Ok(Arc::new(skin))
}

/// The regular mesh upload request (LLMeshUploadThread::wholeModelToLLSD):
/// one instance, no texture, fully transparent face, convex hull physics.
/// The same frozen bytes serve the fee query and the upload.
pub fn request(model: &Model, folder: uuid::Uuid, name: &str, description: &str) -> Result<mesh_upload::Request, AssetError> {
    let hull = process::Physics {
        base: Some(process::base_hull(model)?),
        hulls: Vec::new(),
    };
    let asset = encode::upload_asset(&lods(model), None, &hull, options())?;
    let floats = |v: &[f32]| Llsd::Array(v.iter().map(|f| Llsd::Real(f64::from(*f))).collect());
    let rights = Permissions::default();
    let instance = llsd_map! {
        "position" => floats(&model.center.to_array()),
        "rotation" => floats(&[0.0, 0.0, 0.0, 1.0]),
        "scale" => floats(&model.size.to_array()),
        "material" => 3,
        "physics_shape_type" => 2,
        "mesh" => 0,
        "mesh_name" => model.name.as_str(),
        "face_list" => Llsd::Array(vec![llsd_map! { "diffuse_color" => floats(&[1.0, 1.0, 1.0, 0.0]), "fullbright" => false }]),
    };
    let mut formats = llsd_map! { "high" => 0, "physics" => "generated" };
    for key in ["lowest", "low", "medium", "high"] {
        formats.insert(key, Llsd::String("generated".into()));
    }
    let resources = llsd_map! { "mesh_list" => Llsd::Array(vec![Llsd::Binary(asset)]), "texture_list" => Llsd::Array(Vec::new()),
    "instance_list" => Llsd::Array(vec![instance]), "source_format" => formats, "metric" => "MUT_Unspecified" };
    let mut query_resources = resources.clone();
    query_resources.insert("texture_info", Llsd::Array(Vec::new()));
    let query = llsd_map! { "folder_id" => folder, "texture_folder_id" => folder, "asset_type" => "mesh", "inventory_type" => "object",
    "name" => name, "description" => description, "next_owner_mask" => rights.next_owner as i32, "group_mask" => rights.group as i32,
    "everyone_mask" => rights.everyone as i32, "asset_resources" => query_resources };
    let request = mesh_upload::Request {
        folder,
        texture_folder: folder,
        name: name.into(),
        description: description.into(),
        query: Arc::new(aurora_llsd::to_xml(&query)),
        resources: Arc::new(aurora_llsd::to_xml(&resources)),
        timeout_secs: UPLOAD_TIMEOUT_SECS,
    };
    request.validate().map_err(|_| AssetError::invalid("deformer upload request"))?;
    Ok(request)
}

/// The deformer's inventory name: "Aurora Body Deformer – <shape>", cut to
/// the 63 bytes of an inventory name on a character boundary.
pub fn item_name(shape: &str) -> String {
    let shape = shape.trim();
    let mut name = if shape.is_empty() {
        aurora_i18n::tr!("shape-deform-item-name-plain").to_owned()
    } else {
        aurora_i18n::tr!("shape-deform-item-name", shape = shape.to_owned())
    };
    while name.len() > 63 {
        name.pop();
    }
    name.trim_end().to_owned()
}
