//! AURORA_DEMO_DOME=<radius>: an opaque sculpted sphere turned inside out,
//! around the plaza: a sky dome, or a backdrop, as residents build them
//! (#3895). Its faces look inwards, so the sun meets the half on its side
//! from behind: that half casts no shadow, and the plaza stays in the sun.
//! A radius of a few hundred metres takes the dome out of the shadow maps'
//! range on the sun's side.

use super::{HANDLE, floor_at, prim, shape, te};
use aurora_net::NetEvent;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use glam::{Quat, Vec3};
use uuid::Uuid;

const MAP: Uuid = Uuid::from_u128(0xde7e_5c00_0000_4000_8000_0000_0000_0003);
const SIDE: u32 = 64;
const LOCAL_ID: u32 = 81_150;
/// The plaza's centre.
const CENTRE: (f32, f32) = (140.0, 130.0);

/// The dome's radius in metres (`1`: 14 m, the plaza and a little more).
fn radius() -> Option<f32> {
    let value = std::env::var("AURORA_DEMO_DOME").ok()?;
    let r = value.trim().parse::<f32>().ok()?;
    if r > 1.0 {
        Some(r)
    } else if r == 1.0 {
        Some(14.0)
    } else {
        None
    }
}

pub fn events() -> Vec<NetEvent> {
    let Some(radius) = radius() else {
        return Vec::new();
    };
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 3) as usize);
    for y in 0..SIDE {
        let theta = y as f32 / (SIDE - 1) as f32 * std::f32::consts::PI;
        for x in 0..SIDE {
            let phi = x as f32 / SIDE as f32 * std::f32::consts::TAU;
            let p = Vec3::new(theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos());
            let c = ((p * 0.5 + Vec3::splat(0.5)) * 255.0).round();
            pixels.extend_from_slice(&[c.x as u8, c.y as u8, c.z as u8]);
        }
    }
    let encoded = match aurora_assets::j2k::encode_texture_j2k(SIDE, SIDE, 3, &pixels, true) {
        Ok(encoded) => encoded,
        Err(e) => {
            log::warn!("demo dome: cannot encode its map ({e})");
            return Vec::new();
        }
    };
    let cache = crate::settings::asset_cache_dir().join("tex");
    if let Err(e) = std::fs::create_dir_all(&cache).and_then(|()| crate::cache::write(cache.join(format!("{MAP}.j2c")), &encoded)) {
        log::warn!("demo dome: cannot write its map ({e})");
        return Vec::new();
    }
    let mut volume = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE, 175, 0, 0);
    volume.sculpt = Some(SculptParams {
        texture: MAP,
        sculpt_type: LL_SCULPT_TYPE_SPHERE | LL_SCULPT_FLAG_INVERT,
    });
    let dome = prim(
        LOCAL_ID,
        Vec3::new(CENTRE.0, CENTRE.1, floor_at(CENTRE.0, CENTRE.1)),
        Quat::IDENTITY,
        Vec3::splat(2.0 * radius),
        volume,
        te([0.62, 0.7, 0.82, 1.0], 0, false, 0.0),
        ExtraParams {
            sculpt: volume.sculpt,
            ..Default::default()
        },
        "",
    );
    log::info!("demo dome: an inside-out sculpted sphere of {radius} m around the plaza");
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![dome],
    }]
}
