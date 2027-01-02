//! AURORA_DEMO_WORN_MOTION: our avatar wears long hair and a skirt made here,
//! both rigged mesh, and moves, so that worn motion (scene/worn_motion.rs)
//! can be seen without a grid. The value says how the avatar moves: `walk`
//! (a circle, the default), `spin` (turns to and fro) or `still`; `off` only
//! dresses it, the motion left off, for a picture to compare with. With
//! `dress` in it (`dress-walk`) a short dress takes the skirt's place, which
//! only its name, arriving late, tells from a tight top.
//!
//! The hair is made as bought ones are: two linked meshes, the lower strands
//! weighted to the neck and chest and not reaching the crown.

use super::*;
use crate::scene::avatar::AvatarLibrary;
use aurora_assets::import_mesh::{self, Face, Model, Skin, Vertex, encode};
use glam::Mat4;
use winit::keyboard::KeyCode;

const HAIR: Uuid = Uuid::from_u128(0xD0D0_C107_0000_0000_0000_0000_0000_0001);
const SKIRT: Uuid = Uuid::from_u128(0xD0D0_C107_0000_0000_0000_0000_0000_0002);
const STRANDS: Uuid = Uuid::from_u128(0xD0D0_C107_0000_0000_0000_0000_0000_0003);
const STRANDS_LOCAL: u32 = 9892;
const HAIR_LOCAL: u32 = 9890;
const SKIRT_LOCAL: u32 = 9891;
const JOINTS: [&str; 6] = ["mPelvis", "mHead", "mNeck", "mTorso", "mHipLeft", "mHipRight"];
const START: u64 = 120;

fn value() -> Option<String> {
    std::env::var("AURORA_DEMO_WORN_MOTION").ok()
}

struct Bones {
    at: [Vec3; JOINTS.len()],
    inverse_bind: Vec<Mat4>,
}

fn bones(lib: &AvatarLibrary) -> Option<Bones> {
    let mut at = [Vec3::ZERO; JOINTS.len()];
    let mut inverse_bind = Vec::new();
    for (i, name) in JOINTS.iter().enumerate() {
        let joint = *lib.rig.names.get(*name)?;
        let inv = *lib.rig.default_world_inv.get(joint)?;
        at[i] = inv.inverse().w_axis.truncate();
        inverse_bind.push(inv);
    }
    Some(Bones { at, inverse_bind })
}

type Bind = ([u16; 4], [f32; 4]);

/// A sheet of `cols` by `rows` quads, seen from both sides.
fn sheet(cols: usize, rows: usize, point: &dyn Fn(f32, f32) -> (Vec3, Vec3, Bind), vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>) {
    let first = vertices.len() as u32;
    for r in 0..=rows {
        for c in 0..=cols {
            let (u, v) = (c as f32 / cols as f32, r as f32 / rows as f32);
            let (p, n, (joints, weights)) = point(u, v);
            vertices.push(Vertex {
                position: p.to_array(),
                normal: n.to_array(),
                uv: [u, v],
                joints,
                weights,
            });
        }
    }
    let row = cols as u32 + 1;
    for r in 0..rows as u32 {
        for c in 0..cols as u32 {
            let a = first + r * row + c;
            let (b, d, e) = (a + 1, a + row, a + row + 1);
            indices.extend([a, d, b, b, d, e, a, b, d, b, e, d]);
        }
    }
}

fn pair(a: u16, b: u16, w: f32) -> Bind {
    let w = w.clamp(0.0, 1.0);
    ([a, b, 0, 0], [1.0 - w, w, 0.0, 0.0])
}

/// Strands from the crown round the back and the sides of the head, down past
/// the shoulders. `strands`: the lower half of every other one, which the
/// rest leaves out.
fn hair(b: &Bones, strands: bool) -> Face {
    let head = b.at[1] + Vec3::Z * 0.07;
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    const LOCKS: usize = 34;
    for lock in 0..LOCKS {
        // the face, toward +x, stays free
        let a = 0.3 * std::f32::consts::PI + 1.4 * std::f32::consts::PI * (lock as f32 + 0.5) / LOCKS as f32;
        let long = 0.5 + 0.06 * ((lock * 7) % 5) as f32 / 5.0;
        let split = lock % 2 == 1;
        if strands && !split {
            continue;
        }
        const AT: f32 = 0.3;
        let (top, end) = match (split, strands) {
            (true, true) => (AT, 1.0),
            (true, false) => (0.0, AT),
            _ => (0.0, 1.0),
        };
        sheet(
            2,
            if end - top < 0.5 { 8 } else { 24 },
            &|u, v| {
                let v = top + v * (end - top);
                // neighbours overlap a little: skin seen through the hair is skin poking through
                let turn = a + (u - 0.5) * 0.15;
                let out = Vec3::new(turn.cos(), turn.sin(), 0.0);
                // over the skull, then straight down
                let p = if v < 0.25 {
                    let t = v / 0.25 * std::f32::consts::FRAC_PI_2;
                    head + out * (0.125 * t.sin()) + Vec3::Z * (0.125 * t.cos())
                } else {
                    let t = (v - 0.25) / 0.75;
                    head + out * (0.125 + 0.05 * t) - Vec3::Z * (long * t)
                };
                let bind = if v < 0.6 {
                    pair(1, 2, (v - 0.25) * 2.9)
                } else {
                    pair(2, 3, (v - 0.6) * 2.5)
                };
                (p, out, bind)
            },
            &mut vertices,
            &mut indices,
        );
    }
    Face {
        vertices,
        indices,
        material: 0,
    }
}

/// A flared skirt from the waist to the knees.
fn skirt(b: &Bones) -> Face {
    let pelvis = b.at[0];
    let waist = b.at[3].z + 0.02;
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    sheet(
        64,
        24,
        &|u, v| {
            let a = u * std::f32::consts::TAU;
            let out = Vec3::new(a.cos(), a.sin(), 0.0);
            let fold = 1.0 + 0.06 * v * (a * 12.0).sin();
            let z = waist - 0.55 * v;
            let p = Vec3::new(pelvis.x, pelvis.y, z) + Vec3::new(out.x * (0.14 + 0.14 * v), out.y * (0.19 + 0.13 * v), 0.0) * fold;
            let leg = if a.sin() > 0.0 { 4 } else { 5 };
            (p, out, pair(0, leg, (v - 0.2) * a.sin().abs()))
        },
        &mut vertices,
        &mut indices,
    );
    Face {
        vertices,
        indices,
        material: 0,
    }
}

/// A short dress: a tight top, and a flare down to the middle of the thighs.
fn mini_dress(b: &Bones) -> Face {
    let pelvis = b.at[0];
    let waist = b.at[3].z + 0.02;
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    sheet(
        64,
        36,
        &|u, v| {
            let a = u * std::f32::consts::TAU;
            let out = Vec3::new(a.cos(), a.sin(), 0.0);
            let z = waist + 0.27 - 0.62 * v;
            let flare = ((v - 0.45) / 0.55).max(0.0);
            let fold = 1.0 + 0.05 * flare * (a * 10.0).sin();
            let p =
                Vec3::new(pelvis.x, pelvis.y, z) + Vec3::new(out.x * (0.135 + 0.12 * flare), out.y * (0.175 + 0.12 * flare), 0.0) * fold;
            let leg = if a.sin() > 0.0 { 4 } else { 5 };
            let bind = if v < 0.45 {
                pair(3, 0, (v - 0.25) * 5.0)
            } else {
                pair(0, leg, flare * a.sin().abs())
            };
            (p, out, bind)
        },
        &mut vertices,
        &mut indices,
    );
    Face {
        vertices,
        indices,
        material: 0,
    }
}

fn install(scene: &mut crate::scene::Scene, asset: Uuid, face: Face, bones: &Bones) -> Result<Vec3, aurora_assets::AssetError> {
    let mut model = Model {
        name: "Demo worn motion".into(),
        submodel: 0,
        faces: vec![face],
        skin: Some(Skin {
            names: JOINTS.iter().map(|n| (*n).into()).collect(),
            inverse_bind: bones.inverse_bind.clone(),
            alternate_bind: Vec::new(),
            bind_shape: Mat4::IDENTITY,
            pelvis_offset: 0.0,
        }),
        center: Vec3::ZERO,
        size: Vec3::ONE,
    };
    model.normalize()?;
    let size = model.size;
    let data = encode::asset(
        &[None, None, None, Some(model)],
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
    scene.meshes.insert_local(asset, Arc::new(data), header, skin);
    Ok(size)
}

fn worn(local: u32, asset: Uuid, size: Vec3, wearer: u32, point: u8, color: [f32; 4]) -> ObjectUpdate {
    let mut entry = (*te([0.0, 0.0, 0.0, 0.0], 0, false, 0.0)).clone();
    for face in &mut entry.faces {
        face.color = color;
    }
    let sculpt = SculptParams {
        texture: asset,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut o = prim(
        local,
        Vec3::ZERO,
        Quat::IDENTITY,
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
        "",
    );
    o.parent_id = wearer;
    o.name_values = format!("AttachItemID STRING RW SV {asset}");
    // the attachment point, its nibbles swapped
    o.state = point.rotate_left(4);
    o
}

fn dress(world: &mut crate::world::World, scene: &mut crate::scene::Scene) -> Result<(), aurora_assets::AssetError> {
    let missing = || aurora_assets::AssetError::invalid("a joint or the avatar is missing");
    let bones = bones(&world.avatar_lib).ok_or_else(missing)?;
    let wearer = world
        .objects
        .index_of_uuid(&world.agent_id)
        .and_then(|i| world.objects.get(i))
        .map(|o| o.key.local_id)
        .ok_or_else(missing)?;
    let hair_size = install(scene, HAIR, hair(&bones, false), &bones)?;
    let strands_size = install(scene, STRANDS, hair(&bones, true), &bones)?;
    let cloth = if short() { mini_dress(&bones) } else { skirt(&bones) };
    let skirt_size = install(scene, SKIRT, cloth, &bones)?;
    // linked to the hair
    let strands = ObjectUpdate {
        parent_id: HAIR_LOCAL,
        ..worn(STRANDS_LOCAL, STRANDS, strands_size, wearer, 2, [0.28, 0.12, 0.05, 1.0])
    };
    let objects = vec![
        // skull and pelvis
        worn(HAIR_LOCAL, HAIR, hair_size, wearer, 2, [0.28, 0.12, 0.05, 1.0]),
        worn(SKIRT_LOCAL, SKIRT, skirt_size, wearer, 10, [0.7, 0.08, 0.12, 1.0]),
        strands,
    ];
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
    // the classic avatar's own long skirt and hair would hide the two
    world.show_local_bakes([19, 20].map(|slot| (slot, crate::scene::avatar::IMG_INVISIBLE)).into());
    Ok(())
}

fn short() -> bool {
    value().is_some_and(|v| v.contains("dress"))
}

/// The dress's name, as the inventory brings it: after the dress is worn.
fn name_it(world: &mut crate::world::World) {
    let Some(mut item) = world.inventory.items.values().next().cloned() else {
        return;
    };
    item.id = SKIRT;
    item.name = "Demo Anabel MiniDress - Large".into();
    world.inventory.items.insert(SKIRT, item);
}

/// Whether this run turns the setting on.
pub fn enables() -> bool {
    value().is_some_and(|v| v != "off")
}

/// The movement keys this run holds at `frame` (those the viewer's own
/// walking and turning use); none while it stands.
pub fn keys(frame: u64) -> Vec<(KeyCode, bool)> {
    let Some(value) = value() else {
        return Vec::new();
    };
    if frame <= START + 120 {
        return Vec::new();
    }
    if value.contains("spin") {
        let left = ((frame - START - 120) / 40).is_multiple_of(2);
        vec![(KeyCode::ArrowLeft, left), (KeyCode::ArrowRight, !left)]
    } else if value.contains("still") {
        Vec::new()
    } else {
        // a circle
        vec![(KeyCode::ArrowUp, true), (KeyCode::ArrowLeft, true)]
    }
}

pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64) {
    if value().is_some()
        && frame == START
        && let Err(e) = dress(world, scene)
    {
        log::warn!("demo worn motion: {e}");
    }
    if frame == START + 60 && short() {
        name_it(world);
    }
}
