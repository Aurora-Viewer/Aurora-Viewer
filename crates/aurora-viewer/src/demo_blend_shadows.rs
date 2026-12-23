//! AURORA_DEMO_BLEND_SHADOWS: alpha-blended prims standing in the sun, to
//! see their shadows (fs_shadow) and what they cost.
//!
//! - `1`: six 2 m panels lying 1.3 m above the ground in a row 14 m along
//!   the start view, left to right: a greenhouse pane (opaque frame, panes at texture alpha 0.5);
//!   the same at face alpha 0.6; an opaque texture at face alpha 0.5, then
//!   0.03, then 0.95; a texture at alpha 0.75 everywhere. As in the Legacy
//!   Viewer, the shadows are: the frame alone, solid; the frame alone,
//!   dithered; dithered; none; solid; dithered.
//! - `behind`: two upright panes 8 m along the start view, the left one
//!   blended at face alpha 0.95, the right one opaque, each before an
//!   opaque slab lying 2.2 m up whose shadow lies on the ground behind the
//!   pane. With ray-traced shadows and the contact shadows, the blended
//!   pane is lit as the opaque one is: it must not show the slab's shadow
//!   seen through it.
//! - `heads`: two matching heads in front of recessed boxes. The left head
//!   has a blended fur texture whose middle is fully opaque; the right
//!   head is the opaque control. With AURORA_RT_GI=1 the box behind the
//!   left cheek must not show through it (#5004). `heads-opaque` replaces
//!   the left texture with the opaque control at exactly the same position.
//! - `dense`: 400 greenhouse panes over a 60 m square ahead, for the cost of
//!   the blended casters (AURORA_PROFILE, AURORA_BLEND_SHADOWS=0 to compare).
//!
//! From the start position, or AURORA_DEMO_POS="x,y".

use super::{BLANK_TEXTURE, HANDLE, height, prim, shape, te};
use aurora_net::NetEvent;
use aurora_net::objects::ObjectUpdate;
use aurora_prim::params::{LL_PCODE_PATH_CIRCLE, LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE_HALF, LL_PCODE_PROFILE_SQUARE};
use aurora_prim::{ExtraParams, TextureEntry};
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

const FIRST_ID: u32 = 86_000;
/// Opaque frame bars around four panes at alpha 128.
const TEX_GREENHOUSE: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0040);
/// Alpha 192 (0.75) everywhere: over the 0.598 cutoff, under 0.88.
const TEX_ALPHA_75: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0041);
const TEX_FUR: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_5004);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Row,
    Behind,
    Heads { blended: bool },
    Dense,
}

fn mode() -> Option<Mode> {
    match std::env::var("AURORA_DEMO_BLEND_SHADOWS").ok()?.trim() {
        "1" => Some(Mode::Row),
        "behind" => Some(Mode::Behind),
        mode @ ("heads" | "heads-opaque") => Some(Mode::Heads { blended: mode == "heads" }),
        "dense" => Some(Mode::Dense),
        _ => None,
    }
}

fn panel(id: u32, pos: Vec3, rot: Quat, texture: Uuid, alpha: f32) -> ObjectUpdate {
    let mut t = TextureEntry::default();
    for f in t.faces.iter_mut() {
        f.texture = texture;
        f.color = [0.85, 0.95, 0.9, alpha];
    }
    prim(
        id,
        pos,
        rot,
        Vec3::new(0.04, 2.0, 2.0),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        Arc::new(t),
        ExtraParams::default(),
        "",
    )
}

pub fn events() -> Vec<NetEvent> {
    let Some(mode) = mode() else {
        return Vec::new();
    };
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let yaw = look.y.atan2(look.x);
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    let upright = Quat::from_rotation_z(yaw);
    // the row: roofs lying 1.3 m above the ground, their shadows on it
    let flat = upright * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let above = |p: Vec3, h: f32| Vec3::new(p.x, p.y, height(p.x, p.y) + h);
    let mut objects = Vec::new();
    match mode {
        Mode::Row => {
            let row = [
                (TEX_GREENHOUSE, 1.0),
                (TEX_GREENHOUSE, 0.6),
                (BLANK_TEXTURE, 0.5),
                (BLANK_TEXTURE, 0.03),
                (BLANK_TEXTURE, 0.95),
                (TEX_ALPHA_75, 1.0),
            ];
            for (k, (texture, alpha)) in row.into_iter().enumerate() {
                // (right of the view: clear of the first-launch windows)
                let p = eye + look * 14.0 - across * (4.0 + (k as f32 - 2.5) * 2.4);
                objects.push(panel(FIRST_ID + k as u32, above(p, 1.3), flat, texture, alpha));
            }
        }
        Mode::Behind => {
            for (k, alpha) in [0.95, 1.0].into_iter().enumerate() {
                let side = across * (1.3 - 2.6 * k as f32);
                let id = FIRST_ID + 2 * k as u32;
                objects.push(panel(id, above(eye + look * 8.0 + side, 1.0), upright, BLANK_TEXTURE, alpha));
                objects.push(panel(id + 1, above(eye + look * 9.6 + side, 2.2), flat, BLANK_TEXTURE, 1.0));
            }
        }
        Mode::Heads { blended } => {
            let center = above(eye + look * 5.0, 2.4);
            objects = heads(center, upright, blended);
        }
        Mode::Dense => {
            for gy in 0..20 {
                for gx in 0..20 {
                    let k = gy * 20 + gx;
                    let p = eye + look * (10.0 + gx as f32 * 3.0) + across * ((gy as f32 - 9.5) * 3.0);
                    objects.push(panel(FIRST_ID + k, above(p, 1.2), upright, TEX_GREENHOUSE, 1.0));
                }
            }
        }
    }
    log::info!("demo blend shadows: {mode:?}, {} panels", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

fn heads(center: Vec3, facing: Quat, blended: bool) -> Vec<ObjectUpdate> {
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let cube = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut objects = Vec::new();
    let left = if blended { TEX_FUR } else { BLANK_TEXTURE };
    for (side, texture) in [(1.12, left), (-1.12, BLANK_TEXTURE)] {
        let mut fur = te([0.92, 0.81, 0.73, 1.0], 0, false, 0.0);
        for face in Arc::make_mut(&mut fur).faces.iter_mut() {
            face.texture = texture;
        }
        let dark = te([0.18, 0.13, 0.15, 1.0], 0, false, 0.0);
        let wall = te([0.46, 0.40, 0.38, 1.0], 0, false, 0.0);
        let mut add = |ahead, left, up, scale, volume, surface| {
            objects.push(prim(
                FIRST_ID + objects.len() as u32,
                center + facing * Vec3::new(ahead, side + left, up),
                facing,
                scale,
                volume,
                surface,
                ExtraParams::default(),
                "",
            ));
        };
        add(0.0, 0.0, 0.0, Vec3::new(0.85, 1.8, 1.9), sphere, fur.clone());
        for sign in [-1.0, 1.0] {
            add(0.03, 0.55 * sign, 0.87, Vec3::new(0.3, 0.43, 0.92), sphere, fur.clone());
            add(-0.36, 0.34 * sign, 0.18, Vec3::new(0.18, 0.18, 0.22), sphere, dark.clone());
        }
        add(-0.42, 0.0, -0.23, Vec3::new(0.28, 0.26, 0.18), sphere, dark);
        // A deep, open-front box straddles one half of each head in the
        // image. The uncovered half sees the sky. Its vertical edge is
        // several metres behind the cheek and cannot cast a stripe on it.
        add(5.0, 0.54, 0.2, Vec3::new(0.1, 1.4, 4.8), cube, wall.clone());
        for sign in [-1.0, 1.0] {
            add(3.6, 0.54 + 0.7 * sign, 0.2, Vec3::new(2.8, 0.1, 4.8), cube, wall.clone());
            add(3.6, 0.54, 0.2 + 2.4 * sign, Vec3::new(2.8, 1.5, 0.1), cube, wall.clone());
        }
    }
    objects
}

/// Pixels of this scenario's textures (RGBA8, 64×64).
pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    const N: u32 = 64;
    match *id {
        TEX_GREENHOUSE => {
            let mut px = Vec::with_capacity((N * N * 4) as usize);
            for y in 0..N {
                for x in 0..N {
                    // bars 4 texels wide on the edges and across the middle
                    let bar = |v: u32| !(4..60).contains(&v) || (30..34).contains(&v);
                    if bar(x) || bar(y) {
                        px.extend_from_slice(&[70, 82, 76, 255]);
                    } else {
                        px.extend_from_slice(&[200, 230, 220, 128]);
                    }
                }
            }
            Some((px, N, N))
        }
        TEX_ALPHA_75 => Some(([220, 200, 160, 192].repeat((N * N) as usize), N, N)),
        TEX_FUR => {
            let mut px = Vec::with_capacity((N * N * 4) as usize);
            for y in 0..N {
                for x in 0..N {
                    // A small soft patch at the UV seam puts the whole
                    // face in the blend pass. Both cheeks stay opaque.
                    let edge = x.min(N - 1 - x).max(y.min(N - 1 - y));
                    let alpha = (edge * 32).min(255) as u8;
                    px.extend_from_slice(&[255, 255, 255, alpha]);
                }
            }
            Some((px, N, N))
        }
        _ => None,
    }
}
