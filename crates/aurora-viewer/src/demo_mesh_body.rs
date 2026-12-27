//! AURORA_DEMO_MESH_BODY: our avatar wears a rigged mesh body with stockings.
//!
//! One rigged mesh of two faces, made here: a smooth body (a torso and two
//! legs, standing beside the system body) bound to the pelvis, the torso,
//! the chest, the hips, the knees and the ankles, so that it moves with the
//! animation as a worn mesh body does; and a second skin 2 mm over the legs,
//! the stockings. What a mesh body gives the traced light that the system
//! body does not: long smooth curves that turn to the eye as the view goes
//! round them, and a second surface lying just over the first.
//!
//! `rezzed`: the same mesh standing in the world beside our avatar, a static
//! mesh that nothing moves: its image once the view has stopped is the one
//! each frame of a turn round it should show. `side=<m>`: how far to our
//! avatar's left it stands (0.9 by default; negative, to its right).
//! `masked`: the skin alpha-masked, as a mesh body's is under its bakes: the
//! tracer weighs each of its faces itself where it commits an opaque one.
//! `creased`: a crease round the top of each thigh whose normals are smooth
//! across it, as a body's where the thigh meets the pelvis, and two small
//! lamps behind it: in such a fold the mesh's normals lean more than 45°
//! from their triangles', which the traced light must take for the
//! surface's own (rt_history.wgsl `smooth_normal`).
//! `slats`: a roof of boards over the body, as wide as the gaps between
//! them: half the sky above, so that a ray to it passes or does not, as
//! under trees or a lattice. The share of the sky a pixel sees is then as
//! unsure as a ray can leave it, and a history too short shows.

use super::*;
use crate::scene::avatar::AvatarLibrary;
use aurora_assets::import_mesh::{self, Face, Model, Skin, Vertex, encode};
use glam::Mat4;

pub const MESH: Uuid = Uuid::from_u128(0xD0D0_B0D1_0000_0000_0000_0000_0000_0001);
/// The body's id; its lamps and the roof's boards take the next ones.
pub const LOCAL: u32 = 9240;
const JOINTS: [&str; 9] = [
    "mPelvis",
    "mTorso",
    "mChest",
    "mHipLeft",
    "mKneeLeft",
    "mAnkleLeft",
    "mHipRight",
    "mKneeRight",
    "mAnkleRight",
];
/// Where the body stands from the skeleton it is bound to.
const BESIDE: Vec3 = Vec3::new(0.0, 0.9, 0.0);
const AROUND: usize = 48;
const RINGS: usize = 40;

fn value() -> Option<String> {
    std::env::var("AURORA_DEMO_MESH_BODY").ok()
}

fn rezzed(value: &str) -> bool {
    value.split(',').any(|w| w.trim().eq_ignore_ascii_case("rezzed"))
}

fn masked(value: &str) -> bool {
    value.split(',').any(|w| w.trim().eq_ignore_ascii_case("masked"))
}

fn creased(value: &str) -> bool {
    value.split(',').any(|w| w.trim().eq_ignore_ascii_case("creased"))
}

/// `side=<m>` of the variable's value.
fn slatted(value: &str) -> bool {
    value.split(',').any(|w| w.trim().eq_ignore_ascii_case("slats"))
}

fn side(value: &str) -> f32 {
    value
        .split(',')
        .find_map(|w| w.trim().strip_prefix("side=").and_then(|m| m.parse::<f32>().ok()))
        .map_or(BESIDE.y, |m| m.clamp(-5.0, 5.0))
}

/// How far over the skin the stockings lie, in metres.
const GAP: f32 = 0.002;

/// The ring of a leg the crease of `creased` is at (of `RINGS`: the top of
/// the thigh, under the torso's end), and how deep it is there (m): none a
/// ring away, so that its two walls are steeper than 45° and the normals of
/// its rings, smooth across it, lean further than that from the walls'.
const CREASE_RING: usize = 33;
const CREASE_DEPTH: f32 = 0.035;

/// A leg's radius at `t` of its length, with the crease or without.
fn leg_radius(t: f32, creased: bool) -> f32 {
    let crease = if creased {
        CREASE_DEPTH * (1.0 - (t * RINGS as f32 - CREASE_RING as f32).abs()).max(0.0)
    } else {
        0.0
    };
    mix3(0.05, 0.07, 0.1, t) * closed(t) - crease
}

/// A tube of `RINGS` rings round the line `centre(t)`, of radii `radius(t)`
/// (forward, sideways), t from 0 at its foot to 1 at its top, with the joints
/// `bind(t)` gives each ring. Both ends close to a point.
fn tube(
    centre: &dyn Fn(f32) -> Vec3,
    radius: &dyn Fn(f32) -> (f32, f32),
    bind: &dyn Fn(f32) -> ([u16; 4], [f32; 4]),
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    let first = vertices.len() as u32;
    let place = |ring: usize, col: usize| {
        let t = ring as f32 / RINGS as f32;
        let a = col as f32 / AROUND as f32 * std::f32::consts::TAU;
        let (forward, sideways) = radius(t);
        centre(t) + Vec3::new(forward * a.cos(), sideways * a.sin(), 0.0)
    };
    for ring in 0..=RINGS {
        let t = ring as f32 / RINGS as f32;
        let (joints, weights) = bind(t);
        for col in 0..=AROUND {
            let here = place(ring, col);
            // the surface's own normal, from its neighbours
            let along = place((ring + 1).min(RINGS), col) - place(ring.saturating_sub(1), col);
            let round = place(ring, (col + 1) % AROUND) - place(ring, (col + AROUND - 1) % AROUND);
            let n = round.cross(along).normalize_or(Vec3::Z * if ring == 0 { -1.0 } else { 1.0 });
            vertices.push(Vertex {
                position: here.to_array(),
                normal: n.to_array(),
                uv: [col as f32 / AROUND as f32, t],
                joints,
                weights,
            });
        }
    }
    let row = (AROUND + 1) as u32;
    for ring in 0..RINGS as u32 {
        for col in 0..AROUND as u32 {
            let a = first + ring * row + col;
            indices.extend([a, a + 1, a + row, a + 1, a + row + 1, a + row]);
        }
    }
}

/// How round an end is: 0 at the tube's two ends, 1 a tenth of the way in.
fn closed(t: f32) -> f32 {
    let e = (t.min(1.0 - t) / 0.1).clamp(0.0, 1.0);
    (1.0 - (1.0 - e) * (1.0 - e)).sqrt()
}

fn mix3(a: f32, b: f32, c: f32, t: f32) -> f32 {
    if t < 0.5 {
        a + (b - a) * (t * 2.0)
    } else {
        b + (c - b) * (t * 2.0 - 1.0)
    }
}

/// Two joints sharing a ring: `w` of the second.
fn pair(a: u16, b: u16, w: f32) -> ([u16; 4], [f32; 4]) {
    let w = w.clamp(0.0, 1.0);
    ([a, b, 0, 0], [1.0 - w, w, 0.0, 0.0])
}

/// The body where an uploader would have it, on the default skeleton: face 0
/// the skin, face 1 the stockings, `GAP` over the legs. `creased`: with the
/// crease round each thigh (`leg_radius`).
fn model(lib: &AvatarLibrary, creased: bool) -> Option<Model> {
    let mut at = [Vec3::ZERO; JOINTS.len()];
    let mut inverse_bind = Vec::new();
    for (i, name) in JOINTS.iter().enumerate() {
        let joint = *lib.rig.names.get(*name)?;
        let inv = *lib.rig.default_world_inv.get(joint)?;
        at[i] = inv.inverse().w_axis.truncate();
        inverse_bind.push(inv);
    }
    // beside the system body, which a worn alpha hides on the grid and
    // stands in the way here
    let [pelvis, torso, chest, hip_l, knee_l, ankle_l, hip_r, knee_r, ankle_r] = at.map(|p| p + BESIDE);
    let mut skin_v = Vec::new();
    let mut skin_i = Vec::new();
    // the torso, from under the hips to the shoulders
    let (low, high) = (hip_l.z - 0.07, chest.z + 0.22);
    tube(
        &|t| Vec3::new(pelvis.x, pelvis.y, low + (high - low) * t),
        &|t| {
            let c = closed(t);
            (mix3(0.15, 0.115, 0.14, t) * c, mix3(0.2, 0.15, 0.2, t) * c)
        },
        &|t| {
            let z = low + (high - low) * t;
            if z < torso.z {
                pair(0, 1, (z - pelvis.z) / (torso.z - pelvis.z).max(1e-3))
            } else {
                pair(1, 2, (z - torso.z) / (chest.z - torso.z).max(1e-3))
            }
        },
        &mut skin_v,
        &mut skin_i,
    );
    let mut stockings_v = Vec::new();
    let mut stockings_i = Vec::new();
    for (hip, knee, ankle, first) in [(hip_l, knee_l, ankle_l, 3u16), (hip_r, knee_r, ankle_r, 6u16)] {
        let foot = ankle - Vec3::Z * 0.05;
        let top = hip + Vec3::Z * 0.04;
        let centre = move |t: f32| {
            let z = foot.z + (top.z - foot.z) * t;
            let (a, b) = if z < knee.z { (ankle, knee) } else { (knee, hip) };
            let s = ((z - a.z) / (b.z - a.z).max(1e-3)).clamp(-0.5, 1.5);
            Vec3::new(a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s, z)
        };
        let bind = move |t: f32| {
            let z = foot.z + (top.z - foot.z) * t;
            if z > knee.z + 0.06 {
                pair(first, first + 1, 0.0)
            } else if z > knee.z - 0.06 {
                pair(first, first + 1, (knee.z + 0.06 - z) / 0.12)
            } else {
                pair(first + 1, first + 2, (ankle.z + 0.04 - z) / 0.08)
            }
        };
        tube(
            &centre,
            &|t| {
                let r = leg_radius(t, creased);
                (r, r)
            },
            &bind,
            &mut skin_v,
            &mut skin_i,
        );
        // the stocking: the same leg, a little wider, up to the middle of the thigh
        let up = 0.78;
        tube(
            &|t| centre(t * up),
            &|t| {
                let r = (mix3(0.05, 0.07, 0.1, t * up) + GAP) * closed(t * up).max(closed(t));
                (r, r)
            },
            &|t| bind(t * up),
            &mut stockings_v,
            &mut stockings_i,
        );
    }
    Some(Model {
        name: "Demo mesh body".into(),
        submodel: 0,
        faces: vec![
            Face {
                vertices: skin_v,
                indices: skin_i,
                material: 0,
            },
            Face {
                vertices: stockings_v,
                indices: stockings_i,
                material: 1,
            },
        ],
        skin: Some(Skin {
            names: JOINTS.iter().map(|n| (*n).into()).collect(),
            inverse_bind,
            alternate_bind: Vec::new(),
            bind_shape: Mat4::IDENTITY,
            pelvis_offset: 0.0,
        }),
        center: Vec3::ZERO,
        size: Vec3::ONE,
    })
}

fn install(lib: &AvatarLibrary, scene: &mut crate::scene::Scene, creased: bool) -> Result<Vec3, aurora_assets::AssetError> {
    let mut model = model(lib, creased).ok_or_else(|| aurora_assets::AssetError::invalid("a joint of the body is missing"))?;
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
    scene.meshes.insert_local(MESH, Arc::new(data), header, skin);
    Ok(size)
}

/// The body, pale skin and dark stockings: worn by `wearer`, or (`at`)
/// standing in the world. `masked`: the skin under an alpha mask that cuts
/// nothing out of its plain texture.
fn body(size: Vec3, wearer: u32, at: Option<(Vec3, Quat)>, masked: bool) -> ObjectUpdate {
    let mut entry = (*te([0.0, 0.0, 0.0, 0.0], 0, false, 0.0)).clone();
    entry.faces[0].color = [0.95, 0.8, 0.72, 1.0];
    if masked {
        entry.faces[0].material_id = MAT_MASK;
    }
    entry.faces[1].color = [0.12, 0.1, 0.12, 1.0];
    let sculpt = SculptParams {
        texture: MESH,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut o = prim(
        LOCAL,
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
    match at {
        Some((position, rotation)) => {
            o.position = position;
            o.rotation = rotation;
        }
        None => {
            o.parent_id = wearer;
            o.state = 0x10; // chest
        }
    }
    o
}

/// The two lamps of `creased`, told from the body's feet (x before it, z
/// up), behind it, where the demo's view starts from: one high and one low,
/// each on a wall of the crease the other does not reach, the high one's
/// light stopped by the body above the crease.
const CREASE_LAMPS: [Vec3; 2] = [Vec3::new(-0.45, 0.0, 1.5), Vec3::new(-0.6, 0.0, 0.45)];

/// The lamp `i` of `creased`, a small glowing box at `at`.
fn crease_lamp(i: usize, at: Vec3) -> ObjectUpdate {
    prim(
        LOCAL + 1 + i as u32,
        at,
        Quat::IDENTITY,
        Vec3::splat(0.05),
        aurora_prim::VolumeParams::default(),
        te([1.0, 0.95, 0.9, 1.0], 0, true, 0.3),
        ExtraParams {
            light: Some(aurora_prim::LightParams {
                color: [1.0, 0.95, 0.9, 1.0],
                radius: 4.0,
                cutoff: 0.0,
                falloff: 0.75,
            }),
            ..Default::default()
        },
        "",
    )
}

/// The boards of `slats`: their number, a board's size (along the body's
/// facing, across it, its thickness) and how high over the body's feet they
/// lie.
const SLATS: usize = 10;
const SLAT: Vec3 = Vec3::new(4.0, 0.2, 0.04);
const SLATS_UP: f32 = 2.6;

/// The board `i` of `slats`, over a body whose feet are at `feet`, facing
/// `facing`: a board's width from the next, the row centred over the body.
fn slat(i: usize, feet: Vec3, facing: Quat) -> ObjectUpdate {
    let across = (i as f32 - (SLATS - 1) as f32 * 0.5) * SLAT.y * 2.0;
    prim(
        LOCAL + 1 + (CREASE_LAMPS.len() + i) as u32,
        feet + facing * Vec3::new(0.0, across, SLATS_UP),
        facing,
        SLAT,
        aurora_prim::VolumeParams::default(),
        te([0.5, 0.45, 0.4, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )
}

/// The mesh, then the body, a little after the arrival.
pub fn tick(world: &mut crate::world::World, scene: &mut crate::scene::Scene, frame: u64) {
    let Some(value) = value().filter(|_| frame == 120) else {
        return;
    };
    let creased = creased(&value);
    let size = match install(&world.avatar_lib, scene, creased) {
        Ok(size) => size,
        Err(e) => {
            log::warn!("demo mesh body: {e}");
            return;
        }
    };
    let Some((wearer, stands)) = world
        .objects
        .index_of_uuid(&world.agent_id)
        .and_then(|i| world.objects.get(i))
        .map(|o| (o.key.local_id, (o.position, o.rotation)))
    else {
        log::warn!("demo mesh body: no avatar to wear it");
        return;
    };
    let at = rezzed(&value).then(|| {
        // (the room's own start: this early our avatar's object may still be
        // at the plaza's)
        let (stands, facing) = if neon_room::enabled() {
            let (at, look) = neon_room::start();
            (at, Quat::from_rotation_z(look.y.atan2(look.x)))
        } else {
            stands
        };
        let at = stands + facing * Vec3::new(0.0, side(&value), 0.0);
        (Vec3::new(at.x, at.y, floor_at(at.x, at.y) + 0.04 + size.z * 0.5), facing)
    });
    let masked = masked(&value);
    let slatted = slatted(&value);
    log::info!(
        "demo mesh body: {size:.3?}, {}{}{}{}",
        if at.is_some() { "rezzed" } else { "worn" },
        if masked { ", masked skin" } else { "" },
        if creased { ", creased thighs, two lamps" } else { "" },
        if slatted { ", under a slatted roof" } else { "" }
    );
    let mut objects = vec![body(size, wearer, at, masked)];
    // (worn, the body stands `BESIDE` the skeleton it is bound to)
    let (feet, facing) = match at {
        Some((centre, facing)) => (centre - Vec3::Z * size.z * 0.5, facing),
        None => {
            let feet = stands.0 + stands.1 * BESIDE;
            (Vec3::new(feet.x, feet.y, floor_at(feet.x, feet.y)), stands.1)
        }
    };
    if creased {
        objects.extend(
            CREASE_LAMPS
                .iter()
                .enumerate()
                .map(|(i, lamp)| crease_lamp(i, feet + facing * *lamp)),
        );
    }
    if slatted {
        objects.extend((0..SLATS).map(|i| slat(i, feet, facing)));
    }
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_says_where_the_body_stands() {
        assert!(!rezzed("1"));
        assert!(rezzed("rezzed") && rezzed("1, Rezzed ,side=2"));
        assert_eq!(side("1"), BESIDE.y);
        assert_eq!(side("rezzed,side=-1.2"), -1.2);
        assert_eq!(side("side=40"), 5.0);
        assert_eq!(side("side=left"), BESIDE.y);
    }

    #[test]
    fn the_value_says_whether_the_skin_is_alpha_masked() {
        assert!(!masked("1") && !masked("rezzed,side=2"));
        assert!(masked("masked") && masked("rezzed, Masked ,side=2"));
        let skin = |value: &str| {
            body(Vec3::ONE, 1, None, masked(value))
                .texture_entry
                .map(|te| te.faces[0].material_id)
        };
        assert_eq!(skin("1"), Some(Uuid::nil()));
        assert_eq!(skin("1,masked"), Some(MAT_MASK));
    }

    #[test]
    fn the_value_says_whether_the_thighs_are_creased() {
        assert!(!creased("1") && !creased("rezzed,masked"));
        assert!(creased("creased") && creased("1, Creased ,masked"));
        let lamps: Vec<_> = (0..CREASE_LAMPS.len()).map(|i| crease_lamp(i, CREASE_LAMPS[i])).collect();
        assert!(lamps.iter().all(|l| l.extra.light.is_some()));
        assert_ne!(lamps[0].local_id, lamps[1].local_id);
        assert!(lamps.iter().all(|l| l.local_id != LOCAL));
    }

    #[test]
    fn the_value_says_whether_a_slatted_roof_stands_over_the_body() {
        assert!(!slatted("1") && !slatted("rezzed,creased"));
        assert!(slatted("slats") && slatted("1, Slats ,masked"));
        let roof: Vec<_> = (0..SLATS).map(|i| slat(i, Vec3::ZERO, Quat::IDENTITY)).collect();
        // (boards as wide as the gaps between them: half the sky above)
        let across: Vec<f32> = roof.iter().map(|s| s.position.y).collect();
        assert!(across.windows(2).all(|w| (w[1] - w[0] - 2.0 * SLAT.y).abs() < 1e-5));
        assert!((across[0] + across[SLATS - 1]).abs() < 1e-5, "centred over the body");
        assert!(roof.iter().all(|s| s.position.z > 2.0 && s.scale == SLAT));
        let mut ids: Vec<u32> = roof.iter().map(|s| s.local_id).collect();
        ids.extend((0..CREASE_LAMPS.len()).map(|i| crease_lamp(i, Vec3::ZERO).local_id));
        ids.push(LOCAL);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), SLATS + CREASE_LAMPS.len() + 1);
    }

    /// The whole numbers a source line names, `9_840`, `9840u32` and the ends
    /// of `9800..9840` among them, not the digits of a fraction.
    fn numbers(line: &str) -> impl Iterator<Item = u32> + '_ {
        line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
            .flat_map(|word| word.split(".."))
            .filter_map(|word| {
                let end = word.find(|c: char| !(c.is_ascii_digit() || c == '_')).unwrap_or(word.len());
                let (digits, suffix) = word.split_at(end);
                let whole = suffix.is_empty()
                    || (suffix.starts_with(['u', 'i']) && matches!(&suffix[1..], "8" | "16" | "32" | "64" | "128" | "size"));
                digits.replace('_', "").parse().ok().filter(|_| whole)
            })
    }

    #[test]
    fn a_source_lines_numbers_are_read_with_their_suffixes() {
        let read: Vec<u32> = numbers("prim(9100u32, 9_101, 0.9102, id) for 9103..9_104_u32 { x9105 }").collect();
        assert_eq!(read, [9100, 9101, 9103, 9104]);
    }

    /// Two demos that give one id each replace the other's object: the
    /// map's house and fence took two boards of the roof.
    #[test]
    fn no_other_demo_names_an_id_of_the_body() {
        let own = LOCAL..=LOCAL + (CREASE_LAMPS.len() + SLATS) as u32;
        // (the backpack worn again takes the next ids from its root's + 100 up, with no end)
        assert!(*own.end() < super::super::worn::ROOT, "below the ids a backpack worn again takes");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut named = Vec::new();
        for entry in std::fs::read_dir(&src).expect("the crate's sources") {
            let path = entry.expect("a source file").path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
            if !name.starts_with("demo") || !name.ends_with(".rs") || name == "demo_mesh_body.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("a demo source");
            for (at, line) in text.lines().enumerate() {
                named.extend(
                    numbers(line)
                        .filter(|id| own.contains(id))
                        .map(|id| format!("{name}:{}: {id}", at + 1)),
                );
            }
        }
        assert!(named.is_empty(), "{named:#?}");
    }

    /// The triangles of a leg, between its rounded ends, one of whose
    /// corners has a normal more than 45° from the triangle's own.
    fn leaning_triangles(creased: bool) -> Vec<usize> {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        tube(
            &|t| Vec3::new(0.0, 0.0, 0.9 * t),
            &|t| (leg_radius(t, creased), leg_radius(t, creased)),
            &|_| pair(0, 1, 0.0),
            &mut vertices,
            &mut indices,
        );
        let ends = RINGS / 10 * AROUND * 2;
        indices
            .chunks(3)
            .enumerate()
            .filter(|(i, _)| (ends..RINGS * AROUND * 2 - ends).contains(i))
            .filter(|(_, t)| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(vertices[i as usize].position));
                let flat = (b - a).cross(c - a).normalize();
                t.iter().any(|&i| Vec3::from(vertices[i as usize].normal).dot(flat) < 0.7)
            })
            .map(|(i, _)| i / (AROUND * 2))
            .collect()
    }

    // What the traced light met on a worn mesh body and no demo mesh had:
    // normals more than 45° from their triangles', in a fold alone.
    #[test]
    fn a_creased_thighs_normals_lean_from_its_walls() {
        assert_eq!(leaning_triangles(false), Vec::<usize>::new());
        let rings = leaning_triangles(true);
        // every triangle of the crease's two walls, and no other
        assert_eq!(rings.len(), 2 * AROUND * 2);
        assert!(rings.iter().all(|&ring| ring == CREASE_RING - 1 || ring == CREASE_RING));
        // under the torso's end, over the stockings' top
        assert!((CREASE_RING as f32 / RINGS as f32) > 0.78 + 1.0 / RINGS as f32);
    }

    #[test]
    fn a_tube_is_closed_and_faces_outwards() {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        tube(
            &|t| Vec3::new(0.0, 0.0, t),
            &|t| (0.2 * closed(t), 0.1 * closed(t)),
            &|_| pair(0, 1, 0.25),
            &mut vertices,
            &mut indices,
        );
        assert_eq!(vertices.len(), (RINGS + 1) * (AROUND + 1));
        assert_eq!(indices.len(), RINGS * AROUND * 6);
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        // both ends close to a point on the axis
        for v in vertices[..=AROUND].iter().chain(&vertices[RINGS * (AROUND + 1)..]) {
            assert!(Vec3::from(v.position).truncate().length() < 1e-6);
        }
        // along its side each normal points away from the axis, and each
        // triangle winds the way its normals face
        for v in &vertices[(RINGS / 2) * (AROUND + 1)..(RINGS / 2 + 1) * (AROUND + 1)] {
            let out = Vec3::from(v.position).truncate().extend(0.0).normalize();
            assert!(Vec3::from(v.normal).dot(out) > 0.7, "{v:?}");
            assert_eq!(v.weights, [0.75, 0.25, 0.0, 0.0]);
        }
        for t in indices.chunks(3).skip(RINGS / 2 * AROUND * 2).take(AROUND * 2) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(vertices[i as usize].position));
            let facing = (b - a).cross(c - a);
            assert!(facing.dot(Vec3::from(vertices[t[0] as usize].normal)) > 0.0);
        }
    }
}
