//! AURORA_DEMO_TREE_LIGHTS=1: trees full of small lights and two strings of bulbs,
//! for the discs of a true lens (aurora-render true_lens.rs).
//!
//! Along the start view, 10 m ahead: eight dark trees side by side, each wrapped in a layer
//! of 4,096 lights of a centimetre or so (a texture, as creators make them), and before
//! them, over the ground, two hanging strings of bulbs of a centimetre. With a window as
//! large as the photo, 2400 x 1350, there are more lights than 16,384 cells of 4 pixels,
//! which was once all a lens held: those low on the trees had no disc. The bulbs are about
//! a pixel wide: each picture of the lens has them in other pixels, or in none.
//!
//! In the dark: with AURORA_DEMO_LIGHT_PILLARS=walk and AURORA_DEMO_POS=200,90. Nothing
//! moves.

use super::{HANDLE, TEX_FOLIAGE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

const FIRST_ID: u32 = 88_500;
/// The lights of a tree: white dots on nothing.
const TEX_LIGHTS: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0070);
/// The texture's side, and that of the square each light has in it (texels).
const SIDE: u32 = 1024;
const EACH: u32 = 16;
/// The trees, side by side: how many, how wide (m).
const TREES: u32 = 8;
const WIDE: f32 = 2.3;
/// The bulbs of a string.
const BULBS: u32 = 48;

fn enabled() -> bool {
    std::env::var("AURORA_DEMO_TREE_LIGHTS").is_ok_and(|v| v.trim() == "1")
}

pub fn is_texture(id: &Uuid) -> bool {
    *id == TEX_LIGHTS
}

/// Where a light is in its square, and how large (texels): always the same ones.
fn light(column: u32, row: u32) -> (f32, f32, f32) {
    let mut h = column.wrapping_mul(0x9E37_79B1) ^ row.wrapping_mul(0x85EB_CA77);
    let mut next = || {
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        (h >> 8) as f32 / (1 << 24) as f32
    };
    let room = EACH as f32 - 8.0;
    (4.0 + next() * room, 4.0 + next() * room, 2.0 + next())
}

pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    if !is_texture(id) {
        return None;
    }
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (cx, cy, radius) = light(x / EACH, y / EACH);
            let far = ((x % EACH) as f32 + 0.5 - cx).hypot((y % EACH) as f32 + 0.5 - cy);
            let there = (radius + 0.5 - far).clamp(0.0, 1.0);
            pixels.extend_from_slice(&[255, 255, 255, (there * 255.0) as u8]);
        }
    }
    Some((pixels, SIDE, SIDE))
}

pub fn events() -> Vec<NetEvent> {
    if !enabled() {
        return Vec::new();
    }
    // the start view, as AURORA_DEMO_SOFT_SHADOWS has it
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let start = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let level = height(start.x, start.y);
    let at = |ahead: f32, side: f32, up: f32| {
        let p = start + look * ahead + across * side;
        Vec3::new(p.x, p.y, level + up)
    };
    let turn = Quat::from_rotation_z(look.y.atan2(look.x));
    let sheet = || shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let textured = |color: [f32; 4], bright: bool, glow: f32, texture: Uuid| {
        let mut t = (*te(color, 0, bright, glow)).clone();
        for f in &mut t.faces {
            f.texture = texture;
        }
        Arc::new(t)
    };
    let mut objects = Vec::new();
    let mut id = FIRST_ID;
    let mut add = |place: Vec3, size: Vec3, volume, look| {
        id += 1;
        objects.push(prim(id, place, turn, size, volume, look, ExtraParams::default(), ""));
    };
    let colors = [[1.0, 0.72, 0.35, 1.0], [0.6, 0.75, 1.0, 1.0], [1.0, 0.45, 0.6, 1.0]];
    for k in 0..TREES {
        let side = (k as f32 - (TREES - 1) as f32 * 0.5) * WIDE;
        let size = Vec3::new(0.02, WIDE * 0.96, 4.6);
        let color = colors[k as usize % colors.len()];
        add(at(10.0, side, 3.2), size, sheet(), te([0.03, 0.05, 0.03, 1.0], 0, false, 0.0));
        add(
            at(9.95, side, 3.2),
            size,
            sheet(),
            textured([0.1, 0.16, 0.1, 1.0], false, 0.0, TEX_FOLIAGE),
        );
        add(at(9.88, side, 3.2), size, sheet(), textured(color, true, 0.1, TEX_LIGHTS));
    }
    let bulb = || shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    for (ahead, up) in [(7.5, 1.1), (6.0, 0.7)] {
        for k in 0..BULBS {
            let along = k as f32 / (BULBS - 1) as f32 * 2.0 - 1.0;
            let place = at(ahead, along * 5.0, up - 0.4 * (1.0 - along * along));
            add(place, Vec3::splat(0.012), bulb(), te([1.0, 0.85, 0.6, 1.0], 0, true, 0.2));
        }
    }
    log::info!("demo tree lights: {} prims", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}
