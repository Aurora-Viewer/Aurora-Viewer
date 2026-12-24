//! "Add to the upload": a local preview becomes an ordinary upload draft.

use super::*;

impl Imports {
    /// "Add to the upload" on a local preview's row (human design,
    /// 2026-12-04: the local previews are rows of the one queue): the row
    /// moves to the upload queue. An ordinary upload draft of it joins the
    /// queue, and the local preview becomes that row's hidden twin
    /// (`try_on`): it leaves "Only in your viewer", so the file is not listed
    /// twice, and what it shows in the world stays and follows the row.
    pub fn stage_local_entry(
        &mut self,
        id: Uuid,
        world: &crate::world::World,
        inventory: &crate::ui::inventory::InventoryPreferences,
        prefs: &Preferences,
    ) -> usize {
        let ready = self.entries.iter().any(|entry| {
            entry.id == id
                && entry.local
                && entry.twin_of.is_none()
                && !entry.reloading
                && entry.source.is_some()
                && matches!(entry.status, Status::Ready)
        });
        if !ready {
            return 0;
        }
        let count = self.stage_local(&[id], world, inventory, prefs);
        if count == 0 {
            return 0;
        }
        // `stage_local` selects the row it added
        let Some(row) = self.active else { return count };
        let Some(local) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return count;
        };
        local.twin_of = Some(row);
        local.staged = true;
        local.selected = false;
        let generation = local.preview_generation;
        local.twin_synced = generation;
        let placement = (local.local_model, local.local_use_scale, local.local_scene);
        // the file's watch moves to the row (its refresh switch in the band):
        // the twin then follows the row, never the disk on its own
        let watch = (local.local_live, local.watch.take().map(local::Watch::moved));
        local.local_live = false;
        if let Some(copy) = self.entries.iter_mut().find(|entry| entry.id == row) {
            (copy.local_model, copy.local_use_scale, copy.local_scene) = placement;
            copy.preview_generation = generation;
            (copy.local_live, copy.watch) = watch;
        }
        count
    }

    /// Its row leaves the queue (removed, Clear queue): a staged local
    /// preview becomes one of its own again, still shown where it was, with
    /// the file's watch back. False when the row has no such twin.
    pub fn unstage(&mut self, row: Uuid) -> bool {
        let Some(twin) = self.entries.iter().position(|entry| entry.twin_of == Some(row) && entry.staged) else {
            return false;
        };
        let watch = self.entries.iter_mut().find(|entry| entry.id == row).map(|copy| {
            let live = std::mem::take(&mut copy.local_live);
            let reloading = copy.reloading;
            let watch = copy.watch.take().map(local::Watch::moved).map(|mut watch| {
                // the row's reload of a saved change is not finished: the
                // preview never gets its source, so the file is read again
                // (an empty stamp is a reload to try again)
                if reloading {
                    watch.stamp.clear();
                }
                watch
            });
            (live, watch)
        });
        let local = &mut self.entries[twin];
        local.twin_of = None;
        local.staged = false;
        if let Some((live, watch)) = watch {
            (local.local_live, local.watch) = (live, watch);
        }
        true
    }

    fn stage_local(
        &mut self,
        ids: &[Uuid],
        world: &crate::world::World,
        inventory: &crate::ui::inventory::InventoryPreferences,
        prefs: &Preferences,
    ) -> usize {
        if self.busy() || self.confirm || self.pending_files.is_some() {
            return 0;
        }
        let selected: Vec<_> = self.entries.iter().filter(|entry| ids.contains(&entry.id)).collect();
        if selected.is_empty() {
            return 0;
        }
        let maps = local_maps(&self.entries);
        let mut copies = Vec::with_capacity(selected.len());
        for original in selected {
            let Some(source) = &original.source else { continue };
            // Do not cancel the original preview's work or reuse its fee
            // request, prepared geometry or per-job synchronization.
            let mut source = super::try_on::detached(source);
            resolve_local_maps(&mut source, &maps);
            if let Source::Mesh(draft) = &mut source {
                draft.prepared = None;
            }
            let kind = source.kind();
            let mut copy = Entry::with_cached_alpha(original.path.clone(), Ok(source), original.options, Some(original.empty_alpha));
            copy.image_size_limit = original.image_size_limit;
            copy.name.clone_from(&original.name);
            copy.description.clone_from(&original.description);
            copy.source_folders.clone_from(&original.source_folders);
            copy.material_index = original.material_index;
            copy.loose_maps.clone_from(&original.loose_maps);
            copy.scanned.clone_from(&original.scanned);
            // what it was read from and first loaded with: Refresh and Reset
            // settings on the row it becomes
            copy.read_stamp.clone_from(&original.read_stamp);
            copy.fingerprint.clone_from(&original.fingerprint);
            copy.loaded_with.clone_from(&original.loaded_with);
            copy.folder = if prefs.use_default_folders {
                Self::default_folder(world, inventory, kind)
            } else {
                Self::batch_folder(world, prefs.batch_folder)
            };
            copies.push(copy);
        }
        let Some(first) = copies.first().map(|entry| entry.id) else {
            return 0;
        };
        let count = copies.len();
        for copy in &copies {
            if let Some(index) = Self::type_index(Self::type_choice(copy)) {
                self.type_filters[index] = true;
            }
        }
        self.entries.extend(copies);
        self.sync_destinations(prefs, world, inventory);
        self.open(Choice::Bulk);
        self.tab = ui::Tab::Batch;
        self.active = Some(first);
        self.message.clear();
        count
    }
}

/// Local UUIDs are preview handles, never existing server texture assets.
fn local_maps(entries: &[Entry]) -> HashMap<Uuid, LocalImage> {
    let mut maps = HashMap::new();
    for entry in entries.iter().filter(|entry| entry.local) {
        match &entry.source {
            Some(Source::Texture(pixels) | Source::Stored(pixels, _)) => {
                maps.insert(
                    entry.id,
                    LocalImage {
                        path: Some(entry.path.clone()),
                        key: entry.id,
                        name: entry.name.clone(),
                        pixels: pixels.clone(),
                        asset: None,
                        empty_alpha: entry.empty_alpha,
                        from_group: false,
                        stored: match &entry.source {
                            Some(Source::Stored(_, stored)) => Some(stored.clone()),
                            _ => None,
                        },
                    },
                );
            }
            Some(Source::Material { images, .. }) => {
                maps.extend(
                    images
                        .iter()
                        .flatten()
                        .filter(|image| image.asset.is_none())
                        .map(|image| (image.key, image.clone())),
                );
            }
            Some(Source::Mesh(draft)) => {
                maps.extend(
                    draft
                        .images
                        .values()
                        .filter(|image| image.asset.is_none())
                        .map(|image| (image.key, image.clone())),
                );
            }
            _ => {}
        }
    }
    maps
}

fn resolve_local_maps(source: &mut Source, maps: &HashMap<Uuid, LocalImage>) {
    match source {
        Source::Material { value, images } => {
            for (slot, id) in super::maps::ids(value).into_iter().enumerate() {
                let asset = images[slot].as_ref().and_then(|image| image.asset).or(id);
                if let Some(image) = asset.and_then(|asset| maps.get(&asset)) {
                    images[slot] = Some(image.clone());
                    super::maps::set(value, slot, None);
                }
            }
        }
        Source::Mesh(draft) => {
            for image in draft.images.values_mut() {
                if let Some(local) = image.asset.and_then(|asset| maps.get(&asset)) {
                    *image = local.clone();
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
