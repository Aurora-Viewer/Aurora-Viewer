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

/// The sculpt map's id, one for each size of the map.
fn map(side: u32) -> Uuid {
    Uuid::from_u128(0xde7e_5c00_0000_4000_8000_0000_0000_0003 | (u128::from(side) << 64))
}

/// `AURORA_DEMO_DOME_SHAPE=<height>[,<map side>]`: the dome's height as a
/// share of its width (1: a sphere) and the side of its sculpt map in texels
/// (64; 16 gives a few wide facets, as a megaprim dome's), for a dome
/// scaled unevenly, as residents flatten theirs.
fn dome_shape() -> (f32, u32) {
    shape_of(&std::env::var("AURORA_DEMO_DOME_SHAPE").unwrap_or_default())
}

fn shape_of(value: &str) -> (f32, u32) {
    let mut parts = value.split(',').map(str::trim);
    let height = parts.next().and_then(|h| h.parse::<f32>().ok()).filter(|h| *h > 0.0).unwrap_or(1.0);
    let side = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        // (a power of two: the encoder of the map takes no other side;
        // 8 at least: a smaller map's mesh is one column, pinched)
        .filter(|s| (8..=256).contains(s) && s.is_power_of_two())
        .unwrap_or(64);
    (height, side)
}
const LOCAL_ID: u32 = 81_150;
/// The plaza's centre.
const CENTRE: (f32, f32) = (140.0, 130.0);

/// The PBR material of `pbr`'s shells: plain, no light of its own.
pub const MATERIAL: Uuid = Uuid::from_u128(0xde7e_5c00_0000_4000_8000_0000_0000_0004);

/// The blended PBR material of `pbrclouds`' inner shell, and the texture of
/// its clouds (`clouds` too): white, more or less opaque from one patch to
/// the next.
pub const CLOUD_MATERIAL: Uuid = Uuid::from_u128(0xde7e_5c00_0000_4000_8000_0000_0000_0005);
const CLOUDS: Uuid = Uuid::from_u128(0xde7e_5c00_0000_4000_8000_0000_0000_0006);
const CLOUDS_SIDE: u32 = 256;

pub fn materials() -> [(Uuid, aurora_assets::PbrMaterial); 2] {
    let plain = aurora_assets::PbrMaterial {
        base_color_factor: [1.0; 4],
        metallic_factor: 0.0,
        roughness_factor: 0.9,
        ..Default::default()
    };
    let clouds = aurora_assets::PbrMaterial {
        base_color_factor: [1.0, 1.0, 1.0, option().1],
        base_color_texture: Some(CLOUDS),
        alpha_mode: aurora_assets::AlphaMode::Blend,
        ..plain.clone()
    };
    [(MATERIAL, plain), (CLOUD_MATERIAL, clouds)]
}

/// `AURORA_DEMO_DOME_GAP=<share>`: how far inside the first shell the second
/// lies, as a share of the radius (0.03 without it).
fn gap() -> f32 {
    std::env::var("AURORA_DEMO_DOME_GAP")
        .ok()
        .and_then(|g| g.trim().parse::<f32>().ok())
        .filter(|g| (0.0..0.5).contains(g))
        .unwrap_or(0.03)
}

/// The clouds' texture: patches a few texels to a few dozen wide, from
/// clear to opaque.
fn cloud_pixels() -> Vec<u8> {
    let mut pixels = Vec::with_capacity((CLOUDS_SIDE * CLOUDS_SIDE * 4) as usize);
    for y in 0..CLOUDS_SIDE {
        for x in 0..CLOUDS_SIDE {
            let (u, v) = (
                x as f32 / CLOUDS_SIDE as f32 * std::f32::consts::TAU,
                y as f32 / CLOUDS_SIDE as f32 * std::f32::consts::TAU,
            );
            let wide = (3.0 * u).sin() * (2.0 * v + 0.7).sin();
            let fine = (17.0 * u + 1.3).sin() * (13.0 * v).sin();
            let alpha = (0.55 + 0.4 * wide + 0.25 * fine).clamp(0.0, 1.0);
            pixels.extend_from_slice(&[235, 238, 245, (alpha * 255.0).round() as u8]);
        }
    }
    pixels
}

/// What follows the radius: `shells`, a second shell inside the first,
/// blended (three quarters opaque, or the opacity that follows: `shells,0.9`),
/// as a sky dome's layer of clouds; `pbr`, the two shells with one plain
/// PBR material, both opaque (its colour replaces the faces', so the
/// opacity does not apply); `clouds`, `shells` with a texture of clouds on the inner
/// shell, more or less opaque from patch to patch; `pbrclouds`, the same
/// with PBR materials, the inner one blended.
fn option() -> (String, f32) {
    let value = std::env::var("AURORA_DEMO_DOME").unwrap_or_default();
    let mut parts = value.split(',').skip(1).map(str::trim);
    let name = parts.next().unwrap_or_default().to_string();
    let opacity = parts.next().and_then(|o| o.parse::<f32>().ok()).unwrap_or(0.74);
    (name, opacity.clamp(0.0, 1.0))
}

/// The dome's radius in metres (`1`: 14 m, the plaza and a little more).
fn radius() -> Option<f32> {
    let value = std::env::var("AURORA_DEMO_DOME").ok()?;
    let r = value.split(',').next()?.trim().parse::<f32>().ok()?;
    if r > 1.0 {
        Some(r)
    } else if r == 1.0 {
        Some(14.0)
    } else {
        None
    }
}

/// `AURORA_DEMO_DOME_VIEW=<azimuth>,<elevation>` (degrees, the azimuth from
/// +x towards +y): at frame 61 the camera stands at the plaza's centre and
/// looks at the dome's wall that way, from 40 m above the plaza.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    if frame != 61 {
        return None;
    }
    let radius = radius()?;
    let value = std::env::var("AURORA_DEMO_DOME_VIEW").ok()?;
    let (az, el) = value.split_once(',')?;
    let (az, el) = (
        az.trim().parse::<f32>().ok()?.to_radians(),
        el.trim().parse::<f32>().ok()?.to_radians(),
    );
    // (inside a dome too small for 40 m, whatever its height)
    let up = (0.3 * radius * dome_shape().0).min(40.0);
    let eye = Vec3::new(CENTRE.0, CENTRE.1, floor_at(CENTRE.0, CENTRE.1) + up);
    Some((eye, eye + 50.0 * Vec3::new(el.cos() * az.cos(), el.cos() * az.sin(), el.sin())))
}

pub fn events() -> Vec<NetEvent> {
    let Some(radius) = radius() else {
        return Vec::new();
    };
    let (height, side) = dome_shape();
    let map = map(side);
    let mut pixels = Vec::with_capacity((side * side * 3) as usize);
    for y in 0..side {
        let theta = y as f32 / (side - 1) as f32 * std::f32::consts::PI;
        for x in 0..side {
            let phi = x as f32 / side as f32 * std::f32::consts::TAU;
            let p = Vec3::new(theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos());
            let c = ((p * 0.5 + Vec3::splat(0.5)) * 255.0).round();
            pixels.extend_from_slice(&[c.x as u8, c.y as u8, c.z as u8]);
        }
    }
    let encoded = match aurora_assets::j2k::encode_texture_j2k(side, side, 3, &pixels, true) {
        Ok(encoded) => encoded,
        Err(e) => {
            log::warn!("demo dome: cannot encode its map ({e})");
            return Vec::new();
        }
    };
    let cache = crate::settings::asset_cache_dir().join("tex");
    if let Err(e) = std::fs::create_dir_all(&cache).and_then(|()| crate::cache::write(cache.join(format!("{map}.j2c")), &encoded)) {
        log::warn!("demo dome: cannot write its map ({e})");
        return Vec::new();
    }
    let mut volume = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE, 175, 0, 0);
    volume.sculpt = Some(SculptParams {
        texture: map,
        sculpt_type: LL_SCULPT_TYPE_SPHERE | LL_SCULPT_FLAG_INVERT,
    });
    let (option, opacity) = option();
    let pbr = option == "pbr" || option == "pbrclouds";
    let clouds = option == "clouds" || option == "pbrclouds";
    if clouds {
        let written = aurora_assets::j2k::encode_texture_j2k(CLOUDS_SIDE, CLOUDS_SIDE, 4, &cloud_pixels(), true)
            .map_err(|e| e.to_string())
            .and_then(|bytes| crate::cache::write(cache.join(format!("{CLOUDS}.j2c")), &bytes).map_err(|e| e.to_string()));
        if let Err(e) = written {
            log::warn!("demo dome: cannot write its clouds ({e})");
            return Vec::new();
        }
    }
    let shell = |id: u32, radius: f32, color: [f32; 4], texture: Option<Uuid>, material: Uuid| {
        prim(
            id,
            Vec3::new(CENTRE.0, CENTRE.1, floor_at(CENTRE.0, CENTRE.1)),
            Quat::IDENTITY,
            2.0 * radius * Vec3::new(1.0, 1.0, height),
            volume,
            match texture {
                Some(texture) => {
                    let mut entry = (*te(color, 0, false, 0.0)).clone();
                    for face in entry.faces.iter_mut() {
                        face.texture = texture;
                    }
                    std::sync::Arc::new(entry)
                }
                None => te(color, 0, false, 0.0),
            },
            ExtraParams {
                sculpt: volume.sculpt,
                render_materials: if pbr { vec![(0, material)] } else { Vec::new() },
                ..Default::default()
            },
            "",
        )
    };
    let mut objects = vec![shell(LOCAL_ID, radius, [0.62, 0.7, 0.82, 1.0], None, MATERIAL)];
    if pbr || clouds || option == "shells" {
        objects.push(shell(
            LOCAL_ID + 1,
            radius * (1.0 - gap()),
            [1.0, 1.0, 1.0, opacity],
            clouds.then_some(CLOUDS),
            if option == "pbrclouds" { CLOUD_MATERIAL } else { MATERIAL },
        ));
    }
    log::info!(
        "demo dome: {} inside-out sculpted sphere(s) of {radius} m around the plaza",
        objects.len()
    );
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map side the option takes makes a dome: a power of two (the
    /// encoder's), and a mesh of four rows and columns at least (a map of
    /// 4 texels a side gives one column, pinched to its poles).
    #[test]
    fn a_dome_shapes_map_side_makes_a_mesh() {
        for side in 0..=512u32 {
            let taken = shape_of(&format!("0.4,{side}")).1;
            assert!(taken == side || taken == 64, "{side} gave {taken}");
            assert!(taken.is_power_of_two(), "{side}");
            let (s, t) = aurora_prim::sculpt::sculpt_calc_mesh_resolution(taken, taken, 4.0);
            assert!(s >= 4 && t >= 4, "a map of {side} gives a mesh of {s} x {t}");
        }
        assert_eq!(shape_of("0.4,16"), (0.4, 16));
        assert_eq!(shape_of("0.4,8"), (0.4, 8));
        assert_eq!(shape_of(""), (1.0, 64));
    }
}
