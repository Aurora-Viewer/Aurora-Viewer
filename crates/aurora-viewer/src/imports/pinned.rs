//! Files uploaded into one chosen inventory folder: the folder menu's
//! "Upload assets here…". An Aurora addition: Firestorm only offers "Use as
//! default for › <type> uploads" on a folder (menu_inventory.xml,
//! Inventory.FileUploadLocation), which moves every later upload too.
//!
//! The pick is the uploader's, for every asset type (`Choice::Bulk`,
//! reviewed in its window before sending); its entries keep the folder
//! whatever the default folders or the folder plan say, until the folder
//! stops being a valid destination.

use super::*;
use crate::world::inventory::actions as rules;

impl Imports {
    /// Opens the uploader's file picker for every asset type; the files it
    /// loads go to `folder`.
    pub fn upload_assets_to(
        &mut self,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
        options: import_texture::Options,
        folder: Uuid,
    ) {
        // The menus grey the entry meanwhile (`InventoryUi::imports_busy`).
        if !self.can_pick() {
            return;
        }

        // Every type, whatever an earlier images-only import left: a type
        // filtered out here is dropped as its file loads (`load_selected`).
        self.type_filters = [true; 5];
        self.import_type(jobs, ctx, options, Choice::Bulk);
        self.pin_request = self.pending_files.map(|request| (request, folder));
    }

    /// The entries `request` loaded take its pinned folder, if it has one.
    pub(super) fn pin_loaded(&mut self, request: Uuid, entries: &mut [Entry]) {
        let Some((pinned_request, folder)) = self.pin_request.take() else {
            return;
        };
        if pinned_request != request {
            return;
        }
        for entry in entries.iter_mut().filter(|entry| entry.source.is_some()) {
            entry.folder = folder;
            self.pinned.insert(entry.id, folder);
        }
    }

    /// Forgets the pins of entries gone and of folders no longer valid
    /// (deleted, moved to the trash): those entries follow the usual routing.
    pub(super) fn prune_pins(&mut self, world: &crate::world::World) {
        let ids: HashSet<Uuid> = self.entries.iter().map(|entry| entry.id).collect();
        self.pinned
            .retain(|id, folder| ids.contains(id) && rules::destination(&world.inventory, *folder));
    }

    /// Whether `entry` goes to a pinned folder instead of the routed one.
    pub(super) fn is_pinned(&self, entry: &Entry) -> bool {
        self.pinned.contains_key(&entry.id)
    }
}

#[cfg(test)]
#[path = "pinned_tests.rs"]
mod tests;
