//! The plaza's mirror, and AURORA_DEMO_MIRROR=1: a mirror of its own on
//! the open patch at (100, 100), the avatar 3 m in front of it, facing it,
//! and blended and shiny things between the two (#3479):
//! - on the left, a skin-coloured sphere under a lace shell (a blended
//!   texture of opaque threads, half-covered borders and holes), as sheer
//!   lingerie over a body;
//! - on the right, a pane of red glass at half alpha, over a black shiny
//!   sphere, as latex;
//! - a closed room around them, lit by a warm lamp, with its own probe.
//!
//! AURORA_DEMO_MIRROR_RECOLOR=1, with it: in the place of the red glass, a
//! tilted box whose faces are in turn polished PBR metal and a matte
//! material, and whose colour changes every other frame, as a script
//! recolouring a prim does on the grid (`tick`). Its materials leave the
//! colour out, so nothing is to change on the screen: the box and its image
//! in the mirror hold still.
//!
//! AURORA_DEMO_MIRROR_SHEETS=1, with it: see-through sheets lying exactly on
//! the room's floor, blue ones and lace ones, three before the mirror and,
//! behind our avatar, two that only the mirror shows, each beside a like one
//! 2 mm over the floor. All are to show whole, in the room and in the mirror,
//! in the view and in a photo of any size: torn in bands, each its own way,
//! before their lead (aurora-render object.wgsl `sheet_lead`).
//!
//! The Legacy Viewer's mirror (a hero probe) draws the whole scene, the
//! blended faces included, lit as the main view: the lace and the glass show
//! in the mirror as they do in front of it, the black sphere stays black and
//! the room keeps its dim warm light, the sun stopped at the roof.

use super::{floor_at, height, prim, shape, te};
use aurora_net::objects::ObjectUpdate;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Mat3, Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

pub const SKIN: Uuid = Uuid::from_u128(0xde19_3e71_0000_4000_8000_0000_0000_0001);
pub const LACE: Uuid = Uuid::from_u128(0xde19_3e71_0000_4000_8000_0000_0000_0002);
/// Local ids taken by `objects`, without the sheets.
const COUNT: u32 = 14;
/// Those of the sheets (AURORA_DEMO_MIRROR_SHEETS=1).
const SHEETS: u32 = 7;

/// AURORA_DEMO_MIRROR_RECOLOR=1 (the module's documentation).
fn recolored() -> bool {
    static ASKED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| enabled() && std::env::var("AURORA_DEMO_MIRROR_RECOLOR").is_ok_and(|v| v.trim() == "1"));
    *ASKED
}

/// The local id `objects` gave the recoloured box, 0 before.
static RECOLORED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The recoloured box as the simulator sends it, in `color`.
fn recolored_box(first: u32, color: [f32; 4]) -> Option<ObjectUpdate> {
    let mut b = objects(first).into_iter().nth(5)?;
    b.texture_entry = Some(te(color, 0, false, 0.0));
    Some(b)
}

/// AURORA_DEMO_MIRROR_RECOLOR=1: every other frame the box comes again in
/// another colour, as an object a script recolours.
pub fn tick(world: &mut crate::world::World, frame: u64) {
    let first = RECOLORED.load(std::sync::atomic::Ordering::Relaxed);
    if !recolored() || first == 0 || !frame.is_multiple_of(2) {
        return;
    }
    let shade = if frame.is_multiple_of(4) { 1.0 } else { 0.5 };
    let Some(mut b) = recolored_box(first, [shade, shade, shade, 1.0]) else {
        return;
    };
    // only the colour changes: the box stays where an edit in the demo put
    // it (linked to another object or not), and stays deleted once deleted
    // (an update would bring it back)
    let Some(now) = world.objects.index_of_uuid(&b.full_id).and_then(|at| world.objects.get(at)) else {
        return;
    };
    (b.parent_id, b.position, b.rotation, b.scale) = (now.parent_id, now.position, now.rotation, now.scale);
    world.apply(aurora_net::NetEvent::ObjectUpdates {
        handle: super::HANDLE,
        objects: vec![b],
    });
}

pub fn enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1") && std::env::var("AURORA_DEMO_MIRROR").is_ok_and(|v| v.trim() == "1")
    });
    *ENABLED
}

/// AURORA_DEMO_MIRROR=plaza: a mirror 12 m ahead of the start view (or of
/// AURORA_DEMO_POS), facing it, its center 2.5 m over the ground. A mirror
/// in a busy place draws all of it a second time: with AURORA_DEMO_CROWD,
/// AURORA_DEMO_LIGHTS and AURORA_DEMO_VEILS, the load of a busy store on
/// the grid (issue #3218).
pub fn plaza_enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1")
            && std::env::var("AURORA_DEMO_MIRROR").is_ok_and(|v| v.trim() == "plaza")
    });
    *ENABLED
}

/// The probe and panel of `AURORA_DEMO_MIRROR=plaza`, from local id `first`.
pub fn plaza(first: u32) -> [ObjectUpdate; 2] {
    // the start view of the plaza (demo.rs `events`)
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let at = eye + look * 12.0;
    let center = Vec3::new(at.x, at.y, height(at.x, at.y) + 2.5);
    // its plane along its local +Z, toward the start view; local Y up
    let front = -look;
    let rot = Quat::from_mat3(&Mat3::from_cols(Vec3::Z.cross(front), Vec3::Z, front));
    mirror(first, center, rot, [0.05, 0.05, 0.05, 1.0])
}

/// The plaza's mirror: the center and rotation of its probe and panel (the
/// probe's plane along its local +Z).
pub fn placement() -> (Vec3, Quat) {
    let (cx, cy) = (140.0, 130.0);
    let rot = Quat::from_rotation_z(-1.2) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    (Vec3::new(cx + 2.0, cy - 9.0, height(cx, cy) + 2.0), rot)
}

/// A mirror as built in SL: an invisible box reflection probe flagged as
/// mirror (its plane through the center, along its +Z), and a shiny 10 cm
/// panel of `color` through that plane.
pub fn mirror(first: u32, center: Vec3, rot: Quat, color: [f32; 4]) -> [ObjectUpdate; 2] {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let probe = aurora_prim::extra::ReflectionProbeParams {
        ambiance: 0.0,
        clip_distance: 0.0,
        flags: 0x1 | 0x4,
    };
    [
        prim(
            first,
            center,
            rot,
            Vec3::new(3.4, 3.0, 1.0),
            boxp,
            te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
            ExtraParams {
                reflection_probe: Some(probe),
                ..Default::default()
            },
            "",
        ),
        prim(
            first + 1,
            center,
            rot,
            Vec3::new(3.0, 2.6, 0.1),
            boxp,
            te(color, 3, false, 0.0),
            ExtraParams::default(),
            "",
        ),
    ]
}

/// The scenario's mirror, 4 m east of (100, 100), facing west, upright
/// (its local Y up).
fn axes() -> (Vec3, Vec3, Quat) {
    let (x, y) = (104.0, 100.0);
    // the room's floor half a metre over the ground, clear of its slope
    let center = Vec3::new(x, y, floor_at(x, y) + 0.5 + 1.6);
    let front = -Vec3::X;
    let rot = Quat::from_mat3(&Mat3::from_cols(-Vec3::Y, Vec3::Z, front));
    (center, front, rot)
}

/// Where the avatar starts, and where it looks: 3 m in front of the mirror,
/// facing it.
pub fn start() -> (Vec3, Vec3) {
    let (center, front, _) = axes();
    let at = center + front * 3.0;
    // on the room's floor (its slab's top 5 cm over the floor level)
    (Vec3::new(at.x, at.y, center.z - 1.6 + 0.05 + 0.84), -front)
}

pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    if !enabled() {
        return None;
    }
    match *id {
        SKIN => Some(solid([224, 172, 140, 255])),
        LACE => Some(lace()),
        _ => None,
    }
}

fn solid(rgba: [u8; 4]) -> (Vec<u8>, u32, u32) {
    const N: usize = 16;
    (rgba.repeat(N * N), N as u32, N as u32)
}

/// Black lace: threads every 8 texels (opaque), a half-covered border on
/// each side of them, holes elsewhere.
fn lace() -> (Vec<u8>, u32, u32) {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let edge = |v: usize| match v % 8 {
                0 => 255,
                1 | 7 => 128,
                _ => 0,
            };
            let a: u8 = edge(x).max(edge(y)).max(edge(x + y));
            let i = (y * N + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[20, 16, 18, a]);
        }
    }
    (rgba, N as u32, N as u32)
}

fn faces(texture: Uuid, color: [f32; 4]) -> Arc<aurora_prim::te::TextureEntry> {
    let mut entry = (*te(color, 0, false, 0.0)).clone();
    for face in &mut entry.faces {
        face.texture = texture;
    }
    Arc::new(entry)
}

/// The mirror and the things around it, from local id `first`.
pub fn objects(first: u32) -> Vec<ObjectUpdate> {
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (center, front, rot) = axes();
    // the avatar's left, looking at the mirror
    let left = Vec3::Z.cross(-front);
    // `distance` in front of the mirror, `offset` to the avatar's left, `up`
    // over the room's floor (level: the mirror's)
    let floor = center.z - 1.6;
    let at = |distance: f32, offset: f32, up: f32| {
        let p = center + front * distance + left * offset;
        Vec3::new(p.x, p.y, floor + up)
    };
    let facing = Quat::from_rotation_arc(Vec3::Y, front);
    let lace = at(1.5, 0.9, 1.3);
    // a dark face, as most mirrors are built: the room's lamp would light a
    // pale one over its reflection
    let mut objects = mirror(first, center, rot, [0.05, 0.05, 0.05, 1.0]).to_vec();
    // AURORA_DEMO_MIRROR_METAL=1: the panel in polished PBR metal (metallic
    // 1, roughness 0.05), where SSR's fresnel weight nears 1, and 5 cm thin:
    // its face 2.5 cm off the probe's plane, where the mirror's weight is
    // 0.74, as a mirror commonly built in SL (#3375)
    if std::env::var_os("AURORA_DEMO_MIRROR_METAL").is_some() {
        objects[1].extra.render_materials = (0..6).map(|f| (f, super::MAT_PBR_METAL[0])).collect();
        objects[1].scale.z = 0.05;
    }
    objects.extend([
        prim(
            first + 2,
            lace,
            Quat::IDENTITY,
            Vec3::splat(0.6),
            sphere,
            faces(SKIN, [1.0; 4]),
            ExtraParams::default(),
            "",
        ),
        prim(
            first + 3,
            lace,
            Quat::IDENTITY,
            Vec3::splat(0.64),
            sphere,
            faces(LACE, [1.0; 4]),
            ExtraParams::default(),
            "",
        ),
        // black, shininess high (latex)
        prim(
            first + 4,
            at(1.5, -0.9, 0.4),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            sphere,
            te([0.02, 0.02, 0.02, 1.0], 3, false, 0.0),
            ExtraParams::default(),
            "",
        ),
        // red glass at half alpha
        prim(
            first + 5,
            at(1.5, -0.9, 1.3),
            facing,
            Vec3::new(0.7, 0.04, 0.9),
            boxp,
            te([0.9, 0.1, 0.1, 0.5], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ),
    ]);
    if recolored() {
        RECOLORED.store(first, std::sync::atomic::Ordering::Relaxed);
        let b = &mut objects[5];
        b.position = at(1.5, -0.2, 0.7);
        b.rotation = Quat::from_rotation_z(0.6) * Quat::from_rotation_x(0.5);
        b.scale = Vec3::splat(0.5);
        b.texture_entry = Some(te([1.0, 1.0, 1.0, 1.0], 0, false, 0.0));
        let materials = [super::MAT_PBR_METAL[0], super::dome::MATERIAL];
        b.extra.render_materials = (0..6).zip(materials.into_iter().cycle()).collect();
    }
    // a closed room around them, lit by a warm lamp and its own probe: the
    // sun stops at its roof, its probe holds its dim warm light, as the
    // rooms of the screenshots in #3479
    let wall = te([0.55, 0.5, 0.45, 1.0], 0, false, 0.0);
    let (length, width, height) = (8.6, 6.0, 3.6);
    let mid = length * 0.5 - 0.6;
    let side = Quat::from_rotation_arc(Vec3::Y, left);
    let room = [
        // behind the camera, behind the mirror, left, right
        (at(8.0, 0.0, height * 0.5), facing, Vec3::new(width, 0.2, height)),
        (at(-0.6, 0.0, height * 0.5), facing, Vec3::new(width, 0.2, height)),
        (at(mid, width * 0.5, height * 0.5), side, Vec3::new(length, 0.2, height)),
        (at(mid, -width * 0.5, height * 0.5), side, Vec3::new(length, 0.2, height)),
        // roof and floor
        (at(mid, 0.0, height), facing, Vec3::new(width, length, 0.2)),
        (at(mid, 0.0, 0.0), facing, Vec3::new(width, length, 0.1)),
    ];
    let mut id = first + 6;
    for (pos, rot, scale) in room {
        objects.push(prim(id, pos, rot, scale, boxp, wall.clone(), ExtraParams::default(), ""));
        id += 1;
    }
    // the lamp under the roof, between the avatar and the mirror: what faces
    // the mirror is lit
    objects.push(prim(
        id,
        at(1.8, 0.0, height - 0.4),
        Quat::IDENTITY,
        Vec3::splat(0.25),
        sphere,
        te([1.0, 0.8, 0.55, 1.0], 0, true, 0.0),
        ExtraParams {
            light: Some(aurora_prim::extra::LightParams {
                color: [1.0, 0.55, 0.25, 1.0],
                radius: 10.0,
                cutoff: 0.0,
                falloff: 0.75,
            }),
            ..Default::default()
        },
        "",
    ));
    // the room's probe, an invisible box filling it
    objects.push(prim(
        id + 1,
        at(mid, 0.0, height * 0.5),
        facing,
        Vec3::new(width - 0.2, length - 0.2, height - 0.2),
        boxp,
        te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
        ExtraParams {
            reflection_probe: Some(aurora_prim::extra::ReflectionProbeParams {
                ambiance: 0.0,
                clip_distance: 0.0,
                flags: 0x1,
            }),
            ..Default::default()
        },
        "",
    ));
    if sheets_wanted() {
        objects.extend(sheets(id + 2, at, facing));
    }
    objects
}

/// AURORA_DEMO_MIRROR_SHEETS=1 (the module's documentation).
fn sheets_wanted() -> bool {
    static ASKED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| enabled() && std::env::var("AURORA_DEMO_MIRROR_SHEETS").is_ok_and(|v| v.trim() == "1"));
    *ASKED
}

/// The local ids `objects` takes in this launch.
pub fn count() -> u32 {
    COUNT + if sheets_wanted() { SHEETS } else { 0 }
}

/// The see-through sheets on the room's floor, from local id `first`: `at`
/// places them (`objects`), `facing` turns them as the room is.
fn sheets(first: u32, at: impl Fn(f32, f32, f32) -> Vec3, facing: Quat) -> Vec<ObjectUpdate> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let blue = || te([0.05, 0.3, 0.9, 0.7], 0, false, 0.0);
    let lace = || faces(LACE, [1.0; 4]);
    // their distance from the mirror, their offset, how far over the floor
    // (its slab's top is 5 cm over the floor level, as theirs) and their turn
    let laid = [
        (0.9, 2.2, 0.0, 0.0, blue()),
        (0.9, 1.1, 0.0, 0.0, lace()),
        (0.9, -2.2, 0.0, 0.2, lace()),
        (5.4, 1.1, 0.0, 0.0, blue()),
        (5.4, 0.0, 0.002, 0.0, blue()),
        (5.4, -1.1, 0.0, 0.0, lace()),
        (5.4, -2.2, 0.002, 0.2, lace()),
    ];
    assert_eq!(laid.len(), SHEETS as usize);
    (first..)
        .zip(laid)
        .map(|(id, (distance, offset, over, turn, entry))| {
            prim(
                id,
                at(distance, offset, over),
                facing * Quat::from_rotation_z(turn),
                Vec3::new(1.0, 1.2, 0.1),
                boxp,
                entry,
                ExtraParams::default(),
                "",
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_fixture_stands_in_front_of_the_mirror() {
        let (lace, w, h) = lace();
        assert_eq!(lace.len(), (w * h * 4) as usize);
        // threads, half-covered borders and holes
        for a in [0, 128, 255] {
            assert!(lace.chunks(4).any(|p| p[3] == a));
        }
        let (center, front, rot) = axes();
        // upright, its plane facing the avatar
        assert!((rot * Vec3::Z).distance(front) < 1e-5 && (rot * Vec3::Y).distance(Vec3::Z) < 1e-5);
        let (at, look) = start();
        // on the plaza's side, facing the mirror
        assert!(front.dot(at - center) > 2.5);
        assert!(look.dot(center - at) > 0.0);
        assert_eq!(objects(1).len(), count() as usize);
        // a sheet's top lies on the floor's: slabs of one thickness, level
        let on = |distance: f32, offset: f32, up: f32| Vec3::new(distance, offset, up);
        let laid = sheets(1, on, Quat::IDENTITY);
        assert_eq!(laid.iter().filter(|o| o.position.z == 0.0 && o.scale.z == 0.1).count(), 5);
    }
}
