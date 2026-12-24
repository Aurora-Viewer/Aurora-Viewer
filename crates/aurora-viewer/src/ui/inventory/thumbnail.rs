// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterchangeitemthumbnail.cpp,
//   newview/llfloaterchangeitemthumbnail.h,
//   newview/llfloatersimplesnapshot.cpp, newview/llfloatersimplesnapshot.h,
//   newview/llinspecttexture.cpp, newview/llinspecttexture.h,
//   newview/llinventorygallery.cpp, newview/llinventorygallery.h,
//   newview/llthumbnailctrl.cpp, newview/llthumbnailctrl.h
//     Copyright (C) 2010-2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Item image editor, picker and scene snapshot (LLFloaterChangeItemThumbnail).

use super::*;
use crate::ui::widgets::{Floater, flat_button, search_field};
use std::{collections::HashMap, sync::Arc};

mod choices;
pub(crate) use choices::FileChoices;

pub enum Input {
    File,
    Capture,
    Pixels(Arc<Vec<u8>>),
    Crop { image: Arc<image::RgbaImage>, origin: [u32; 2] },
    Texture { asset: Uuid, resize: bool },
    Paste,
}

#[derive(Default)]
pub struct ThumbnailUi {
    pub item: Option<Uuid>,
    pub pending: Option<Uuid>,
    pub error: String,
    pub saved: bool,
    pub photo_open: bool,
    pub photo: Option<egui::TextureHandle>,
    pub pixels: Option<Arc<Vec<u8>>>,
    pub picker_open: bool,
    selected: Option<Uuid>,
    // Keep the inventory row as well as its asset: several items may share one image.
    selected_item: Option<Uuid>,
    filter: String,
    uuid_text: String,
    choices: Vec<choices::Choice>,
}

impl ThumbnailUi {
    pub fn open(&mut self, item: Uuid) {
        if self.item != Some(item) {
            *self = Self {
                item: Some(item),
                ..Default::default()
            };
        }
    }
    fn request(&mut self, item: Uuid, input: Input, actions: &mut Vec<InvAction>) {
        let request = Uuid::new_v4();
        self.pending = Some(request);
        self.error.clear();
        self.saved = false;
        actions.push(InvAction::Thumbnail { request, item, input });
    }
    /// LLFloaterSimpleSnapshot::onSend closes the snapshot once upload starts.
    /// Firestorm indra/newview/llfloatersimplesnapshot.cpp (LGPL 2.1).
    pub(crate) fn save_photo(&mut self, actions: &mut Vec<InvAction>) {
        if let Some(item) = self.item
            && let Some(pixels) = self.pixels.clone()
        {
            self.request(item, Input::Pixels(pixels), actions);
            self.photo_open = false;
        }
    }
    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        icons: &Icons,
        world: &mut World,
        prefs: &InventoryPreferences,
        ui_id: Uuid,
        images: &HashMap<Uuid, egui::TextureHandle>,
        wanted: &mut HashSet<Uuid>,
        mutation_pending: bool,
        actions: &mut Vec<InvAction>,
    ) {
        let Some(item) = self.item else {
            return;
        };
        if !world.inventory.items.contains_key(&item) && !world.inventory.folders.contains_key(&item) {
            self.item = None;
            self.choices.clear();
            return;
        }
        let asset = image(&world.inventory, item);
        let ready = self.pending.is_none() && !mutation_pending && can_update(&world.inventory, item);
        // The automatic picture lives here, after Image on the item's menu:
        // only an attachable object or a system wearable can be photographed
        // (the same rule the session enforces when it opens).
        let auto_ok = ready
            && world
                .inventory
                .items
                .get(&item)
                .is_some_and(|it| crate::app::inventory_auto_image::auto_image_eligible(it.asset_type));
        let folder_ok = ready && world.inventory.folders.contains_key(&item);
        let position = ctx.content_rect().center() - egui::vec2(360.0, 200.0);
        let mut open = true;
        let mut caption = String::new();
        Floater::new(
            &format!("inventory_image_{ui_id}"),
            aurora_i18n::tr!("ui-inventory-thumbnail-edit-object-picture"),
            position,
            Vec2::new(300.0, 398.0),
        )
        .fixed()
        .show(ctx, p, &mut open, |ui| {
            ui.horizontal(|ui| {
                type_name(ui, p, icons, &world.inventory, item);
            });
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                let rect = picture(ui, p, asset, 256.0, images, wanted);
                let drop_ready = ready && !self.photo_open && !self.picker_open && self.choices.is_empty();
                if let Some(source) = dropped_texture(ui, p, &world.inventory, rect, drop_ready) {
                    // Pass the inventory item id so fetch_inventory_image checks
                    // the dropped row's rights before resolving its asset id.
                    self.request(
                        item,
                        Input::Texture {
                            asset: source,
                            resize: true,
                        },
                        actions,
                    );
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if toolbar_button(
                    ui,
                    p,
                    "file-upload-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-upload-from-your-computer"),
                    ready,
                    &mut caption,
                ) {
                    self.request(item, Input::File, actions);
                }
                if toolbar_button(
                    ui,
                    p,
                    "camera-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-take-snapshot"),
                    ready,
                    &mut caption,
                ) {
                    self.photo_open = true;
                    self.request(item, Input::Capture, actions);
                }
                if toolbar_button(
                    ui,
                    p,
                    "wand",
                    aurora_i18n::tr!("ui-inventory-auto-image-command"),
                    auto_ok,
                    &mut caption,
                ) {
                    actions.push(InvAction::AutoImage(item));
                }
                if folder_ok
                    && toolbar_button(
                        ui,
                        p,
                        "wand",
                        aurora_i18n::tr!("ui-inventory-auto-image-folder"),
                        ready,
                        &mut caption,
                    )
                {
                    actions.push(InvAction::FolderImage(item));
                }
                if toolbar_button(
                    ui,
                    p,
                    "photo-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-choose-image"),
                    ready,
                    &mut caption,
                ) {
                    self.picker_open = true;
                    self.selected = (!asset.is_nil()).then_some(asset);
                    self.selected_item = world
                        .inventory
                        .items
                        .values()
                        .filter(|it| it.asset_id == asset && usable(&world.inventory, it))
                        .map(|it| it.id)
                        .min();
                    // the picker's UUID field, as LLFloaterTexturePicker
                    // writes it: zeros unless the asset id rule allows it
                    let shown = crate::world::inventory::asset_ids::AssetIds::of(world).shown(&asset);
                    self.uuid_text = if shown { asset } else { Uuid::nil() }.to_string();
                    self.filter.clear();
                }
                if toolbar_button(
                    ui,
                    p,
                    "copy-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-copy-to-clipboard"),
                    !asset.is_nil()
                        && (private_copy_allowed(&world.inventory, item, asset)
                            || crate::world::inventory::asset_ids::AssetIds::per_frame(world).shown(&asset)),
                    &mut caption,
                ) {
                    let clipboard = crate::world::inventory::asset_ids::AssetIds::of(world).shown(&asset);
                    if clipboard {
                        ctx.copy_text(asset.to_string());
                    }
                    if clipboard || private_copy_allowed(&world.inventory, item, asset) {
                        actions.push(InvAction::ThumbnailCopied { item, asset, clipboard });
                    }
                }
                if toolbar_button(
                    ui,
                    p,
                    "clipboard-text-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-paste-from-clipboard"),
                    ready,
                    &mut caption,
                ) {
                    self.request(item, Input::Paste, actions);
                }
                if toolbar_button(
                    ui,
                    p,
                    "trash-filled",
                    aurora_i18n::tr!("ui-inventory-thumbnail-remove-image"),
                    ready && !asset.is_nil(),
                    &mut caption,
                ) {
                    match rules::patch(
                        &world.inventory,
                        item,
                        aurora_net::inventory::operations::metadata_thumbnail(Uuid::nil()),
                    ) {
                        Ok(change) => actions.push(InvAction::Edit(change)),
                        Err(reason) => self.error = reason,
                    }
                }
            });
            ui.label(RichText::new(&caption).size(11.0).color(p.muted));
            if self.pending.is_some() || mutation_pending {
                ui.label(RichText::new(aurora_i18n::tr!("ui-inventory-thumbnail-processing-image")).color(p.muted));
            } else if self.saved && self.error.is_empty() {
                ui.label(RichText::new(aurora_i18n::tr!("inventory-thumbnail-upload-complete")).color(p.success));
            }
            if !self.error.is_empty() {
                ui.label(RichText::new(&self.error).color(p.warn));
            }
        });
        if !open {
            self.item = None;
            self.choices.clear();
            self.picker_open = false;
            self.photo_open = false;
            return;
        }
        self.show_file_choices(ctx, p, ui_id, &rules::name(&world.inventory, item), ready, actions);
        if self.photo_open {
            let mut photo_open = true;
            let mut cancel = false;
            Floater::new(
                &format!("inventory_photo_{ui_id}"),
                aurora_i18n::tr!("ui-inventory-thumbnail-object-picture"),
                position + egui::vec2(312.0, 0.0),
                Vec2::new(300.0, 326.0),
            )
            .fixed()
            .show(ctx, p, &mut photo_open, |ui| {
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(256.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, p.field);
                    if let Some(texture) = &self.photo {
                        paint_image(ui, rect, texture);
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            aurora_i18n::tr!("ui-inventory-thumbnail-taking-snapshot"),
                            egui::FontId::proportional(13.0),
                            p.muted,
                        );
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(ready, egui::Button::new(aurora_i18n::tr!("ui-inventory-thumbnail-take-snapshot")))
                        .clicked()
                    {
                        self.request(item, Input::Capture, actions);
                    }
                    if ui
                        .add_enabled(ready && self.pixels.is_some(), egui::Button::new(aurora_i18n::tr!("common-save")))
                        .clicked()
                    {
                        self.save_photo(actions);
                    }
                    if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
            self.photo_open &= photo_open && !cancel;
        }
        if self.picker_open {
            view::set_picker_sort(ctx, prefs.sort);
            let order = view::picker_order(ctx, &world.inventory);
            let mut picker_open = true;
            let mut chosen = None;
            let mut cancel = false;
            Floater::new(
                &format!("inventory_image_picker_{ui_id}"),
                aurora_i18n::tr!("ui-inventory-thumbnail-choose-object-picture"),
                position + egui::vec2(312.0, 0.0),
                Vec2::new(450.0, 392.0),
            )
            .fixed()
            .show(ctx, p, &mut picker_open, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        picture(ui, p, self.selected.unwrap_or_default(), 164.0, images, wanted);
                        ui.label(aurora_i18n::tr!("common-inventory"));
                        ui.label(aurora_i18n::tr!("ui-inventory-thumbnail-size-64-to-256-pixels"));
                        for (label, id) in [
                            (aurora_i18n::tr!("common-blank"), aurora_prim::te::BLANK_TEXTURE),
                            (aurora_i18n::tr!("common-transparent"), aurora_prim::te::TRANSPARENT_TEXTURE),
                        ] {
                            if flat_button(ui, p, label).clicked() {
                                self.selected = Some(id);
                                self.selected_item = None;
                                self.uuid_text = id.to_string();
                            }
                        }
                    });
                    ui.vertical(|ui| {
                        ui.set_width(250.0);
                        let filter = search_field(ui, p, &mut self.filter, aurora_i18n::tr!("common-filter-textures"), 250.0);
                        #[cfg(test)]
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(egui::Id::unique("thumbnail_search"), (filter.id, filter.rect)));
                        let _ = filter;
                        let reveal: HashSet<_> = if widgets::search_cleared(ui) {
                            self.selected_item
                                .map(|id| rules::ancestors(&world.inventory, id).collect())
                                .unwrap_or_default()
                        } else {
                            HashSet::new()
                        };
                        crate::ui::scroll_area::ScrollArea::both()
                            .id_salt("thumbnail_tree")
                            .max_height(255.0)
                            .min_scrolled_height(255.0)
                            .show(ui, |ui| {
                                let query = self.filter.trim().to_lowercase();
                                if query.is_empty() {
                                    let root = world.inventory.root;
                                    picker_folder(
                                        ui,
                                        p,
                                        icons,
                                        &mut world.inventory,
                                        &order,
                                        root,
                                        0,
                                        &mut self.selected,
                                        &mut self.selected_item,
                                        &reveal,
                                        prefs,
                                    );
                                } else {
                                    let mut items: Vec<_> = world
                                        .inventory
                                        .items
                                        .values()
                                        .filter(|it| usable(&world.inventory, it) && it.name.to_lowercase().contains(&query))
                                        .collect();
                                    items.sort_by_key(|it| order.rank(it.id));
                                    for it in items.into_iter().take(500) {
                                        ui.horizontal(|ui| {
                                            resolved_item_type_icon(ui, icons, &world.inventory, it, p);
                                            picker_texture(ui, it, &mut self.selected, &mut self.selected_item);
                                        });
                                    }
                                }
                            });
                    });
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.uuid_text)
                            .hint_text(aurora_i18n::tr!("ui-inventory-thumbnail-image-uuid"))
                            .desired_width(320.0),
                    );
                    if flat_button(ui, p, aurora_i18n::tr!("common-apply-uuid")).clicked() {
                        match Uuid::parse_str(self.uuid_text.trim()) {
                            Ok(id) if !id.is_nil() => {
                                self.selected = Some(id);
                                self.selected_item = None;
                            }
                            _ => self.error = aurora_i18n::tr!("ui-inventory-thumbnail-invalid-image-uuid").into(),
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(ready && self.selected.is_some(), egui::Button::new(aurora_i18n::tr!("common-ok")))
                        .clicked()
                    {
                        chosen = self.selected;
                    }
                    if flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
            self.picker_open = picker_open && !cancel && chosen.is_none();
            if let Some(asset) = chosen {
                self.request(item, Input::Texture { asset, resize: true }, actions);
            }
        }
    }
}

pub(super) fn image(inv: &Inventory, item: Uuid) -> Uuid {
    inv.items
        .get(&item)
        .map(|it| it.thumbnail)
        .or_else(|| inv.folders.get(&item).map(|f| f.info.thumbnail))
        .unwrap_or_default()
}

/// Whether the inventory location permits updating this picture. Item image
/// metadata is editable without the item's Modify permission.
pub(crate) fn can_update(inv: &Inventory, id: Uuid) -> bool {
    rules::mutable(inv, id)
}

/// The picture an entry shows in the gallery and its tooltip: its own image,
/// a link's original's (LLViewerInventoryItem::getThumbnailUUID), or for an
/// outfit folder without one its only direct texture
/// (LLInventoryGallery::getOutfitImageID,
/// indra/newview/llinventorygallery.cpp). A texture is not its own picture
/// there: the tooltip adds it (`hover`).
pub(super) fn shown(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    let own = image(inv, id);
    if !own.is_nil() {
        return Some(own);
    }
    let original = rules::original(inv, id)?;
    let linked = image(inv, original);
    if !linked.is_nil() {
        return Some(linked);
    }
    let folder = inv.folders.get(&original)?;
    if folder.info.type_default != 47 || folder.state != FetchState::Fetched {
        return None;
    }
    // Exactly one direct texture, links included. Never walk or fetch a
    // folder tree for it: a folder's picture is drawn every frame.
    let mut textures = folder.items.iter().filter_map(|id| {
        let item = inv.items.get(&rules::original(inv, *id)?)?;
        (item.asset_type == 0).then_some(item.asset_id)
    });
    let texture = textures.next()?;
    (!texture.is_nil() && textures.next().is_none()).then_some(texture)
}
/// The folder's items looked at, at most, for its preview: a folder's tile
/// is drawn every frame.
const PREVIEW_SCAN: usize = 256;

/// The folder previews already worked out, by folder and count, for the
/// inventory generation and RLVa preview mask they were worked out under:
/// a tile is drawn every frame, its folder's items looked at once.
#[derive(Default)]
pub struct PreviewCache {
    at: (u64, u8),
    map: HashMap<(Uuid, usize), Vec<Uuid>>,
}

impl PreviewCache {
    /// The pictures of `folder_preview`, from the cache while nothing
    /// changed.
    pub(super) fn get(&mut self, inv: &Inventory, id: Uuid, max: usize) -> Vec<Uuid> {
        let at = (inv.generation, inv.rlva_preview_mask);
        // a long scroll through many folders does not grow it for ever
        if self.at != at || self.map.len() > 4096 {
            self.at = at;
            self.map.clear();
        }
        self.map.entry((id, max)).or_insert_with(|| folder_preview(inv, id, max)).clone()
    }
}

/// Dolphin's folder previews (Aurora's): the pictures a folder without one
/// of its own borrows from its items, at most `max`: their own pictures
/// first, then its textures, in the folder's order. Only a folder already
/// loaded (a folder is never loaded for its preview; the pictures chosen
/// load as any tile's), its own items (never a subfolder's), and nothing
/// while RLVa forbids previews (@viewtexture: stricter than the tiles' own
/// pictures, which it leaves, since a folder preview also shows textures).
pub(super) fn folder_preview(inv: &Inventory, id: Uuid, max: usize) -> Vec<Uuid> {
    let Some(folder) = inv.folders.get(&id) else {
        return Vec::new();
    };
    if max == 0 || !inv.can_preview(0) || folder.state != FetchState::Fetched || shown(inv, id).is_some() {
        return Vec::new();
    }
    let mut pictures = Vec::new();
    let mut textures = Vec::new();
    for item in folder.items.iter().take(PREVIEW_SCAN) {
        if let Some(picture) = shown(inv, *item) {
            if !pictures.contains(&picture) {
                pictures.push(picture);
            }
        } else if let Some(texture) = rules::original(inv, *item)
            .and_then(|id| inv.items.get(&id))
            .filter(|it| it.asset_type == 0 && !it.asset_id.is_nil())
            .map(|it| it.asset_id)
            && textures.len() < max
            && !textures.contains(&texture)
        {
            textures.push(texture);
        }
        if pictures.len() >= max {
            break;
        }
    }
    pictures.extend(textures.into_iter().filter(|t| !pictures.contains(t)).collect::<Vec<_>>());
    pictures.truncate(max);
    pictures
}

/// How many pictures a folder's tile of `side` points borrows: none on
/// small tiles, one on medium ones, four from the large ones up.
pub(super) fn preview_count(side: f32) -> usize {
    if side < 112.0 {
        0
    } else if side < 176.0 {
        1
    } else {
        4
    }
}

/// The picture of an entry's tile. RLVa's @viewtexture leaves it
/// (LLInventoryGallery and LLThumbnailCtrl, indra/newview, ask nothing of
/// RLVa): it takes the tooltip's picture alone (LLInspectTexture,
/// llinspecttexture.cpp).
pub(super) fn tile_picture(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    shown(inv, id)
}
pub(super) fn type_name(ui: &mut egui::Ui, p: &Palette, icons: &Icons, inv: &Inventory, item: Uuid) {
    match inv.items.get(&item) {
        Some(it) => resolved_item_type_icon(ui, icons, inv, it, p),
        None => icon(ui, icons, "Inv_FolderClosed", p),
    }
    ui.label(RichText::new(rules::name(inv, item)).color(p.ink));
}
fn paint_image(ui: &egui::Ui, rect: egui::Rect, texture: &egui::TextureHandle) {
    ui.painter().image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        crate::ui::widgets::PICTURE_TINT,
    );
}
pub(super) fn picture(
    ui: &mut egui::Ui,
    p: &Palette,
    asset: Uuid,
    size: f32,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.field);
    ui.painter()
        .rect_stroke(rect, 0.0, egui::Stroke::new(1.0, p.raised), egui::StrokeKind::Inside);
    if !asset.is_nil() {
        wanted.insert(asset);
        if let Some(texture) = images.get(&asset) {
            paint_image(ui, rect, texture);
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                aurora_i18n::tr!("common-loading-2"),
                egui::FontId::proportional(12.0),
                p.muted,
            );
        }
    } else if let Some(camera) = crate::ui::icons::global("camera-filled") {
        let camera_rect = egui::Rect::from_center_size(rect.center(), Vec2::splat(size * 0.28));
        ui.painter().image(
            camera.id(),
            camera_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            p.muted_dim,
        );
        ui.painter().line_segment(
            [camera_rect.left_bottom(), camera_rect.right_top()],
            egui::Stroke::new(2.0, p.muted_dim),
        );
    }
    rect
}

/// LLFloaterChangeItemThumbnail::handleDragAndDrop / assignAndValidateTexture
/// (indra/newview/llfloaterchangeitemthumbnail.cpp, LGPL 2.1 only). Use the
/// shared resource target. Stricter than Firestorm's handleDragAndDrop, which
/// takes any non-null texture: the drop applies onPasteFromClipboard's copy
/// and transfer rule (usable), like our picker.
fn dropped_texture(ui: &egui::Ui, p: &Palette, inv: &Inventory, rect: egui::Rect, ready: bool) -> Option<Uuid> {
    let target = crate::ui::resource_drop::Target::hovered(ui, rect, false, ready)?;
    target
        .receive(ui.ctx(), p, inv, |it| usable(inv, it))
        .map(|resource| resource.item.id)
}

/// Firestorm's onCopyToClipboard stores an existing thumbnail as AT_NONE,
/// not as an inventory texture. Aurora keeps non-exportable ids private and
/// restricts that route to an actual thumbnail of an editable inventory entry.
/// Library exclusion follows Firestorm's Image menu; excluding Current Outfit
/// and Received Items is stricter. The underlying item's asset rights are not
/// the thumbnail's rights.
pub(crate) fn private_copy_allowed(inv: &Inventory, item: Uuid, asset: Uuid) -> bool {
    !asset.is_nil() && rules::mutable(inv, item) && image(inv, item) == asset
}

/// A texture item whose asset may become an item image: copy and transfer
/// for the agent (LLFloaterChangeItemThumbnail::onPasteFromClipboard,
/// allowCopyBy and allowOperationBy(PERM_TRANSFER),
/// indra/newview/llfloaterchangeitemthumbnail.cpp), that is the everyone
/// mask for a Library item (`held`).
pub(crate) fn usable(inv: &Inventory, it: &aurora_net::inventory::InvItem) -> bool {
    it.asset_type == 0
        && !it.asset_id.is_nil()
        && !rules::in_type(inv, it.id, 14)
        && rules::held(inv, it) & (rules::COPY | rules::TRANSFER) == rules::COPY | rules::TRANSFER
}
/// A texture id that may become an item image (pasted, typed or picked):
/// a built-in or local texture, any id in demo mode, or the asset of a
/// texture in the inventory that allows copying and transfer (`usable`).
pub(crate) fn image_source_allowed(inv: &Inventory, asset: &Uuid, local: bool, demo: bool) -> bool {
    !asset.is_nil()
        && (crate::world::inventory::asset_ids::built_in(asset)
            || demo
            || local
            || inv.items.values().any(|it| it.asset_id == *asset && usable(inv, it)))
}
#[allow(clippy::too_many_arguments)]
fn picker_folder(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    order: &view::PickerOrder,
    id: Uuid,
    depth: usize,
    selected: &mut Option<Uuid>,
    selected_item: &mut Option<Uuid>,
    reveal: &HashSet<Uuid>,
    prefs: &InventoryPreferences,
) {
    if depth > 24 {
        return;
    }
    let Some(folder) = inv.folders.get(&id) else {
        return;
    };
    if folder.info.type_default == 14 {
        return;
    }
    super::tree_spacing(ui);
    let name = if id == inv.root {
        aurora_i18n::tr!("common-my-inventory").to_owned()
    } else if id == inv.lib_root {
        aurora_i18n::tr!("common-library").to_owned()
    } else {
        folder.info.name.clone()
    };
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id(("thumbnail_folder", id)),
        depth == 0,
    );
    if reveal.contains(&id) {
        state.set_open(true);
        ui.ctx().animate_bool_with_time(state.id(), true, 0.0);
    }
    let folder_open = state.is_open();
    state
        .show_header(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let tint = super::folder_colors::tint(prefs, id);
                tree::icon(ui, icons, folder_icon(folder.info.type_default, folder_open), p, tint);
                ui.label(RichText::new(name).color(p.ink));
            });
        })
        .body(|ui| {
            inv.request(id);
            for &item in order.children(id) {
                if inv.folders.contains_key(&item) {
                    picker_folder(ui, p, icons, inv, order, item, depth + 1, selected, selected_item, reveal, prefs);
                } else if let Some(it) = inv.items.get(&item)
                    && usable(inv, it)
                {
                    ui.horizontal(|ui| {
                        resolved_item_type_icon(ui, icons, inv, it, p);
                        picker_texture(ui, it, selected, selected_item);
                    });
                }
            }
        });
}

fn picker_texture(ui: &mut egui::Ui, it: &aurora_net::inventory::InvItem, selected: &mut Option<Uuid>, selected_item: &mut Option<Uuid>) {
    let on = selected_item.map_or(*selected == Some(it.asset_id), |id| id == it.id);
    let response = ui.selectable_label(on, &it.name);
    widgets::reveal_search_selection(ui, &response, *selected_item == Some(it.id));
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("thumbnail_texture", it.id)), (response.rect, ui.clip_rect())));
    if response.clicked() {
        *selected = Some(it.asset_id);
        *selected_item = Some(it.id);
    }
}

fn toolbar_button(ui: &mut egui::Ui, p: &Palette, name: &str, tip: &str, enabled: bool, caption: &mut String) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    ui.painter().rect_filled(
        rect,
        ui.visuals().window_corner_radius,
        if enabled && response.hovered() { p.raised } else { p.field },
    );
    if let Some(texture) = crate::ui::icons::global(name) {
        ui.painter().image(
            texture.id(),
            egui::Rect::from_center_size(rect.center(), Vec2::splat(22.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            if enabled { p.ink } else { p.muted_dim },
        );
    }
    if response.hovered() {
        caption.clone_from(&tip.to_owned());
    }
    response.on_hover_text(tip).clicked() && enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumbnail_of(inv: &Inventory, id: Uuid) -> Uuid {
        shown(inv, id).unwrap_or_default()
    }

    #[test]
    fn a_loaded_folder_borrows_its_items_pictures_then_its_textures() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let folder = Uuid::from_u128(8000);
        let (texture, object) = (Uuid::from_u128(8104), Uuid::from_u128(8100));
        let texture_asset = inv.items[&texture].asset_id;
        assert_eq!(folder_preview(&inv, folder, 4), vec![texture_asset], "a texture, without pictures");
        crate::world::inventory::demo::seed_gallery(&mut inv);
        let pictures = folder_preview(&inv, folder, 4);
        assert_eq!(pictures.len(), 4);
        let own: Vec<Uuid> = inv.folders[&folder].items.iter().map(|id| thumbnail_of(&inv, *id)).collect();
        assert!(
            pictures.iter().all(|p| own.contains(p)),
            "the items' own pictures before the textures"
        );
        assert!(own.contains(&inv.items[&object].thumbnail));
        assert_eq!(folder_preview(&inv, folder, 1).len(), 1);
        assert!(folder_preview(&inv, folder, 0).is_empty(), "small tiles: the icon");
        // a folder with a picture of its own keeps it
        assert!(folder_preview(&inv, Uuid::from_u128(8001), 4).is_empty());
        // nothing while RLVa forbids previews, nor before the folder is loaded
        inv.rlva_preview_mask = 1;
        assert!(folder_preview(&inv, folder, 4).is_empty());
        inv.rlva_preview_mask = 0;
        inv.folders.get_mut(&folder).unwrap().state = FetchState::Unknown;
        assert!(folder_preview(&inv, folder, 4).is_empty(), "never fetched for it");
        assert_eq!((preview_count(96.0), preview_count(128.0), preview_count(192.0)), (0, 1, 4));
    }

    #[test]
    fn the_preview_cache_follows_the_inventory_and_rlva() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let folder = Uuid::from_u128(8000);
        let mut cache = PreviewCache::default();
        let one = cache.get(&inv, folder, 4);
        assert_eq!(one, folder_preview(&inv, folder, 4));
        // a change unseen by the generation keeps what was worked out
        inv.folders.get_mut(&folder).unwrap().state = FetchState::Unknown;
        assert_eq!(cache.get(&inv, folder, 4), one);
        inv.generation += 1;
        assert!(cache.get(&inv, folder, 4).is_empty(), "a new generation");
        inv.folders.get_mut(&folder).unwrap().state = FetchState::Fetched;
        inv.generation += 1;
        assert_eq!(cache.get(&inv, folder, 4), one);
        inv.rlva_preview_mask = 1;
        assert!(cache.get(&inv, folder, 4).is_empty(), "@viewtexture");
    }

    #[test]
    fn an_item_image_takes_a_texture_the_agent_may_copy_and_transfer() {
        let me = Uuid::from_u128(0xA1);
        let other = Uuid::from_u128(0xB2);
        let full = rules::COPY | rules::MODIFY | rules::TRANSFER;
        let mut inv = Inventory {
            owner: me,
            ..Default::default()
        };
        let texture = |n: u128, owner: Uuid, owner_mask: u32, everyone_mask: u32, group_owned: bool| aurora_net::inventory::InvItem {
            id: Uuid::from_u128(n),
            asset_id: Uuid::from_u128(0x100 + n),
            asset_type: 0,
            owner,
            owner_mask,
            everyone_mask,
            group_owned,
            ..Default::default()
        };
        // (what, item, usable)
        let cases = [
            ("ours, full permissions", texture(1, me, full, 0, false), true),
            ("ours, no copy", texture(2, me, full & !rules::COPY, 0, false), false),
            ("ours, no transfer", texture(3, me, full & !rules::TRANSFER, 0, false), false),
            ("ours, no modify", texture(4, me, full & !rules::MODIFY, 0, false), true),
            ("a Library item, copy only", texture(5, other, full, rules::COPY, false), false),
            (
                "a Library item, copy and transfer",
                texture(6, other, full, rules::COPY | rules::TRANSFER, false),
                true,
            ),
            ("group owned", texture(7, me, full, 0, true), false),
            ("someone else's", texture(8, other, full, 0, false), false),
        ];
        for (_, it, _) in &cases {
            inv.items.insert(it.id, it.clone());
        }
        for (what, it, allowed) in cases {
            assert_eq!(usable(&inv, &it), allowed, "{what}");
            assert_eq!(image_source_allowed(&inv, &it.asset_id, false, false), allowed, "{what} (by id)");
        }
    }

    #[test]
    fn changing_an_item_picture_does_not_require_modify() {
        let me = Uuid::from_u128(0xA1);
        let item = Uuid::from_u128(0xA2);
        let root = Uuid::from_u128(0xA0);
        let mut inv = Inventory {
            owner: me,
            root,
            ..Default::default()
        };
        inv.folders.insert(
            root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: root,
                    ..Default::default()
                },
                children: Vec::new(),
                items: vec![item],
                state: FetchState::Fetched,
                library: false,
            },
        );
        inv.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                parent: root,
                owner: me,
                owner_mask: rules::COPY | rules::TRANSFER,
                ..Default::default()
            },
        );
        assert!(can_update(&inv, item));
    }

    #[test]
    fn clearing_thumbnail_search_reopens_the_chosen_items_path_and_reveals_the_exact_duplicate() {
        for method in 0..3 {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.inventory.owner = Uuid::from_u128(2);
            let root = Uuid::from_u128(1);
            let target = Uuid::from_u128(500);
            let asset = Uuid::from_u128(1001);
            world.inventory.root = root;
            world.inventory.created_folders(
                (1..=3)
                    .map(|id| aurora_net::inventory::InvFolder {
                        id: Uuid::from_u128(id),
                        parent: Uuid::from_u128(id - 1),
                        name: format!("Folder {id}"),
                        type_default: -1,
                        ..Default::default()
                    })
                    .collect(),
            );
            for folder in world.inventory.folders.values_mut() {
                folder.state = FetchState::Fetched;
            }
            world.inventory.add_items(
                (0..101)
                    .map(|i| aurora_net::inventory::InvItem {
                        id: if i == 100 { target } else { Uuid::from_u128(100 + i) },
                        parent: Uuid::from_u128(3),
                        asset_id: if i == 100 { asset } else { Uuid::from_u128(1000 + i) },
                        name: if i == 100 { "Needle".into() } else { format!("A texture {i:03}") },
                        asset_type: 0,
                        inv_type: 0,
                        owner: Uuid::from_u128(2),
                        owner_mask: rules::COPY | rules::TRANSFER,
                        ..Default::default()
                    })
                    .collect(),
            );
            let mut picker = ThumbnailUi {
                item: Some(root),
                picker_open: true,
                filter: "Needle".into(),
                ..Default::default()
            };
            let row_key = egui::Id::unique(("thumbnail_texture", target));
            let mut frame = |picker: &mut ThumbnailUi, events| {
                ctx.data_mut(|data| data.remove::<(egui::Rect, egui::Rect)>(row_key));
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                        events,
                        ..Default::default()
                    },
                    |_| {
                        picker.show(
                            &ctx,
                            &theme.palette(),
                            &Icons::default(),
                            &mut world,
                            &InventoryPreferences::default(),
                            Uuid::nil(),
                            &HashMap::new(),
                            &mut HashSet::new(),
                            false,
                            &mut Vec::new(),
                        );
                    },
                );
                output.textures_delta.clear();
            };
            for _ in 0..4 {
                frame(&mut picker, Vec::new());
            }
            let pos = ctx
                .data(|data| data.get_temp::<(egui::Rect, egui::Rect)>(row_key))
                .expect("filtered texture")
                .0
                .center();
            let click = |pos, pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            for pressed in [true, false] {
                frame(&mut picker, click(pos, pressed));
            }
            assert_eq!(picker.selected_item, Some(target));
            assert_eq!(picker.selected, Some(asset));
            let (field, rect) = ctx
                .data(|data| data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("thumbnail_search")))
                .expect("search field");
            let pos = if method == 0 {
                ctx.read_response(field.with("clear")).expect("clear action").rect.center()
            } else {
                rect.center()
            };
            for pressed in [true, false] {
                frame(&mut picker, click(pos, pressed));
            }
            if method != 0 {
                let modifiers = egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                };
                frame(
                    &mut picker,
                    vec![
                        egui::Event::Key {
                            key: egui::Key::A,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers,
                        },
                        egui::Event::Key {
                            key: if method == 1 { egui::Key::Delete } else { egui::Key::Backspace },
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert!(picker.filter.is_empty());
            for _ in 0..5 {
                frame(&mut picker, Vec::new());
            }
            assert_eq!(picker.selected_item, Some(target), "another item shares this asset");
            assert_eq!(picker.selected, Some(asset));
            let (rect, clip) = ctx
                .data(|data| data.get_temp::<(egui::Rect, egui::Rect)>(row_key))
                .expect("the closed ancestors were reopened");
            assert!(clip.contains(rect.center()), "method={method}: {rect:?} outside {clip:?}");
            assert!(ctx.memory(|memory| memory.has_focus(field)));
        }
    }

    #[test]
    fn an_item_image_comes_from_a_copy_and_transfer_texture_built_in_local_or_demo() {
        let mut inv = Inventory {
            owner: Uuid::from_u128(2),
            ..Default::default()
        };
        let root = Uuid::from_u128(1);
        inv.root = root;
        let (open, no_transfer, unknown) = (Uuid::from_u128(0x61), Uuid::from_u128(0x62), Uuid::from_u128(0x63));
        inv.add_items(vec![
            aurora_net::inventory::InvItem {
                id: Uuid::from_u128(0x71),
                parent: root,
                asset_id: open,
                asset_type: 0,
                owner: inv.owner,
                owner_mask: rules::COPY | rules::TRANSFER,
                ..Default::default()
            },
            aurora_net::inventory::InvItem {
                id: Uuid::from_u128(0x72),
                parent: root,
                asset_id: no_transfer,
                asset_type: 0,
                owner: inv.owner,
                owner_mask: rules::COPY,
                ..Default::default()
            },
        ]);
        assert!(image_source_allowed(&inv, &open, false, false));
        assert!(!image_source_allowed(&inv, &no_transfer, false, false), "copy without transfer");
        assert!(!image_source_allowed(&inv, &unknown, false, false), "not in the inventory");
        assert!(image_source_allowed(&inv, &unknown, true, false), "a local texture");
        assert!(image_source_allowed(&inv, &unknown, false, true), "demo mode");
        assert!(!image_source_allowed(&inv, &Uuid::nil(), false, true));
    }

    #[test]
    fn thumbnail_copy_accepts_existing_metadata_not_arbitrary_assets() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let item = Uuid::from_u128(8100);
        let folder = Uuid::from_u128(8000);
        let snapshot = Uuid::from_u128(0x5719);
        inv.items.get_mut(&item).unwrap().thumbnail = snapshot;
        inv.folders.get_mut(&folder).unwrap().info.thumbnail = snapshot;
        assert!(!image_source_allowed(&inv, &snapshot, false, false));
        assert!(private_copy_allowed(&inv, item, snapshot));
        assert!(private_copy_allowed(&inv, folder, snapshot));
        assert!(!private_copy_allowed(&inv, item, Uuid::from_u128(0x5720)));
        assert!(!private_copy_allowed(&inv, item, Uuid::nil()));
        assert!(!private_copy_allowed(&inv, Uuid::from_u128(0x99), snapshot));
        // Agent inventory has no group-owned or other residents' items.
        for mask in [
            rules::FULL,
            rules::FULL & !rules::COPY,
            rules::FULL & !rules::TRANSFER,
            rules::FULL & !rules::MODIFY,
        ] {
            inv.items.get_mut(&item).unwrap().owner_mask = mask;
            assert!(private_copy_allowed(&inv, item, snapshot), "owner mask {mask:#x}");
        }
        crate::world::inventory::demo::seed_received(&mut inv, Uuid::from_u128(2));
        let library_item = Uuid::from_u128(0x5721);
        let cof_item = Uuid::from_u128(0x5722);
        let received_item = Uuid::from_u128(8_300_002);
        let library = inv.lib_root;
        let library_owner = inv.lib_owner;
        let cof = rules::system(&inv, 46).unwrap();
        let owner = inv.owner;
        inv.add_items(vec![
            aurora_net::inventory::InvItem {
                id: library_item,
                parent: library,
                owner: library_owner,
                owner_mask: rules::FULL,
                everyone_mask: rules::FULL,
                thumbnail: snapshot,
                ..Default::default()
            },
            aurora_net::inventory::InvItem {
                id: cof_item,
                parent: cof,
                owner,
                owner_mask: rules::FULL,
                thumbnail: snapshot,
                ..Default::default()
            },
        ]);
        inv.items.get_mut(&received_item).unwrap().thumbnail = snapshot;
        for restricted in [library_item, cof_item, received_item] {
            assert_eq!(image(&inv, restricted), snapshot);
            assert!(!private_copy_allowed(&inv, restricted, snapshot));
        }
        inv.folders.get_mut(&folder).unwrap().library = true;
        assert!(!private_copy_allowed(&inv, folder, snapshot));
    }

    #[test]
    fn thumbnail_drop_accepts_one_eligible_texture_only_on_release() {
        for (kind, mask, ready, linked, accepted) in [
            (0, rules::FULL, true, false, true),
            (0, rules::COPY | rules::TRANSFER, true, true, true),
            (0, rules::COPY, true, false, false),
            (0, rules::TRANSFER, true, false, false),
            (0, rules::FULL, false, false, false),
            (6, rules::FULL, true, false, false),
            (15, rules::FULL, true, false, false),
        ] {
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            let mut inv = Inventory {
                owner: Uuid::from_u128(4),
                ..Default::default()
            };
            let item = Uuid::from_u128(1);
            inv.items.insert(
                item,
                aurora_net::inventory::InvItem {
                    id: item,
                    asset_id: Uuid::from_u128(2),
                    asset_type: kind,
                    owner: inv.owner,
                    owner_mask: mask,
                    ..Default::default()
                },
            );
            let cargo = if linked {
                let link = Uuid::from_u128(3);
                inv.items.insert(
                    link,
                    aurora_net::inventory::InvItem {
                        id: link,
                        asset_id: item,
                        asset_type: 24,
                        owner: inv.owner,
                        ..Default::default()
                    },
                );
                link
            } else {
                item
            };
            let pos = egui::pos2(40.0, 40.0);
            let mut received = None;
            for frame in 0..4 {
                if frame == 2 {
                    egui::DragAndDrop::set_payload(&ctx, InvDrag(cargo));
                }
                let mut events = vec![egui::Event::PointerMoved(pos)];
                if frame == 3 {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    });
                }
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let rect = picture(ui, &p, Uuid::nil(), 256.0, &HashMap::new(), &mut HashSet::new());
                        if let Some(source) = dropped_texture(ui, &p, &inv, rect, ready) {
                            received = Some(source);
                        }
                    },
                );
                output.textures_delta.clear();
                if frame < 3 {
                    assert!(received.is_none(), "hover must not assign the texture");
                }
            }
            assert_eq!(
                received,
                accepted.then_some(item),
                "kind={kind}, mask={mask}, ready={ready}, linked={linked}"
            );
            assert!(!egui::DragAndDrop::has_payload_of_type::<InvDrag>(&ctx));
        }
    }

    #[test]
    fn open_thumbnail_picker_tracks_inventory_order_in_tree_and_search() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory.owner = Uuid::from_u128(2);
        let root = Uuid::from_u128(1);
        world.inventory.root = root;
        world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
            id: root,
            name: "Inventory".into(),
            type_default: -1,
            ..Default::default()
        }]);
        world.inventory.folders.get_mut(&root).expect("root").state = FetchState::Fetched;
        world.inventory.add_items(
            [("Texture 10", 200), ("texture 2", 100)]
                .into_iter()
                .enumerate()
                .map(|(i, (name, date))| aurora_net::inventory::InvItem {
                    id: Uuid::from_u128(10 + i as u128),
                    parent: root,
                    asset_id: Uuid::from_u128(110 + i as u128),
                    name: name.into(),
                    created_at: date,
                    asset_type: 0,
                    inv_type: 0,
                    owner: Uuid::from_u128(2),
                    owner_mask: rules::COPY | rules::TRANSFER,
                    ..Default::default()
                })
                .collect(),
        );
        let mut picker = ThumbnailUi {
            item: Some(root),
            picker_open: true,
            ..Default::default()
        };
        for (by_date, query) in [(false, ""), (true, ""), (false, "texture"), (true, "texture")] {
            let prefs = InventoryPreferences {
                sort: view::Sort {
                    by_date,
                    ..Default::default()
                },
                ..Default::default()
            };
            picker.filter = query.into();
            let mut names = HashMap::new();
            for _ in 0..3 {
                let output = headless_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                        ..Default::default()
                    },
                    |_| {
                        picker.show(
                            &ctx,
                            &crate::theme::Theme::default().palette(),
                            &Icons::default(),
                            &mut world,
                            &prefs,
                            Uuid::nil(),
                            &HashMap::new(),
                            &mut HashSet::new(),
                            false,
                            &mut Vec::new(),
                        )
                    },
                ));
                for shape in output.shapes {
                    if let egui::Shape::Text(text) = shape.shape {
                        names.insert(text.galley.text().to_owned(), text.pos.y);
                    }
                }
            }
            assert_eq!(names["Texture 10"] < names["texture 2"], by_date, "query={query}");
        }
    }

    #[test]
    fn clicking_save_uploads_the_photo_and_closes_only_the_snapshot_window() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        crate::world::inventory::demo::seed(&mut world.inventory, Uuid::from_u128(2));
        let item = Uuid::from_u128(8101);
        let pixels = Arc::new(vec![128; 256 * 256 * 4]);
        let mut st = ThumbnailUi {
            item: Some(item),
            photo_open: true,
            pixels: Some(pixels.clone()),
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut frame = |events| {
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |_ui| {
                    st.show(
                        &ctx,
                        &p,
                        &Icons::default(),
                        &mut world,
                        &InventoryPreferences::default(),
                        Uuid::nil(),
                        &HashMap::new(),
                        &mut HashSet::new(),
                        false,
                        &mut actions,
                    );
                },
            ))
        };
        for _ in 0..4 {
            frame(Vec::new());
        }
        let output = frame(Vec::new());
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("common-save") => Some(t.pos + egui::vec2(4.0, 4.0)),
                _ => None,
            })
            .expect("save button");
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let output = frame(Vec::new());
        assert!(
            matches!(&actions[..], [InvAction::Thumbnail { item: target, input: Input::Pixels(photo), .. }]
            if *target == item && Arc::ptr_eq(photo, &pixels))
        );
        assert!(!st.photo_open);
        assert_eq!(st.item, Some(item));
        assert!(st.pending.is_some());
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t)
            if t.galley.text() == aurora_i18n::tr!("ui-inventory-thumbnail-edit-object-picture"))));
        assert!(!output.shapes.iter().any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t)
            if t.galley.text() == aurora_i18n::tr!("ui-inventory-thumbnail-object-picture"))));
    }

    /// LLInventoryGallery and LLThumbnailCtrl (indra/newview) ask nothing of
    /// RLVa: @viewtexture leaves the tiles' pictures, and takes the
    /// tooltip's (LLInspectTexture, llinspecttexture.cpp; `hover.rs`).
    #[test]
    fn rlva_viewtexture_leaves_the_tiles_pictures() {
        let mut inv = super::super::tests::view_inventory(false);
        crate::world::inventory::demo::seed_gallery(&mut inv);
        let item = Uuid::from_u128(8100);
        assert_eq!(tile_picture(&inv, item), Some(crate::demo::TEX_SNAPSHOT));
        inv.rlva_preview_mask = 1;
        assert!(!inv.can_preview(0));
        assert_eq!(tile_picture(&inv, item), Some(crate::demo::TEX_SNAPSHOT));
    }
}
