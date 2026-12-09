//! AURORA_DEMO_LOD_REPAIR=1: meshes whose levels of detail are poorly made,
//! each drawn as uploaded and with its levels replaced by generated ones
//! (the "Repair poor levels of detail" and "Lighten dense meshes seen from
//! a distance" settings, scene/meshes.rs).
//!
//! One shape, a knot of 51,200 triangles on a round base (a second face),
//! as three mesh assets with the faults `aurora_assets::mesh_lod::repair`
//! looks for:
//! - **collapsed** (orange): its medium, low and lowest levels are two
//!   triangles a face, as a creator leaves them to lower the land impact;
//! - **heavy** (blue): its four levels are the high level again;
//! - **wrong shape** (green): its medium, low and lowest levels have a fair
//!   number of triangles (a tenth of the high level) and another shape, a
//!   bumpy ball in place of the knot.
//!
//! Four rows stand along the start view, at the distances the high
//! (6.5 m), medium (10 m), low (36 m) and lowest (71 m) levels are drawn at
//! with the default level of detail factor (2), a farther row higher in
//! the view (`AURORA_DEMO_POS=100,100` is clear of the plaza). In each row,
//! from the left: the collapsed mesh as uploaded, the same repaired, the
//! heavy mesh as uploaded, the same repaired, the mesh of the wrong shape
//! as uploaded, the same repaired. The copies "as uploaded" are meshes held
//! in memory, which are never repaired nor lightened;
//! `MeshStreamer::repair_local` lets the three others through.
//!
//! To look at: in the three far rows, the orange knot of the left is a
//! flat sheet, the one next to it keeps its shape; the two blue ones look
//! the same, with far fewer triangles on the right; the green one is a
//! ball, and a knot again next to it. In the near row the six knots look
//! the same: the second, the fourth and the sixth are drawn from the
//! lighter version of their high level (the objects stand where
//! `scene::high_band` has it drawn). The counts are written to the log at
//! frames 420, 700 and 900 (`demo lod repair:`).
//!
//! `AURORA_DEMO_LOD_REPAIR=switch` also turns the two settings off at
//! frame 600 and on again at frame 780, as the switches of
//! `AURORA_LOD_REPAIR_BAR` do: at frame 700 the three repaired columns are
//! drawn as uploaded (two flat sheets, two heavy knots, two balls in the
//! far rows), at frame 900 they are repaired again. It presses the bar's
//! buttons too: at frame 620 the nine objects of these three columns in the
//! far rows flash (strongest around frame 692 at 60 frames a second), at
//! frame 960 the three of the near row drawn from a lighter high level
//! (frame 1032).
//!
//! `AURORA_DEMO_LOD_REPAIR=field` shows the lighter versions of a dense high
//! level instead (`scene::high_band`): one mesh, 1.5 m across, in twelve
//! rows of six from 2.5 m to 14 m along the start view, just under the eye
//! and each row a little higher than the one before. The near row draws
//! the high level as uploaded, the next ones its three lighter versions in
//! turn, each for half the size of the one before, the last ones the
//! medium level. The mesh is the
//! heavy knot, or the glTF or COLLADA file `AURORA_DEMO_LOD_FILE` names (a
//! file of the tester's: none is in the repository), its models together
//! as the file places them, without their skin. The counts are written at
//! the same frames, with the objects drawn from each version of the high
//! level. `AURORA_LOD_HIGH_BANDS=0` draws the high levels as uploaded, for
//! an A/B measurement.
//!
//! `AURORA_DEMO_LOD_REPAIR=worn` dresses the avatars of `AURORA_DEMO_CROWD`
//! instead: each wears the knot rigged to its chest, or the model of
//! `AURORA_DEMO_LOD_FILE` at the knot's size (a real mesh asset with its
//! skin, where the dense mesh of `AURORA_DEMO_ANIMESH` is built straight
//! for the GPU and never lightened), drawn from the versions of what an
//! avatar wears (`scene::worn_band`: from 2.5 m, 5 m and 10 m). From
//! `AURORA_DEMO_POS=135,134` the crowd stands 3 to 18 m away.
//!
//! `AURORA_DEMO_LOD_GLASS=<faces>` (their numbers, with commas) makes those
//! faces of the objects of `field` and `worn` of glass, blended at half
//! their colour: the triangles enclosed in the shells of the other faces
//! alone are left out (`meshes::SHUT`, the mesh's set for those faces; the
//! objects of `field` are rezzed, and leave triangles out only with
//! `AURORA_LOD_SHUT=all`).
//! Each face of the file's models is then a face of its own (a list that
//! names none: the same faces, all opaque). `<faces>@<frame>` turns them to
//! glass at that frame only, as a script hides a shell: the objects must
//! show what it held from the next frames on, and the counts are written
//! again 1, 2, 3, 5, 10, 30 and 120 frames later.
//!
//! `AURORA_DEMO_LOD_LAYERS=<frame>` gives the knot of `worn`, coarser
//! then, a second face
//! a millimetre over the first, with its texture coordinates, as a tattoo
//! layer lies on the skin of a mesh body (a layer once it is of glass:
//! `AURORA_DEMO_LOD_GLASS=1`; red, to tell at a glance whether it is
//! drawn), and presses the bar's count of the layers
//! at that frame; `AURORA_DEMO_LOD_LAYERS_TRIAL=<frame>` then presses its
//! trial without them (app/lod_layers_trial.rs).
//!
//! `AURORA_DEMO_LOD_SHUT=<frame>` flips the switch of the enclosed
//! triangles (`Scene::set_lod_shut`, the fourth row of the bar of
//! AURORA_LOD_REPAIR_BAR) at that frame, and back 120 frames later: every
//! object must draw them again, then leave them out again, the counts
//! written 1, 2, 3, 5, 10 and 30 frames after each.

use super::*;
use aurora_assets::import_mesh::{self, Face, Model, Vertex, encode};

const COLLAPSED_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0001);
const COLLAPSED: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0002);
const HEAVY_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0003);
const HEAVY: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0004);
const MISSHAPEN_PLAIN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0005);
const MISSHAPEN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0006);
const FIELD: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0007);
/// `field`: the distances of its rows, the objects of a row, their size.
/// Most of them where the high level is drawn, from its lighter versions
/// past the first rows (`scene::high_band`).
const FIELD_ROWS: [f32; 12] = [2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 6.0, 7.0, 8.0, 9.0, 11.0, 14.0];
const FIELD_COLUMNS: usize = 6;
const WORN: Uuid = Uuid::from_u128(0xD0D0_C0DE_10D0_0000_0000_0000_0000_0008);
/// `worn`: the local id of the knot an avatar of the crowd wears, from the
/// avatar's (`demo::crowd_events` leaves it free).
const WORN_SLOT: u32 = 61;
const FIELD_SIZE: f32 = 1.5;
const LOCAL_ID: u32 = 9_860;
const ARRIVE_FRAME: u64 = 120;
const REPORT_FRAMES: [u64; 3] = [420, 700, 900];
/// `switch`: the frames the setting is turned off, then on again.
const SWITCH_FRAMES: [u64; 2] = [600, 780];
const REVEAL_FRAME: u64 = 620;
const LIGHT_REVEAL_FRAME: u64 = 960;
/// Distances of the rows: the high, medium, low and lowest levels of an
/// object of this size at a level of detail factor of 2 (`scene::lod_for`).
const ROWS: [f32; 4] = [6.5, 10.0, 36.0, 71.0];
/// How high each row stands over the horizontal look, in radians: a far
/// row shows above the nearer ones.
const RISE: [f32; 4] = [0.0, 0.14, 0.25, 0.32];
/// Size of the objects against the shape as modelled (3.2 m across).
const SCALE: f32 = 0.33;

fn on() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| !matches!(v.trim(), "" | "0"))
}

fn field() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| v.trim() == "field")
}

fn wearing() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| v.trim() == "worn")
}

fn switching() -> bool {
    std::env::var("AURORA_DEMO_LOD_REPAIR").is_ok_and(|v| v.trim() == "switch")
}

/// The setting changes at this frame (`AURORA_DEMO_LOD_REPAIR=switch`).
pub fn switches(frame: u64) -> bool {
    SWITCH_FRAMES.contains(&frame) && switching()
}

/// A button of the bar is pressed at this frame (`switch`): the repaired
/// objects start to flash (false), or the lightened ones (true).
pub fn reveals(frame: u64) -> Option<bool> {
    match frame {
        REVEAL_FRAME => Some(false),
        LIGHT_REVEAL_FRAME => Some(true),
        _ => None,
    }
    .filter(|_| switching())
}

/// A grid of `nu` by `nv` quads over `f(u, v) -> (position, normal)`.
fn grid(material: usize, nu: u32, nv: u32, f: impl Fn(f32, f32) -> (Vec3, Vec3)) -> Face {
    let mut vertices = Vec::new();
    for j in 0..=nv {
        for i in 0..=nu {
            let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
            let (position, normal) = f(u, v);
            vertices.push(Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                uv: [u * 8.0, v],
                joints: [0; 4],
                weights: [0.0; 4],
            });
        }
    }
    let row = nu + 1;
    let indices = (0..nv)
        .flat_map(|j| (0..nu).map(move |i| j * row + i))
        .flat_map(|a| [a, a + 1, a + row + 1, a, a + row + 1, a + row])
        .collect();
    Face {
        vertices,
        indices,
        material,
    }
}

/// A trefoil knot, a tube of 0.16 m around its curve.
fn knot() -> Face {
    knot_of(400, 64)
}

/// The knot as `nu` by `nv` quads.
fn knot_of(nu: u32, nv: u32) -> Face {
    let curve = |t: f32| {
        let r = 1.0 + 0.45 * (3.0 * t).cos();
        Vec3::new(r * (2.0 * t).cos(), r * (2.0 * t).sin(), 0.45 * (3.0 * t).sin())
    };
    grid(0, nu, nv, |u, v| {
        let t = u * std::f32::consts::TAU;
        let centre = curve(t);
        let tangent = (curve(t + 1e-3) - centre).normalize_or(Vec3::X);
        let side = tangent.cross(Vec3::Z).normalize_or(Vec3::Y);
        let up = side.cross(tangent);
        let a = v * std::f32::consts::TAU;
        let normal = side * a.cos() + up * a.sin();
        (centre + normal * 0.16, normal)
    })
}

/// The base under the knot: the side and the top of a low cylinder.
fn base() -> Face {
    grid(1, 48, 6, |u, v| {
        let a = u * std::f32::consts::TAU;
        let out = Vec3::new(a.cos(), a.sin(), 0.0);
        // up the side for half of it, then across the top to the centre
        if v < 0.5 {
            (out * 1.5 + Vec3::Z * (-0.95 + v * 0.4), out)
        } else {
            (out * (1.5 * (1.0 - v) * 2.0) + Vec3::Z * -0.75, Vec3::Z)
        }
    })
}

/// A level of the wrong shape: a bumpy ball where the knot is, with about
/// a tenth of its triangles (neither nearly empty nor heavy for
/// `repair::plan`, at any level).
fn ball() -> Face {
    grid(0, 80, 32, |u, v| {
        let (a, b) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
        let out = Vec3::new(a.cos() * b.sin(), a.sin() * b.sin(), b.cos());
        (
            out * (1.0 + 0.12 * (a * 5.0).sin() * (b * 4.0).sin()) * Vec3::new(1.4, 1.4, 0.5),
            out,
        )
    })
}

/// The two triangles a creator leaves for a level: a sheet across the box
/// of the shape, which faces the start view (the objects look along it).
fn sheet(material: usize) -> Face {
    let corner = |y: f32, z: f32, u: f32, v: f32| Vertex {
        position: [y * 0.3, y, z],
        normal: [-1.0, 0.0, 0.0],
        uv: [u, v],
        joints: [0; 4],
        weights: [0.0; 4],
    };
    let (lo, hi) = if material == 0 { (-0.6, 0.6) } else { (-0.95, -0.75) };
    Face {
        vertices: vec![
            corner(-1.5, lo, 0.0, 0.0),
            corner(1.5, lo, 1.0, 0.0),
            corner(1.5, hi, 1.0, 1.0),
            corner(-1.5, hi, 0.0, 1.0),
        ],
        indices: vec![0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2],
        material,
    }
}

fn model(faces: Vec<Face>) -> Model {
    Model {
        name: "Demo LOD repair".into(),
        submodel: 0,
        faces,
        skin: None,
        center: Vec3::ZERO,
        size: Vec3::ONE,
    }
}

/// The collapsed asset or the heavy one, and the size its upload gives the
/// object.
pub(crate) fn asset(collapsed: bool) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    encoded(if collapsed {
        vec![sheet(0), sheet(1)]
    } else {
        vec![knot(), base()]
    })
}

/// The asset whose lower levels have the wrong shape, and the size of its
/// object.
pub(crate) fn misshapen() -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    encoded(vec![ball(), base()])
}

/// The asset whose lower levels are the knot again with a twelfth of its
/// triangles, as a creator makes them with care; `scrambled`: with texture
/// coordinates that point anywhere, as an uploader generates them. (The
/// demo objects have no picture to show it: for the tests.)
#[cfg(test)]
pub(crate) fn mistextured(scrambled: bool) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    let mut knot = knot_of(160, 26);
    if scrambled {
        let mut k = 7u32;
        for vertex in &mut knot.vertices {
            k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            vertex.uv = [(k >> 8) as f32 / 16_777_216.0 * 8.0, (k >> 4 & 0xffff) as f32 / 65_536.0];
        }
    }
    encoded(vec![knot, base()])
}

/// The knot on its base as the high level, `lower` as the three others.
fn encoded(lower: Vec<Face>) -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    let mut high = model(vec![knot(), base()]);
    high.normalize()?;
    let mut lower = model(lower);
    lower.normalize_to(high.center, high.size)?;
    let size = high.size;
    let data = encode::asset(
        &[Some(lower.clone()), Some(lower.clone()), Some(lower), Some(high)],
        None,
        &import_mesh::process::Physics::default(),
        encode::Options::default(),
    )?;
    Ok((data, size))
}

/// The mesh of `field`: the file `AURORA_DEMO_LOD_FILE` names, else the
/// heavy knot; the size its upload gives the object.
fn field_asset() -> Result<(Vec<u8>, Vec3), aurora_assets::AssetError> {
    let Some(path) = std::env::var_os("AURORA_DEMO_LOD_FILE") else {
        return asset(false);
    };
    let mut model = file_model(std::path::Path::new(&path))?;
    model.normalize()?;
    let size = model.size;
    let data = encode::asset(
        &[Some(model.clone()), Some(model.clone()), Some(model.clone()), Some(model)],
        None,
        &import_mesh::process::Physics::default(),
        encode::Options::default(),
    )?;
    Ok((data, size))
}

/// The models of a glTF or COLLADA file as one static model: each instance
/// placed as the file places it, the faces of one material together,
/// without the skin. With `AURORA_DEMO_LOD_GLASS` each face of each
/// instance stays a face of its own instead (the eighth takes the rest),
/// so that a part of the model can be of glass.
fn file_model(path: &std::path::Path) -> Result<Model, aurora_assets::AssetError> {
    use aurora_assets::AssetError;
    let bytes = std::fs::read(path).map_err(|e| AssetError::invalid(e.to_string()))?;
    let skeleton = aurora_assets::Skeleton::default();
    let scene = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dae")) {
        import_mesh::collada::parse(&bytes, &skeleton)?
    } else {
        let folder = path.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
        let document = aurora_assets::import_gltf::Document::parse_mesh(&bytes, |name| {
            std::fs::read(folder.join(name)).map_err(|e| AssetError::invalid(e.to_string()))
        })?;
        import_mesh::gltf::parse(&document, &skeleton)?
    };
    let apart = std::env::var_os("AURORA_DEMO_LOD_GLASS").is_some();
    let mut faces: Vec<Face> = Vec::new();
    let mut number = 0;
    for instance in &scene.instances {
        let Some(source) = scene.models.get(instance.model) else {
            continue;
        };
        let turn = glam::Mat3::from_mat4(instance.transform).inverse().transpose();
        for face in &source.faces {
            let material = if apart {
                number += 1;
                (number - 1).min(7)
            } else {
                instance.materials.get(face.material).copied().unwrap_or(face.material)
            };
            let index = match faces.iter().position(|f| f.material == material) {
                Some(index) => index,
                None => {
                    faces.push(Face {
                        vertices: Vec::new(),
                        indices: Vec::new(),
                        material,
                    });
                    faces.len() - 1
                }
            };
            let into = &mut faces[index];
            let base = into.vertices.len() as u32;
            into.vertices.extend(face.vertices.iter().map(|v| Vertex {
                position: instance.transform.transform_point3(Vec3::from(v.position)).to_array(),
                normal: (turn * Vec3::from(v.normal)).normalize_or_zero().to_array(),
                uv: v.uv,
                joints: [0; 4],
                weights: [0.0; 4],
            }));
            into.indices.extend(face.indices.iter().map(|i| i + base));
        }
    }
    let mut split = Vec::new();
    for face in faces {
        split.extend(import_mesh::split_face(face.vertices, face.indices, face.material)?);
    }
    for (slot, face) in split.iter_mut().enumerate() {
        face.material = slot;
    }
    Ok(model(split))
}

/// `field`: the mesh in the scene's mesh cache, repaired; the size of the
/// objects.
fn install_field(scene: &mut crate::scene::Scene) -> Result<Vec3, aurora_assets::AssetError> {
    let (data, modelled) = field_asset()?;
    let header = aurora_assets::parse_mesh_header(&data)?;
    scene.meshes.insert_local(FIELD, Arc::new(data), header, None);
    scene.meshes.repair_local(&FIELD);
    Ok(modelled / modelled.max_element().max(1e-6) * FIELD_SIZE)
}

/// `worn`: the knot, or the model of the file `AURORA_DEMO_LOD_FILE` names,
/// rigged to the chest, 0.5 m across in front of it, its four levels the
/// same (a heavy mesh body); the asset and its skin.
fn worn_asset(
    rig: &crate::scene::anim::Rig,
) -> Result<(Vec<u8>, aurora_assets::MeshHeader, Option<Arc<aurora_assets::SkinInfo>>), aurora_assets::AssetError> {
    use aurora_assets::AssetError;
    let joint = *rig.names.get("mChest").ok_or_else(|| AssetError::invalid("no mChest"))?;
    let inverse = rig.default_world_inv[joint];
    let chest = inverse.inverse().w_axis.truncate();
    // the knot's plane faces the avatar's front (+X)
    let turn = |v: [f32; 3]| Vec3::new(v[2], v[0], v[1]);
    // (the knot is some 2.9 across; a file's model is brought to the same
    // 0.46 m)
    let (mut faces, centre, scale) = match std::env::var_os("AURORA_DEMO_LOD_FILE") {
        Some(path) => {
            let faces = file_model(std::path::Path::new(&path))?.faces;
            let points = || faces.iter().flat_map(|f| &f.vertices).map(|v| Vec3::from(v.position));
            let (min, max) = points().fold((Vec3::MAX, Vec3::MIN), |(min, max), p| (min.min(p), max.max(p)));
            (faces, (min + max) * 0.5, 0.46 / (max - min).max_element().max(1e-6))
        }
        None => {
            // AURORA_DEMO_LOD_LAYERS: a second face a millimetre over the
            // first (in metres once worn), with its texture coordinates.
            // Both of a coarse knot: a blended face makes the whole
            // object four times as complex, and an avatar over the
            // complexity limit draws nothing of what it wears
            let layered = std::env::var_os("AURORA_DEMO_LOD_LAYERS").is_some();
            let mut faces = vec![if layered { knot_of(100, 16) } else { knot() }];
            if layered {
                let mut layer = knot_of(100, 16);
                layer.material = 1;
                for vertex in &mut layer.vertices {
                    vertex.position = (Vec3::from(vertex.position) + Vec3::from(vertex.normal) * (0.001 / 0.16)).to_array();
                }
                faces.push(layer);
            }
            (faces, Vec3::ZERO, 0.16)
        }
    };
    for vertex in faces.iter_mut().flat_map(|f| &mut f.vertices) {
        vertex.position = (chest + Vec3::X * 0.3 + turn((Vec3::from(vertex.position) - centre).to_array()) * scale).to_array();
        vertex.normal = turn(vertex.normal).to_array();
        vertex.joints = [0; 4];
        vertex.weights = [1.0, 0.0, 0.0, 0.0];
    }
    let mut model = model(faces);
    model.skin = Some(import_mesh::Skin {
        names: vec!["mChest".into()],
        inverse_bind: vec![inverse],
        alternate_bind: Vec::new(),
        bind_shape: glam::Mat4::IDENTITY,
        pelvis_offset: 0.0,
    });
    let data = encode::asset(
        &[Some(model.clone()), Some(model.clone()), Some(model.clone()), Some(model)],
        None,
        &import_mesh::process::Physics::default(),
        encode::Options {
            skin: true,
            ..Default::default()
        },
    )?;
    let header = aurora_assets::parse_mesh_header(&data)?;
    let skin = header
        .skin
        .and_then(|range| aurora_assets::mesh::section_bytes(&data, range))
        .map(aurora_assets::decode_skin)
        .transpose()?
        .map(Arc::new);
    Ok((data, header, skin))
}

/// `worn`: the rigged knot in the scene's mesh cache, repaired.
fn install_worn(scene: &mut crate::scene::Scene) -> Result<(), aurora_assets::AssetError> {
    let rig = scene.avatar_lib.rig.clone();
    let (data, header, skin) = worn_asset(&rig)?;
    scene.meshes.insert_local(WORN, Arc::new(data), header, skin);
    scene.meshes.repair_local(&WORN);
    Ok(())
}

/// `AURORA_DEMO_LOD_GLASS`: the faces of glass, and the frame they turn
/// to glass at (none: from the start).
fn glass() -> (Vec<usize>, Option<u64>) {
    let value = std::env::var("AURORA_DEMO_LOD_GLASS").unwrap_or_default();
    let (faces, frame) = match value.split_once('@') {
        Some((faces, frame)) => (faces, frame.trim().parse().ok()),
        None => (value.as_str(), None),
    };
    (faces.split(',').filter_map(|face| face.trim().parse().ok()).collect(), frame)
}

/// `AURORA_DEMO_LOD_SHUT`: the frame the enclosed triangles are drawn
/// again at, as the bar's switch does; they are left out again
/// [`SHUT_BACK`] frames later.
fn shut_switch() -> Option<u64> {
    std::env::var("AURORA_DEMO_LOD_SHUT").ok()?.trim().parse().ok()
}

const SHUT_BACK: u64 = 120;

/// `AURORA_DEMO_LOD_COVER=<frame>`: the bar's measure of what the outfits
/// of the nearest avatars hide starts at this frame, as its button does
/// (`App::measure_worn_cover`; the bar has to be shown).
pub fn covers(frame: u64) -> bool {
    on() && std::env::var("AURORA_DEMO_LOD_COVER").ok().and_then(|v| v.trim().parse().ok()) == Some(frame)
}

/// `AURORA_DEMO_LOD_LAYERS=<frame>`: the bar's count of the layers of
/// what every avatar present wears starts at this frame, as its button
/// does (`App::count_worn_layers`; the bar has to be shown).
pub fn counts_layers(frame: u64) -> bool {
    on() && std::env::var("AURORA_DEMO_LOD_LAYERS").ok().and_then(|v| v.trim().parse().ok()) == Some(frame)
}

/// `AURORA_DEMO_LOD_LAYERS_TRIAL=<frame>`: the bar's trial without the
/// layers its count found starts at this frame, as its button does
/// (`App::try_worn_layers`; after the count of `AURORA_DEMO_LOD_LAYERS`).
pub fn tries_layers(frame: u64) -> bool {
    on() && std::env::var("AURORA_DEMO_LOD_LAYERS_TRIAL")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        == Some(frame)
}

/// The objects at the high level, by version, in the log.
fn log_high_counts(scene: &crate::scene::Scene, frame: u64) {
    log::info!(
        "demo lod repair: frame {frame}, objects drawn at the high level as uploaded and from each lighter version: {:?}, \
         {} of them without enclosed triangles",
        scene.lod_high_variants(),
        scene.lod_shut_objects()
    );
}

/// What the objects of `field` and `worn` are dressed in: one colour, and
/// once `glazed` the faces `AURORA_DEMO_LOD_GLASS` names blended at half of
/// it.
fn dress(glazed: bool) -> Arc<TextureEntry> {
    let mut entry = (*te([0.8, 0.78, 0.74, 1.0], 0, false, 0.0)).clone();
    for face in glass().0.into_iter().filter(|_| glazed) {
        if let Some(face) = entry.faces.get_mut(face) {
            face.color[3] = 0.5;
        }
    }
    // (the layer of AURORA_DEMO_LOD_LAYERS: red over the knot)
    if std::env::var_os("AURORA_DEMO_LOD_LAYERS").is_some()
        && let Some(face) = entry.faces.get_mut(1)
    {
        face.color[..3].copy_from_slice(&[0.85, 0.1, 0.1]);
    }
    Arc::new(entry)
}

/// Where the objects of `field` were put (`field_objects`), for the frame
/// their faces turn to glass at.
static FIELD_PLACE: std::sync::Mutex<Option<(Vec3, Vec3, Vec3)>> = std::sync::Mutex::new(None);

/// `worn`: the rigged knot on the chest of each of the `n` avatars of
/// `AURORA_DEMO_CROWD` (`demo::crowd_events`).
fn worn_objects(n: u32, glazed: bool) -> Vec<ObjectUpdate> {
    let sculpt = SculptParams {
        texture: WORN,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    (0..n)
        .map(|k| {
            let avatar = 100_000 + k * 64;
            let mut worn = prim(
                avatar + WORN_SLOT,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(0.5),
                aurora_prim::VolumeParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                dress(glazed),
                ExtraParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                "",
            );
            worn.parent_id = avatar;
            worn.state = 0x10; // chest
            worn
        })
        .collect()
}

/// `field`: `FIELD_COLUMNS` objects in each row, `FIELD_ROWS` metres along
/// the horizontal look from `pos`, spread across it.
fn field_objects(size: Vec3, pos: Vec3, look: Vec3, glazed: bool) -> Vec<ObjectUpdate> {
    let across = Vec3::new(look.y, -look.x, 0.0);
    let mut out = Vec::new();
    for (row, distance) in FIELD_ROWS.into_iter().enumerate() {
        // our avatar stands between the two middle columns
        let step = (distance * 0.25).max(size.max_element() * 1.2);
        for column in 0..FIELD_COLUMNS {
            let sculpt = SculptParams {
                texture: FIELD,
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let side = (column as f32 - (FIELD_COLUMNS - 1) as f32 * 0.5) * step;
            out.push(prim(
                LOCAL_ID + 100 + (row * FIELD_COLUMNS + column) as u32,
                pos + look * distance + across * side + Vec3::Z * (row as f32 * 0.22 - 1.2),
                Quat::from_rotation_z(look.y.atan2(look.x) + column as f32 * 0.7),
                size,
                aurora_prim::VolumeParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                dress(glazed),
                ExtraParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                "",
            ));
        }
    }
    out
}

/// The three assets in the scene's mesh cache, twice each; the size of the
/// objects.
fn install(scene: &mut crate::scene::Scene) -> Result<Vec3, aurora_assets::AssetError> {
    let mut size = Vec3::ONE;
    for (made, plain, repaired) in [
        (asset(true), COLLAPSED_PLAIN, COLLAPSED),
        (asset(false), HEAVY_PLAIN, HEAVY),
        (misshapen(), MISSHAPEN_PLAIN, MISSHAPEN),
    ] {
        let (data, modelled) = made?;
        size = modelled * SCALE;
        let header = aurora_assets::parse_mesh_header(&data)?;
        let data = Arc::new(data);
        scene.meshes.insert_local(plain, data.clone(), header.clone(), None);
        scene.meshes.insert_local(repaired, data, header, None);
        scene.meshes.repair_local(&repaired);
    }
    Ok(size)
}

/// The six objects of each row: `ROWS` metres along the horizontal look
/// from `pos`, spread across it from the left to the right.
fn objects(size: Vec3, pos: Vec3, look: Vec3) -> Vec<ObjectUpdate> {
    let across = Vec3::new(look.y, -look.x, 0.0);
    let columns = [
        (COLLAPSED_PLAIN, [1.0, 0.55, 0.2, 1.0], "Collapsed levels\nas uploaded"),
        (COLLAPSED, [1.0, 0.55, 0.2, 1.0], "Collapsed levels\nrepaired"),
        (HEAVY_PLAIN, [0.3, 0.6, 1.0, 1.0], "Heavy levels\nas uploaded"),
        (HEAVY, [0.3, 0.6, 1.0, 1.0], "Heavy levels\nrepaired"),
        (MISSHAPEN_PLAIN, [0.35, 0.8, 0.4, 1.0], "Wrong shape\nas uploaded"),
        (MISSHAPEN, [0.35, 0.8, 0.4, 1.0], "Wrong shape\nrepaired"),
    ];
    let mut out = Vec::new();
    for (row, distance) in ROWS.into_iter().enumerate() {
        // the same spread on screen in every row; our avatar stands in the middle
        let step = distance * 0.2;
        for (column, (mesh, color, label)) in columns.into_iter().enumerate() {
            let sculpt = SculptParams {
                texture: mesh,
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let mut entry = (*te(color, 0, false, 0.0)).clone();
            entry.faces[1].color = [0.55, 0.55, 0.6, 1.0];
            let side = (column as f32 - 2.5) * step;
            out.push(prim(
                LOCAL_ID + (row * columns.len() + column) as u32,
                pos + look * distance + across * side + Vec3::Z * (0.4 + distance * RISE[row].tan()),
                Quat::from_rotation_z(look.y.atan2(look.x)) * Quat::from_rotation_y(-0.5),
                size,
                aurora_prim::VolumeParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                Arc::new(entry),
                ExtraParams {
                    sculpt: Some(sculpt),
                    ..Default::default()
                },
                if row == 0 { label } else { "" },
            ));
        }
    }
    out
}

/// The meshes and the objects at ARRIVE_FRAME; the counts at REPORT_FRAMES.
pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64, (eye, forward): (Vec3, Vec3)) {
    if !on() {
        return;
    }
    if REPORT_FRAMES.contains(&frame) {
        let r = crate::scene::meshes::MeshStreamer::repairs();
        log::info!(
            "demo lod repair: frame {frame}, repair {}, {} objects drawn with a level it replaces; \
             {} levels rebuilt, {} rebuilt for their shape, {} rebuilt for their texture, {} lightened, \
             {} kept as uploaded; \
             {} triangles uploaded, {} drawn; {:.1} ms of jobs; \
             lighter high levels {}, {} objects drawn from one; {} made, {} kept as uploaded; \
             {} triangles uploaded, {} drawn; {:.1} ms of jobs; {} levels taken back from the disk cache; \
             {} versions without enclosed triangles ({} triangles left out, {:.1} ms looking for them)",
            if scene.lod_repair { "on" } else { "off" },
            scene.lod_repair_objects().len(),
            r.rebuilt,
            r.reshaped,
            r.retextured,
            r.lightened,
            r.kept,
            r.uploaded_triangles,
            r.drawn_triangles,
            r.ms,
            if scene.lod_lighten { "on" } else { "off" },
            scene.lod_lightened_objects().len(),
            r.high_lightened,
            r.high_kept,
            r.high_uploaded_triangles,
            r.high_drawn_triangles,
            r.high_ms,
            r.from_cache,
            r.shut_levels,
            r.shut_triangles,
            r.shut_ms
        );
        log_high_counts(scene, frame);
    }
    let (_, glass_frame) = glass();
    if let Some(at) = glass_frame.filter(|at| *at > ARRIVE_FRAME) {
        if frame == at {
            // the faces turn to glass on the objects already there
            let objects = if wearing() {
                crate::demo::crowd_count().map(|n| worn_objects(n, true))
            } else {
                let place = *FIELD_PLACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                place.map(|(size, pos, look)| field_objects(size, pos, look, true))
            };
            if let Some(objects) = objects {
                log::info!("demo lod repair: frame {frame}, the faces of glass turn to glass");
                world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
            }
        }
        if [1, 2, 3, 5, 10, 30, 120].contains(&frame.wrapping_sub(at)) {
            log_high_counts(scene, frame);
        }
    }
    if let Some(at) = shut_switch().filter(|at| *at > ARRIVE_FRAME) {
        // what the bar's switch does (`App::show_lod_repair_bar`)
        let since = frame.wrapping_sub(at);
        if since == 0 || since == SHUT_BACK {
            scene.set_lod_shut(world, since != 0);
            let now = if since == 0 { "drawn again" } else { "left out again" };
            log::info!("demo lod repair: frame {frame}, the enclosed triangles are {now}");
        }
        if [1, 2, 3, 5, 10, 30].iter().any(|n| since == *n || since == SHUT_BACK + n) {
            log_high_counts(scene, frame);
        }
    }
    let glazed = glass_frame.is_none_or(|at| at <= ARRIVE_FRAME);
    if frame != ARRIVE_FRAME {
        return;
    }
    let look = Vec3::new(forward.x, forward.y, 0.0).try_normalize().unwrap_or(Vec3::X);
    if wearing() {
        let Some(n) = crate::demo::crowd_count() else {
            log::warn!("demo lod repair: worn needs AURORA_DEMO_CROWD");
            return;
        };
        let start = std::time::Instant::now();
        match install_worn(scene) {
            Ok(()) => {
                log::info!(
                    "demo lod repair: frame {frame}, {n} avatars wearing a knot from {eye:.1?} ({:.0} ms to load)",
                    start.elapsed().as_secs_f64() * 1e3
                );
                world.apply(NetEvent::ObjectUpdates {
                    handle: HANDLE,
                    objects: worn_objects(n, glazed),
                });
            }
            Err(e) => log::warn!("demo lod repair: worn: {e}"),
        }
        return;
    }
    if field() {
        let start = std::time::Instant::now();
        match install_field(scene) {
            Ok(size) => {
                log::info!(
                    "demo lod repair: frame {frame}, field of {} objects {size:.2?} m at {FIELD_ROWS:?} m from {eye:.1?} ({:.0} ms to load)",
                    FIELD_ROWS.len() * FIELD_COLUMNS,
                    start.elapsed().as_secs_f64() * 1e3
                );
                *FIELD_PLACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((size, eye, look));
                world.apply(NetEvent::ObjectUpdates {
                    handle: HANDLE,
                    objects: field_objects(size, eye, look, glazed),
                });
            }
            Err(e) => log::warn!("demo lod repair: field: {e}"),
        }
        return;
    }
    let size = match install(scene) {
        Ok(size) => size,
        Err(e) => {
            log::warn!("demo lod repair: {e}");
            return;
        }
    };
    log::info!("demo lod repair: frame {frame}, rows at {ROWS:?} m from {eye:.1?}");
    world.apply(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: objects(size, eye, look),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_assets::mesh_lod::repair::{Plan, plan};

    /// The three assets have the faults the scenario is about, at every level.
    #[test]
    fn the_assets_have_the_faults_the_repair_looks_for() {
        for (made, expected) in [
            (asset(true), Plan::Rebuild),
            (asset(false), Plan::Lighten),
            (misshapen(), Plan::Check),
        ] {
            let (data, _) = made.unwrap();
            let header = aurora_assets::parse_mesh_header(&data).unwrap();
            let size = |lod: usize| header.lods[header.actual_lod(lod).unwrap()].unwrap().1;
            for lod in 0..3u8 {
                assert_eq!(plan(lod, size(usize::from(lod)), size(3)), expected, "level {lod}");
            }
        }
    }

    /// Each row stands where its level is drawn, for the size of the objects.
    #[test]
    fn the_rows_stand_at_the_distances_of_their_levels() {
        let (_, size) = asset(true).unwrap();
        let radius = (size * SCALE * 0.5).length();
        let fov = 60f32.to_radians();
        for (distance, level) in ROWS.into_iter().zip([3u8, 2, 1, 0]) {
            assert_eq!(crate::scene::lod_for(radius, distance, 2.0, fov), level, "{distance} m");
        }
        // the near row is drawn from the lighter version of the high level
        assert!(crate::scene::high_far(radius, ROWS[0], 2.0, fov));
    }

    /// The field's rows go through every version of the high level of its
    /// knot, then the medium level.
    #[test]
    fn the_field_crosses_every_version_of_the_high_level() {
        let (data, size) = field_asset().expect("knot");
        let radius = (size / size.max_element() * FIELD_SIZE * 0.5).length();
        let fov = 60f32.to_radians();
        let shown: Vec<(u8, u8)> = FIELD_ROWS
            .into_iter()
            .map(|d| {
                (
                    crate::scene::lod_for(radius, d, 2.0, fov),
                    crate::scene::high_band(radius, d, 2.0, fov, false, None),
                )
            })
            .collect();
        for wanted in [(3, 0), (3, 1), (3, 2), (3, 3), (2, 0)] {
            assert!(shown.contains(&wanted), "{wanted:?} in {shown:?}");
        }
        assert!(aurora_assets::parse_mesh_header(&data).is_ok() && size.max_element() > 0.0);
        assert_eq!(
            field_objects(size, Vec3::ZERO, Vec3::X, true).len(),
            FIELD_ROWS.len() * FIELD_COLUMNS
        );
    }

    /// The worn knot is a rigged mesh dense enough for lighter versions, one
    /// per avatar of the crowd, which stands at the distances of all three.
    #[test]
    fn the_worn_knot_is_rigged_and_dense() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let (data, header, skin) = worn_asset(&library.rig).expect("worn knot");
        assert_eq!(skin.expect("skin").joint_names, ["mChest"]);
        let high = header.lods[header.actual_lod(3).unwrap()].unwrap().1;
        assert_eq!(plan(3, high, high), Plan::Lighten);
        assert!(!data.is_empty());
        let objects = worn_objects(40, true);
        assert_eq!(objects.len(), 40);
        for (k, o) in (0u32..).zip(&objects) {
            assert_eq!((o.parent_id, o.local_id), (100_000 + k * 64, 100_000 + k * 64 + WORN_SLOT));
        }
        // from AURORA_DEMO_POS=135,134 the crowd (138 to 152.4 m east) is
        // 3 to 18 m away: every worn version
        let fov = 60f32.to_radians();
        let near = Some(crate::scene::WORN_NEAR);
        let bands: Vec<u8> = [3.0, 6.0, 12.0, 18.0]
            .into_iter()
            .map(|d| crate::scene::high_band(2.2, d, 2.0, fov, true, near))
            .collect();
        assert_eq!(bands, [1, 2, 3, 3]);
    }

    /// The high level of both assets is dense enough for a lighter version.
    #[test]
    fn the_high_level_is_dense() {
        for collapsed in [true, false] {
            let (data, _) = asset(collapsed).unwrap();
            let header = aurora_assets::parse_mesh_header(&data).unwrap();
            let high = header.lods[header.actual_lod(3).unwrap()].unwrap().1;
            assert_eq!(plan(3, high, high), Plan::Lighten);
        }
    }
}
