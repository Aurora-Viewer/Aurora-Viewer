// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llmaterialeditor.cpp, newview/llmaterialeditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Material map selection and cached inventory texture previews.

use super::*;
pub fn ids(value: &PbrMaterial) -> [Option<Uuid>; 4] {
    [
        value.base_color_texture,
        value.normal_texture,
        value.metallic_roughness_texture,
        value.emissive_texture,
    ]
}
/// The maps a material has: a slot with a local image, or an asset id
/// whose picture may still be on its way, each slot once.
pub fn assigned<T>(value: &PbrMaterial, images: &[Option<T>; 4]) -> usize {
    let ids = ids(value);
    (0..4).filter(|&slot| images[slot].is_some() || ids[slot].is_some()).count()
}
pub fn set(value: &mut PbrMaterial, slot: usize, asset: Option<Uuid>) {
    match slot {
        0 => value.base_color_texture = asset,
        1 => value.normal_texture = asset,
        2 => value.metallic_roughness_texture = asset,
        _ => value.emissive_texture = asset,
    }
}
impl Entry {
    /// File selection belongs to one map slot, not to its preview resolution.
    /// A later choice for that slot supersedes even an open native dialog.
    pub(super) fn begin_map_file_request(&mut self, slot: usize) -> Option<Uuid> {
        if self.reloading || !matches!(self.source, Some(Source::Material { .. })) {
            return None;
        }
        let pending = self.material_map_requests.get_mut(slot)?;
        let request = Uuid::new_v4();
        *pending = Some(request);
        Some(request)
    }
}
impl Imports {
    pub fn open_map_picker(&mut self, id: Uuid, slot: usize) {
        if slot >= 4 {
            return;
        }
        let Some(Source::Material { value, images }) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.source.as_ref()) else {
            return;
        };
        let asset = ids(value)[slot];
        let current = asset.or_else(|| {
            images[slot].as_ref().map(|image| {
                self.entries
                    .iter()
                    .find(|entry| {
                        entry.local
                            && matches!(&entry.source, Some(Source::Texture(pixels) | Source::Stored(pixels, _)) if Arc::ptr_eq(pixels, &image.pixels))
                    })
                    .map_or(image.asset.unwrap_or(image.key), |entry| entry.id)
            })
        });
        self.map_before = Some((asset, images[slot].clone()));
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.material_map_requests[slot] = None;
        }
        self.map_target = Some((id, slot));
        self.map_picker
            .open_with_defaults(aurora_i18n::tr!("import-texture"), current.unwrap_or_default(), None, true);
        if slot == 1 {
            self.map_picker.blank_is_flat_normal();
        }
        self.map_picker.allow_local = true;
        // The same maps as the material editor takes
        // (LLMaterialEditor::postBuild's setFilterPermissionMasks).
        self.map_picker.required_permissions = {
            use crate::world::inventory::actions;
            actions::COPY | actions::TRANSFER
        };
    }

    pub fn show_map_picker(
        &mut self,
        ctx: &egui::Context,
        p: &crate::theme::Palette,
        world: &mut crate::world::World,
        images: &HashMap<Uuid, egui::TextureHandle>,
    ) {
        let chosen = self.map_picker.show_live(ctx, p, world, images);
        if let Some((id, slot)) = self.map_target {
            if self.map_picker.cancelled() {
                // An imported map may have local pixels and no inventory UUID.
                // Restore them even if the last choice had the original UUID.
                if let Some((asset, image)) = &self.map_before
                    && let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
                    && let Some(Source::Material { value, images }) = &mut entry.source
                {
                    set(value, slot, *asset);
                    images[slot] = image.clone();
                    entry.material_map_requests[slot] = None;
                    entry.preview_generation += 1;
                    entry.model = None;
                    entry.preview_error = None;
                }
            } else if let Some(asset) = chosen
                && (self.entries.iter().any(|entry| entry.id == asset && entry.local)
                    || crate::ui::texture_library::map_allowed(world, asset))
            {
                self.select_map(id, slot, asset);
            }
        }
        if !self.map_picker.open {
            self.map_target = None;
            self.map_before = None;
        }
    }

    /// A direct drop commits the map and ends an older reversible picker.
    pub fn drop_map(&mut self, id: Uuid, slot: usize, asset: Uuid) {
        self.map_picker.open = false;
        self.map_target = None;
        self.map_before = None;
        self.select_map(id, slot, asset);
    }

    pub fn select_map(&mut self, id: Uuid, slot: usize, asset: Uuid) {
        // A local file contributes pixels to the material's normal upload
        // path; its viewer-only UUID must never become a remote map asset.
        // its file as that local texture read it
        let read = self
            .entries
            .iter()
            .find(|entry| entry.id == asset && entry.local)
            .map(|entry| entry.read_stamp.clone())
            .unwrap_or_default();
        let local = self
            .entries
            .iter()
            .find(|entry| entry.id == asset && entry.local)
            .and_then(|entry| {
                let (pixels, stored) = match entry.source.as_ref()? {
                    Source::Texture(pixels) => (pixels, None),
                    Source::Stored(header, stored) => (header, Some(stored.clone())),
                    _ => return None,
                };
                Some(LocalImage {
                    path: Some(entry.path.clone()),
                    key: Uuid::new_v4(),
                    name: entry.name.clone(),
                    pixels: pixels.clone(),
                    asset: None,
                    empty_alpha: entry.empty_alpha,
                    from_group: false,
                    stored,
                })
            });
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id)
            && let Some(Source::Material { value, images }) = &mut entry.source
        {
            set(value, slot, (local.is_none() && !asset.is_nil()).then_some(asset));
            if let Some(path) = local.as_ref().and_then(|image| image.path.as_ref()) {
                // a row of the queue keeps what it read, for Refresh turned
                // on later
                if entry.local || entry.watch.is_some() {
                    local::Watch::add(&mut entry.watch, &mut entry.read_stamp, path.clone(), &read);
                } else {
                    entry.read_stamp = local::merge(&read, &entry.read_stamp);
                }
            }
            images[slot] = local;
            entry.material_map_requests[slot] = None;
            entry.preview_generation += 1;
            entry.model = None;
            entry.preview_error = None;
        }
    }
    pub fn cached_map(&mut self, asset: Uuid, image: LocalImage) {
        self.pending_remote.remove(&asset);
        for entry in &mut self.entries {
            if let Some(Source::Material { value, images }) = &mut entry.source {
                let mut changed = false;
                for (slot, id) in ids(value).into_iter().enumerate() {
                    if id == Some(asset) && images[slot].is_none() {
                        images[slot] = Some(image.clone());
                        changed = true;
                    }
                }
                if changed {
                    entry.preview_generation += 1;
                    entry.model = None;
                    entry.preview_error = None;
                }
            }
        }
    }
    /// `name` is what the map is called on screen: the caller asks the shared
    /// rule ([`crate::world::inventory::actions::asset_label`]), never the UUID
    /// of a texture the agent may not see.
    pub fn request_remote_map(
        &mut self,
        asset: Uuid,
        name: String,
        pixels: Arc<crate::scene::jobs::SculptMap>,
        jobs: &crate::scene::jobs::Jobs,
        ctx: &egui::Context,
    ) {
        if !self.pending_remote.insert(asset) {
            return;
        }
        let tx = self.tx.clone();
        let wake = ctx.clone();
        jobs.execute(move || {
            let stride = pixels.width as usize * usize::from(pixels.components);
            let mut data = pixels.pixels.clone();
            for y in 0..pixels.height as usize / 2 {
                let (first, last) = data.split_at_mut((pixels.height as usize - 1 - y) * stride);
                first[y * stride..(y + 1) * stride].swap_with_slice(&mut last[..stride]);
            }
            let image = LocalImage {
                path: None,
                empty_alpha: false,
                key: asset,
                name,
                asset: Some(asset),
                pixels: Arc::new(DecodedImage {
                    width: pixels.width,
                    height: pixels.height,
                    components: pixels.components,
                    data,
                    discard: 0,
                }),
                from_group: false,
                stored: None,
            };
            let _ = tx.send(Worker::Remote(asset, image));
            wake.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map counts once whether its picture is here, its asset id only
    /// (its picture still on its way), or both.
    #[test]
    fn assigned_maps_count_ids_and_pictures_once() {
        let mut value = PbrMaterial::default();
        let mut images: [Option<u8>; 4] = [None; 4];
        assert_eq!(assigned(&value, &images), 0);
        set(&mut value, 1, Some(Uuid::from_u128(1)));
        assert_eq!(assigned(&value, &images), 1, "an id whose picture is not here yet");
        images[1] = Some(0);
        assert_eq!(assigned(&value, &images), 1, "its picture came: still one");
        images[2] = Some(0);
        assert_eq!(assigned(&value, &images), 2, "a local picture");
    }

    #[test]
    fn material_map_picker_accepts_local_pixels_without_an_asset_reference() {
        let pixels = Arc::new(DecodedImage {
            width: 1,
            height: 1,
            components: 3,
            data: vec![128, 128, 255],
            discard: 0,
        });
        let mut texture = Entry::new("normal.png".into(), Ok(Source::Texture(pixels.clone())), Default::default());
        texture.local = true;
        let texture_id = texture.id;
        let material = Entry::new(
            "material.gltf".into(),
            Ok(Source::Material {
                value: PbrMaterial::default(),
                images: Box::new(std::array::from_fn(|_| None)),
            }),
            Default::default(),
        );
        let material_id = material.id;
        let mut imports = Imports {
            entries: vec![texture, material],
            ..Default::default()
        };
        imports.open_map_picker(material_id, 1);
        assert!(imports.map_picker.allow_local);
        assert_eq!(imports.map_picker.blank, aurora_prim::te::BLANK_NORMAL);
        // the material editor's filter (LLMaterialEditor::postBuild)
        assert_eq!(imports.map_picker.required_permissions, {
            use crate::world::inventory::actions;
            actions::COPY | actions::TRANSFER
        });
        imports.select_map(material_id, 1, texture_id);
        let Some(Source::Material { value, images }) = &imports.entries[1].source else {
            panic!("material")
        };
        assert_eq!(value.normal_texture, None);
        let image = images[1].as_ref().unwrap();
        assert_eq!(image.asset, None);
        assert!(Arc::ptr_eq(&image.pixels, &pixels));
        assert_ne!(image.key, texture_id);
    }

    #[test]
    fn live_picker_restores_imported_pixels_and_keeps_its_target_until_confirmation() {
        let mut ui = crate::ui::texture_picker::tests::PickerUi::new();
        let mut world = crate::world::World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let pixels = Arc::new(DecodedImage {
            width: 1,
            height: 1,
            components: 3,
            data: vec![10, 20, 30],
            discard: 0,
        });
        let image = LocalImage {
            path: None,
            key: Uuid::from_u128(77),
            name: "Imported map".into(),
            pixels: pixels.clone(),
            asset: None,
            empty_alpha: false,
            from_group: false,
            stored: None,
        };
        let mut images = Box::new(std::array::from_fn(|_| None));
        images[1] = Some(image);
        let entry = Entry::new(
            "material.gltf".into(),
            Ok(Source::Material {
                value: PbrMaterial::default(),
                images,
            }),
            Default::default(),
        );
        let id = entry.id;
        let mut imports = Imports::default();
        imports.entries.push(entry);
        imports.open_map_picker(id, 1);
        ui.settle(|ctx, p| imports.show_map_picker(ctx, p, &mut world, &HashMap::new()));
        ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
            imports.show_map_picker(ctx, p, &mut world, &HashMap::new())
        });
        assert!(imports.map_picker.open);
        assert_eq!(imports.map_target, Some((id, 1)));
        let Some(Source::Material { value, images }) = &imports.entries[0].source else {
            panic!("material")
        };
        // the slot is the normal map: its "Blank" is the flat one
        assert_eq!(value.normal_texture, Some(aurora_prim::te::BLANK_NORMAL));
        assert!(images[1].is_none());
        ui.click(aurora_i18n::tr!("common-none-2"), |ctx, p| {
            imports.show_map_picker(ctx, p, &mut world, &HashMap::new())
        });
        let Some(Source::Material { value, .. }) = &imports.entries[0].source else {
            panic!("material")
        };
        assert_eq!(value.normal_texture, None);
        ui.click(aurora_i18n::tr!("common-cancel"), |ctx, p| {
            imports.show_map_picker(ctx, p, &mut world, &HashMap::new())
        });
        let Some(Source::Material { value, images }) = &imports.entries[0].source else {
            panic!("material")
        };
        assert_eq!(value.normal_texture, None);
        assert!(Arc::ptr_eq(&images[1].as_ref().unwrap().pixels, &pixels));
        assert_eq!(imports.map_target, None);
        imports.open_map_picker(id, 1);
        ui.settle(|ctx, p| imports.show_map_picker(ctx, p, &mut world, &HashMap::new()));
        ui.click(aurora_i18n::tr!("common-none-2"), |ctx, p| {
            imports.show_map_picker(ctx, p, &mut world, &HashMap::new())
        });
        let Some(Source::Material { images, .. }) = &imports.entries[0].source else {
            panic!("material")
        };
        assert!(
            images[1].is_none(),
            "None clears a local map whose inventory UUID was already absent"
        );
        let generation = imports.entries[0].preview_generation;
        ui.click(aurora_i18n::tr!("common-ok"), |ctx, p| {
            imports.show_map_picker(ctx, p, &mut world, &HashMap::new())
        });
        assert_eq!(
            imports.entries[0].preview_generation, generation,
            "OK does not rebuild the preview again"
        );
        assert_eq!(imports.map_target, None);
    }
}
