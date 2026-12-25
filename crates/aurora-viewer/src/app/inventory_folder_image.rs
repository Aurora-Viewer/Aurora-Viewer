//! Folder Auto image combines the visible child previews into a square
//! thumbnail without temporarily wearing items.

use super::App;
use aurora_render::Renderer;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a child picture may take to decode before the folder picture is
/// made from whatever arrived.
const WAIT: Duration = Duration::from_secs(20);
const SIDE: u32 = 256;
const CELL: u32 = 124;
const GAP: u32 = 4;

pub(super) struct FolderJob {
    folder: Uuid,
    /// The inventory pane that started the picture, for its feedback.
    editor: Uuid,
    /// The folder's picture when the job started: a manual edit can replace
    /// it while the collage waits.
    thumbnail: Option<Uuid>,
    assets: Vec<Uuid>,
    images: HashMap<Uuid, (u32, u32, Vec<u8>)>,
    at: Instant,
}

impl App {
    /// Make the folder's picture from up to four of its children's pictures.
    pub(super) fn folder_auto_image(&mut self, folder: Uuid, editor: Uuid) {
        if !crate::world::inventory::actions::mutable(&self.world.inventory, folder) {
            return;
        }
        if self.inventory_images.picture_busy() {
            return;
        }
        // A folder picture is an inventory edit like any other: wait for the
        // mutation under way (and the undo history's flights) to end.
        if self.inventory_ui.pending.is_some() || self.world.inventory.undo.busy() {
            self.inventory_pane(editor).message = aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish").to_owned();
            return;
        }
        let assets = folder_pictures(&self.world.inventory, folder);
        if assets.is_empty() {
            self.inventory_pane(editor).message = aurora_i18n::tr!("ui-inventory-auto-image-folder-empty").to_owned();
            return;
        }
        log::info!("inventory folder image: composing {} child picture(s) for {folder}", assets.len());
        let thumbnail = self.world.inventory.folders.get(&folder).map(|entry| entry.info.thumbnail);
        self.inventory_images.folder = Some(FolderJob {
            folder,
            editor,
            thumbnail,
            assets,
            images: HashMap::new(),
            at: Instant::now(),
        });
    }

    /// Drop a folder picture being composed or uploaded, at logout: its
    /// collected pictures and its pending upload belong to that session.
    pub(super) fn cancel_folder_auto_image(&mut self) {
        if self.inventory_images.folder.is_some() || self.inventory_images.folder_upload.is_some() {
            log::info!("inventory folder image: cancelled");
        }
        self.inventory_images.cancel_folder();
    }

    /// Take the child images the texture streamer has decoded, if any, and
    /// finish the picture once all (or enough) are here.
    pub(super) fn folder_image_frame(&mut self, renderer: &mut Renderer) {
        if self.inventory_images.folder.is_none() {
            return;
        }
        let assets = self.inventory_images.folder.as_ref().expect("folder job").assets.clone();
        for asset in assets {
            if self
                .inventory_images
                .folder
                .as_ref()
                .is_some_and(|job| job.images.contains_key(&asset))
            {
                continue;
            }
            self.scene.textures.want_ui_image(renderer, asset, &self.scene.jobs);
            if let Some(image) = self.scene.textures.take_ui_image(&asset)
                && let Some(job) = &mut self.inventory_images.folder
            {
                job.images.insert(asset, image);
            }
        }
        let ready = self
            .inventory_images
            .folder
            .as_ref()
            .is_some_and(|job| job.images.len() == job.assets.len() || job.at.elapsed() > WAIT);
        if !ready {
            return;
        }
        // Keep the collected pictures while a mutation, another picture job
        // or an edit of this folder is under way, or the request table is
        // full.
        let edit_in_flight = self
            .inventory_images
            .folder
            .as_ref()
            .is_some_and(|job| self.inventory_images.has_request_for(job.folder));
        if self.inventory_ui.pending.is_some()
            || self.world.inventory.undo.busy()
            || self.inventory_images.other_picture_busy()
            || edit_in_flight
        {
            return;
        }
        let Some(job) = self.inventory_images.folder.take() else {
            return;
        };
        if folder_picture_changed(&self.world.inventory, job.folder, job.thumbnail) {
            self.inventory_pane(job.editor).message = aurora_i18n::tr!("ui-inventory-auto-image-folder-changed").to_owned();
            return;
        }
        let order = job.assets.iter().filter_map(|id| job.images.get(id)).cloned().collect::<Vec<_>>();
        if order.is_empty() {
            // No child picture arrived before the wait ended: a solid field
            // would be a blank thumbnail, so say why nothing was uploaded.
            self.inventory_pane(job.editor).message = aurora_i18n::tr!("ui-inventory-auto-image-folder-timeout").to_owned();
            return;
        }
        let pixels = collage(&order);
        let folder = job.folder;
        if let Some(request) = self.item_photo_pixels(folder, (SIDE, SIDE), pixels, None) {
            self.inventory_images.folder_upload = Some(request);
            self.inventory_images.folder_pane = job.editor;
        } else {
            self.inventory_pane(job.editor).message =
                aurora_i18n::tr!("app-inventory-thumbnail-an-edit-is-already-in-progress-or-the-item").to_owned();
        }
    }
}

fn folder_picture_changed(inv: &crate::world::inventory::Inventory, folder: Uuid, snapshot: Option<Uuid>) -> bool {
    inv.folders.get(&folder).map(|entry| entry.info.thumbnail) != snapshot
}

/// A folder's own entries' thumbnails first, then texture fallbacks, in
/// folder order. Never walks a subfolder. These pictures are already
/// visible in gallery tiles, so composing them needs no extra source-item
/// permission.
pub(super) fn folder_pictures(inv: &crate::world::inventory::Inventory, folder: Uuid) -> Vec<Uuid> {
    let Some(entry) = inv.folders.get(&folder) else {
        return Vec::new();
    };
    // RLVa can hide textures: with no texture preview, a collage of the
    // children's pictures would be misleading (`can_preview` gates asset
    // type 0, textures, against the behaviour's preview mask).
    if !inv.can_preview(0) {
        return Vec::new();
    }
    let mut thumbnails = Vec::new();
    let mut textures = Vec::new();
    for id in entry.items.iter().take(256) {
        // A link's own thumbnail is its preview; only without one does the
        // original entry stand in for it.
        let own_thumbnail = inv.items.get(id).map(|item| item.thumbnail).filter(|thumbnail| !thumbnail.is_nil());
        if let Some(thumbnail) = own_thumbnail {
            if !thumbnails.contains(&thumbnail) {
                thumbnails.push(thumbnail);
                if thumbnails.len() == 4 {
                    break;
                }
            }
            continue;
        }
        let Some(item) = crate::world::inventory::actions::original(inv, *id).and_then(|original| inv.items.get(&original)) else {
            continue;
        };
        if !item.thumbnail.is_nil() {
            if !thumbnails.contains(&item.thumbnail) {
                thumbnails.push(item.thumbnail);
                if thumbnails.len() == 4 {
                    break;
                }
            }
        } else if item.asset_type == 0 && !item.asset_id.is_nil() && !textures.contains(&item.asset_id) {
            textures.push(item.asset_id);
        }
    }
    for picture in textures {
        if thumbnails.len() == 4 {
            break;
        }
        if !thumbnails.contains(&picture) {
            thumbnails.push(picture);
        }
    }
    thumbnails
}

/// The pictures in a square, two by two, over a dark field. Each child is
/// centre-cropped so the result does not stretch a landscape snapshot.
fn collage(images: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut canvas = image::RgbaImage::from_pixel(SIDE, SIDE, image::Rgba([0x20, 0x23, 0x2b, 255]));
    for (i, (w, h, rgba)) in images.iter().take(4).enumerate() {
        let (w, h) = (*w, *h);
        let Some(source) = image::RgbaImage::from_raw(w, h, rgba.clone()) else {
            continue;
        };
        let edge = w.min(h);
        if edge == 0 {
            continue;
        }
        let cropped = image::imageops::crop_imm(&source, (w - edge) / 2, (h - edge) / 2, edge, edge).to_image();
        let tile = image::imageops::resize(&cropped, CELL, CELL, image::imageops::FilterType::Lanczos3);
        let x = GAP + (i % 2) as u32 * (CELL + GAP);
        let y = GAP + (i / 2) as u32 * (CELL + GAP);
        image::imageops::overlay(&mut canvas, &tile, x as i64, y as i64);
    }
    canvas.into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_collage_is_a_square_with_one_tile_per_child() {
        let red = (2, 1, vec![255, 0, 0, 255, 255, 0, 0, 255]);
        let blue = (1, 2, vec![0, 0, 255, 255, 0, 0, 255, 255]);
        let pixels = collage(&[red, blue]);
        let image = image::RgbaImage::from_raw(SIDE, SIDE, pixels).expect("square");
        assert_eq!(image.get_pixel(20, 20).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(200, 20).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(20, 200).0, [0x20, 0x23, 0x2b, 255]);
    }

    #[test]
    fn an_empty_collage_still_has_the_fields_size() {
        assert_eq!(collage(&[]).len(), (SIDE * SIDE * 4) as usize);
    }

    #[test]
    fn a_folder_picture_includes_the_same_sources_as_gallery_tiles() {
        use crate::world::inventory::{FetchState, Folder, Inventory};

        let [agent, root, folder, full_rights, no_rights] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let mut inv = Inventory {
            owner: agent,
            root,
            ..Default::default()
        };
        inv.folders.insert(
            folder,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    parent: root,
                    ..Default::default()
                },
                children: Vec::new(),
                items: vec![full_rights, no_rights],
                state: FetchState::Fetched,
                library: false,
            },
        );
        for (id, asset, rights) in [
            (
                full_rights,
                6,
                crate::world::inventory::actions::COPY | crate::world::inventory::actions::TRANSFER,
            ),
            (no_rights, 7, 0),
        ] {
            inv.items.insert(
                id,
                aurora_net::inventory::InvItem {
                    id,
                    parent: folder,
                    asset_type: 0,
                    asset_id: Uuid::from_u128(asset),
                    thumbnail: Uuid::from_u128(asset + 10),
                    owner: agent,
                    owner_mask: rights,
                    ..Default::default()
                },
            );
        }
        assert_eq!(folder_pictures(&inv, folder), vec![Uuid::from_u128(16), Uuid::from_u128(17)]);
    }

    #[test]
    fn a_real_thumbnail_is_not_pushed_out_by_earlier_textures() {
        use crate::world::inventory::{FetchState, Folder, Inventory};

        let [agent, root, folder] = [1, 2, 3].map(Uuid::from_u128);
        let mut inv = Inventory {
            owner: agent,
            root,
            ..Default::default()
        };
        let items: Vec<Uuid> = (30..36).map(Uuid::from_u128).collect();
        inv.folders.insert(
            folder,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    parent: root,
                    ..Default::default()
                },
                children: Vec::new(),
                items: items.clone(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        let rights = crate::world::inventory::actions::COPY | crate::world::inventory::actions::TRANSFER;
        for (index, id) in items.iter().enumerate() {
            let (asset_type, thumbnail) = if index < 5 { (0, Uuid::nil()) } else { (6, Uuid::from_u128(21)) };
            inv.items.insert(
                *id,
                aurora_net::inventory::InvItem {
                    id: *id,
                    parent: folder,
                    asset_type,
                    asset_id: Uuid::from_u128(100 + index as u128),
                    thumbnail,
                    owner: agent,
                    owner_mask: rights,
                    ..Default::default()
                },
            );
        }
        let textures: Vec<Uuid> = (100..105).map(Uuid::from_u128).collect();
        assert_eq!(
            folder_pictures(&inv, folder),
            vec![Uuid::from_u128(21), textures[0], textures[1], textures[2]]
        );
    }

    #[test]
    fn a_changed_folder_picture_drops_the_collage() {
        use crate::world::inventory::{FetchState, Folder, Inventory};

        let [agent, root, folder] = [1, 2, 3].map(Uuid::from_u128);
        let mut inv = Inventory {
            owner: agent,
            root,
            ..Default::default()
        };
        let mut info = aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            thumbnail: Uuid::from_u128(10),
            ..Default::default()
        };
        inv.folders.insert(
            folder,
            Folder {
                info: info.clone(),
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        let snapshot = Some(info.thumbnail);
        assert!(!folder_picture_changed(&inv, folder, snapshot));
        info.thumbnail = Uuid::from_u128(11);
        inv.folders.insert(
            folder,
            Folder {
                info,
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        assert!(folder_picture_changed(&inv, folder, snapshot));
    }

    #[test]
    fn a_links_own_thumbnail_is_read_before_its_original() {
        use crate::world::inventory::{FetchState, Folder, Inventory};

        let [agent, root, folder, link, original] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let mut inv = Inventory {
            owner: agent,
            root,
            ..Default::default()
        };
        inv.folders.insert(
            folder,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id: folder,
                    parent: root,
                    ..Default::default()
                },
                children: Vec::new(),
                items: vec![link],
                state: FetchState::Fetched,
                library: false,
            },
        );
        inv.items.insert(
            original,
            aurora_net::inventory::InvItem {
                id: original,
                parent: folder,
                asset_type: 0,
                asset_id: Uuid::from_u128(20),
                thumbnail: Uuid::from_u128(21),
                owner: agent,
                owner_mask: crate::world::inventory::actions::COPY,
                ..Default::default()
            },
        );
        inv.items.insert(
            link,
            aurora_net::inventory::InvItem {
                id: link,
                parent: folder,
                asset_type: 24,
                asset_id: original,
                thumbnail: Uuid::from_u128(22),
                owner: agent,
                owner_mask: crate::world::inventory::actions::COPY,
                ..Default::default()
            },
        );
        assert_eq!(folder_pictures(&inv, folder), vec![Uuid::from_u128(22)]);
    }
}
