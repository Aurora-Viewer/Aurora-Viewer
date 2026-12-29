//! The demo's light textures for a studio spot (AURORA_DEMO_PLACED_LIGHTS):
//! an arched window whose top right pane is blue, for a texture projected
//! upside down or mirrored to show at once, and one the agent may not copy,
//! greyed out in the picker.

use crate::world::inventory::{Inventory, actions};
use aurora_net::inventory::InvItem;
use uuid::Uuid;

const BASE: u128 = 0xDE40_1168_0000_0000_0000_0000_0000_0000;
/// The window's texture.
const WINDOW: Uuid = Uuid::from_u128(BASE + 1);
/// Its inventory item.
pub const WINDOW_ITEM: Uuid = Uuid::from_u128(BASE + 2);
const NO_COPY_ITEM: Uuid = Uuid::from_u128(BASE + 3);

/// `AURORA_DEMO_STUDIO_LIGHTS_FILE=<file>`: where the demo saves the studio
/// lights kept on, and reads them at the next start. None: in memory.
pub fn kept_file() -> Option<std::path::PathBuf> {
    std::env::var_os("AURORA_DEMO_STUDIO_LIGHTS_FILE").map(Into::into)
}

/// The side of the picture (texels).
const SIDE: u32 = 256;

/// The two items, at the top of the agent's inventory.
pub fn seed(inv: &mut Inventory, agent: Uuid) {
    // the agent's inventory, as the login gives it
    if inv.owner.is_nil() {
        inv.owner = agent;
    }
    let item = |id: Uuid, name: &str, owner_mask: u32| InvItem {
        id,
        parent: inv.root,
        asset_id: WINDOW,
        name: name.into(),
        owner: agent,
        creator: agent,
        base_mask: actions::FULL,
        owner_mask,
        ..Default::default()
    };
    let items = vec![
        item(WINDOW_ITEM, "Arched window (light)", actions::COPY),
        item(NO_COPY_ITEM, "Arched window (light, no copy)", actions::TRANSFER),
    ];
    inv.add_items(items);
}

pub fn is_texture(id: &Uuid) -> bool {
    *id == WINDOW
}

/// The picture of the window: light panes, dark around them.
pub fn texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    if !is_texture(id) {
        return None;
    }
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (u, v) = ((x as f32 + 0.5) / SIDE as f32, (y as f32 + 0.5) / SIDE as f32);
            pixels.extend(pane(u, v));
        }
    }
    Some((pixels, SIDE, SIDE))
}

/// The colour at `u` across and `v` down the picture (0 to 1).
fn pane(u: f32, v: f32) -> [u8; 4] {
    const DARK: [u8; 4] = [0, 0, 0, 255];
    let (left, right, top, bottom, radius) = (0.2, 0.8, 0.38, 0.94, 0.3);
    let arch = (u - 0.5).hypot(v - top) < radius;
    let inside = (left..right).contains(&u) && (v >= top || arch) && v < bottom;
    // the bars between the panes, three across and four down
    let bar = |t: f32, count: f32| {
        let at = (t * count).fract();
        at.min(1.0 - at) / count < 0.02
    };
    let across = (u - left) / (right - left);
    let down = (v - (top - radius)) / (bottom - top + radius);
    if !inside || bar(across, 3.0) || bar(down, 4.0) {
        DARK
    } else if across > 2.0 / 3.0 && down < 0.5 {
        [70, 120, 255, 255]
    } else {
        [255, 240, 214, 255]
    }
}
