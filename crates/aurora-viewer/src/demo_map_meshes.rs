//! AURORA_DEMO_MAP=mini,prims: two meshes for the maps, which draw a mesh as
//! the ground it covers once the scene holds it (`world::footprints`): a
//! house built around a courtyard open to the south, and the fence of a
//! garden, a line around it and not the garden. Both are made here and put
//! in the scene's mesh cache, as the preview of an upload is.

use super::*;
use aurora_assets::import_mesh::{self, Face, Model, Vertex, encode};

const HOUSE: Uuid = Uuid::from_u128(0xDE40_6D61_7000_0000_0000_0000_0000_0001);
const FENCE: Uuid = Uuid::from_u128(0xDE40_6D61_7000_0000_0000_0000_0000_0002);
/// The local ids of the two objects, after those of `minimap_prim_event`.
const LOCAL_ID: u32 = 9850;

/// Boxes as the one face of a mesh, each from its low corner to its high
/// one, in metres.
fn model(name: &str, boxes: &[(Vec3, Vec3)]) -> Model {
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (low, high) in boxes {
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for outwards in [false, true] {
                let first = vertices.len() as u32;
                let mut normal = Vec3::ZERO;
                normal[axis] = if outwards { 1.0 } else { -1.0 };
                for (a, b) in [(false, false), (true, false), (true, true), (false, true)] {
                    let mut position = *low;
                    position[axis] = if outwards { high[axis] } else { low[axis] };
                    position[u] = if a { high[u] } else { low[u] };
                    position[v] = if b { high[v] } else { low[v] };
                    vertices.push(Vertex {
                        position: position.to_array(),
                        normal: normal.to_array(),
                        uv: [f32::from(u8::from(a)), f32::from(u8::from(b))],
                        joints: [0; 4],
                        weights: [0.0; 4],
                    });
                }
                // seen from outside, a side turns counter-clockwise
                let corners = if outwards { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
                indices.extend(corners.map(|corner| first + corner));
            }
        }
    }
    Model {
        name: name.into(),
        submodel: 0,
        faces: vec![Face {
            vertices,
            indices,
            material: 0,
        }],
        skin: None,
        center: Vec3::ZERO,
        size: Vec3::ONE,
    }
}

/// The mesh in the scene's cache: the centre of its boxes and their size,
/// which an upload gives the object.
fn install(scene: &mut crate::scene::Scene, id: Uuid, mut model: Model) -> Result<(Vec3, Vec3), aurora_assets::AssetError> {
    model.normalize()?;
    let (centre, size) = (model.center, model.size);
    let data = encode::asset(
        &[None, None, None, Some(model)],
        None,
        &import_mesh::process::Physics::default(),
        encode::Options::default(),
    )?;
    let header = aurora_assets::parse_mesh_header(&data)?;
    scene.meshes.insert_local(id, Arc::new(data), header, None);
    Ok((centre, size))
}

/// The two meshes, someone's, around `center` (where the demo stands our
/// avatar): the house south-east of it, the fence south-west.
pub fn events(scene: &mut crate::scene::Scene, center: Vec3) -> Vec<NetEvent> {
    use crate::ui::context::flags::OBJECT_YOU_OWNER;
    let ground = center.z - 0.84;
    let wall = |low: (f32, f32), high: (f32, f32), height: f32| (Vec3::new(low.0, low.1, 0.0), Vec3::new(high.0, high.1, height));
    // two wings and the block that joins them to the north
    let house = [
        wall((-7.0, -6.0), (-3.0, 6.0), 4.0),
        wall((3.0, -6.0), (7.0, 6.0), 4.0),
        wall((-3.0, 1.0), (3.0, 6.0), 4.0),
    ];
    let fence = [
        wall((-6.0, -6.0), (6.0, -5.75), 1.2),
        wall((-6.0, 5.75), (6.0, 6.0), 1.2),
        wall((-6.0, -5.75), (-5.75, 5.75), 1.2),
        wall((5.75, -5.75), (6.0, 5.75), 1.2),
    ];
    let meshes = [
        (
            HOUSE,
            "Demo courtyard house",
            &house[..],
            (27.0f32, -25.0f32),
            20.0f32,
            [0.78, 0.72, 0.66, 1.0],
        ),
        (FENCE, "Demo garden fence", &fence[..], (-9.0, -29.0), 30.0, [0.5, 0.4, 0.32, 1.0]),
    ];
    let mut objects = Vec::new();
    for (i, (id, name, boxes, at, turn, color)) in meshes.into_iter().enumerate() {
        let (centre, size) = match install(scene, id, model(name, boxes)) {
            Ok(placed) => placed,
            Err(e) => {
                log::warn!("demo map meshes: {name}: {e}");
                continue;
            }
        };
        let sculpt = SculptParams {
            texture: id,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        let rotation = Quat::from_rotation_z(turn.to_radians());
        let mut o = prim(
            LOCAL_ID + i as u32,
            Vec3::new(center.x + at.0, center.y + at.1, ground) + rotation * centre,
            rotation,
            size,
            aurora_prim::VolumeParams {
                sculpt: Some(sculpt),
                ..Default::default()
            },
            te(color, 0, false, 0.0),
            ExtraParams {
                sculpt: Some(sculpt),
                ..Default::default()
            },
            "",
        );
        o.update_flags &= !OBJECT_YOU_OWNER;
        objects.push(o);
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}
