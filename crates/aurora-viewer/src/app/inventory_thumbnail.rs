// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llui/llclipboard.cpp, llui/llclipboard.h,
//   newview/llfloatersimplesnapshot.cpp, newview/llfloatersimplesnapshot.h,
//   newview/llviewertexturelist.cpp, newview/llviewertexturelist.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloaterchangeitemthumbnail.cpp
//     Copyright (C) 2023, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerdisplay.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Bounded thumbnail jobs. File dialogs, decoding, resizing and JPEG2000
//! encoding run off the event thread; AIS is applied only after confirmation.

use super::*;
use crate::ui::inventory::thumbnail::FileChoices;
use crate::ui::inventory::{
    AnimationStats, InventoryUi,
    thumbnail::{Input as ImageInput, ThumbnailUi},
};
use crate::world::inventory::actions as rules;
use std::collections::{HashMap, VecDeque};
use uuid::Uuid;

enum Prepared {
    Photo(Vec<u8>),
    Choices(FileChoices),
    Upload(Vec<u8>),
    Existing(Uuid),
}
struct Reply {
    request: Uuid,
    result: Result<Option<Prepared>, String>,
}
pub(super) struct ImageJobs {
    tx: crossbeam_channel::Sender<Reply>,
    rx: crossbeam_channel::Receiver<Reply>,
    requests: HashMap<Uuid, Uuid>,
    paste: VecDeque<Uuid>,
    clipboard: ThumbnailClipboard,
    pub capture: Option<Uuid>,
    pub capturing: Option<Uuid>,
    /// The asked photo has had its bare frame: the request comes from the
    /// interface, after the frame's world was prepared, so the capture waits
    /// for the next one, drawn without the build tools' outlines nor the
    /// world's overlays (#5652).
    pub staged: bool,
    pub auto_capture_pending: bool,
    /// An outfit's picture waiting for the photo pass, or drawn by it.
    pub photo: Option<(Uuid, bool)>,
    /// The request of the gallery's Take snapshot under way (#2716), drawn,
    /// encoded or sent: a job of its own, that no image editor shows, so
    /// one the user has open on another item is left as it is.
    outfit: Option<Uuid>,
    /// The same for an attachable item's automatic picture.
    pub(super) auto_image: Option<Uuid>,
    /// The auto image session that owns `auto_image`; None for a folder
    /// upload (or an image editor's own picture).
    pub(super) auto_image_owner: Option<Uuid>,
    /// A folder's picture being composed from its children's pictures.
    pub(super) folder: Option<super::inventory_folder_image::FolderJob>,
    /// The upload of that composed picture, for its confirmation.
    pub(super) folder_upload: Option<Uuid>,
    /// The inventory pane that started that folder picture's feedback.
    pub(super) folder_pane: Uuid,
    /// Locally uploaded wearable bake textures waiting for a renderer to
    /// free them: (texture id, renderer slot). They outlive the auto image
    /// session that made them, so the queue lives here and the auto image
    /// frame drains it every frame.
    pub(super) retired_bakes: Vec<(Uuid, u32)>,
    /// The outfit's paid HD picture (`outfit_hd`).
    pub hd: super::outfit_hd::OutfitHd,
}
impl Default for ImageJobs {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::bounded(4);
        Self {
            tx,
            rx,
            requests: HashMap::new(),
            paste: VecDeque::new(),
            clipboard: ThumbnailClipboard::default(),
            capture: None,
            capturing: None,
            staged: false,
            auto_capture_pending: false,
            photo: None,
            outfit: None,
            auto_image: None,
            auto_image_owner: None,
            folder: None,
            folder_upload: None,
            folder_pane: Uuid::nil(),
            retired_bakes: Vec::new(),
            hd: Default::default(),
        }
    }
}
impl ImageJobs {
    pub(super) fn contains_request(&self, request: Uuid) -> bool {
        self.requests.contains_key(&request)
    }
    /// Whether an image request currently targets this folder or item.
    pub(super) fn has_request_for(&self, item: Uuid) -> bool {
        self.requests.values().any(|target| *target == item)
    }
    /// An outfit, auto image or folder upload already runs, or the request
    /// table is full; the folder job itself is not counted.
    pub(super) fn other_picture_busy(&self) -> bool {
        self.outfit.is_some() || self.auto_image.is_some() || self.folder_upload.is_some() || self.requests.len() >= 4
    }
    /// An outfit, item or folder picture already runs, or the shared image
    /// jobs hold their full four requests.
    pub(super) fn picture_busy(&self) -> bool {
        self.folder.is_some() || self.other_picture_busy()
    }
    /// Forget one request and free the shared auto image slot if it names it.
    fn release_request(&mut self, request: Uuid) {
        self.requests.remove(&request);
        if self.auto_image == Some(request) {
            self.auto_image = None;
            self.auto_image_owner = None;
        }
    }
    /// Drop the folder picture being composed or uploaded.
    pub(super) fn cancel_folder(&mut self) {
        self.folder = None;
        self.folder_pane = Uuid::nil();
        if let Some(request) = self.folder_upload.take() {
            self.release_request(request);
        }
    }
    /// Cancel a pending auto image upload at logout. A folder upload owns the
    /// shared slot and is left to `cancel_folder`.
    pub(super) fn cancel_auto_image_upload(&mut self) -> Option<Uuid> {
        let request = self.auto_image?;
        if self.folder_upload == Some(request) {
            return None;
        }
        self.release_request(request);
        Some(request)
    }
    /// An item's picture is staged or being taken: the world is drawn
    /// alone, as LLFloaterSimpleSnapshot's snapshot skips render_ui and with
    /// it the selections and the HUD effects, the edit beam included
    /// (indra/newview/llviewerdisplay.cpp; #5652). A request still waiting
    /// behind another capture (an abuse report's screenshot) leaves the
    /// world as it is: that screenshot keeps its overlays.
    pub(super) fn photo_pending(&self) -> bool {
        self.staged || self.capturing.is_some()
    }
}
fn panel(st: &mut InventoryUi, request: Uuid) -> Option<&mut ThumbnailUi> {
    if st.thumbnail.pending == Some(request) {
        return Some(&mut st.thumbnail);
    }
    st.windows.iter_mut().find_map(|w| panel(&mut w.state, request))
}
fn inventory_panel(app: &mut App, request: Uuid) -> Option<&mut ThumbnailUi> {
    panel(&mut app.inventory_ui, request).or_else(|| panel(&mut app.dual_inventory_ui, request))
}
fn inventory_state(st: &mut InventoryUi, request: Uuid) -> Option<&mut InventoryUi> {
    if st.thumbnail.pending == Some(request) {
        return Some(st);
    }
    st.windows.iter_mut().find_map(|window| inventory_state(&mut window.state, request))
}
fn inventory_request_state(app: &mut App, request: Uuid) -> Option<&mut InventoryUi> {
    inventory_state(&mut app.inventory_ui, request).or_else(|| inventory_state(&mut app.dual_inventory_ui, request))
}
impl App {
    pub(super) fn demo_inventory_file_choices(&mut self, landscape: bool) {
        let Some(item) = self.inventory_ui.thumbnail.item else { return };
        let request = Uuid::new_v4();
        self.inventory_ui.thumbnail.pending = Some(request);
        self.inventory_images.requests.insert(request, item);
        let tx = self.inventory_images.tx.clone();
        std::thread::spawn(move || {
            let (width, height) = if landscape { (640, 320) } else { (320, 640) };
            let source = image::RgbaImage::from_fn(width, height, |x, y| {
                let u = x as f32 / width as f32;
                let v = y as f32 / height as f32;
                let color = if !(0.04..0.96).contains(&u) || !(0.02..0.98).contains(&v) {
                    [238, 173, 92, 255]
                } else if (u - 0.72).powi(2) + (v - 0.22).powi(2) * 4.0 < 0.016 {
                    [255, 220, 151, 255]
                } else if v > 0.82 {
                    if (0.1..0.9).contains(&u) && ((v > 0.86 && v < 0.88) || (v > 0.92 && v < 0.94)) {
                        [196, 237, 223, 255]
                    } else {
                        [24, 74, 83, 255]
                    }
                } else if v > 0.68 - 0.5 * (1.0 - (u - 0.35).abs() * 2.0).max(0.0) {
                    [55, 139, 143, 255]
                } else {
                    [35, 48 + (v * 60.0) as u8, 88 + (v * 50.0) as u8, 255]
                };
                image::Rgba(color)
            });
            let result = file_choices(&source).map(|pixels| Some(Prepared::Choices(pixels)));
            let _ = tx.send(Reply { request, result });
        });
    }

    pub(super) fn inventory_image_action(&mut self, request: Uuid, item: Uuid, input: ImageInput) {
        if self.inventory_images.requests.len() >= 4
            || self.inventory_ui.pending.is_some()
            || !crate::ui::inventory::thumbnail::can_update(&self.world.inventory, item)
        {
            self.finish_inventory_image(
                request,
                Some(aurora_i18n::tr!("app-inventory-thumbnail-an-edit-is-already-in-progress-or-the-item").into()),
            );
            return;
        }
        self.inventory_images.requests.insert(request, item);
        let tx = self.inventory_images.tx.clone();
        match input {
            ImageInput::File => {
                std::thread::spawn(move || {
                    let result = rfd::FileDialog::new()
                        .set_title(aurora_i18n::tr!("app-inventory-thumbnail-choose-inventory-image"))
                        .add_filter(
                            aurora_i18n::tr!("app-inventory-thumbnail-images"),
                            &["png", "jpg", "jpeg", "bmp", "tga", "j2c", "j2k", "jp2"],
                        )
                        .pick_file()
                        .map(|path| file_thumbnails(&path).map(Prepared::Choices))
                        .transpose();
                    let _ = tx.send(Reply { request, result });
                });
            }
            ImageInput::Capture => {
                if self.inventory_images.capture.is_some() || self.inventory_images.capturing.is_some() {
                    self.finish_inventory_image(
                        request,
                        Some(aurora_i18n::tr!("app-inventory-thumbnail-a-snapshot-is-already-in-progress").into()),
                    );
                } else {
                    self.inventory_images.capture = Some(request);
                }
            }
            ImageInput::Pixels(pixels) => {
                std::thread::spawn(move || {
                    let result = aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, &pixels)
                        .map(|data| Some(Prepared::Upload(data)))
                        .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-could-not-encode-the-picture").into());
                    let _ = tx.send(Reply { request, result });
                });
            }
            ImageInput::Crop { image, origin } => {
                std::thread::spawn(move || {
                    let result = crop_at(&image, origin)
                        .and_then(|pixels| {
                            aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, pixels.as_raw())
                                .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-could-not-encode-the-picture").to_owned())
                        })
                        .map(|data| Some(Prepared::Upload(data)));
                    let _ = tx.send(Reply { request, result });
                });
            }
            ImageInput::Texture { asset, resize } => self.fetch_inventory_image(request, asset, resize),
            ImageInput::Paste => self.inventory_images.paste.push_back(request),
        }
    }
    fn fetch_inventory_image(&mut self, request: Uuid, asset: Uuid, resize: bool) {
        let inv = &self.world.inventory;
        let asset = if let Some(it) = inv.items.get(&asset) {
            if !crate::ui::inventory::thumbnail::usable(inv, it) {
                self.finish_inventory_image(
                    request,
                    Some(aurora_i18n::tr!("app-inventory-thumbnail-this-texture-must-allow-copying-and-transfer").into()),
                );
                return;
            }
            it.asset_id
        } else {
            asset
        };
        let local = self.world.local_assets.contains_key(&asset);
        if !crate::ui::inventory::thumbnail::image_source_allowed(inv, &asset, local, self.demo) {
            let in_inventory = inv.items.values().any(|it| it.asset_type == 0 && it.asset_id == asset);
            let notice = if asset.is_nil() || in_inventory {
                aurora_i18n::tr!("app-inventory-thumbnail-this-texture-must-allow-copying-and-transfer")
            } else {
                aurora_i18n::tr!("app-inventory-thumbnail-this-texture-is-not-in-your-inventory")
            };
            self.finish_inventory_image(request, Some(notice.into()));
            return;
        }
        self.fetch_thumbnail_asset(request, asset, resize);
    }

    /// An authorized texture choice or a thumbnail copied from inventory
    /// metadata. Both go through the same asset and dimension validation.
    fn fetch_thumbnail_asset(&mut self, request: Uuid, asset: Uuid, resize: bool) {
        if self.demo {
            let pixels = vec![128; 256 * 256 * 4];
            match aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, &pixels) {
                Ok(data) => self.inventory_image_source(request, asset, resize, Ok(data)),
                Err(_) => self.finish_inventory_image(
                    request,
                    Some(aurora_i18n::tr!("app-inventory-thumbnail-demo-image-unavailable").into()),
                ),
            }
        } else {
            self.send(NetCommand::FetchInventoryThumbnail { request, asset, resize });
        }
    }
    pub(super) fn inventory_image_source(&mut self, request: Uuid, asset: Uuid, resize: bool, result: Result<Vec<u8>, String>) {
        if !self.inventory_images.requests.contains_key(&request) {
            return;
        }
        let tx = self.inventory_images.tx.clone();
        std::thread::spawn(move || {
            let result = result.and_then(|data| texture_thumbnail(asset, resize, &data)).map(Some);
            let _ = tx.send(Reply { request, result });
        });
    }
    /// The gallery's Take snapshot (#2716): the scene, square, saved as the
    /// outfit's picture at once; the image editor's own steps, with no
    /// window. Appearance says why one is refused or fails.
    pub(super) fn outfit_snapshot(&mut self, outfit: Uuid) {
        if self.inventory_images.outfit.is_some() {
            self.appearance_ui.message = aurora_i18n::tr!("app-inventory-thumbnail-a-snapshot-is-already-in-progress").into();
            return;
        }
        let request = Uuid::new_v4();
        self.appearance_ui.message.clear();
        self.inventory_images.outfit = Some(request);
        self.inventory_images.requests.insert(request, outfit);
        self.inventory_images.photo = Some((request, false));
    }

    /// The outfit's auto portrait, confirmed (`app::outfit_portrait`): its
    /// pixels go the gallery snapshot's way, reduced to the free square
    /// thumbnail. False when another is still on its way.
    pub(super) fn outfit_photo_pixels(&mut self, outfit: Uuid, (w, h): (u32, u32), pixels: Vec<u8>) -> bool {
        if self.inventory_images.outfit.is_some() {
            self.appearance_ui.message = aurora_i18n::tr!("app-inventory-thumbnail-a-snapshot-is-already-in-progress").into();
            return false;
        }
        let request = Uuid::new_v4();
        self.appearance_ui.message.clear();
        self.inventory_images.outfit = Some(request);
        self.inventory_images.requests.insert(request, outfit);
        self.prepare_inventory_photo(request, w, h, pixels);
        true
    }

    /// An attachable item's picture, confirmed: its pixels go the gallery
    /// snapshot's way, reduced to the free square thumbnail. False when
    /// another image job is still on its way.
    pub(super) fn item_photo_pixels(&mut self, item: Uuid, (w, h): (u32, u32), pixels: Vec<u8>, owner: Option<Uuid>) -> Option<Uuid> {
        if self.inventory_images.outfit.is_some() || self.inventory_images.auto_image.is_some() {
            return None;
        }
        let request = Uuid::new_v4();
        self.inventory_images.auto_image = Some(request);
        self.inventory_images.auto_image_owner = owner;
        self.inventory_images.requests.insert(request, item);
        self.prepare_inventory_photo(request, w, h, pixels);
        Some(request)
    }

    /// An outfit's picture is still being drawn, encoded or sent.
    pub(super) fn outfit_photo_busy(&self) -> bool {
        self.inventory_images.outfit.is_some()
    }

    /// Every frame: the outfit's picture starts once no photo is being
    /// drawn; a job that ended without its pixels says so.
    pub(super) fn poll_outfit_photo(&mut self, renderer: &aurora_render::Renderer) {
        let Some((request, started)) = self.inventory_images.photo else {
            return;
        };
        if self.snapshots.drawing() {
            return;
        }
        if started {
            self.inventory_images.photo = None;
            self.finish_inventory_image(
                request,
                Some(self.snapshots.failure_message(&super::snapshot::Purpose::Outfit(request))),
            );
        } else {
            self.inventory_images.photo = Some((request, true));
            self.photo_job(super::snapshot::Purpose::Outfit(request), renderer);
        }
    }
    pub(super) fn prepare_inventory_photo(&mut self, request: Uuid, w: u32, h: u32, pixels: Vec<u8>) {
        let tx = self.inventory_images.tx.clone();
        std::thread::spawn(move || {
            let result = image::RgbaImage::from_raw(w, h, pixels)
                .ok_or_else(|| aurora_i18n::tr!("app-inventory-thumbnail-invalid-capture").to_owned())
                .and_then(|image| square(&image))
                .map(|image| Some(Prepared::Photo(image.into_raw())));
            let _ = tx.send(Reply { request, result });
        });
    }
    pub(super) fn finish_inventory_image(&mut self, request: Uuid, error: Option<String>) {
        self.inventory_images.requests.remove(&request);
        if self.inventory_images.outfit == Some(request) {
            // the gallery's snapshot has no window: Appearance says why
            self.inventory_images.outfit = None;
            self.outfit_batch_picture_ended(error.as_deref());
            if let Some(error) = error {
                self.appearance_ui.message = error;
            }
            return;
        }
        if self.inventory_images.folder_upload == Some(request) {
            // The folder's picture has no editor window: the result goes to
            // the pane that started it, and the shared photo slot is freed.
            self.inventory_images.folder_upload = None;
            let pane = std::mem::take(&mut self.inventory_images.folder_pane);
            if self.inventory_images.auto_image == Some(request) {
                self.inventory_images.auto_image = None;
                self.inventory_images.auto_image_owner = None;
            }
            let message = match error {
                Some(error) => error,
                None => aurora_i18n::tr!("ui-inventory-auto-image-saved").to_owned(),
            };
            self.inventory_pane(pane).message = message;
            return;
        }
        if self.inventory_images.auto_image == Some(request) {
            self.inventory_images.auto_image = None;
            let owner = self.inventory_images.auto_image_owner.take();
            if error.is_some() {
                self.inventory_auto_image_upload_done(owner, request, error);
            }
            return;
        }
        if let Some(st) = inventory_panel(self, request) {
            st.pending = None;
            st.error = error.unwrap_or_default();
        }
    }
    pub(super) fn finish_inventory_image_upload(&mut self, request: Uuid, error: Option<String>) {
        if let Some(st) = inventory_request_state(self, request) {
            st.thumbnail.saved = error.is_none();
            st.finish_thumbnail_upload(request, error.as_deref(), std::time::Instant::now());
        }
        let auto = self.inventory_images.auto_image == Some(request);
        let folder = self.inventory_images.folder_upload == Some(request);
        let owner = self.inventory_images.auto_image_owner;
        self.finish_inventory_image(request, error.clone());
        // A folder picture's outcome was already reported by
        // `finish_inventory_image`; it has no auto image session to tell.
        if auto && !folder && error.is_none() {
            self.inventory_auto_image_upload_done(owner, request, None);
        }
    }
    /// The item image window's Copy: an id the asset id rule allows went on
    /// the system clipboard too; any other stays in the viewer, like the
    /// Legacy Viewer's LLClipboard entry (AT_NONE), for Paste.
    pub(super) fn thumbnail_copied(&mut self, item: Uuid, asset: Uuid, clipboard: bool) {
        let private = !clipboard && crate::ui::inventory::thumbnail::private_copy_allowed(&self.world.inventory, item, asset);
        self.inventory_images.clipboard.copy(private.then_some(asset));
    }

    pub(super) fn thumbnail_clipboard_output(&mut self, commands: &[egui::OutputCommand], read: impl FnOnce() -> Option<String>) {
        self.inventory_images.clipboard.output(commands, read);
    }

    pub(super) fn clear_thumbnail_clipboard(&mut self) {
        self.inventory_images.clipboard = ThumbnailClipboard::default();
    }
    pub(super) fn poll_inventory_images(&mut self) {
        while let Some(request) = self.inventory_images.paste.pop_front() {
            let text = self.gfx.as_mut().and_then(|g| g.egui_state.clipboard_text()).unwrap_or_default();
            match self.inventory_images.clipboard.paste(&text) {
                Ok(PastedImage::Thumbnail(asset)) => self.fetch_thumbnail_asset(request, asset, false),
                Ok(PastedImage::Text(asset)) => self.fetch_inventory_image(request, asset, false),
                Err(_) => self.finish_inventory_image(
                    request,
                    Some(aurora_i18n::tr!("app-inventory-thumbnail-the-clipboard-must-contain-an-image-uuid").into()),
                ),
            }
        }
        while let Ok(reply) = self.inventory_images.rx.try_recv() {
            let Some(item) = self.inventory_images.requests.get(&reply.request).copied() else {
                continue;
            };
            let outfit = self.inventory_images.outfit == Some(reply.request);
            let auto = self.inventory_images.auto_image == Some(reply.request);
            if !outfit && !auto && inventory_panel(self, reply.request).is_none_or(|st| st.item != Some(item)) {
                self.finish_inventory_image(reply.request, None);
                continue;
            }
            match reply.result {
                Err(error) => self.finish_inventory_image(reply.request, Some(error)),
                Ok(None) => self.finish_inventory_image(reply.request, None),
                Ok(Some(Prepared::Choices(pixels))) => {
                    let ctx = self.egui_ctx.clone();
                    if let Some(st) = inventory_panel(self, reply.request) {
                        st.set_file_choices(&ctx, pixels);
                    }
                    self.finish_inventory_image(reply.request, None);
                }
                // the gallery's snapshot and the item's auto image are saved
                // at once, with no preview
                Ok(Some(Prepared::Photo(pixels))) if outfit || auto => {
                    self.inventory_images.requests.remove(&reply.request);
                    let folder = self.inventory_images.folder_upload == Some(reply.request);
                    let owner = self.inventory_images.auto_image_owner;
                    let request = Uuid::new_v4();
                    if auto {
                        self.inventory_images.auto_image = Some(request);
                        if folder {
                            // The crop was a step of the folder picture: its
                            // confirmation follows the request the encode and
                            // upload run under next.
                            self.inventory_images.folder_upload = Some(request);
                        } else {
                            // The auto image session's crop also moves on to
                            // the encode and upload request: its
                            // confirmation and logout cancellation follow
                            // that id.
                            self.inventory_auto_image_upload_moved(owner, reply.request, request);
                        }
                    } else {
                        self.inventory_images.outfit = Some(request);
                    }
                    self.inventory_image_action(request, item, ImageInput::Pixels(Arc::new(pixels)));
                }
                Ok(Some(Prepared::Photo(pixels))) => {
                    let texture = self.egui_ctx.load_texture(
                        format!("inventory_snapshot_{}", reply.request),
                        egui::ColorImage::from_rgba_unmultiplied([256, 256], &pixels),
                        egui::TextureOptions::LINEAR,
                    );
                    if let Some(st) = inventory_panel(self, reply.request) {
                        st.photo = Some(texture);
                        st.pixels = Some(Arc::new(pixels));
                    }
                    self.finish_inventory_image(reply.request, None);
                }
                Ok(Some(prepared)) => {
                    if self.inventory_ui.pending.is_some() {
                        // Keep a prepared image until the current AIS operation ends.
                        let _ = self.inventory_images.tx.try_send(Reply {
                            request: reply.request,
                            result: Ok(Some(prepared)),
                        });
                        break;
                    }
                    // (an outfit's photo: what it was taken for may be no
                    // outfit any more, though still writable)
                    if !rules::mutable(&self.world.inventory, item)
                        || (outfit && !crate::world::outfit_folders::takes_picture(&self.world.inventory, item))
                    {
                        self.finish_inventory_image(
                            reply.request,
                            Some(aurora_i18n::tr!("app-inventory-thumbnail-this-item-can-no-longer-be-modified").into()),
                        );
                        continue;
                    }
                    let Some(parent) = rules::parent(&self.world.inventory, item).filter(|id| !id.is_nil()) else {
                        self.finish_inventory_image(
                            reply.request,
                            Some(aurora_i18n::tr!("app-inventory-thumbnail-parent-folder-not-found").into()),
                        );
                        continue;
                    };
                    match prepared {
                        Prepared::Existing(asset) => {
                            match rules::patch(
                                &self.world.inventory,
                                item,
                                aurora_net::inventory::operations::metadata_thumbnail(asset),
                            ) {
                                Ok(change) => {
                                    self.inventory_ui.pending = Some(reply.request);
                                    if let Some(st) = inventory_request_state(self, reply.request) {
                                        st.begin_thumbnail_upload(reply.request);
                                    }
                                    self.inventory_ui.pending_refresh = change.refresh.clone();
                                    self.send(NetCommand::EditInventory {
                                        request: reply.request,
                                        change,
                                    });
                                }
                                Err(error) => self.finish_inventory_image(reply.request, Some(error)),
                            }
                        }
                        Prepared::Upload(data) => {
                            self.inventory_ui.pending = Some(reply.request);
                            if let Some(st) = inventory_request_state(self, reply.request) {
                                st.begin_thumbnail_upload(reply.request);
                            }
                            self.inventory_ui.pending_refresh = vec![parent];
                            self.send(NetCommand::UploadInventoryThumbnail {
                                request: reply.request,
                                item,
                                folder: self.world.inventory.folders.contains_key(&item),
                                parent,
                                data,
                            });
                        }
                        Prepared::Photo(_) | Prepared::Choices(_) => unreachable!(),
                    }
                }
            }
        }
    }
    pub(super) fn poll_inventory_animation_stats(&mut self) {
        fn poll(st: &mut InventoryUi, inv: &crate::world::inventory::Inventory, anims: &mut crate::scene::anim::AnimStreamer) {
            if let Some(it) = st.preview.and_then(|id| inv.items.get(&id)).filter(|it| it.asset_type == 20)
                && let Some(bound) = anims.get(&it.asset_id)
            {
                let a = &bound.anim;
                st.animation_stats = Some((
                    it.id,
                    AnimationStats {
                        priority: a.base_priority,
                        duration: a.duration,
                        looping: a.looping,
                        entry: a.ease_in,
                        exit: a.ease_out,
                        joints: a.joints.len(),
                    },
                ));
            }
            for w in &mut st.windows {
                poll(&mut w.state, inv, anims);
            }
        }
        poll(&mut self.inventory_ui, &self.world.inventory, &mut self.scene.anims);
        poll(&mut self.dual_inventory_ui, &self.world.inventory, &mut self.scene.anims);
    }
}

fn square(image: &image::RgbaImage) -> Result<image::RgbaImage, String> {
    let edge = image.width().min(image.height());
    if edge == 0 {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-image-is-empty").into());
    }
    let crop = image::imageops::crop_imm(image, (image.width() - edge) / 2, (image.height() - edge) / 2, edge, edge).to_image();
    Ok(image::imageops::resize(&crop, 256, 256, image::imageops::FilterType::Lanczos3))
}
fn rgba(data: &[u8]) -> Result<image::RgbaImage, String> {
    let info = aurora_assets::j2k_info(data)
        .ok_or_else(|| aurora_i18n::tr!("app-inventory-thumbnail-the-jpeg2000-image-is-invalid").to_owned())?;
    if info.width > 4096 || info.height > 4096 {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-image-exceeds-4096-pixels").into());
    }
    let decoded = aurora_assets::decode_j2k(data, 0)
        .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-could-not-decode-the-jpeg2000-image").to_owned())?;
    let mut pixels = Vec::with_capacity(decoded.width as usize * decoded.height as usize * 4);
    for pixel in decoded.data.chunks_exact(decoded.components as usize) {
        let color = match pixel {
            [v] => [*v, *v, *v, 255],
            [v, a] => [*v, *v, *v, *a],
            [r, g, b] => [*r, *g, *b, 255],
            [r, g, b, a] => [*r, *g, *b, *a],
            _ => return Err(aurora_i18n::tr!("app-inventory-thumbnail-invalid-image-format").into()),
        };
        pixels.extend_from_slice(&color);
    }
    image::RgbaImage::from_raw(decoded.width, decoded.height, pixels)
        .ok_or_else(|| aurora_i18n::tr!("app-inventory-thumbnail-invalid-image-pixels").into())
}
fn texture_thumbnail(asset: Uuid, resize: bool, bytes: &[u8]) -> Result<Prepared, String> {
    let info = aurora_assets::j2k_info(bytes)
        .ok_or_else(|| aurora_i18n::tr!("app-inventory-thumbnail-the-selected-image-is-invalid").to_owned())?;
    if info.width != info.height || info.width < 64 {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-image-must-be-square-and-at-least-64").into());
    }
    if info.width <= 256 {
        rgba(bytes)?;
        return Ok(Prepared::Existing(asset));
    }
    if !resize {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-clipboard-image-must-be-between-64-and-256").into());
    }
    let image = square(&rgba(bytes)?)?;
    aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, image.as_raw())
        .map(Prepared::Upload)
        .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-could-not-encode-the-image").into())
}
fn file_thumbnails(path: &std::path::Path) -> Result<FileChoices, String> {
    if std::fs::metadata(path)
        .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-cannot-access-file").to_owned())?
        .len()
        > 32 * 1024 * 1024
    {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-file-exceeds-32-mb").into());
    }
    let bytes = std::fs::read(path).map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-could-not-read-the-file").to_owned())?;
    let image = if matches!(
        path.extension().and_then(|s| s.to_str()).map(str::to_ascii_lowercase).as_deref(),
        Some("j2c" | "j2k" | "jp2")
    ) {
        rgba(&bytes)?
    } else {
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-invalid-image-format").to_owned())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        reader
            .decode()
            .map_err(|_| aurora_i18n::tr!("app-inventory-thumbnail-invalid-or-oversized-image").to_owned())?
            .into_rgba8()
    };
    file_choices(&image)
}

fn file_choices(image: &image::RgbaImage) -> Result<FileChoices, String> {
    if image.width() == 0 || image.height() == 0 {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-the-image-is-empty").into());
    }
    // LLFloaterSimpleSnapshot::uploadThumbnail(file) requests force_square in
    // LLViewerTextureList::convertToUploadFile (indra/newview/llviewertexturelist.cpp).
    // Preserve the entire source; proportional fit and crop are optional alternatives.
    let stretched = image::imageops::resize(image, 256, 256, image::imageops::FilterType::Lanczos3);
    let edge = image.width().max(image.height());
    let width = (u64::from(image.width()) * 256 / u64::from(edge)).max(1) as u32;
    let height = (u64::from(image.height()) * 256 / u64::from(edge)).max(1) as u32;
    let fitted = image::imageops::resize(image, width, height, image::imageops::FilterType::Lanczos3);
    let mut padded = image::RgbaImage::new(256, 256);
    image::imageops::replace(&mut padded, &fitted, i64::from((256 - width) / 2), i64::from((256 - height) / 2));
    // A draggable crop keeps the entire source, with its short edge at most 256 px.
    // This retains every output pixel's detail while bounding the canvas to 4 MiB,
    // including 1 x 4096 inputs; never upscale a long strip just for its preview.
    let short = image.width().min(image.height());
    let crop = if short > 256 {
        image::imageops::resize(
            image,
            (u64::from(image.width()) * 256 / u64::from(short)) as u32,
            (u64::from(image.height()) * 256 / u64::from(short)) as u32,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        image.clone()
    };
    Ok(FileChoices {
        pixels: [stretched.into_raw(), padded.into_raw()],
        crop,
    })
}

/// Firestorm's LLFloaterChangeItemThumbnail::onCopyToClipboard and
/// onPasteFromClipboard distinguish a thumbnail (AT_NONE) from an inventory
/// item. A private copy is authorized by the source metadata, not by text
/// supplied to the system clipboard. Only the latter needs a texture item.
#[derive(Debug, PartialEq, Eq)]
enum PastedImage {
    Thumbnail(Uuid),
    Text(Uuid),
}

#[derive(Default)]
struct ThumbnailClipboard {
    pending: Option<Uuid>,
    copied: Option<(Uuid, String)>,
}

impl ThumbnailClipboard {
    fn copy(&mut self, private: Option<Uuid>) {
        self.copied = None;
        self.pending = private;
    }

    /// During draw_ui the frame owns Gfx, so App::gfx is None. Read the
    /// real native clipboard here, through the frame's egui state, once a
    /// private copy has been requested. An unrelated native copy replaces it.
    fn output(&mut self, commands: &[egui::OutputCommand], read: impl FnOnce() -> Option<String>) {
        if commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(_) | egui::OutputCommand::CopyImage(_)))
        {
            self.copy(None);
        }
        if let Some(asset) = self.pending.take() {
            self.copied = Some((asset, read().unwrap_or_default()));
        }
    }

    fn paste(&mut self, text: &str) -> Result<PastedImage, uuid::Error> {
        if let Some((asset, at_copy)) = &self.copied
            && at_copy == text
        {
            return Ok(PastedImage::Thumbnail(*asset));
        }
        self.copied = None;
        Uuid::parse_str(text.trim()).map(PastedImage::Text)
    }
}

fn crop_at(image: &image::RgbaImage, [x, y]: [u32; 2]) -> Result<image::RgbaImage, String> {
    let edge = image.width().min(image.height());
    if edge == 0 || x > image.width() - edge || y > image.height() - edge {
        return Err(aurora_i18n::tr!("app-inventory-thumbnail-invalid-image-pixels").into());
    }
    let pixels = image::imageops::crop_imm(image, x, y, edge, edge).to_image();
    Ok(image::imageops::resize(&pixels, 256, 256, image::imageops::FilterType::Lanczos3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_pending_auto_image_upload_frees_the_picture_slot() {
        let request = Uuid::from_u128(0x51);
        let mut jobs = ImageJobs {
            auto_image: Some(request),
            ..Default::default()
        };
        jobs.requests.insert(request, Uuid::from_u128(0x52));
        assert!(jobs.picture_busy());
        assert_eq!(jobs.cancel_auto_image_upload(), Some(request));
        assert!(jobs.auto_image.is_none());
        assert!(!jobs.contains_request(request));
        assert!(!jobs.picture_busy(), "the cancelled upload must not block the next picture");
        // A folder upload owns the shared slot: cancel_folder clears it.
        jobs.folder_upload = Some(request);
        jobs.auto_image = Some(request);
        assert_eq!(jobs.cancel_auto_image_upload(), None);
        assert_eq!(jobs.auto_image, Some(request));
        jobs.cancel_folder();
        assert!(!jobs.picture_busy());
    }

    #[test]
    fn other_picture_busy_covers_outfit_and_the_request_cap() {
        let mut jobs = ImageJobs::default();
        assert!(!jobs.other_picture_busy());
        jobs.outfit = Some(Uuid::from_u128(0x61));
        assert!(jobs.other_picture_busy());
        jobs.outfit = None;
        for index in 0..4 {
            jobs.requests.insert(Uuid::from_u128(0x70 + index), Uuid::nil());
        }
        assert!(jobs.other_picture_busy());
        assert!(jobs.picture_busy());
        jobs.requests.clear();
        assert!(!jobs.other_picture_busy());
    }

    #[test]
    fn thumbnail_callbacks_resolve_to_the_pane_that_started_the_request() {
        let mut primary = InventoryUi::default();
        let mut dual = InventoryUi::default();
        let primary_request = Uuid::from_u128(101);
        let dual_request = Uuid::from_u128(202);
        primary.thumbnail.pending = Some(primary_request);
        dual.thumbnail.pending = Some(dual_request);

        assert!(inventory_state(&mut primary, dual_request).is_none());
        assert!(inventory_state(&mut dual, primary_request).is_none());
        assert!(inventory_state(&mut primary, primary_request).is_some());
        assert!(inventory_state(&mut dual, dual_request).is_some());
    }

    #[test]
    fn a_copy_kept_in_the_viewer_pastes_until_the_clipboard_changes() {
        let kept = Uuid::from_u128(0xa1);
        let other = Uuid::from_u128(0xa2);
        let mut clipboard = ThumbnailClipboard::default();
        clipboard.copy(Some(kept));
        clipboard.output(&[], || Some("some text".into()));
        for _ in 0..3 {
            assert_eq!(clipboard.paste("some text").ok(), Some(PastedImage::Thumbnail(kept)));
        }
        assert_eq!(
            clipboard.paste(&other.to_string()).ok(),
            Some(PastedImage::Text(other)),
            "copied after"
        );
        assert!(clipboard.paste("some text").is_err(), "old private copy is not resurrected");
        assert_eq!(clipboard.paste(&format!(" {other} ")).ok(), Some(PastedImage::Text(other)));
        assert!(clipboard.paste("").is_err());
    }

    #[test]
    fn thumbnail_private_clipboard_does_not_confuse_native_uuid_text_with_a_trusted_copy() {
        let asset = Uuid::from_u128(0x5719);
        let mut clipboard = ThumbnailClipboard::default();
        clipboard.copy(Some(asset));
        clipboard.output(&[], || None);
        assert_eq!(clipboard.paste("").ok(), Some(PastedImage::Thumbnail(asset)));
        clipboard.output(&[egui::OutputCommand::CopyText(asset.to_string())], || {
            panic!("no clipboard read without a pending copy")
        });
        assert_eq!(clipboard.paste(&asset.to_string()).ok(), Some(PastedImage::Text(asset)));
        clipboard.copy(Some(asset));
        clipboard.output(&[egui::OutputCommand::CopyText("other".into())], || panic!("superseded copy"));
        assert!(clipboard.paste("other").is_err());
    }
    #[test]
    fn uploaded_pngs_become_valid_square_jpeg2000_with_alpha() {
        let path = std::env::temp_dir().join(format!("aurora-inventory-thumbnail-{}.png", Uuid::new_v4()));
        let source = image::RgbaImage::from_pixel(96, 80, image::Rgba([21, 42, 63, 170]));
        source.save(&path).expect("generated PNG");
        let result = file_thumbnails(&path);
        let _ = std::fs::remove_file(&path);
        let choices = result.expect("thumbnail choices");
        let edge = choices.crop.width().min(choices.crop.height());
        let cropped = crop_at(
            &choices.crop,
            [(choices.crop.width() - edge) / 2, (choices.crop.height() - edge) / 2],
        )
        .expect("center crop");
        for pixels in choices.pixels.into_iter().chain([cropped.into_raw()]) {
            let data = aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, &pixels).expect("encode chosen thumbnail");
            let image = rgba(&data).expect("JPEG2000");
            assert_eq!(image.dimensions(), (256, 256));
            assert_eq!(image.get_pixel(128, 128), &image::Rgba([21, 42, 63, 170]));
            assert_eq!(image.as_raw(), &pixels, "the uploaded choice preserves its preview and alpha");
        }
    }
    #[test]
    fn rectangular_png_and_jpeg2000_files_produce_the_same_thumbnail_choices() {
        let source = image::RgbaImage::from_fn(128, 512, |x, y| image::Rgba([x as u8, (y / 2) as u8, 63, 170]));
        let expected = file_choices(&source).expect("source choices");
        for extension in ["png", "j2c"] {
            let path = std::env::temp_dir().join(format!("aurora-thumbnail-{}.{}", Uuid::new_v4(), extension));
            if extension == "png" {
                source.save(&path).expect("generated PNG");
            } else {
                let data = aurora_assets::j2k::encode_texture_j2k(128, 512, 4, source.as_raw(), true).expect("generated JPEG2000");
                std::fs::write(&path, data).expect("JPEG2000 file");
            }
            let actual = file_thumbnails(&path);
            let _ = std::fs::remove_file(&path);
            assert_eq!(actual.expect("file choices"), expected, "{extension}");
        }
    }

    #[test]
    fn local_thumbnail_choices_preserve_all_edges_or_crop_only_when_requested() {
        let red = image::Rgba([230, 0, 0, 170]);
        let blue = image::Rgba([0, 0, 230, 170]);
        let green = image::Rgba([0, 230, 0, 170]);
        let yellow = image::Rgba([230, 230, 0, 170]);
        for (width, height) in [(512, 1024), (1024, 512), (256, 256), (32, 64), (64, 32)] {
            let source = image::RgbaImage::from_fn(width, height, |x, y| {
                if y < height / 8 {
                    red
                } else if y >= height * 7 / 8 {
                    blue
                } else if x < width / 8 {
                    green
                } else if x >= width * 7 / 8 {
                    yellow
                } else {
                    image::Rgba([21, 42, 63, 170])
                }
            });
            let choices = file_choices(&source).expect("choices");
            let edge = choices.crop.width().min(choices.crop.height());
            let cropped = crop_at(
                &choices.crop,
                [(choices.crop.width() - edge) / 2, (choices.crop.height() - edge) / 2],
            )
            .expect("center crop");
            let [stretched, fitted] = choices
                .pixels
                .map(|pixels| image::RgbaImage::from_raw(256, 256, pixels).expect("256 px RGBA"));
            assert_eq!(stretched.get_pixel(128, 8), &red);
            assert_eq!(stretched.get_pixel(128, 248), &blue);
            assert_eq!(stretched.get_pixel(8, 128), &green);
            assert_eq!(stretched.get_pixel(248, 128), &yellow);
            if width < height {
                assert_eq!(fitted.get_pixel(8, 128).0[3], 0);
                assert_eq!(fitted.get_pixel(128, 8), &red);
                assert_eq!(fitted.get_pixel(128, 248), &blue);
                assert_ne!(cropped.get_pixel(128, 8), &red);
                assert_ne!(cropped.get_pixel(128, 248), &blue);
            } else if width > height {
                assert_eq!(fitted.get_pixel(128, 8).0[3], 0);
                assert_eq!(fitted.get_pixel(8, 128), &green);
                assert_eq!(fitted.get_pixel(248, 128), &yellow);
                assert_ne!(cropped.get_pixel(8, 128), &green);
                assert_ne!(cropped.get_pixel(248, 128), &yellow);
            } else {
                assert_eq!(stretched, fitted);
                assert_eq!(stretched, cropped);
            }
        }
        assert!(file_choices(&image::RgbaImage::new(0, 1)).is_err());
        assert!(file_choices(&image::RgbaImage::new(1, 0)).is_err());
        for (width, height) in [(1, 4096), (4096, 1)] {
            let choices = file_choices(&image::RgbaImage::from_pixel(width, height, red)).expect("thin source");
            assert_eq!(choices.crop.dimensions(), (width, height));
        }
    }

    #[test]
    fn dragged_crop_uploads_the_selected_source_region_with_alpha() {
        for (width, height) in [(256, 640), (640, 256)] {
            let source = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba([(x / 3) as u8, (y / 3) as u8, 77, 170]));
            let choices = file_choices(&source).expect("choices");
            let edge = choices.crop.width().min(choices.crop.height());
            let limit = [width - edge, height - edge];
            for origin in [[0, 0], [limit[0] / 2, limit[1] / 2], limit] {
                let cropped = crop_at(&choices.crop, origin).expect("valid position");
                assert_eq!(cropped.dimensions(), (256, 256));
                assert_eq!(cropped.get_pixel(128, 128), source.get_pixel(origin[0] + 128, origin[1] + 128));
                let data = aurora_assets::j2k::encode_thumbnail_j2k(256, 256, 4, cropped.as_raw()).expect("encoded crop");
                assert_eq!(rgba(&data).expect("decoded crop"), cropped);
            }
            assert!(crop_at(&choices.crop, [limit[0] + 1, 0]).is_err());
            assert!(crop_at(&choices.crop, [0, limit[1] + 1]).is_err());
        }
        assert!(crop_at(&image::RgbaImage::new(0, 1), [0, 0]).is_err());
        let small = image::RgbaImage::from_pixel(32, 80, image::Rgba([21, 42, 63, 170]));
        assert_eq!(
            crop_at(&small, [0, 48]).expect("small source").get_pixel(128, 128),
            &image::Rgba([21, 42, 63, 170])
        );
    }

    #[test]
    fn panning_source_keeps_full_image_content_in_a_bounded_canvas() {
        for (width, height) in [(1024, 2048), (4096, 256), (256, 4096), (1, 4096), (4096, 1)] {
            let source = image::RgbaImage::from_pixel(width, height, image::Rgba([21, 42, 63, 170]));
            let choices = file_choices(&source).expect("choices");
            assert!(choices.crop.width().min(choices.crop.height()) <= 256);
            assert!(choices.crop.as_raw().len() <= 4 * 1024 * 1024);
            assert_eq!(choices.crop.get_pixel(0, 0), source.get_pixel(0, 0));
            assert_eq!(
                choices.crop.get_pixel(choices.crop.width() - 1, choices.crop.height() - 1),
                source.get_pixel(width - 1, height - 1)
            );
        }
    }
    #[test]
    fn pasted_images_are_validated_and_photos_are_cropped_to_square() {
        let id = Uuid::from_u128(1);
        let pixels = vec![32; 64 * 64 * 4];
        let data = aurora_assets::j2k::encode_thumbnail_j2k(64, 64, 4, &pixels).expect("encode");
        assert!(matches!(texture_thumbnail(id,false,&data), Ok(Prepared::Existing(actual)) if actual == id));
        assert!(texture_thumbnail(id, false, b"invalid").is_err());
        let image = image::RgbaImage::from_fn(640, 480, |x, _| {
            if (80..560).contains(&x) {
                image::Rgba([10, 20, 30, 128])
            } else {
                image::Rgba([255, 0, 0, 255])
            }
        });
        let photo = square(&image).expect("square");
        assert_eq!(photo.dimensions(), (256, 256));
        assert_eq!(photo.get_pixel(0, 0), &image::Rgba([10, 20, 30, 128]));
    }
}
