// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/daeexport.cpp
//     Copyright (C) 2013 Latif Khalifa
//     Authors: Latif Khalifa, Cinder Biscuits
//     originally LGPL 2.1 or later
//   newview/fsexportperms.cpp
//     Copyright (C) 2013 Cinder Biscuits
//     Authors: Cinder Biscuits
//     originally LGPL 2.1 or later
//   [Second Life viewer] newview/llface.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llskinningutil.cpp
//     Copyright (C) 2015, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llviewerobject.cpp, newview/llviewerobject.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The model an export writes: each prim's faces gathered into one vertex
//! list, its transform from the first root, and the materials of its faces.
//! Port of DAESaver::saveDAE, transformTexCoord, skipFace, getMaterial(s)
//! and getFacesWithMaterial (indra/newview/daeexport.cpp, Latif Khalifa and
//! Cinder Biscuits, LGPL 2.1); the writers (`collada.rs`, `obj.rs`) only
//! format it.

use super::Settings;
use aurora_assets::material::{AlphaMode, PbrMaterial};
use aurora_assets::mesh::SkinInfo;
use aurora_prim::te::{TRANSPARENT_TEXTURE, TextureFace};
use glam::{Mat4, Quat, Vec2, Vec3};
use std::sync::Arc;
use uuid::Uuid;

/// One face of a prim as its volume or mesh gives it: unit-scale positions
/// (the object's scale is in the prim's transform), in texture-entry order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceFace {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub te: TextureFace,
    /// A rigged mesh's per-vertex joints (into its skin's joint names) and
    /// weights; empty otherwise.
    pub joints: Vec<[u8; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// The face's PBR material as drawn (its override applied, the textures
    /// the rights do not allow taken out), when it has one the rights let
    /// through; a format that cannot carry it keeps the texture entry.
    pub pbr: Option<Arc<Pbr>>,
}

/// A face's PBR material, named after the item that lets it be exported.
#[derive(Debug, Clone, PartialEq)]
pub struct Pbr {
    pub name: String,
    pub material: PbrMaterial,
}

impl Pbr {
    /// The textures it draws.
    pub fn textures(&self) -> impl Iterator<Item = Uuid> + use<> {
        let m = &self.material;
        [
            m.base_color_texture,
            m.normal_texture,
            m.metallic_roughness_texture,
            m.emissive_texture,
        ]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_nil())
    }
}

/// A prim to write.
#[derive(Debug, Clone, PartialEq)]
pub struct SourcePrim {
    /// Render position, rotation and scale (getRenderPosition,
    /// getRenderRotation, getScale).
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub faces: Vec<SourceFace>,
    /// A rigged mesh's skin (LLMeshSkinInfo).
    pub skin: Option<Arc<SkinInfo>>,
}

/// One material of the file (MaterialInfo): a face's texture and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// "Material<n>".
    pub name: String,
    pub texture: Uuid,
    /// The face's colour and alpha, as the texture entry holds them.
    pub color: [f32; 4],
    /// The face's PBR material (glTF writes it; the other formats keep the
    /// texture and colour).
    pub pbr: Option<Arc<Pbr>>,
}

/// The triangles of a prim drawn with one material (a `<polylist>`).
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub material: usize,
    /// Into the prim's vertex lists.
    pub indices: Vec<u32>,
}

/// A prim's geometry, ready to write.
#[derive(Debug, Clone, PartialEq)]
pub struct Prim {
    /// "prim<n>".
    pub name: String,
    /// Scale, rotation, then the position from the first root.
    pub transform: Mat4,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub groups: Vec<Group>,
    /// A rigged prim: its skin, and each vertex's joints and weights. The
    /// formats that cannot carry rigging leave them out.
    pub skin: Option<Arc<SkinInfo>>,
    pub joints: Vec<[u8; 4]>,
    pub weights: Vec<[f32; 4]>,
}

/// A skin usable for a file: one inverse bind matrix per joint name.
pub fn usable_skin(skin: &Option<Arc<SkinInfo>>) -> Option<&Arc<SkinInfo>> {
    let valid = |matrix: &Mat4| matrix.is_finite() && matrix.determinant().abs() > f32::MIN_POSITIVE;
    skin.as_ref().filter(|s| {
        !s.joint_names.is_empty()
            && s.inverse_bind.len() == s.joint_names.len()
            && s.inverse_bind.iter().all(valid)
            && valid(&s.bind_shape)
            && (s.alt_inverse_bind.len() != s.joint_names.len() || s.alt_inverse_bind.iter().all(valid))
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub prims: Vec<Prim>,
    pub materials: Vec<Material>,
}

impl Model {
    pub fn triangles(&self) -> usize {
        self.prims.iter().flat_map(|p| &p.groups).map(|g| g.indices.len() / 3).sum()
    }
}

/// skipFace: with "Skip transparent", a face fully transparent or bearing
/// the transparent texture.
pub fn skip_face(settings: &Settings, te: &TextureFace, pbr: &Option<Arc<Pbr>>) -> bool {
    if !settings.skip_transparent {
        return false;
    }
    if let Some(pbr) = pbr {
        let material = &pbr.material;
        // (the transparent texture's alpha is 0 everywhere)
        let alpha = if material.base_color_texture == Some(TRANSPARENT_TEXTURE) {
            0.0
        } else {
            material.base_color_factor[3]
        };
        return match material.alpha_mode {
            AlphaMode::Opaque => false,
            // drawn from the cutoff up: at a cutoff of 0, whatever its alpha
            AlphaMode::Mask => alpha < material.alpha_cutoff,
            AlphaMode::Blend => alpha < 0.01,
        };
    }
    te.color[3] < 0.01 || te.texture == TRANSPARENT_TEXTURE
}

/// Clamp and combine a vertex's joint influences. glTF does not allow the
/// same joint to occur twice with nonzero weights.
fn vertex_influences(joints: [u8; 4], weights: [f32; 4], last_joint: u8) -> ([u8; 4], [f32; 4]) {
    let mut out_joints = [0; 4];
    let mut out_weights = [0.0; 4];
    let mut used = 0;
    for (joint, weight) in joints.into_iter().zip(weights) {
        if !weight.is_finite() || weight <= 0.0 {
            continue;
        }
        let joint = joint.min(last_joint);
        if let Some(slot) = out_joints[..used].iter().position(|candidate| *candidate == joint) {
            out_weights[slot] += weight;
        } else if used < 4 {
            out_joints[used] = joint;
            out_weights[used] = weight;
            used += 1;
        } else {
            out_weights[3] += weight;
        }
    }
    if used == 0 {
        // A vertex without usable weights follows the first joint whole.
        out_weights[0] = 1.0;
    }
    (out_joints, out_weights)
}

/// Gather `prims` (the first is the root the file is centred on).
pub fn build(prims: &[SourcePrim], settings: &Settings) -> Model {
    let mut model = Model::default();
    let offset = prims.first().map_or(Vec3::ZERO, |p| -p.position);
    for (n, prim) in prims.iter().enumerate() {
        let mut out = Prim {
            name: format!("prim{n}"),
            transform: Mat4::from_scale_rotation_translation(prim.scale, prim.rotation, prim.position + offset),
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            groups: Vec::new(),
            skin: usable_skin(&prim.skin).cloned(),
            joints: Vec::new(),
            weights: Vec::new(),
        };
        let rigged = out.skin.is_some();
        // The last joint a vertex may name: a Weights byte past the skin's
        // list is clamped to it, as LLSkinningUtil::scrubSkinWeights does
        // (indra/newview/llskinningutil.cpp), so no vertex points past
        // `skin.joints` (an invalid glTF file) or at a joint of another
        // mesh listed after this one's. (usable_skin: at least one joint)
        let last_joint = out
            .skin
            .as_ref()
            .map_or(0, |s| u8::try_from(s.joint_names.len().saturating_sub(1)).unwrap_or(u8::MAX));
        // (face's material, its indices into the prim's lists)
        let mut faces: Vec<(usize, Vec<u32>)> = Vec::new();
        for face in &prim.faces {
            if skip_face(settings, &face.te, &face.pbr) || face.positions.is_empty() {
                continue;
            }
            let base = out.positions.len() as u32;
            let count = face.positions.len();
            out.positions.extend_from_slice(&face.positions);
            out.normals
                .extend((0..count).map(|i| face.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0])));
            let uv = |i: usize| face.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            // a PBR face takes its material's own transforms, never the
            // texture entry's repeats, but it is mapped from its position
            // when it is planar (LLFace::getGeometryVolume)
            if settings.texture_params {
                out.uvs.extend((0..count).map(|i| {
                    let normal = face.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                    let (position, te) = (face.positions[i], &face.te);
                    if face.pbr.is_some() {
                        generated_coord(uv(i), position, normal, te, prim.scale).to_array()
                    } else {
                        transform_tex_coord(uv(i), position, normal, te, prim.scale)
                    }
                }));
            } else {
                out.uvs.extend((0..count).map(uv));
            }
            if rigged {
                for i in 0..count {
                    let (joints, weights) = vertex_influences(
                        face.joints.get(i).copied().unwrap_or([0; 4]),
                        face.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]),
                        last_joint,
                    );
                    out.joints.push(joints);
                    out.weights.push(weights);
                }
            }
            let indices = face
                .indices
                .iter()
                .filter(|&&i| (i as usize) < count)
                .map(|&i| base + i)
                .collect::<Vec<_>>();
            // whole triangles only
            let indices = indices[..indices.len() / 3 * 3].to_vec();
            faces.push((material(&mut model.materials, &face.te, &face.pbr, settings), indices));
        }
        if settings.consolidate {
            // one list per material, in the order its first face came
            for (material, indices) in faces {
                match out.groups.iter_mut().find(|g| g.material == material) {
                    Some(group) => group.indices.extend(indices),
                    None => out.groups.push(Group { material, indices }),
                }
            }
        } else {
            out.groups
                .extend(faces.into_iter().map(|(material, indices)| Group { material, indices }));
        }
        model.prims.push(out);
    }
    model
}

/// getMaterial: with "Consolidate textures", faces of the same texture and
/// colour share one material; without, each face has its own.
fn material(materials: &mut Vec<Material>, te: &TextureFace, pbr: &Option<Arc<Pbr>>, settings: &Settings) -> usize {
    if settings.consolidate
        && let Some(n) = materials
            .iter()
            .position(|m| m.texture == te.texture && m.color == te.color && m.pbr == *pbr)
    {
        return n;
    }
    materials.push(Material {
        name: format!("Material{}", materials.len()),
        texture: te.texture,
        color: te.color,
        pbr: pbr.clone(),
    });
    materials.len() - 1
}

/// A vertex's texture coordinates before any repeats: its own, or planar
/// mapping computed from the position as the renderer does.
fn generated_coord(uv: [f32; 2], position: [f32; 3], normal: [f32; 3], te: &TextureFace, scale: Vec3) -> Vec2 {
    let mut coord = Vec2::from(uv);
    if te.planar() {
        let normal = Vec3::from(normal);
        let d = normal.dot(Vec3::X);
        let binormal = if d >= 0.5 || d <= -0.5 {
            if normal.x < 0.0 { -Vec3::Y } else { Vec3::Y }
        } else if normal.y > 0.0 {
            -Vec3::X
        } else {
            Vec3::X
        };
        let tangent = binormal.cross(normal);
        let scaled = Vec3::from(position) * scale;
        coord.x = 1.0 + (binormal.dot(scaled) * 2.0 - 0.5);
        coord.y = -(tangent.dot(scaled) * 2.0 - 0.5);
    }
    coord
}

/// transformTexCoord: the face's repeats, offset and rotation applied to
/// its texture coordinates ("Apply texture params").
pub fn transform_tex_coord(uv: [f32; 2], position: [f32; 3], normal: [f32; 3], te: &TextureFace, scale: Vec3) -> [f32; 2] {
    let coord = generated_coord(uv, position, normal, te, scale);
    let (sin, cos) = te.rotation.sin_cos();
    let t = coord - Vec2::splat(0.5);
    [
        (t.x * cos + t.y * sin) * te.scale_s + te.offset_s + 0.5,
        (-t.x * sin + t.y * cos) * te.scale_t + te.offset_t + 0.5,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(te: TextureFace) -> SourceFace {
        SourceFace {
            positions: vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            te,
            ..Default::default()
        }
    }

    fn prim(position: Vec3, faces: Vec<SourceFace>) -> SourcePrim {
        SourcePrim {
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::new(2.0, 1.0, 1.0),
            faces,
            skin: None,
        }
    }

    fn tex(n: u128, color: [f32; 4]) -> TextureFace {
        TextureFace {
            texture: Uuid::from_u128(n),
            color,
            ..Default::default()
        }
    }

    #[test]
    fn prims_are_placed_from_the_first_root_with_their_scale() {
        let prims = [
            prim(Vec3::new(10.0, 20.0, 30.0), vec![quad(tex(1, [1.0; 4]))]),
            prim(Vec3::new(11.0, 20.0, 30.0), vec![quad(tex(1, [1.0; 4]))]),
        ];
        let model = build(&prims, &Settings::default());
        assert_eq!(model.prims.len(), 2);
        assert_eq!(model.prims[0].name, "prim0");
        assert_eq!(model.prims[0].transform.transform_point3(Vec3::ZERO), Vec3::ZERO);
        assert_eq!(
            model.prims[1].transform.transform_point3(Vec3::new(0.5, 0.0, 0.0)),
            Vec3::new(2.0, 0.0, 0.0)
        );
        assert_eq!(model.triangles(), 4);
    }

    #[test]
    fn consolidate_shares_materials_of_the_same_texture_and_colour() {
        let faces = vec![
            quad(tex(1, [1.0; 4])),
            quad(tex(2, [1.0; 4])),
            quad(tex(1, [1.0; 4])),
            quad(tex(1, [1.0, 0.0, 0.0, 1.0])),
        ];
        let prims = [prim(Vec3::ZERO, faces.clone()), prim(Vec3::ZERO, faces.clone())];
        let model = build(&prims, &Settings::default());
        assert_eq!(model.materials.len(), 3, "texture 1 white, texture 2, texture 1 red");
        assert_eq!(model.prims[0].groups.len(), 3);
        assert_eq!(model.prims[0].groups[0].indices, vec![0, 1, 2, 0, 2, 3, 8, 9, 10, 8, 10, 11]);
        assert_eq!(model.prims[1].groups[0].material, 0, "shared across prims");

        let apart = Settings {
            consolidate: false,
            ..Settings::default()
        };
        let model = build(&prims, &apart);
        assert_eq!(model.materials.len(), 8, "one per face");
        assert_eq!(model.materials[7].name, "Material7");
        assert_eq!(model.prims[1].groups[0].indices, vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn skip_transparent_drops_invisible_faces_and_their_vertices() {
        let faces = vec![
            quad(tex(1, [1.0, 1.0, 1.0, 0.0])),
            quad(TextureFace {
                texture: TRANSPARENT_TEXTURE,
                ..Default::default()
            }),
            quad(tex(2, [1.0; 4])),
        ];
        let model = build(&[prim(Vec3::ZERO, faces.clone())], &Settings::default());
        assert_eq!(model.prims[0].positions.len(), 4);
        assert_eq!(model.prims[0].groups[0].indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(model.materials.len(), 1);

        let keep = Settings {
            skip_transparent: false,
            ..Settings::default()
        };
        assert_eq!(build(&[prim(Vec3::ZERO, faces)], &keep).prims[0].positions.len(), 12);
    }

    #[test]
    fn broken_indices_never_reach_the_file() {
        let mut face = quad(tex(1, [1.0; 4]));
        face.indices = vec![0, 1, 2, 0, 9, 3, 1];
        let model = build(&[prim(Vec3::ZERO, vec![face])], &Settings::default());
        assert_eq!(model.prims[0].groups[0].indices, vec![0, 1, 2, 0, 3, 1]);
    }

    #[test]
    fn a_rigged_prim_keeps_its_skin_and_each_vertex_weights() {
        let skin = Arc::new(SkinInfo {
            joint_names: vec!["mPelvis".into(), "mChest".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            ..Default::default()
        });
        let mut weighted = quad(tex(1, [1.0; 4]));
        weighted.joints = vec![[1, 0, 0, 0]; 4];
        weighted.weights = vec![[0.75, 0.25, 0.0, 0.0]; 4];
        let mut rigged = prim(Vec3::ZERO, vec![weighted, quad(tex(1, [1.0; 4]))]);
        rigged.skin = Some(skin.clone());
        let model = build(&[rigged.clone()], &Settings::default());
        let p = &model.prims[0];
        assert_eq!(p.skin.as_ref(), Some(&skin));
        assert_eq!(p.joints.len(), 8);
        assert_eq!(p.weights[0], [0.75, 0.25, 0.0, 0.0]);
        assert_eq!(
            (p.joints[4], p.weights[4]),
            ([0; 4], [1.0, 0.0, 0.0, 0.0]),
            "no weights: the first joint"
        );
        // a joint byte past the skin's list follows its last joint
        let mut past = quad(tex(1, [1.0; 4]));
        past.joints = vec![[0, 1, 2, 255]; 4];
        past.weights = vec![[0.25; 4]; 4];
        let mut stray = prim(Vec3::ZERO, vec![past]);
        stray.skin = Some(skin.clone());
        let model = build(&[stray], &Settings::default());
        assert_eq!(model.prims[0].joints[0], [0, 1, 0, 0], "clamped influences share one joint");
        assert_eq!(model.prims[0].weights[0], [0.25, 0.75, 0.0, 0.0], "duplicate weights are combined");
        // a skin whose matrices do not match its joints is left out
        rigged.skin = Some(Arc::new(SkinInfo {
            joint_names: vec!["mPelvis".into()],
            ..Default::default()
        }));
        let model = build(&[rigged.clone()], &Settings::default());
        assert!(model.prims[0].skin.is_none() && model.prims[0].joints.is_empty());
        // singular and nonfinite inverse-bind matrices are left out too
        rigged.skin = Some(Arc::new(SkinInfo {
            joint_names: vec!["mPelvis".into()],
            inverse_bind: vec![Mat4::ZERO],
            ..Default::default()
        }));
        let model = build(&[rigged.clone()], &Settings::default());
        assert!(model.prims[0].skin.is_none() && model.prims[0].joints.is_empty());
        rigged.skin = Some(Arc::new(SkinInfo {
            joint_names: vec!["mPelvis".into()],
            inverse_bind: vec![Mat4::from_cols_array(&[f32::NAN; 16])],
            ..Default::default()
        }));
        let model = build(&[rigged.clone()], &Settings::default());
        assert!(model.prims[0].skin.is_none() && model.prims[0].joints.is_empty());
        rigged.skin = Some(Arc::new(SkinInfo {
            joint_names: vec!["mPelvis".into()],
            inverse_bind: vec![Mat4::IDENTITY],
            bind_shape: Mat4::ZERO,
            alt_inverse_bind: vec![Mat4::ZERO],
            ..Default::default()
        }));
        let model = build(&[rigged], &Settings::default());
        assert!(model.prims[0].skin.is_none() && model.prims[0].joints.is_empty());
        assert!(
            build(&[prim(Vec3::ZERO, vec![quad(tex(1, [1.0; 4]))])], &Settings::default()).prims[0]
                .skin
                .is_none()
        );
    }

    #[test]
    fn pbr_opacity_controls_transparent_face_filtering() {
        let settings = Settings {
            skip_transparent: true,
            ..Settings::default()
        };
        let transparent = TextureFace {
            color: [1.0, 1.0, 1.0, 0.0],
            ..Default::default()
        };
        assert!(skip_face(&settings, &transparent, &None));
        let visible_pbr = Arc::new(Pbr {
            name: "Visible".into(),
            material: PbrMaterial {
                base_color_factor: [1.0, 1.0, 1.0, 0.0],
                ..Default::default()
            },
        });
        assert!(!skip_face(&settings, &transparent, &Some(visible_pbr)));
        let invisible_pbr = Arc::new(Pbr {
            name: "Invisible".into(),
            material: PbrMaterial {
                base_color_factor: [1.0, 1.0, 1.0, 0.0],
                alpha_mode: AlphaMode::Blend,
                ..Default::default()
            },
        });
        assert!(skip_face(&settings, &transparent, &Some(invisible_pbr)));
        // a mask draws from its cutoff up
        let mask = |alpha, alpha_cutoff| {
            Some(Arc::new(Pbr {
                name: "Mask".into(),
                material: PbrMaterial {
                    base_color_factor: [1.0, 1.0, 1.0, alpha],
                    alpha_mode: AlphaMode::Mask,
                    alpha_cutoff,
                    ..Default::default()
                },
            }))
        };
        assert!(!skip_face(&settings, &transparent, &mask(0.0, 0.0)));
        assert!(!skip_face(&settings, &transparent, &mask(0.5, 0.5)));
        assert!(skip_face(&settings, &transparent, &mask(0.4, 0.5)));
        // the transparent texture hides a face only where its alpha counts
        let clear = |alpha_mode, alpha_cutoff| {
            Some(Arc::new(Pbr {
                name: "Clear".into(),
                material: PbrMaterial {
                    base_color_texture: Some(TRANSPARENT_TEXTURE),
                    alpha_mode,
                    alpha_cutoff,
                    ..Default::default()
                },
            }))
        };
        assert!(!skip_face(&settings, &transparent, &clear(AlphaMode::Opaque, 0.5)));
        assert!(!skip_face(&settings, &transparent, &clear(AlphaMode::Mask, 0.0)));
        assert!(skip_face(&settings, &transparent, &clear(AlphaMode::Mask, 0.5)));
        assert!(skip_face(&settings, &transparent, &clear(AlphaMode::Blend, 0.5)));
    }

    #[test]
    fn a_pbr_face_keeps_its_own_material_and_its_raw_texture_coordinates() {
        let steel = Arc::new(Pbr {
            name: "Steel".into(),
            material: PbrMaterial {
                metallic_factor: 0.8,
                ..Default::default()
            },
        });
        let repeated = TextureFace {
            texture: Uuid::from_u128(1),
            color: [1.0; 4],
            scale_s: 3.0,
            scale_t: 3.0,
            ..Default::default()
        };
        let mut pbr_face = quad(repeated);
        pbr_face.pbr = Some(steel.clone());
        let faces = vec![pbr_face.clone(), quad(repeated), pbr_face];
        let model = build(&[prim(Vec3::ZERO, faces)], &Settings::default());
        assert_eq!(model.materials.len(), 2, "same texture and colour, but one is PBR");
        assert_eq!(model.materials[0].pbr.as_ref(), Some(&steel));
        assert!(model.materials[1].pbr.is_none());
        assert_eq!(model.prims[0].groups[0].indices.len(), 12, "both PBR faces share it");
        // the PBR face's coordinates as they are; the other one's repeated
        assert_eq!(model.prims[0].uvs[2], [1.0, 1.0]);
        assert_eq!(model.prims[0].uvs[6], [2.0, 2.0]);
    }

    #[test]
    fn texture_params_apply_repeats_offset_and_rotation() {
        let te = TextureFace {
            scale_s: 2.0,
            scale_t: 3.0,
            offset_s: 0.25,
            offset_t: -0.5,
            ..Default::default()
        };
        let out = transform_tex_coord([1.0, 1.0], [0.0; 3], [0.0, 0.0, 1.0], &te, Vec3::ONE);
        assert_eq!(out, [0.5 * 2.0 + 0.25 + 0.5, 0.5 * 3.0 - 0.5 + 0.5]);
        let turned = TextureFace {
            rotation: std::f32::consts::FRAC_PI_2,
            ..Default::default()
        };
        let out = transform_tex_coord([1.0, 0.5], [0.0; 3], [0.0, 0.0, 1.0], &turned, Vec3::ONE);
        assert!((out[0] - 0.5).abs() < 1e-6 && (out[1] - 0.0).abs() < 1e-6, "{out:?}");

        let model = build(
            &[prim(Vec3::ZERO, vec![quad(te)])],
            &Settings {
                texture_params: false,
                ..Settings::default()
            },
        );
        assert_eq!(model.prims[0].uvs[2], [1.0, 1.0], "raw coordinates without the option");
    }

    #[test]
    fn planar_faces_map_from_their_position() {
        let te = TextureFace {
            media_flags: 0b10,
            ..Default::default()
        };
        assert!(te.planar());
        // a face looking up: binormal X, tangent -Y; the position is scaled
        let out = transform_tex_coord([0.0, 0.0], [0.25, 0.1, 0.5], [0.0, 0.0, 1.0], &te, Vec3::new(2.0, 1.0, 1.0));
        let u = 1.0 + (0.5 * 2.0 - 0.5);
        let v = -(-0.1 * 2.0 - 0.5);
        assert!((out[0] - u).abs() < 1e-6 && (out[1] - v).abs() < 1e-6, "{out:?}");

        // a PBR face is planar too, without the texture entry's repeats
        let te = TextureFace {
            scale_s: 3.0,
            offset_t: 0.25,
            ..te
        };
        let mut face = quad(te);
        face.pbr = Some(Arc::new(Pbr {
            name: "Steel".to_owned(),
            material: Default::default(),
        }));
        let (position, normal) = (face.positions[2], face.normals[2]);
        let of = prim(Vec3::ZERO, vec![face]);
        let once = TextureFace {
            media_flags: 0b10,
            ..Default::default()
        };
        let want = transform_tex_coord([0.0; 2], position, normal, &once, of.scale);
        let got = build(&[of], &Settings::default()).prims[0].uvs[2];
        assert!(
            (got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6,
            "{got:?}, {want:?}"
        );
    }
}
