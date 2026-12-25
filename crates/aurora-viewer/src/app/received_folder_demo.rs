//! AURORA_DEMO_INVENTORY=aurora-received-folder[-compact|-narrowed]: an
//! object's kept offer whose folder arrives before its items, with "Show
//! accepted items in the inventory" on.
use super::*;
use aurora_net::inventory::{InvFolder, InvItem};
use uuid::Uuid;

/// The folder the object gives.
const GIVEN: Uuid = Uuid::from_u128(0x0FFE_0000_0000_0000_0000_0000_0000_0100);

impl App {
    pub(super) fn demo_received_folder_steps(&mut self) {
        if !self.demo {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_INVENTORY") else {
            return;
        };
        if !mode.starts_with("aurora-received-folder") {
            return;
        }
        let (mut folders, mut items) = (Vec::new(), Vec::new());
        match self.frame_count {
            // the folder alone, undated: the last of the empty folders
            700 => {
                self.settings.show_accepted_in_inventory = true;
                self.world.demo_keep_object_offer();
                folders.push(InvFolder {
                    id: GIVEN,
                    parent: self.world.inventory.root,
                    name: aurora_i18n::tr!("received-filing-demo-object").into(),
                    type_default: -1,
                    version: 1,
                    ..Default::default()
                });
            }
            // still among the undated ones, far down the list
            750 if mode.ends_with("-narrowed") => ui::inventory::aurora_demo_narrow(&self.egui_ctx, "inventory"),
            // its items, made just now: the first of the dated folders
            800 => {
                let now = ui::inventory::view::now();
                items.extend((0..10u128).map(|n| InvItem {
                    id: Uuid::from_u128(GIVEN.as_u128() + 1 + n),
                    parent: GIVEN,
                    name: aurora_i18n::tr!("world-inventory-demo-item", n = format!("{}", n + 1)),
                    asset_type: 7,
                    inv_type: 7,
                    owner: self.world.agent_id,
                    base_mask: 0x7fffffff,
                    owner_mask: 0x7fffffff,
                    created_at: now,
                    ..Default::default()
                }));
            }
            _ => {}
        }
        if folders.is_empty() && items.is_empty() {
            return;
        }
        if let Some(event) = self.world.apply(NetEvent::InventoryUpdated {
            folders,
            items,
            bulk: false,
        }) {
            self.on_app_event(event);
        }
    }
}
