// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterbvhpreview.cpp, llcharacter/llhandmotion.cpp,
//   llcharacter/llhandmotion.h, llcharacter/lljoint.cpp,
//   newview/llmodelpreview.cpp, newview/llmodelpreview.h,
//   llappearance/llpolymorph.cpp, newview/llvoavatar.cpp,
//   newview/llvoavatar.h
//     Copyright (C) 2010-2020, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Prepares preview geometry and image maps on background workers. Orbit,
//! lighting, PBR maps and the final display run entirely on the GPU.

use super::*;
use aurora_render::preview::{Image, Material, Model, Part, Vertex};
use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialShape {
    #[default]
    Sphere,
    Cube,
}
impl MaterialShape {
    pub const ALL: [Self; 2] = [Self::Sphere, Self::Cube];
    pub fn label(self) -> &'static str {
        match self {
            Self::Sphere => aurora_i18n::tr!("import-preview-sphere"),
            Self::Cube => aurora_i18n::tr!("import-preview-cube"),
        }
    }
}

pub(crate) fn material_geometry(shape: MaterialShape) -> Result<Vec<(Arc<[Vertex]>, Arc<[u32]>)>, aurora_assets::AssetError> {
    match shape {
        MaterialShape::Sphere => {
            let (vertices, indices) = sphere();
            Ok(vec![(vertices.into(), indices.into())])
        }
        MaterialShape::Cube => {
            let volume = aurora_prim::generate_volume(&aurora_prim::VolumeParams::default(), 2.0);
            Ok(volume
                .faces
                .into_iter()
                .map(|face| {
                    let vertices = face
                        .positions
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            // Prim UVs start at the bottom; preview images start at the top.
                            let uv = face.uvs[i];
                            Vertex::new(*p, face.normals[i], [uv[0], 1.0 - uv[1]])
                        })
                        .collect::<Vec<_>>();
                    (
                        vertices.into(),
                        face.indices.iter().map(|i| u32::from(*i)).collect::<Vec<_>>().into(),
                    )
                })
                .collect())
        }
    }
}

fn material_thumbnails(source: &Source) -> [Option<(Uuid, egui::ColorImage)>; 4] {
    let Source::Material { images, .. } = source else {
        return std::array::from_fn(|_| None);
    };
    images.each_ref().map(|image| {
        image.as_ref().and_then(|image| {
            let pixels = &image.pixels;
            let rgba = crate::scene::jobs::to_rgba(pixels.components, &pixels.data, pixels.width as usize * pixels.height as usize);
            let rgba = image::RgbaImage::from_raw(pixels.width, pixels.height, rgba)?;
            let pixels = if pixels.width <= 96 && pixels.height <= 96 {
                rgba
            } else {
                image::DynamicImage::ImageRgba8(rgba).thumbnail(96, 96).into_rgba8()
            };
            Some((
                image.key,
                egui::ColorImage::from_rgba_unmultiplied([pixels.width() as usize, pixels.height() as usize], pixels.as_raw()),
            ))
        })
    })
}

pub fn material(value: &PbrMaterial) -> Material {
    Material {
        uv: Material::default().uv,
        color: value.base_color_factor,
        emissive: value.emissive_factor,
        metallic: value.metallic_factor,
        roughness: value.roughness_factor,
        alpha_mode: match value.alpha_mode {
            aurora_assets::AlphaMode::Opaque => 0,
            aurora_assets::AlphaMode::Blend => 1,
            aurora_assets::AlphaMode::Mask => 2,
        },
        alpha_cutoff: value.alpha_cutoff,
        normal_scale: 1.0,
        double_sided: value.double_sided,
    }
}
fn image(pixels: &DecodedImage, options: import_texture::Options) -> Result<Arc<Image>, aurora_assets::AssetError> {
    let pixels = import_texture::prepare(pixels, options)?;
    let rgba = crate::scene::jobs::to_rgba(pixels.components, &pixels.data, pixels.width as usize * pixels.height as usize);
    Ok(Arc::new(Image {
        size: [pixels.width, pixels.height],
        rgba: rgba.into(),
    }))
}
pub(crate) fn sphere() -> (Vec<Vertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for y in 0..=32 {
        let latitude = y as f32 / 32.0 * std::f32::consts::PI;
        for x in 0..=64 {
            let longitude = x as f32 / 64.0 * std::f32::consts::TAU;
            let normal = [latitude.sin() * longitude.cos(), latitude.sin() * longitude.sin(), latitude.cos()];
            vertices.push(Vertex {
                position: normal,
                normal,
                uv: [x as f32 / 64.0, y as f32 / 32.0],
                ..Default::default()
            });
            if x < 64 && y < 32 {
                let first = y * 65 + x;
                indices.extend_from_slice(&[first, first + 65, first + 1, first + 1, first + 65, first + 66]);
            }
        }
    }
    (vertices, indices)
}
/// Where a vertex stands at rest: skinned by its part's rest pose.
pub(in crate::imports) fn rest_point(part: &Part, vertex: &Vertex) -> Vec3 {
    let point = Vec3::from_array(vertex.position);
    let mut p = Vec3::ZERO;
    let mut sum = 0.0;
    if let Some(skin) = &part.skin {
        for (j, w) in vertex.joints.iter().zip(vertex.weights) {
            if w > 0.0
                && let Some(m) = skin.rest.get(*j as usize)
            {
                p += m.transform_point3(point) * w;
                sum += w;
            }
        }
    }
    if sum > 0.0001 { p / sum } else { point }
}

/// The box around the parts at rest, without the joints shown over them.
fn extent<'a>(parts: impl Iterator<Item = &'a Part>) -> Option<(Vec3, Vec3)> {
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for part in parts.filter(|part| part.guide.is_none()) {
        for vertex in part.vertices.iter() {
            let p = rest_point(part, vertex);
            min = min.min(p);
            max = max.max(p);
        }
    }
    (min.is_finite() && max.is_finite() && min.cmple(max).all()).then_some((min, max))
}

/// The framing of a model: its parts' centre and radius. The joints shown
/// over a rigged mesh never move the camera.
pub(crate) fn bounds(parts: &[Part]) -> (Vec3, f32) {
    let Some((min, max)) = extent(parts.iter()) else {
        return (Vec3::ZERO, 1.0);
    };
    let center = (min + max) * 0.5;
    if !center.is_finite() {
        return (Vec3::ZERO, 1.0);
    }
    let radius = parts
        .iter()
        .filter(|part| part.guide.is_none())
        .flat_map(|part| part.vertices.iter().map(|v| rest_point(part, v).distance_squared(center)))
        .fold(0.0, f32::max)
        .sqrt();
    (center, radius.max(0.01))
}

fn classic_morphs(vertices: &mut [Vertex], part: &str, hand: u32, emote: &str) {
    // Port of LLHandMotion (Firestorm, indra/llcharacter/llhandmotion.cpp) and
    // LLPolyMorphTarget (Firestorm, indra/llappearance/llpolymorph.cpp),
    // originally LGPL 2.1.
    // Deltas are static between edits; apply them once on the worker.
    const HANDS: [&str; 14] = [
        "",
        "Hands_Relaxed",
        "Hands_Point",
        "Hands_Fist",
        "Hands_Relaxed_L",
        "Hands_Point_L",
        "Hands_Fist_L",
        "Hands_Relaxed_R",
        "Hands_Point_R",
        "Hands_Fist_R",
        "Hands_Salute_R",
        "Hands_Typing",
        "Hands_Peace_R",
        "Hands_Spread_R",
    ];
    let hand = HANDS.get(hand as usize).copied().unwrap_or("");
    if hand.is_empty() && emote.is_empty() {
        return;
    }
    let file = match part {
        "head" => "avatar_head.llm",
        "upper" => "avatar_upper_body.llm",
        "lower" => "avatar_lower_body.llm",
        _ => return,
    };
    let Some(data) = crate::scene::avatar::AvatarLibrary::file(file) else {
        return;
    };
    let Ok(mesh) = aurora_assets::parse_llm(data) else { return };
    let mut remaps: HashMap<u32, Vec<usize>> = HashMap::new();
    for (from, to) in &mesh.vertex_remaps {
        if *from >= 0 && *to >= 0 {
            remaps.entry(*from as u32).or_default().push(*to as usize);
        }
    }
    for morph in mesh
        .morphs
        .iter()
        .filter(|m| (!hand.is_empty() && m.name == hand) || (!emote.is_empty() && m.name.eq_ignore_ascii_case(emote)))
    {
        for (slot, index) in morph.vertex_indices.iter().enumerate() {
            let apply = |vertex: &mut Vertex| {
                if let Some(delta) = morph.d_positions.get(slot) {
                    vertex.position = (Vec3::from_array(vertex.position) + Vec3::from_array(*delta)).to_array();
                }
                if let Some(delta) = morph.d_normals.get(slot) {
                    vertex.normal = (Vec3::from_array(vertex.normal) + Vec3::from_array(*delta))
                        .normalize_or_zero()
                        .to_array();
                }
            };
            if let Some(vertex) = vertices.get_mut(*index as usize) {
                apply(vertex);
            }
            for to in remaps.get(index).into_iter().flatten() {
                if let Some(vertex) = vertices.get_mut(*to) {
                    apply(vertex);
                }
            }
        }
    }
}

fn mesh_joint_world<'a>(
    rig: &crate::scene::anim::Rig,
    skins: impl IntoIterator<Item = &'a aurora_assets::import_mesh::Skin>,
    imported: bool,
    pelvis: f32,
    bend: f32,
) -> Vec<glam::Mat4> {
    joint_world(rig, &imported_positions(rig, skins, imported), pelvis, bend)
}

/// The joints' local positions: the skeleton's, or the ones the skins
/// import when `imported` (the last skin that names a joint wins: one
/// skeleton for every piece, as worn).
fn imported_positions<'a>(
    rig: &crate::scene::anim::Rig,
    skins: impl IntoIterator<Item = &'a aurora_assets::import_mesh::Skin>,
    imported: bool,
) -> Vec<Vec3> {
    let mut positions = rig.local_pos.clone();
    if imported {
        // the last skin naming a joint wins, as in mesh::preview::imported_base
        for skin in skins {
            for (name, bind) in skin.names.iter().zip(&skin.alternate_bind) {
                if let Some(&joint) = rig.names.get(name) {
                    positions[joint] = bind.w_axis.truncate();
                }
            }
        }
    }
    positions
}

fn joint_world(rig: &crate::scene::anim::Rig, positions: &[Vec3], pelvis: f32, bend: f32) -> Vec<glam::Mat4> {
    let mut rotations = rig.local_rot.clone();
    let bend = bend.clamp(0.0, 90.0).to_radians();
    for (name, turn) in [
        ("mElbowLeft", glam::Quat::from_rotation_z(-bend)),
        ("mElbowRight", glam::Quat::from_rotation_z(bend)),
        ("mKneeLeft", glam::Quat::from_rotation_y(bend)),
        ("mKneeRight", glam::Quat::from_rotation_y(bend)),
    ] {
        if let Some(&joint) = rig.names.get(name) {
            rotations[joint] *= turn;
        }
    }
    rig.world_with(&rotations, Vec3::Z * pelvis, positions, &rig.scale)
}

/// The rig preview's colours: indices into the view's `guide_colors`, which
/// the import window fills from its palette (`ui::apply_preview_colors`).
pub(crate) mod rig_colors {
    /// Collision volumes.
    pub const VOLUME: usize = 0;
    /// Bones the mesh is not rigged to.
    pub const OTHER: usize = 1;
    /// Bones the mesh is rigged to.
    pub const RIGGED: usize = 2;
    /// Bones an imported joint position moves.
    pub const MOVED: usize = 3;
    /// The joint selected on the mesh card.
    pub const SELECTED: usize = 4;
    pub const GROUND: usize = 5;
}

/// The avatar's rig under a rigged mesh (Rig preview), after the joint
/// display of the reference viewers' upload window: LLModelPreview::render
/// (Firestorm, indra/newview/llmodelpreview.cpp) calls
/// LLVOAvatar::renderCollisionVolumes and renderBones
/// (indra/newview/llvoavatar.cpp), then renderGroundPlane. Aurora draws them
/// its own way:
/// - the collision volumes are flat bubbles that the mesh hides, where
///   Firestorm shows them through it;
/// - the bones the mesh is rigged to, those an imported position moves and
///   the selected joint are drawn over everything, each with a dot that
///   grows with its importance (its colour is never the only cue); the
///   other bones are plain lines the bubbles and the mesh hide;
/// - the ground is a rectangle under the lowest point of the rig and the
///   mesh (`floor_from`), where Firestorm takes the preview avatar's
///   extents.
///
/// Firestorm highlights the selected joint only while its Avatar tab is
/// open; Aurora's joint list sits on the mesh card, so it always is.
fn joint_overlay<'a>(
    avatars: &crate::scene::avatar::AvatarLibrary,
    skins: impl IntoIterator<Item = &'a aurora_assets::import_mesh::Skin>,
    imported: bool,
    pelvis: f32,
    bend: f32,
    selected: &str,
    mesh: &[Part],
) -> Vec<Part> {
    use aurora_render::preview::Guide;
    let Some(skeleton) = avatars.skeleton.as_ref() else {
        return Vec::new();
    };
    let rig = &avatars.rig;
    let count = rig.local_pos.len();
    let positions = imported_positions(rig, skins, imported);
    let world = joint_world(rig, &positions, pelvis, bend);
    // rigged as drawn: the skins of the shown parts, a level read from its
    // own file included
    let rigged = mesh
        .iter()
        .filter_map(|part| part.skin.as_ref())
        .flat_map(|skin| skin.joints.iter().copied())
        .collect::<std::collections::HashSet<_>>();
    let skin = Arc::new(aurora_render::preview::Skin {
        joints: (0..count).collect(),
        inverse_bind: vec![glam::Mat4::IDENTITY; count],
        rest: world.clone(),
    });
    struct Batch {
        color: usize,
        on_top: bool,
        triangles: (Vec<Vertex>, Vec<u32>),
        lines: (Vec<Vertex>, Vec<u32>),
    }
    let batch = |color, on_top| Batch {
        color,
        on_top,
        triangles: Default::default(),
        lines: Default::default(),
    };
    let mut batches = [
        batch(rig_colors::VOLUME, false),
        batch(rig_colors::OTHER, false),
        batch(rig_colors::RIGGED, true),
        batch(rig_colors::MOVED, true),
        batch(rig_colors::SELECTED, true),
    ];
    let at = |joint: usize, position: Vec3| Vertex {
        position: position.to_array(),
        joints: [joint as u32, 0, 0, 0],
        weights: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    };
    let (ball, ball_indices) = coarse_sphere();
    let sphere = |batch: &mut Batch, joint: usize, scale: f32| {
        let (vertices, indices) = &mut batch.triangles;
        let first = vertices.len() as u32;
        vertices.extend(ball.iter().map(|v| at(joint, Vec3::from_array(v.position) * scale)));
        indices.extend(ball_indices.iter().map(|i| first + i));
    };
    let line = |batch: &mut Batch, joint: usize, end: Vec3| {
        let (vertices, indices) = &mut batch.lines;
        let first = vertices.len() as u32;
        vertices.extend([at(joint, Vec3::ZERO), at(joint, end)]);
        indices.extend([first, first + 1]);
    };
    // the file may name the joint by an alias (avatar_skeleton.xml)
    let selected = rig.names.get(selected).copied();
    for (joint, bone) in skeleton.joints.iter().enumerate().take(count) {
        if bone.is_collision_volume {
            // its own ellipsoid: the volume's scale is in its matrix
            sphere(&mut batches[0], joint, 1.0);
            if selected == Some(joint) {
                // at its centre, whose sphere would hide it otherwise
                let (vertices, indices) = &mut batches[4].triangles;
                let first = vertices.len() as u32;
                let unscaled = rig.scale.get(joint).map_or(Vec3::ONE, |s| s.max(Vec3::splat(0.0001)));
                vertices.extend(ball.iter().map(|v| at(joint, Vec3::from_array(v.position) * 0.016 / unscaled)));
                indices.extend(ball_indices.iter().map(|i| first + i));
            }
            continue;
        }
        // LLJoint::aboveJointPosThreshold: 0.1 mm off the skeleton's
        let moved = imported && positions[joint].distance_squared(rig.local_pos[joint]) > 0.0001 * 0.0001;
        let (index, dot) = if selected == Some(joint) {
            (4, Some(0.016))
        } else if moved {
            (3, Some(0.009))
        } else if rigged.contains(&joint) {
            (2, Some(0.006))
        } else {
            (1, None)
        };
        if let Some(dot) = dot {
            sphere(&mut batches[index], joint, dot);
        }
        line(&mut batches[index], joint, bone.end);
    }
    // the ground: under the rig and the mesh at rest
    let (mut low, mut high) = extent(mesh.iter()).unwrap_or((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)));
    for vertex in batches.iter().flat_map(|batch| batch.triangles.0.iter().chain(&batch.lines.0)) {
        let point = world[vertex.joints[0] as usize].transform_point3(Vec3::from_array(vertex.position));
        low = low.min(point);
        high = high.max(point);
    }
    let mut parts = Vec::new();
    let mut push = |color: usize,
                    lines: bool,
                    on_top: bool,
                    (vertices, indices): (Vec<Vertex>, Vec<u32>),
                    skin: Option<Arc<aurora_render::preview::Skin>>| {
        if indices.is_empty() {
            return;
        }
        parts.push(Part {
            diagnostic: false,
            guide: Some(Guide { color, lines, on_top }),
            vertices: vertices.into(),
            indices: indices.into(),
            textures: std::array::from_fn(|_| None),
            material: Material::default(),
            skin,
        });
    };
    for batch in batches {
        push(batch.color, false, batch.on_top, batch.triangles, Some(skin.clone()));
        push(batch.color, true, batch.on_top, batch.lines, Some(skin.clone()));
    }
    if low.is_finite() && high.is_finite() && low.cmple(high).all() {
        let corner = |x: f32, y: f32| Vertex {
            position: [x, y, low.z],
            ..Default::default()
        };
        let ground = vec![
            corner(low.x, low.y),
            corner(high.x, low.y),
            corner(high.x, high.y),
            corner(low.x, high.y),
        ];
        push(rig_colors::GROUND, true, false, (ground, vec![0, 1, 1, 2, 2, 3, 3, 0]), None);
    }
    parts
}

/// A light sphere of radius 1 for the skeleton's many joints (front faces
/// outside, counter-clockwise, like [`sphere`]).
fn coarse_sphere() -> (Vec<Vertex>, Vec<u32>) {
    const ROWS: u32 = 8;
    const COLUMNS: u32 = 16;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for y in 0..=ROWS {
        let latitude = y as f32 / ROWS as f32 * std::f32::consts::PI;
        for x in 0..=COLUMNS {
            let longitude = x as f32 / COLUMNS as f32 * std::f32::consts::TAU;
            let normal = [latitude.sin() * longitude.cos(), latitude.sin() * longitude.sin(), latitude.cos()];
            vertices.push(Vertex {
                position: normal,
                normal,
                ..Default::default()
            });
            if x < COLUMNS && y < ROWS {
                let first = y * (COLUMNS + 1) + x;
                indices.extend_from_slice(&[
                    first,
                    first + COLUMNS + 1,
                    first + 1,
                    first + 1,
                    first + COLUMNS + 1,
                    first + COLUMNS + 2,
                ]);
            }
        }
    }
    (vertices, indices)
}

pub(super) fn build(
    source: &Source,
    target: usize,
    shape: MaterialShape,
    options: import_texture::Options,
    avatars: &crate::scene::avatar::AvatarLibrary,
) -> Result<Model, aurora_assets::AssetError> {
    let mut parts = Vec::new();
    match source {
        Source::Mesh(draft) => {
            let mut cache = HashMap::new();
            // a shown level whose skin names a joint the rig lacks is drawn
            // at its file pose: no rig over it
            let mut unposed = false;
            for instance in &draft.scene.instances {
                let Some(high) = draft.scene.models.get(instance.model) else {
                    continue;
                };
                let transform = instance.transform;
                let normal_matrix = transform.inverse().transpose();
                let model = draft
                    .prepared
                    .as_ref()
                    .and_then(|prepared| {
                        if draft.preview_physics {
                            prepared.physics.get(instance.model).and_then(Option::as_ref)
                        } else {
                            prepared
                                .lods
                                .get(instance.model)
                                .and_then(|lods| lods[draft.preview_lod.min(3)].as_ref())
                        }
                    })
                    .unwrap_or(high);
                if draft.preview_physics
                    && let Some(physics) = draft.prepared.as_ref().and_then(|p| p.hulls.get(instance.model))
                {
                    let hulls: Vec<_> = if !physics.hulls.is_empty() {
                        physics.hulls.iter().collect()
                    } else if draft.prepared.as_ref().is_some_and(|p| p.physics[instance.model].is_none()) {
                        physics.base.iter().collect()
                    } else {
                        Vec::new()
                    };
                    for hull in hulls {
                        let center = hull.vertices.iter().map(|p| Vec3::from_array(*p)).fold(Vec3::ZERO, |a, b| a + b)
                            / hull.vertices.len().max(1) as f32;
                        let vertices = hull
                            .vertices
                            .iter()
                            .map(|p| {
                                Vertex::new(
                                    transform.transform_point3(Vec3::from_array(*p) + center * draft.explode).to_array(),
                                    normal_matrix
                                        .transform_vector3((Vec3::from_array(*p) - center).normalize_or_zero())
                                        .normalize_or_zero()
                                        .to_array(),
                                    [0.0; 2],
                                )
                            })
                            .collect::<Vec<_>>();
                        parts.push(Part {
                            diagnostic: false,
                            guide: None,
                            vertices: vertices.into(),
                            indices: hull.indices.iter().flatten().copied().collect::<Vec<_>>().into(),
                            textures: std::array::from_fn(|_| None),
                            material: Material::default(),
                            skin: None,
                        });
                    }
                    if !physics.hulls.is_empty() || draft.prepared.as_ref().is_some_and(|p| p.physics[instance.model].is_none()) {
                        continue;
                    }
                }
                let skin = if draft.preview_weights && !draft.preview_physics {
                    // a level read from a file without the skin its High
                    // model has is drawn unposed too
                    unposed |= model.skin.is_none() && high.skin.is_some();
                    model.skin.as_ref().and_then(|skin| {
                        let Some(joints) = skin
                            .names
                            .iter()
                            .map(|name| avatars.rig.names.get(name).copied())
                            .collect::<Option<Vec<_>>>()
                        else {
                            unposed = true;
                            return None;
                        };
                        let inverse = skin.inverse_bind.iter().map(|m| *m * skin.bind_shape).collect::<Vec<_>>();
                        // one skeleton for every piece, as the Weights view's
                        // pose (mesh::preview::imported_base): the floor and
                        // the drawing agree when files disagree on a joint
                        let skins = draft.scene.models.iter().filter_map(|model| model.skin.as_ref());
                        let world = mesh_joint_world(&avatars.rig, skins, draft.show_overrides, draft.options.pelvis, draft.preview_bend);
                        let rest = joints.iter().zip(&inverse).map(|(j, m)| world[*j] * *m).collect();
                        Some(Arc::new(aurora_render::preview::Skin {
                            joints,
                            inverse_bind: inverse,
                            rest,
                        }))
                    })
                } else {
                    None
                };
                for (slot, face) in model.faces.iter().enumerate() {
                    let value = draft.scene.materials.get(*instance.materials.get(slot).unwrap_or(&face.material));
                    let mut maps = std::array::from_fn(|_| None);
                    if draft.show_textures
                        && !draft.preview_physics
                        && let Some(value) = value
                    {
                        for (slot, index) in value.images.iter().enumerate() {
                            if let Some(local) = index.and_then(|i| draft.images.get(&i)) {
                                let map = if let Some(map) = cache.get(&local.key) {
                                    Arc::clone(map)
                                } else {
                                    let map = image(&local.pixels, options)?;
                                    cache.insert(local.key, map.clone());
                                    map
                                };
                                maps[slot] = Some(map);
                            }
                        }
                    }
                    let vertices = face
                        .vertices
                        .iter()
                        .map(|v| Vertex {
                            position: if skin.is_some() {
                                v.position
                            } else {
                                transform.transform_point3(Vec3::from_array(v.position)).to_array()
                            },
                            normal: if skin.is_some() {
                                v.normal
                            } else {
                                normal_matrix
                                    .transform_vector3(Vec3::from_array(v.normal))
                                    .normalize_or_zero()
                                    .to_array()
                            },
                            uv: [v.uv[0], 1.0 - v.uv[1]],
                            joints: v.joints.map(u32::from),
                            weights: if skin.is_some() { v.weights } else { [0.0; 4] },
                        })
                        .collect::<Vec<_>>();
                    let mut diagnostic_part = None;
                    if draft.preview_physics {
                        let mut diagnostic = Vec::new();
                        for triangle in face.indices.as_chunks::<3>().0 {
                            if *triangle != [0; 3]
                                && aurora_assets::import_mesh::process::degenerate(
                                    triangle.map(|i| Vec3::from_array(face.vertices[i as usize].position) * 0.5),
                                )
                            {
                                diagnostic.extend(triangle.iter().map(|i| vertices[*i as usize]));
                            }
                        }
                        if !diagnostic.is_empty() {
                            let indices = (0..diagnostic.len() as u32).collect::<Vec<_>>();
                            diagnostic_part = Some(Part {
                                diagnostic: true,
                                guide: None,
                                vertices: diagnostic.into(),
                                indices: indices.into(),
                                textures: std::array::from_fn(|_| None),
                                material: Material::default(),
                                skin: None,
                            });
                        }
                    }
                    let mut preview_material = value.map(|v| material(&v.value)).unwrap_or_default();
                    // LLModelPreview::render (indra/newview/llmodelpreview.cpp):
                    // mesh previews draw with depth writes and blending disabled,
                    // even when the source glTF material is BLEND. Keep masks as
                    // they are; this change is limited to the blend mode.
                    if preview_material.alpha_mode == 1 {
                        preview_material.alpha_mode = 0;
                    }
                    parts.push(Part {
                        diagnostic: false,
                        guide: None,
                        vertices: vertices.into(),
                        indices: face.indices.clone().into(),
                        textures: maps,
                        material: preview_material,
                        skin: skin.clone(),
                    });
                    parts.extend(diagnostic_part);
                }
            }
            // LLModelPreview::render draws the skeleton only over the
            // skinned mesh (show_skin_weight), never in the collision view,
            // and never for weights that cannot go up (unknown joints: the
            // Weights view is off then, whatever preview_weights says).
            let rigged = draft.inspector.avatar.valid() && draft.options.skin;
            if draft.show_joints && draft.preview_weights && rigged && !unposed && !draft.preview_physics {
                // in the order of the models, as the Weights view's pose
                // takes the imported positions (mesh::preview::imported_base)
                let skins = draft
                    .scene
                    .models
                    .iter()
                    .filter_map(|model| model.skin.as_ref())
                    .collect::<Vec<_>>();
                if !skins.is_empty() {
                    let overlay = joint_overlay(
                        avatars,
                        skins.iter().copied(),
                        draft.show_overrides,
                        draft.options.pelvis,
                        draft.preview_bend,
                        &draft.inspector.selected_joint,
                        &parts,
                    );
                    parts.extend(overlay);
                }
            }
            // the standard body under the mesh, on the same skeleton and
            // pose as the Weights view's (human request, 2026-12-21); after
            // the overlay, which marks the joints the mesh's own skins use
            if draft.preview_body == super::MeshBody::Standard && draft.preview_weights && rigged && !unposed && !draft.preview_physics {
                let skins = draft.scene.models.iter().filter_map(|model| model.skin.as_ref());
                let world = mesh_joint_world(&avatars.rig, skins, draft.show_overrides, draft.options.pelvis, draft.preview_bend);
                parts.extend(standard_body(avatars, &world));
            }
        }
        Source::Material { value, images } => {
            let mut maps: [Option<Arc<Image>>; 4] = std::array::from_fn(|_| None);
            let mut cache = HashMap::new();
            for (slot, source) in images.iter().enumerate() {
                if let Some(source) = source {
                    let map = if let Some(map) = cache.get(&source.key) {
                        Arc::clone(map)
                    } else {
                        let map = image(&source.pixels, options)?;
                        cache.insert(source.key, map.clone());
                        map
                    };
                    maps[slot] = Some(map);
                }
            }
            for (vertices, indices) in material_geometry(shape)? {
                parts.push(Part {
                    diagnostic: false,
                    guide: None,
                    vertices,
                    indices,
                    textures: maps.clone(),
                    material: material(value),
                    skin: None,
                });
            }
        }
        // decoded again by the caller (`Source::load_pixels`)
        Source::Stored(..) => return Err(aurora_assets::AssetError::invalid("texture pixels are not loaded")),
        Source::Texture(pixels) if target == 9 => {
            let params = aurora_prim::VolumeParams {
                sculpt: Some(aurora_prim::params::SculptParams {
                    texture: Uuid::nil(),
                    sculpt_type: 1,
                }),
                ..Default::default()
            };
            let volume = aurora_prim::sculpt::generate_sculpt(&params, 4.0, pixels.width, pixels.height, pixels.components, &pixels.data);
            for face in volume.faces {
                let vertices = face
                    .positions
                    .iter()
                    .enumerate()
                    .map(|(i, position)| Vertex {
                        position: *position,
                        normal: face.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]),
                        uv: face.uvs.get(i).copied().unwrap_or([0.0; 2]),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                parts.push(Part {
                    diagnostic: false,
                    guide: None,
                    vertices: vertices.into(),
                    indices: face.indices.iter().map(|i| u32::from(*i)).collect::<Vec<_>>().into(),
                    textures: std::array::from_fn(|_| None),
                    material: Default::default(),
                    skin: None,
                });
            }
        }
        Source::Texture(pixels) => {
            let map = image(pixels, options)?;
            let target_name = match target {
                1 => "hair",
                2 | 5 => "head",
                3 | 6 => "upper",
                4 | 7 => "lower",
                _ => "skirt",
            };
            let male = (5..=7).contains(&target);
            let shape = avatars.shape_params.preview_shape(male, &avatars.rig);
            let world = avatars
                .rig
                .world_with(&avatars.rig.local_rot, Vec3::ZERO, &shape.local_pos, &shape.scale);
            let mut inverse = avatars.rig.default_world_inv.clone();
            inverse.push(glam::Mat4::IDENTITY);
            let mut rest = world.iter().zip(&inverse).map(|(m, inv)| *m * *inv).collect::<Vec<_>>();
            rest.push(glam::Mat4::IDENTITY);
            let skin = Arc::new(aurora_render::preview::Skin {
                joints: (0..inverse.len()).collect(),
                inverse_bind: inverse,
                rest,
            });
            for part in avatars.parts.iter().filter(|part| part.name == target_name) {
                let mut vertices = part
                    .vertices
                    .iter()
                    .enumerate()
                    .map(|(index, vertex)| Vertex {
                        position: vertex.pos,
                        normal: [
                            vertex.normal[0] as f32 / 127.0,
                            vertex.normal[1] as f32 / 127.0,
                            vertex.normal[2] as f32 / 127.0,
                        ],
                        uv: [vertex.uv[0], 1.0 - vertex.uv[1]],
                        joints: part.skin.get(index).copied().unwrap_or_default().joints.map(u32::from),
                        weights: part
                            .skin
                            .get(index)
                            .copied()
                            .unwrap_or_default()
                            .weights
                            .map(|w| f32::from(w) / 255.0),
                    })
                    .collect::<Vec<_>>();
                if male {
                    let file = match target_name {
                        "head" => "avatar_head.llm",
                        "upper" => "avatar_upper_body.llm",
                        "lower" => "avatar_lower_body.llm",
                        _ => "",
                    };
                    if let Some(bytes) = crate::scene::avatar::AvatarLibrary::file(file)
                        && let Ok(mesh) = aurora_assets::parse_llm(bytes)
                    {
                        let name = match target_name {
                            "head" => "Male_Head",
                            "upper" => "Male_Torso",
                            _ => "Male_Legs",
                        };
                        if let Some(morph) = mesh.morphs.iter().find(|m| m.name == name) {
                            for (index, delta) in morph.vertex_indices.iter().zip(&morph.d_positions) {
                                if let Some(vertex) = vertices.get_mut(*index as usize) {
                                    vertex.position = (Vec3::from_array(vertex.position) + Vec3::from_array(*delta)).to_array();
                                }
                            }
                        }
                    }
                }
                parts.push(Part {
                    diagnostic: false,
                    guide: None,
                    vertices: vertices.into(),
                    indices: part.indices.iter().map(|i| u32::from(*i)).collect::<Vec<_>>().into(),
                    textures: [Some(map.clone()), None, None, None],
                    material: Default::default(),
                    skin: Some(skin.clone()),
                });
            }
        }
        Source::Animation { animation, .. } => {
            parts = dummy_avatar_parts(avatars, animation.hand_pose, &animation.emote_name);
        }
        _ => {}
    }
    let (center, radius) = bounds(&parts);
    Ok(Model { parts, center, radius })
}

/// The preview's stand-in avatar: the default body meshes (no skirt),
/// skinned to the default skeleton, with the hand pose and the emote of the
/// animation shown (LLPreviewAnimation's dummy avatar,
/// indra/newview/llfloaterbvhpreview.cpp, originally LGPL 2.1). The pose
/// palette has one more matrix than the rig, the identity.
pub(crate) fn dummy_avatar_parts(avatars: &crate::scene::avatar::AvatarLibrary, hand_pose: u32, emote: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let rig = &avatars.rig;
    let mut inverse = rig.default_world_inv.clone();
    inverse.push(glam::Mat4::IDENTITY);
    let skin = Arc::new(aurora_render::preview::Skin {
        joints: (0..inverse.len()).collect(),
        rest: vec![glam::Mat4::IDENTITY; inverse.len()],
        inverse_bind: inverse,
    });
    for part in avatars.parts.iter().filter(|p| p.name != "skirt") {
        let mut vertices = part
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let weights = part.skin.get(i).copied().unwrap_or_default();
                Vertex {
                    position: v.pos,
                    normal: v.normal[..3]
                        .try_into()
                        .map(|a: [i8; 3]| a.map(|n| n as f32 / 127.0))
                        .unwrap_or([0.0, 0.0, 1.0]),
                    uv: [v.uv[0], 1.0 - v.uv[1]],
                    joints: weights.joints.map(u32::from),
                    weights: weights.weights.map(|w| f32::from(w) / 255.0),
                }
            })
            .collect::<Vec<_>>();
        classic_morphs(&mut vertices, part.name, hand_pose, emote);
        parts.push(Part {
            diagnostic: false,
            guide: None,
            vertices: vertices.into(),
            indices: part.indices.iter().map(|i| u32::from(*i)).collect::<Vec<_>>().into(),
            textures: std::array::from_fn(|_| None),
            material: Material::default(),
            skin: Some(skin.clone()),
        });
    }
    parts
}

/// The standard body a rigged mesh is shown on (the Weights view's model
/// menu): [`dummy_avatar_parts`] with relaxed hands, at rest on `world`,
/// the joints the mesh's own parts stand on, so that the two agree with no
/// pose too.
pub(crate) fn standard_body(avatars: &crate::scene::avatar::AvatarLibrary, world: &[glam::Mat4]) -> Vec<Part> {
    let rig = &avatars.rig;
    let mut parts = dummy_avatar_parts(avatars, 1, "");
    let mut inverse = rig.default_world_inv.clone();
    inverse.push(glam::Mat4::IDENTITY);
    let rest = inverse
        .iter()
        .enumerate()
        .map(|(joint, m)| world.get(joint).map_or(glam::Mat4::IDENTITY, |at| *at * *m))
        .collect();
    let skin = Arc::new(aurora_render::preview::Skin {
        joints: (0..inverse.len()).collect(),
        inverse_bind: inverse,
        rest,
    });
    for part in &mut parts {
        part.skin = Some(skin.clone());
    }
    parts
}

/// [`dummy_avatar_parts`] as a whole preview model.
pub(crate) fn dummy_avatar(avatars: &crate::scene::avatar::AvatarLibrary, hand_pose: u32, emote: &str) -> Model {
    let parts = dummy_avatar_parts(avatars, hand_pose, emote);
    let (center, radius) = bounds(&parts);
    Model { parts, center, radius }
}

impl Imports {
    pub fn request_large_map(&mut self, id: Uuid, slot: usize, jobs: &crate::scene::jobs::Jobs, ctx: &egui::Context) {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        entry.sync_image_size(self.load_preferences.limit_texture_size);
        let Some(Source::Material { images, .. }) = &entry.source else {
            return;
        };
        let Some(image) = images.get(slot).and_then(Option::as_ref) else {
            return;
        };
        if entry.material_large_pending[slot] {
            return;
        }
        entry.material_large_pending[slot] = true;
        let image = image.clone();
        // asked for by hand, it never waits; previews wait for it
        let turn = image.stored.is_some().then(|| self.reading.clone());
        let options = if image.asset.is_none() {
            entry.options
        } else {
            // Existing inventory maps are reused, not resized for upload.
            import_texture::Options {
                max_width: 2048,
                max_height: 2048,
                ..entry.options
            }
        };
        let generation = entry.preview_generation;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            // The loupe keeps native detail when it already fits. Larger maps
            // show the actual upload reduction instead of a 2K-only preview.
            let pixels = image.loaded().map_err(|error| {
                log::warn!("import: no large map preview: {error}");
                let _ = tx.send(Worker::Unreadable(id, generation, error));
            });
            let pixels = pixels.ok().and_then(|pixels| {
                if pixels.width <= options.max_width && pixels.height <= options.max_height {
                    Some(pixels)
                } else {
                    import_texture::prepare(&pixels, options).ok().map(Arc::new)
                }
            });
            let pixels = pixels.map(|pixels| {
                let rgba = crate::scene::jobs::to_rgba(pixels.components, &pixels.data, pixels.width as usize * pixels.height as usize);
                egui::ColorImage::from_rgba_unmultiplied([pixels.width as usize, pixels.height as usize], &rgba)
            });
            drop(turn);
            let _ = tx.send(Worker::MaterialLargePreview(id, generation, slot, image.key, pixels));
            wake.request_repaint();
        });
    }
    pub fn request_model(
        &mut self,
        id: Uuid,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        avatars: Arc<crate::scene::avatar::AvatarLibrary>,
    ) {
        let Some(entry) = self.entries.iter().find(|e| e.id == id) else {
            return;
        };
        if let Some(deadline) = entry.preview_not_before
            && let Some(delay) = deadline.checked_duration_since(std::time::Instant::now())
        {
            ctx.request_repaint_after(delay);
            return;
        }
        let Some(mut source) = entry.source.clone() else {
            return;
        };
        if matches!(source, Source::Animation { .. })
            && let Some(custom) = &entry.animation_model.current
        {
            let model = custom.geometry.clone();
            let entry = self.entries.iter_mut().find(|e| e.id == id).expect("entry exists");
            entry.model = Some(model);
            entry.model_generation = Some(entry.preview_generation);
            entry.preview_not_before = None;
            entry.preview_pending = false;
            entry.preview_error = None;
            return;
        }
        let Some(turn) = self.preview_turn(&source, ctx) else {
            // the window asks again for a model of another generation
            let entry = self.entries.iter_mut().find(|e| e.id == id).expect("entry exists");
            entry.preview_error = None;
            entry.model_generation = None;
            return;
        };
        let options = self.options(entry);
        let target = entry.texture_target;
        let shape = entry.material_shape;
        let generation = entry.preview_generation;
        let tx = self.tx.clone();
        let wake = ctx.clone();
        let entry = self.entries.iter_mut().find(|e| e.id == id).expect("entry exists");
        entry.preview_pending = true;
        entry.preview_job_generation = generation;
        entry.preview_error = None;
        self.clear_preview_message(id);
        jobs.execute(move || {
            if let Err(error) = source.load_pixels() {
                drop(turn);
                let _ = tx.send(Worker::Unreadable(id, generation, error));
                wake.request_repaint();
                return;
            }
            let result = (|| {
                let prepared = if let Source::Mesh(draft) = &mut source {
                    if draft.prepared.is_none() {
                        draft.prepared = Some(Arc::new(super::mesh::prepare(draft)?));
                    }
                    draft.prepared.clone()
                } else {
                    None
                };
                build(&source, target, shape, options, &avatars).map(|model| (model, prepared))
            })();
            match result {
                Ok((model, prepared)) => {
                    if matches!(source, Source::Material { .. }) {
                        let _ = tx.send(Worker::MaterialPreviews(id, generation, material_thumbnails(&source)));
                    }
                    // its floor measured here, off the frame loop
                    let floor = super::ui::lowest(&model);
                    let _ = tx.send(Worker::Model(id, generation, Arc::new(model), prepared, floor));
                }
                Err(error) => {
                    let _ = tx.send(Worker::PreviewFailed(id, generation, error.to_string()));
                }
            }
            wake.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enlarged_material_maps_show_the_effective_upload_limit_and_keep_existing_assets() {
        let ctx = egui::Context::default();
        let (jobs, _) = crate::scene::jobs::Jobs::new();
        let mut map = crate::imports::files::local_image((*crate::imports::tests::image(4096, 128)).clone(), "Map".into());
        for (limit, existing, expected) in [
            (ImageSizeLimit::Default, false, [1024, 32]),
            (ImageSizeLimit::Size2048, false, [2048, 64]),
            (ImageSizeLimit::Default, true, [2048, 64]),
        ] {
            map.asset = existing.then(Uuid::new_v4);
            let mut entry = Entry::new(
                "material.gltf".into(),
                Ok(Source::Material {
                    value: PbrMaterial::default(),
                    images: Box::new([Some(map.clone()), None, None, None]),
                }),
                Default::default(),
            );
            entry.image_size_limit = limit;
            let id = entry.id;
            let mut imports = Imports {
                entries: vec![entry],
                load_preferences: Preferences {
                    limit_texture_size: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            imports.request_large_map(id, 0, &jobs, &ctx);
            let result = imports
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("large map worker");
            let Worker::MaterialLargePreview(returned, _, 0, _, Some(pixels)) = result else {
                panic!("large map preview")
            };
            assert_eq!(returned, id);
            assert_eq!(pixels.size, expected);
        }
    }

    #[test]
    fn mesh_preview_ignores_blend_without_changing_the_source_or_material_preview() {
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let mut draft = crate::imports::tests::mesh_fixture();
        for source in &mut Arc::make_mut(&mut draft.scene).materials {
            source.value.alpha_mode = aurora_assets::AlphaMode::Blend;
            source.value.base_color_factor = [0.2, 0.4, 0.6, 0.5];
        }
        for show_textures in [false, true] {
            draft.show_textures = show_textures;
            let model = build(
                &Source::Mesh(Box::new(draft.clone())),
                0,
                MaterialShape::default(),
                Default::default(),
                &avatars,
            )
            .expect("mesh preview");
            assert!(!model.parts.is_empty());
            for part in &model.parts {
                assert_eq!(part.material.alpha_mode, 0, "mesh surfaces write depth");
                assert_eq!(part.material.color, [0.2, 0.4, 0.6, 0.5]);
            }
        }
        for source in &draft.scene.materials {
            assert_eq!(source.value.alpha_mode, aurora_assets::AlphaMode::Blend);
            assert_eq!(material(&source.value).alpha_mode, 1, "material previews retain blending");
        }
        for source in &mut Arc::make_mut(&mut draft.scene).materials {
            source.value.alpha_mode = aurora_assets::AlphaMode::Mask;
        }
        let model = build(
            &Source::Mesh(Box::new(draft)),
            0,
            MaterialShape::default(),
            Default::default(),
            &avatars,
        )
        .expect("masked mesh preview");
        assert!(model.parts.iter().all(|part| part.material.alpha_mode == 2));
    }

    /// The Weights view's Standard body: the standard avatar under the mesh,
    /// on the same skeleton (overrides and all), and nothing else in any
    /// other view or with any other choice.
    #[test]
    fn the_standard_body_wears_the_mesh_on_its_own_skeleton_in_the_weights_view_only() {
        use aurora_assets::import_mesh::Skin;
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let mut draft = crate::imports::tests::mesh_fixture();
        let model = &mut Arc::make_mut(&mut draft.scene).models[0];
        model.skin = Some(Skin {
            names: vec!["mPelvis".into()],
            inverse_bind: vec![glam::Mat4::IDENTITY],
            alternate_bind: vec![glam::Mat4::from_translation(Vec3::new(0.0, 0.0, 1.4))],
            bind_shape: glam::Mat4::IDENTITY,
            pelvis_offset: 0.0,
        });
        for vertex in model.faces.iter_mut().flat_map(|face| &mut face.vertices) {
            vertex.weights = [1.0, 0.0, 0.0, 0.0];
        }
        let faces = model.faces.len();
        draft.inspector = super::super::mesh::inspector::Inspector::new(&draft.scene);
        draft.options.skin = true;
        draft.preview_weights = true;
        draft.show_joints = false;
        draft.show_overrides = true;
        let render = |draft: &super::super::mesh::Draft| {
            build(
                &Source::Mesh(Box::new(draft.clone())),
                0,
                MaterialShape::default(),
                Default::default(),
                &avatars,
            )
            .expect("mesh preview")
        };
        for body in [super::MeshBody::Skeleton, super::MeshBody::Own] {
            draft.preview_body = body;
            assert_eq!(render(&draft).parts.len(), faces, "{body:?}: the mesh alone");
        }
        draft.preview_body = super::MeshBody::Standard;
        let worn = render(&draft);
        let mesh = &worn.parts[..faces];
        let body = &worn.parts[faces..];
        assert!(!body.is_empty(), "the standard body");
        assert!(body.iter().all(|part| part.guide.is_none() && !part.diagnostic));
        let rig = &avatars.rig;
        let skin = body[0].skin.as_ref().expect("posed with the skeleton");
        assert_eq!(skin.joints.len(), rig.len() + 1);
        // at rest, its pelvis is where the mesh's is: the file's position
        // 1.4 m up, as the Weights view's pose takes it
        let pelvis = rig.pelvis;
        let body_pelvis = (skin.rest[pelvis] * rig.default_world_inv[pelvis].inverse()).w_axis;
        let mesh_pelvis = mesh[0].skin.as_ref().expect("skinned").rest[0].w_axis;
        assert!((body_pelvis - mesh_pelvis).length() < 0.0001, "{body_pelvis} and {mesh_pelvis}");
        // the floor under its feet
        let alone = render(&super::super::mesh::Draft {
            preview_body: super::MeshBody::Skeleton,
            ..draft.clone()
        });
        assert!(super::ui::lowest(&worn) < super::ui::lowest(&alone));
        // the rig preview marks the joints the mesh uses, not the body's
        draft.show_joints = true;
        let marked = render(&draft);
        let rigged = marked
            .parts
            .iter()
            .filter(|part| {
                part.guide
                    .is_some_and(|g| g.color == rig_colors::RIGGED || g.color == rig_colors::SELECTED)
            })
            .flat_map(|part| part.vertices.iter().map(|v| v.joints[0]))
            .collect::<std::collections::HashSet<_>>();
        assert!(rigged.len() <= 2, "the pelvis alone (and the selected joint): {rigged:?}");
        draft.show_joints = false;
        // nowhere else than the Weights view, and only rigged
        for (weights, physics, skinned) in [(false, false, true), (true, true, true), (true, false, false)] {
            let mut other = draft.clone();
            other.preview_weights = weights;
            other.preview_physics = physics;
            other.options.skin = skinned;
            let shown = render(&other);
            assert!(
                shown
                    .parts
                    .iter()
                    .all(|part| part.skin.as_ref().is_none_or(|s| s.joints.len() != rig.len() + 1)),
                "no body: weights {weights}, physics {physics}, skin {skinned}"
            );
        }
    }

    #[test]
    fn rig_preview_draws_the_rig_under_the_skinned_mesh() {
        use aurora_assets::import_mesh::Skin;
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let mut draft = crate::imports::tests::mesh_fixture();
        assert!(draft.show_joints, "Rig preview is on by default");
        let model = &mut Arc::make_mut(&mut draft.scene).models[0];
        model.skin = Some(Skin {
            names: vec!["mPelvis".into()],
            inverse_bind: vec![glam::Mat4::IDENTITY],
            alternate_bind: vec![glam::Mat4::from_translation(Vec3::new(0.0, 0.0, 1.4))],
            bind_shape: glam::Mat4::IDENTITY,
            pelvis_offset: 0.0,
        });
        for vertex in model.faces.iter_mut().flat_map(|face| &mut face.vertices) {
            vertex.weights = [1.0, 0.0, 0.0, 0.0];
        }
        let faces = model.faces.len();
        // rigged as a file read with its skin is (Draft::new)
        draft.inspector = super::super::mesh::inspector::Inspector::new(&draft.scene);
        draft.options.skin = true;
        draft.preview_weights = true;
        draft.show_joints = false;
        draft.show_overrides = true;
        draft.inspector.selected_joint = "mPelvis".into();
        let render = |draft: &super::super::mesh::Draft| {
            build(
                &Source::Mesh(Box::new(draft.clone())),
                0,
                MaterialShape::default(),
                Default::default(),
                &avatars,
            )
            .expect("rig preview")
        };
        let plain = render(&draft);
        assert_eq!(plain.parts.len(), faces, "overrides alone never add geometry");
        assert!((plain.parts[0].skin.as_ref().expect("skin").rest[0].w_axis.z - 1.4).abs() < 0.0001);
        // the studio floor of the Weights view: under the mesh as it is
        // posed (1.4 m up), not as it is in the file
        let posed_low = plain
            .parts
            .iter()
            .flat_map(|part| part.vertices.iter().map(move |v| rest_point(part, v).z))
            .fold(f32::INFINITY, f32::min);
        let file_low = plain
            .parts
            .iter()
            .flat_map(|part| part.vertices.iter())
            .map(|v| v.position[2])
            .fold(f32::INFINITY, f32::min);
        assert!((posed_low - file_low - 1.4).abs() < 0.001);
        assert!((super::ui::lowest(&plain) - posed_low).abs() < 0.0001);
        draft.show_joints = true;
        let marked = render(&draft);
        assert!(marked.parts[..faces].iter().all(|part| part.guide.is_none()));
        let overlay = &marked.parts[faces..];
        assert!(!overlay.is_empty() && overlay.iter().all(|part| part.guide.is_some()));
        // the joints never move the camera
        assert_eq!((marked.center, marked.radius), (plain.center, plain.radius));
        let colored = |color: usize, lines: bool| {
            overlay
                .iter()
                .find(|part| part.guide.is_some_and(|g| g.color == color && g.lines == lines))
        };
        // LLVOAvatar::renderCollisionVolumes: one ellipsoid per volume, at
        // the volume's own scale, which its rest matrix carries; bubbles the
        // mesh hides
        let volumes = colored(rig_colors::VOLUME, false).expect("collision volumes");
        assert!(!volumes.guide.expect("guide").on_top);
        let pelvis_volume = avatars.rig.names["PELVIS"];
        let skin = volumes.skin.as_ref().expect("posed with the skeleton");
        assert_eq!(skin.joints.len(), avatars.rig.local_pos.len());
        assert!(volumes.vertices.iter().any(|v| v.joints[0] == pelvis_volume as u32));
        assert!(skin.rest[pelvis_volume].x_axis.length() > 0.05);
        assert!(colored(rig_colors::VOLUME, true).is_none(), "volumes are bubbles only");
        // the selected joint: a 16 mm dot over everything
        let selected = colored(rig_colors::SELECTED, false).expect("selected joint");
        assert!(selected.guide.expect("guide").on_top);
        assert!(selected.vertices.iter().all(|v| v.joints[0] == avatars.rig.pelvis as u32));
        assert!(
            selected
                .vertices
                .iter()
                .all(|v| (Vec3::from_array(v.position).length() - 0.016).abs() < 0.00001)
        );
        // the other bones: lines only, which the bubbles and the mesh hide
        let other = colored(rig_colors::OTHER, true).expect("other bones");
        assert!(!other.guide.expect("guide").on_top);
        assert!(colored(rig_colors::OTHER, false).is_none(), "no dot on the other bones");
        assert!(
            colored(rig_colors::RIGGED, true).is_none(),
            "the pelvis is the only rigged joint, and selected"
        );
        // the ground: lines under everything, hidden only by depth
        let ground = colored(rig_colors::GROUND, true).expect("ground plane");
        assert!(ground.skin.is_none() && ground.indices.len() == 8);
        let floor = ground.vertices[0].position[2];
        assert!(
            (super::ui::lowest(&marked) - super::ui::lowest(&plain)).abs() < 0.0001,
            "the studio floor stays under the mesh: the rig never moves it"
        );
        assert!(
            overlay
                .iter()
                .filter_map(|part| part.skin.as_ref().map(|skin| (part, skin)))
                .all(|(part, _)| { part.vertices.iter().all(|v| rest_point(part, v).z >= floor - 0.0001) })
        );
        // another joint selected: the moved pelvis shows apart, a 9 mm dot
        // over everything, like a bone with a position override
        draft.inspector.selected_joint = "mTorso".into();
        let moved = render(&draft);
        let overridden = moved
            .parts
            .iter()
            .find(|part| part.guide.is_some_and(|g| g.color == rig_colors::MOVED && !g.lines))
            .expect("moved joint");
        assert!(overridden.guide.expect("guide").on_top);
        assert!(overridden.vertices.iter().all(|v| v.joints[0] == avatars.rig.pelvis as u32));
        assert!(
            overridden
                .vertices
                .iter()
                .all(|v| (Vec3::from_array(v.position).length() - 0.009).abs() < 0.00001)
        );
        draft.show_overrides = false;
        assert!(
            render(&draft)
                .parts
                .iter()
                .all(|part| part.guide.is_none_or(|g| g.color != rig_colors::MOVED)),
            "without imported positions nothing is moved"
        );
        // the selection named by an alias (avatar_skeleton.xml), then a
        // collision volume: both marked
        draft.inspector.selected_joint = "hip".into();
        let selected_parts = |draft: &super::super::mesh::Draft| {
            render(draft)
                .parts
                .into_iter()
                .filter(|part| part.guide.is_some_and(|g| g.color == rig_colors::SELECTED && !g.lines))
                .flat_map(|part| part.vertices.iter().map(|v| v.joints[0]).collect::<Vec<_>>())
                .collect::<std::collections::HashSet<_>>()
        };
        assert_eq!(selected_parts(&draft), std::collections::HashSet::from([avatars.rig.pelvis as u32]));
        draft.inspector.selected_joint = "PELVIS".into();
        assert_eq!(selected_parts(&draft), std::collections::HashSet::from([pelvis_volume as u32]));
        // a level read from its own file: its skin says what is rigged as
        // drawn, and a joint the rig lacks there leaves the mesh unposed,
        // so no rig over it
        draft.inspector.selected_joint = "mPelvis".into();
        let with_level = |names: Option<Vec<String>>| {
            let mut draft = draft.clone();
            let mut level = draft.scene.models[0].clone();
            match names {
                Some(names) => level.skin.as_mut().expect("skinned").names = names,
                None => level.skin = None,
            }
            draft.prepared = Some(Arc::new(super::super::mesh::Prepared {
                lods: vec![[None, None, None, Some(level)]],
                physics: vec![None],
                hulls: Vec::new(),
                degenerate_triangles: 0,
            }));
            draft.preview_lod = 3;
            draft
        };
        let torso = avatars.rig.names["mTorso"] as u32;
        let rigged_torso = render(&with_level(Some(vec!["mTorso".into()]))).parts.into_iter().any(|part| {
            part.guide.is_some_and(|g| g.color == rig_colors::RIGGED && !g.lines) && part.vertices.iter().all(|v| v.joints[0] == torso)
        });
        assert!(rigged_torso, "the shown level's joint is marked rigged");
        assert_eq!(
            render(&with_level(Some(vec!["Bip01 Spine".into()]))).parts.len(),
            faces,
            "no rig over a level the rig cannot pose"
        );
        assert_eq!(
            render(&with_level(None)).parts.len(),
            faces,
            "no rig over a level read without its skin"
        );
        // weights that cannot go up (unknown joints turn them off): no rig
        draft.options.skin = false;
        assert_eq!(render(&draft).parts.len(), faces, "no rig without weights to upload");
        draft.options.skin = true;
        draft.show_overrides = true;
        draft.preview_weights = false;
        assert_eq!(
            render(&draft).parts.len(),
            faces,
            "only over the skinned mesh, as with show_skin_weight"
        );
        draft.preview_weights = true;
        draft.preview_physics = true;
        assert!(
            render(&draft).parts.iter().all(|part| part.guide.is_none()),
            "collision view never adds the skeleton"
        );
    }

    /// Two files that place the pelvis differently: every piece takes the
    /// last one, as the Weights view's pose does (imported_base), so the
    /// floor measured on the pieces is the floor under the drawn pose.
    #[test]
    fn pieces_share_one_skeleton_when_files_disagree_on_a_joint() {
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let rig = &avatars.rig;
        let skin = |z: f32| aurora_assets::import_mesh::Skin {
            names: vec!["mPelvis".into()],
            inverse_bind: vec![glam::Mat4::IDENTITY],
            alternate_bind: vec![glam::Mat4::from_translation(Vec3::new(0.0, 0.0, z))],
            bind_shape: glam::Mat4::IDENTITY,
            pelvis_offset: 0.0,
        };
        let (low, high) = (skin(1.0), skin(1.4));
        let both = super::mesh_joint_world(rig, [&low, &high], true, 0.0, 0.0);
        assert!((both[rig.pelvis].w_axis.z - 1.4).abs() < 0.0001, "the last file wins");
        let mut draft = crate::imports::tests::mesh_fixture();
        let scene = Arc::make_mut(&mut draft.scene);
        scene.models[0].skin = Some(low.clone());
        let mut second = scene.models[0].clone();
        second.skin = Some(high.clone());
        scene.models.push(second);
        let base = crate::imports::mesh::preview::imported_base(&draft, rig);
        assert!(
            (base.local_pos[rig.pelvis].z - both[rig.pelvis].w_axis.z).abs() < 0.0001,
            "the pose agrees"
        );
    }

    #[test]
    fn mesh_lod_bend_diagnostic_moves_wrists_and_ankles_without_editing_the_upload_geometry() {
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let mut draft = crate::imports::tests::mesh_fixture();
        let skin = aurora_assets::import_mesh::Skin {
            names: vec!["mPelvis".into()],
            inverse_bind: vec![glam::Mat4::IDENTITY],
            alternate_bind: Vec::new(),
            bind_shape: glam::Mat4::IDENTITY,
            pelvis_offset: 0.0,
        };
        let neutral = super::mesh_joint_world(&avatars.rig, [&skin], false, 0.0, 0.0);
        let bent = super::mesh_joint_world(&avatars.rig, [&skin], false, 0.0, 60.0);
        for name in ["mWristLeft", "mWristRight", "mAnkleLeft", "mAnkleRight"] {
            let joint = avatars.rig.names[name];
            assert!((neutral[joint].w_axis - bent[joint].w_axis).length() > 0.05, "{name}");
        }
        let original = crate::imports::mesh::prepare(&draft).expect("original upload data");
        draft.preview_bend = 60.0;
        let diagnostic = crate::imports::mesh::prepare(&draft).expect("same upload data");
        for (a, b) in original.lods.iter().zip(&diagnostic.lods) {
            for (a, b) in a.iter().zip(b) {
                let a = a.as_ref().expect("LOD");
                let b = b.as_ref().expect("LOD");
                let positions = |model: &aurora_assets::import_mesh::Model| {
                    model
                        .faces
                        .iter()
                        .flat_map(|face| face.vertices.iter().map(|vertex| vertex.position))
                        .collect::<Vec<_>>()
                };
                assert_eq!(positions(a), positions(b));
            }
        }
    }
    use super::*;

    #[test]
    fn each_material_shape_uses_the_inspected_material_and_its_maps_on_all_faces() {
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let pixels = DecodedImage {
            width: 1,
            height: 1,
            components: 4,
            data: vec![30, 60, 90, 120],
            discard: 0,
        };
        let map = files::local_image(pixels, "test map".into());
        let value = PbrMaterial {
            metallic_factor: 0.7,
            roughness_factor: 0.23,
            ..Default::default()
        };
        let source = Source::Material {
            value: value.clone(),
            images: Box::new(std::array::from_fn(|_| Some(map.clone()))),
        };
        let mut triangles = Vec::new();
        for shape in MaterialShape::ALL {
            let model = build(&source, 0, shape, Default::default(), &avatars).expect("material preview");
            assert!(model.center.is_finite() && model.radius.is_finite() && model.radius > 0.0);
            for part in &model.parts {
                assert!(part.material == material(&value));
                assert!(part.textures.iter().all(Option::is_some));
                assert!(Arc::ptr_eq(
                    part.textures[0].as_ref().expect("map"),
                    part.textures[1].as_ref().expect("map")
                ));
                assert!(part.indices.iter().all(|i| (*i as usize) < part.vertices.len()));
                if shape == MaterialShape::Cube {
                    for vertex in part.vertices.iter().filter(|v| v.normal[2].abs() < 0.5) {
                        assert!(
                            (vertex.uv[1] - (0.5 - vertex.position[2])).abs() < 0.00001,
                            "cube side faces show the top image row at the top"
                        );
                    }
                    for triangle in part.indices.as_chunks::<3>().0 {
                        let vertices = triangle.map(|i| part.vertices[i as usize]);
                        let [a, b, c] = vertices.map(|v| Vec3::from_array(v.position));
                        let normal = vertices.iter().map(|v| Vec3::from_array(v.normal)).sum::<Vec3>();
                        assert!((b - a).cross(c - a).dot(normal) >= -0.00001, "cube triangles face outwards");
                    }
                }
            }
            triangles.push(model.parts.iter().map(|part| part.indices.len() / 3).sum::<usize>());
        }
        assert!(triangles[1] >= 12 && triangles[1] < triangles[0]);
        let thumbs = material_thumbnails(&source);
        assert!(
            thumbs
                .iter()
                .all(|thumb| thumb.as_ref().is_some_and(|(key, image)| *key == map.key && image.size == [1, 1]))
        );
    }

    #[test]
    fn preview_uses_the_selected_prepared_lod_geometry() {
        let mut draft = crate::imports::tests::reducible_mesh_fixture();
        draft.prepared = Some(Arc::new(super::super::mesh::prepare(&draft).expect("LODs")));
        let avatars = crate::scene::avatar::AvatarLibrary::load();
        let mut counts = Vec::new();
        for level in (0..4).rev() {
            draft.preview_lod = level;
            let expected = draft.prepared.as_ref().expect("prepared").lods[0][level]
                .as_ref()
                .expect("LOD")
                .triangles();
            let model = build(
                &Source::Mesh(Box::new(draft.clone())),
                0,
                MaterialShape::default(),
                Default::default(),
                &avatars,
            )
            .expect("preview");
            let count = model.parts.iter().map(|part| part.indices.len() / 3).sum::<usize>();
            assert_eq!(count, expected);
            counts.push(count);
        }
        assert!(counts[1..].iter().all(|count| *count < counts[0]));
    }
}
