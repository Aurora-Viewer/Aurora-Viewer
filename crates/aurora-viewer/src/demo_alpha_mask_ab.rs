//! Offline layered-alpha benchmark for issues #1696 and #3442.
//! AURORA_DEMO_ALPHA_MASK_AB=planes|cross|spheres|none:<layers>:blend|mask[:touch],
//! marsh:<tufts>[:mask|blend] (cut-out grass in and by the water), or
//! shells:<layers>[:white][:inside] (faint spheres one inside the other, #5563).
use super::{HANDLE, height, prim, shape};
use aurora_net::NetEvent;
use aurora_prim::params::*;
use aurora_prim::te::BLANK_TEXTURE;
use aurora_prim::{ExtraParams, TextureEntry};
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

const TEX_BLEND: Uuid = Uuid::from_u128(0xDE40_AB16_9600_0000_0000_0000_0000_0001);
const TEX_MASK: Uuid = Uuid::from_u128(0xDE40_AB16_9600_0000_0000_0000_0000_0002);
const TEX_GRASS: Uuid = Uuid::from_u128(0xDE40_AB16_9600_0000_0000_0000_0000_0003);
pub fn events() -> Vec<NetEvent> {
    let Ok(spec) = std::env::var("AURORA_DEMO_ALPHA_MASK_AB") else {
        return Vec::new();
    };
    let parts: Vec<_> = spec.split(':').collect();
    if parts.first() == Some(&"none") {
        log::info!("alpha mask AB: scene={spec}, existing demo geometry only");
        return Vec::new();
    }
    let layers = parts.get(1).and_then(|n| n.parse::<u32>().ok()).unwrap_or(64).clamp(1, 512);
    if parts.first() == Some(&"marsh") {
        return marsh(&spec, layers, parts.get(2) != Some(&"blend"));
    }
    if parts.first() == Some(&"shells") {
        let option = |name: &str| parts.iter().skip(2).any(|p| *p == name);
        return shells(&spec, layers, option("white"), option("inside"));
    }
    let texture = if parts.get(2) == Some(&"mask") { TEX_MASK } else { TEX_BLEND };
    let curved = parts.first() == Some(&"spheres");
    let crossing = parts.first() == Some(&"cross");
    let touch = parts.get(3) == Some(&"touch");
    let look = Vec3::new(0.8, 0.4, 0.0).normalize();
    let across = Vec3::new(-look.y, look.x, 0.0);
    let origin = Vec3::new(132.0, 126.0, 0.0);
    let mut objects = Vec::new();
    for k in 0..layers {
        let p = origin + look * (8.0 + k as f32 * 0.06) + across * ((k % 3) as f32 - 1.0) * 0.1;
        let mut te = TextureEntry::default();
        for f in &mut te.faces {
            f.texture = texture;
            f.color = match k % 3 {
                0 => [0.95, 0.45, 0.35, 1.0],
                1 => [0.35, 0.95, 0.45, 1.0],
                _ => [0.45, 0.35, 0.95, 1.0],
            };
            f.offset_s = k as f32 * 0.023;
        }
        let volume = if curved {
            shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0)
        } else {
            shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0)
        };
        let mut o = prim(
            96_000 + k,
            Vec3::new(p.x, p.y, height(p.x, p.y) + 4.0),
            Quat::from_rotation_z(look.y.atan2(look.x) + if crossing { ((k % 3) as f32 - 1.0) * 0.45 } else { 0.0 }),
            Vec3::new(0.035, 18.0, 18.0),
            volume,
            Arc::new(te),
            ExtraParams::default(),
            "",
        );
        if touch {
            o.update_flags |= 1 << 7;
        }
        objects.push(o);
    }
    log::info!("alpha mask AB: scene={spec} layers={layers} touch={touch}");
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// `shells:<layers>[:white][:inside]`: `layers` spheres one inside the
/// other, 3 to 5 m in radius, 9 m ahead of the start view (or of
/// AURORA_DEMO_POS="x,y": the plaza's own objects stand ahead of the default
/// start) and 5.5 m above its ground.
/// Each is a plain veil, 5 % opaque, black or white: the stack of #5563,
/// hardly visible, where each layer of each pixel is lit (black, the
/// lighting has nothing to add: common.wgsl `light_skip`).
/// `inside`: around the start view instead, hollow, the avatar and its
/// camera within the smallest one, so that every pixel of the screen
/// crosses every layer, as for someone standing in such a stack.
fn shells(spec: &str, layers: u32, white: bool, inside: bool) -> Vec<NetEvent> {
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
    // (inside: 2 m behind the avatar, between it and its camera)
    let (along, up) = if inside { (-2.0, 2.0) } else { (9.0, 5.5) };
    let ahead = eye + Vec3::new(0.8, 0.4, 0.0).normalize() * along;
    let centre = Vec3::new(ahead.x, ahead.y, height(eye.x, eye.y) + up);
    let grey = if white { 1.0 } else { 0.0 };
    let mut te = TextureEntry::default();
    for f in &mut te.faces {
        f.texture = BLANK_TEXTURE;
        f.color = [grey, grey, grey, 0.05];
    }
    let te = Arc::new(te);
    let objects: Vec<_> = (0..layers)
        .map(|k| {
            let radius = 3.0 + 2.0 * k as f32 / (layers.max(2) - 1) as f32;
            prim(
                96_000 + k,
                centre,
                Quat::IDENTITY,
                Vec3::splat(radius * 2.0),
                // (inside: hollow, 95 %, the most: seen from within, a plain
                // sphere shows nothing, its faces all turned away)
                shape(
                    LL_PCODE_PATH_CIRCLE,
                    LL_PCODE_PROFILE_CIRCLE_HALF,
                    100,
                    if inside { 47_500 } else { 0 },
                    0,
                ),
                te.clone(),
                ExtraParams::default(),
                "",
            )
        })
        .collect();
    log::info!("alpha mask AB: scene={spec} shells={layers} white={white} inside={inside}");
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Centre of the `marsh` field: in the lagoon west of the plaza, where the
/// shore crosses the water (20 m), so that a start at `AURORA_DEMO_POS=70,128`
/// sees the tufts on the bank and their reflection in the water (#3442).
const MARSH_CENTRE: (f32, f32) = (64.0, 128.0);
/// Radius of the field (m).
const MARSH_RADIUS: f32 = 26.0;

/// `marsh:<tufts>[:mask|blend]`: `tufts` clumps of three crossed grass
/// cards (1.4 m tall, blades with holes between them), scattered over a
/// disc around [`MARSH_CENTRE`], standing in the water or on the bank: the
/// mesh grass of a marsh in a region, drawn by the main pass, the shadows,
/// the water reflection and the probes.
fn marsh(spec: &str, tufts: u32, masked: bool) -> Vec<NetEvent> {
    let texture = if masked { TEX_GRASS } else { TEX_BLEND };
    let mut objects = Vec::new();
    // a golden-angle spiral: even cover, the same layout on every launch
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    for k in 0..tufts {
        let r = MARSH_RADIUS * ((k as f32 + 0.5) / tufts as f32).sqrt();
        let a = k as f32 * golden;
        let (x, y) = (MARSH_CENTRE.0 + r * a.cos(), MARSH_CENTRE.1 + r * a.sin());
        let ground = height(x, y).max(20.0);
        for blade in 0..3u32 {
            let mut te = TextureEntry::default();
            for f in &mut te.faces {
                f.texture = texture;
                f.color = [0.55, 0.75 + 0.05 * blade as f32, 0.35, 1.0];
                f.offset_s = (k * 3 + blade) as f32 * 0.137;
            }
            objects.push(prim(
                97_000 + k * 3 + blade,
                Vec3::new(x, y, ground + 0.55),
                Quat::from_rotation_z(a + blade as f32 * std::f32::consts::FRAC_PI_3),
                Vec3::new(0.02, 1.6, 1.4),
                shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
                Arc::new(te),
                ExtraParams::default(),
                "",
            ));
        }
    }
    log::info!("alpha mask AB: scene={spec} tufts={tufts} cards={}", objects.len());
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    if *id == TEX_GRASS {
        return Some(grass_texture());
    }
    if *id != TEX_BLEND && *id != TEX_MASK {
        return None;
    }
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for _y in 0..64 {
        for x in 0..64 {
            let alpha = if x % 16 < 4 { if *id == TEX_MASK { 255 } else { 160 } } else { 0 };
            rgba.extend_from_slice(&[150, 190, 230, alpha]);
        }
    }
    Some((rgba, 64, 64))
}

/// Grass blades on a 128 px card: eight blades narrowing to their tips,
/// fully opaque or fully empty (about a quarter covered), as cut-out grass.
fn grass_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 128;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        // row 0 is the top of the card: the blades narrow towards it
        let up = 1.0 - y as f32 / N as f32;
        for x in 0..N {
            let cell = x % 16;
            let lean = (up * up * (3.0 + (x / 16) as f32 % 3.0)) as u32;
            let half = 4.5 * (1.0 - up * 0.85);
            let centre = 8 + lean.min(6);
            let inside = (cell as f32 - centre as f32).abs() < half && up < 0.92 - 0.05 * ((x / 16) % 4) as f32;
            let shade = (110.0 + 90.0 * up) as u8;
            rgba.extend_from_slice(&[shade / 2, shade, shade / 3, if inside { 255 } else { 0 }]);
        }
    }
    (rgba, N, N)
}
