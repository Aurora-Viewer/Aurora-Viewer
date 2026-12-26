//! AURORA_DEMO_DECK=1|below|map|map-below: a wide pale deck 3 m over a white
//! floor, high above the plaza, for the traced indirect light between two
//! bright faces that face each other: seen from beside, where the view shows
//! the floor and not the deck's underside, or from under the deck (`below`),
//! where it shows both. `map`: the deck has a PBR material whose emissive
//! colour is white and whose emissive map is black, as exported materials
//! that do not glow often are: the view draws no glow on it.

use super::*;

const FLOOR: u32 = 3_710_001;
const DECK: u32 = 3_710_002;
/// The floor's top, above the plaza: nothing else of the demo is near.
const HEIGHT: f32 = 60.0;
const GAP: f32 = 3.0;
pub const MATERIAL: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_00DE);
pub const TEX_NO_GLOW: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_00DE);

/// The deck's material of `map`: a pale base, white emissive colour, black
/// emissive map.
pub fn materials() -> [(Uuid, aurora_assets::PbrMaterial); 1] {
    [(
        MATERIAL,
        aurora_assets::PbrMaterial {
            base_color_factor: [0.9, 0.75, 0.6, 1.0],
            metallic_factor: 0.0,
            roughness_factor: 0.8,
            emissive_factor: [1.0; 3],
            emissive_texture: Some(TEX_NO_GLOW),
            ..Default::default()
        },
    )]
}

fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_DECK").ok()
}

pub fn enabled() -> bool {
    mode().is_some()
}

fn centre() -> Vec3 {
    let (x, y) = (131.0, 134.0);
    Vec3::new(x, y, floor_at(x, y) + HEIGHT)
}

fn slab(id: u32, at: Vec3, size: Vec3, color: [f32; 4]) -> ObjectUpdate {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    prim(
        id,
        at,
        Quat::IDENTITY,
        size,
        boxp,
        te(color, 0, false, 0.0),
        ExtraParams::default(),
        "",
    )
}

/// The camera at frame 61: beside the deck and a little above the floor,
/// looking under it, or under its near edge looking along its underside.
pub fn view(frame: u64) -> Option<(Vec3, Vec3)> {
    if frame != 61 {
        return None;
    }
    let below = mode()?.ends_with("below");
    let c = centre();
    let eye = if below {
        c + Vec3::new(0.0, -14.0, 1.2)
    } else {
        c + Vec3::new(0.0, -42.0, 2.2)
    };
    Some((eye, c + Vec3::new(0.0, 0.0, if below { 2.2 } else { 1.0 })))
}

pub fn tick(world: &mut crate::world::World, frame: u64) {
    if !enabled() || frame != 60 {
        return;
    }
    let c = centre();
    let mut deck = slab(DECK, c + Vec3::Z * (GAP + 0.15), Vec3::new(40.0, 40.0, 0.3), [0.9, 0.75, 0.6, 1.0]);
    if mode().is_some_and(|m| m.starts_with("map")) {
        deck.extra.render_materials = (0..6).map(|f| (f, MATERIAL)).collect();
    }
    let objects = vec![
        slab(FLOOR, c - Vec3::Z * 0.25, Vec3::new(64.0, 64.0, 0.5), [1.0, 1.0, 1.0, 1.0]),
        deck,
    ];
    log::info!("demo deck: a pale deck {GAP} m over a white floor");
    world.apply(NetEvent::ObjectUpdates { handle: HANDLE, objects });
}
