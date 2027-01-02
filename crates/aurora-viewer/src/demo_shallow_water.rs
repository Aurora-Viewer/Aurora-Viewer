//! AURORA_DEMO_BLEND_AO=water: a tabletop harbor, shallow see-through water
//! with thin posts standing in it. Ahead of the start position, left of the
//! avatar:
//! - an opaque sandy bed;
//! - a blended PBR sheet 2.6 cm over it (opacity 0.42, a rippled normal
//!   map), and two fainter ones of a tide 0.8 and 1.6 cm over that one, on
//!   half of the harbor;
//! - opaque wooden posts 8 mm thick through the sheets, a few pixels wide on
//!   the screen: some hold a low jetty at its edges, the others stand alone.
//!
//! Nothing moves: from one place of the camera to the next, the water before
//! a post must not change its shade.

use super::{BLANK_TEXTURE, TEX_BUMPS, floor_at, prim, shape, te};
use aurora_assets::{AlphaMode, PbrMaterial, TextureTransform};
use aurora_net::objects::ObjectUpdate;
use aurora_prim::ExtraParams;
use aurora_prim::params::*;
use aurora_prim::te::TextureEntry;
use glam::{Quat, Vec3};
use std::sync::Arc;
use uuid::Uuid;

const WATER: Uuid = Uuid::from_u128(0xde19_3e71_0000_4000_8000_0000_0000_0011);
const TIDE: Uuid = Uuid::from_u128(0xde19_3e71_0000_4000_8000_0000_0000_0012);

/// Where the posts stand from the middle of the bed, along the start view
/// and to its left (m), and how high they rise over the bed: the first six
/// under the jetty, the others alone.
const POSTS: [(f32, f32, f32); 12] = [
    (-0.194, -0.134, 0.05),
    (-0.194, 0.08, 0.05),
    (-0.194, 0.294, 0.05),
    (0.034, -0.134, 0.05),
    (0.034, 0.08, 0.05),
    (0.034, 0.294, 0.05),
    (-0.32, -0.35, 0.08),
    (-0.32, -0.15, 0.08),
    (-0.32, 0.05, 0.08),
    (-0.1, -0.35, 0.08),
    (0.2, -0.35, 0.08),
    (0.2, 0.0, 0.08),
];
/// How thick the posts are (m).
const THICK: f32 = 0.008;
/// Local ids taken by `objects`: the bed, the three sheets, the jetty.
pub const COUNT: u32 = 5 + POSTS.len() as u32;

/// How high the sheets lie over the bed (m).
const SHEETS: [f32; 3] = [0.026, 0.034, 0.042];

pub fn enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("AURORA_DEMO").is_ok_and(|v| v.trim() == "1")
            && std::env::var("AURORA_DEMO_BLEND_AO").is_ok_and(|v| v.trim() == "water")
    });
    *ENABLED
}

pub fn materials() -> Vec<(Uuid, PbrMaterial)> {
    let sheet = |color: [f32; 4]| {
        let mut transforms = [TextureTransform::default(); 4];
        // (the normal map: ripples a few centimetres long)
        transforms[1].scale = [3.0, 3.0];
        PbrMaterial {
            base_color_factor: color,
            normal_texture: Some(TEX_BUMPS),
            metallic_factor: 0.6,
            roughness_factor: 0.18,
            alpha_mode: AlphaMode::Blend,
            transforms,
            ..Default::default()
        }
    };
    vec![(WATER, sheet([0.25, 0.75, 0.88, 0.42])), (TIDE, sheet([0.6, 0.9, 0.95, 0.15]))]
}

/// A sheet: the top of a very thin box, its other faces invisible.
fn sheet_faces() -> Arc<TextureEntry> {
    let mut entry = TextureEntry::default();
    for (index, face) in entry.faces.iter_mut().enumerate() {
        face.texture = BLANK_TEXTURE;
        face.color = [1.0, 1.0, 1.0, if index == 0 { 1.0 } else { 0.0 }];
    }
    Arc::new(entry)
}

/// The harbor, from local id `first`, 2 m ahead of the start position
/// `(sx, sy)` along the start look-at (0.8, 0.4).
pub fn objects(first: u32, sx: f32, sy: f32) -> Vec<ObjectUpdate> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (dx, dy) = (0.894_427_2, 0.447_213_6);
    let ahead = Vec3::new(dx, dy, 0.0);
    let left = Vec3::new(-dy, dx, 0.0);
    let facing = Quat::from_rotation_z(dy.atan2(dx));
    let (x, y) = (sx + dx * 2.0 - dy * 0.9, sy + dy * 2.0 + dx * 0.9);
    // the bed's upper side
    let bed = Vec3::new(x, y, floor_at(x, y) + 0.9);
    let wood = te([0.42, 0.26, 0.15, 1.0], 0, false, 0.0);
    let mut objects = Vec::with_capacity(COUNT as usize);
    let mut id = first;
    let mut add = |at: Vec3, scale: Vec3, entry, material: Option<Uuid>| {
        let extra = ExtraParams {
            render_materials: material.map(|material| (0, material)).into_iter().collect(),
            ..Default::default()
        };
        objects.push(prim(id, at, facing, scale, boxp, entry, extra, ""));
        id += 1;
    };
    add(
        bed - Vec3::Z * 0.02,
        Vec3::new(0.9, 1.1, 0.04),
        te([0.86, 0.78, 0.58, 1.0], 0, false, 0.0),
        None,
    );
    for (k, height) in SHEETS.into_iter().enumerate() {
        // the tide over the half on the left
        let (at, width, material) = if k == 0 {
            (bed, 1.1, WATER)
        } else {
            (bed + left * 0.275, 0.55, TIDE)
        };
        let thin = 0.0005;
        add(
            at + Vec3::Z * (height - thin * 0.5),
            Vec3::new(0.9, width, thin),
            sheet_faces(),
            Some(material),
        );
    }
    add(
        bed + ahead * -0.08 + left * 0.08 + Vec3::Z * 0.06,
        Vec3::new(0.24, 0.44, 0.02),
        wood.clone(),
        None,
    );
    for (along, across, height) in POSTS {
        add(
            bed + ahead * along + left * across + Vec3::Z * (height * 0.5),
            Vec3::new(THICK, THICK, height),
            wood.clone(),
            None,
        );
    }
    objects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_posts_stand_through_the_sheets() {
        assert_eq!(objects(1, 100.0, 100.0).len(), COUNT as usize);
        assert!(POSTS.iter().all(|post| post.2 > SHEETS[2]));
        assert!(materials().iter().all(|(_, m)| m.alpha_mode == AlphaMode::Blend));
    }
}
