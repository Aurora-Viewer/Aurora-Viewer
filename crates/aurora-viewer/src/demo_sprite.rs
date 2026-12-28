//! The sprite panel of `AURORA_DEMO_TEXANIM`: a script that shows a cell of
//! a 4 × 4 sheet at a time by moving the texture itself, over a texture
//! animation left on at rate 0, as 2D sprite avatars do (#6157). One cell
//! must show at a time, from the script's first move: not the whole sheet,
//! nor a corner of four cells.

use aurora_net::NetEvent;
use aurora_net::objects::{ObjectUpdate, TerseUpdate, TextureAnim};
use aurora_prim::{ExtraParams, TextureEntry, VolumeParams};
use glam::{Quat, Vec3};
use std::sync::{Arc, OnceLock};

/// Past the ids of the crowd and of the hall (demo_hall.rs).
const LOCAL_ID: u32 = 2_400_000;

/// Whether `AURORA_DEMO_TEXANIM` is on.
pub fn active() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AURORA_DEMO_TEXANIM").is_some())
}

/// Frames of the viewer between two moves, about the script's 0.2 s.
const EVERY: u64 = 12;
/// Moves spent on a pose: its two cells take turns.
const POSE: u64 = 8;

/// The texture entry the script sets at its move `step`: two cells side by
/// side for a pose, two poses to a row, eight for the sheet.
fn entry(step: u64) -> Arc<TextureEntry> {
    let pose = step / POSE % 8;
    let column = (pose % 2 * 2 + step % 2) as f32;
    let row = (pose / 2) as f32;
    let mut te = TextureEntry::default();
    for face in &mut te.faces {
        face.texture = super::TEX_FRAMES;
        (face.scale_s, face.scale_t) = (0.25, 0.25);
        (face.offset_s, face.offset_t) = (-0.375 + 0.25 * column, 0.375 - 0.25 * row);
    }
    Arc::new(te)
}

/// The panel, its script's llSetTextureAnim(ANIM_ON | LOOP, ALL_SIDES, 0, 0,
/// 0, 0.0, 0.0) as a full update carries it.
pub fn panel(position: Vec3, rotation: Quat, scale: Vec3, volume: VolumeParams) -> ObjectUpdate {
    let label = "llSetTextureAnim, rate 0";
    let mut o = super::prim(LOCAL_ID, position, rotation, scale, volume, entry(0), ExtraParams::default(), label);
    o.texture_anim = Some(TextureAnim {
        mode: TextureAnim::ON | TextureAnim::LOOP,
        face: -1,
        size_x: 1,
        size_y: 1,
        ..Default::default()
    });
    o
}

/// The script's move at `frame`, where the panel stands.
pub fn tick(frame: u64, world: &crate::world::World) -> Option<NetEvent> {
    if !active() || !frame.is_multiple_of(EVERY) {
        return None;
    }
    let key = crate::world::objects::ObjKey {
        region: super::HANDLE,
        local_id: LOCAL_ID,
    };
    let o = world.objects.get(world.objects.index_of(&key)?)?;
    Some(NetEvent::TerseUpdates {
        handle: super::HANDLE,
        updates: vec![TerseUpdate {
            local_id: LOCAL_ID,
            state: o.state,
            is_avatar: false,
            foot_plane: None,
            position: o.position,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            rotation: o.rotation,
            angular_velocity: Vec3::ZERO,
            texture_entry: Some(entry(frame / EVERY)),
        }],
    })
}
