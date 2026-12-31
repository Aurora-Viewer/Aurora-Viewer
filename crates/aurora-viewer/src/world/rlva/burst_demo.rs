//! The demo of `AURORA_DEMO_RLVA=burst` (#7458): a wardrobe of 500 outfits
//! under #RLV, 30 worn objects, and a controller that locks every folder,
//! then releases it, one command per message.

use crate::world::World;
use aurora_net::inventory::{InvFolder, InvItem};
use uuid::Uuid;

/// `@detachallthis` on every outfit, `@attachallthis` on the first 200.
pub(crate) const COMMANDS: usize = 700;
const OUTFITS: usize = 500;
const PIECES: usize = 8;
const GROUPS: usize = 20;
const WORN: usize = 30;

fn id(n: usize) -> Uuid {
    Uuid::from_u128(0x726c_7662_7572_7374_0000_0000 + n as u128)
}

impl World {
    pub(crate) fn rlva_demo_burst_seed(&mut self) {
        let folder = |id: Uuid, parent: Uuid, name: String| InvFolder {
            id,
            parent,
            name,
            type_default: -1,
            ..Default::default()
        };
        let (rlv, store) = (id(0), id(1));
        let mut folders = vec![
            folder(rlv, self.inventory.root, "#RLV".into()),
            folder(store, self.inventory.root, "Clothes".into()),
        ];
        folders.extend((0..GROUPS).map(|g| folder(id(100 + g), rlv, format!("wardrobe {g}"))));
        folders.extend((0..OUTFITS).map(|n| folder(id(1000 + n), id(100 + n % GROUPS), format!("outfit {n}"))));
        self.inventory.created_folders(folders);
        let owner = self.agent_id;
        let item = |id: Uuid, parent: Uuid, asset_id: Uuid, asset_type: i32, piece: usize| InvItem {
            id,
            parent,
            owner,
            asset_id,
            name: format!("Piece {piece}"),
            asset_type,
            inv_type: 6,
            ..Default::default()
        };
        let pieces = 0..OUTFITS * PIECES;
        self.inventory
            .add_items(pieces.clone().map(|p| item(id(10_000 + p), store, Uuid::nil(), 6, p)).collect());
        // (24: a link to an item)
        self.inventory.add_items(
            pieces
                .map(|p| item(id(20_000 + p), id(1000 + p / PIECES), id(10_000 + p), 24, p))
                .collect(),
        );
        let Some(handle) = self.main_region else {
            return;
        };
        let objects = (0..WORN)
            .map(|p| {
                crate::demo::outfit_attachment(&aurora_net::AttachRequest {
                    item_id: id(10_000 + p * PIECES),
                    owner_id: owner,
                    point: p as u8 % 10 + 1,
                    add: true,
                    flags: 0,
                    group_mask: 0,
                    everyone_mask: 0,
                    next_owner_mask: 0,
                    name: String::new(),
                    desc: String::new(),
                })
            })
            .collect();
        self.apply(aurora_net::NetEvent::ObjectUpdates { handle, objects });
    }

    /// The commands of one burst: every folder locked, or released.
    pub(crate) fn rlva_demo_burst(lock: bool) -> impl Iterator<Item = String> {
        let value = if lock { "n" } else { "y" };
        (0..COMMANDS).map(move |i| {
            let (rule, n) = (["detachallthis", "attachallthis"][i / OUTFITS], i % OUTFITS);
            format!("@{rule}:wardrobe {}/outfit {n}={value}", n % GROUPS)
        })
    }
}
