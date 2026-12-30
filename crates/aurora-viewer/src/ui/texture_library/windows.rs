// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloaterreg.cpp, llui/llfloaterreg.h, newview/llinventorybridge.cpp,
//   newview/llpreviewtexture.cpp, newview/llpreviewtexture.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Techwolf Lupindo (FS:Techwolf Lupindo, uploader and
//     upload date)
//   newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Per-inventory-item windows, following LLFloaterReg::showInstance in
//! LLTextureBridgeAction::doIt and LLMaterialBridgeAction::doIt (Legacy Viewer,
//! indra/newview/llinventorybridge.cpp). The library and inventory share them.

use super::*;

pub(super) struct PreviewWindow {
    pub id: Uuid,
    /// The item it first opened: its floater keeps that identity, and so its
    /// place, when Save As or the variant selector moves it to another item.
    pub(super) key: Uuid,
    /// Shape and Variants state carried to the editor of the next variant.
    carry: Option<(crate::imports::preview::MaterialShape, material_variants::Panel)>,
    pub view: aurora_render::preview::View,
    first_show: bool,
    pub(super) editor: Option<material_editor::Editor>,
    pub(super) texture: texture_view::ImageView,
    description: Option<String>,
    /// The 360° view of a 2:1 texture: None follows the item's name (an
    /// Aurora 360° upload opens as a panorama), Some is the user's choice.
    pano: Option<bool>,
    pano_view: Option<crate::ui::panorama::PanoView>,
    /// Discard was asked for: the window closes once the item is in the
    /// trash, not when the listing question is cancelled or the move refused.
    discarding: bool,
}

/// Whether a texture can be looked into as a panorama, and whether it is:
/// 2:1 and wide enough (`capture_360::is_equirect`); on when the user chose it,
/// or, with no choice made, when the item's name is an Aurora 360° upload's.
pub(super) fn panorama_state(dimensions: Option<(u32, u32)>, name: &str, choice: Option<bool>) -> (bool, bool) {
    let eligible = dimensions.is_some_and(crate::snapshot::capture_360::is_equirect);
    let on = eligible && choice.unwrap_or_else(|| crate::snapshot::capture_360::is_marked(name));
    (eligible, on)
}

pub(super) struct BatchExport {
    item: Uuid,
    asset: Uuid,
    view: texture_view::ImageView,
}

/// The preview model of a variant as saved, shown while it is pointed at:
/// apart from the item's own, which its editor's draft uses.
fn saved_model_key(item: Uuid) -> Uuid {
    Uuid::from_u128(!item.as_u128())
}

pub(crate) fn window_id(item: Uuid) -> String {
    format!("resource_preview_{item}")
}

impl LibraryUi {
    /// LLTextureBridge::save_as / LLInventoryAction::saveMultipleTextures.
    /// Every image still passes the ordinary full-resolution export path.
    pub(crate) fn begin_exports(&mut self, ctx: &egui::Context, world: &World, items: Vec<Uuid>, png: bool) {
        let full = rules::COPY | rules::MODIFY | rules::TRANSFER;
        let mut seen = HashSet::new();
        let items: Vec<_> = items
            .into_iter()
            .filter(|id| seen.insert(*id))
            .filter(|id| {
                world
                    .inventory
                    .items
                    .get(id)
                    .is_some_and(|item| matches!(item.asset_type, 0 | 15) && rules::held(&world.inventory, item) & full == full)
            })
            .collect();
        if items.len() == 1 {
            self.open_preview(ctx, world, items[0]);
            self.export_texture(items[0], png);
        } else if !items.is_empty() && self.export_folder.is_none() {
            if self.export_jobs.is_empty() && self.export_queue.is_empty() {
                self.export_error = None;
            }
            self.export_items = items.into_iter().map(|id| (id, png)).collect();
            let (sender, receiver) = crossbeam_channel::bounded(1);
            self.export_folder = Some(receiver);
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let folder = rfd::FileDialog::new()
                    .set_title(aurora_i18n::tr!("inventory-save-selected-textures"))
                    .pick_folder();
                let _ = sender.send(folder);
                wake.request_repaint();
            });
        }
    }

    fn update_exports(&mut self, ctx: &egui::Context, world: &World, scene: &mut Scene, actions: &mut Vec<Action>) {
        if let Some(folder) = self.export_folder.as_ref().and_then(|receiver| receiver.try_recv().ok()) {
            self.export_folder = None;
            let items = std::mem::take(&mut self.export_items);
            if let Some(folder) = folder {
                self.export_queue
                    .extend(items.into_iter().map(|(id, png)| (id, folder.clone(), png)));
            }
        }
        let full = rules::COPY | rules::MODIFY | rules::TRANSFER;
        let mut completed = false;
        // Bounded decoding and IO; a large selection does not open hundreds
        // of preview windows or retain all full-resolution images together.
        self.export_jobs.retain_mut(|job| {
            if world
                .inventory
                .items
                .get(&job.item)
                .is_none_or(|item| item.asset_id != job.asset || rules::held(&world.inventory, item) & full != full)
            {
                return false;
            }
            self.wanted_images.insert(job.asset);
            scene.textures.note_usage_fixed(&job.asset, 16384.0);
            job.view.prepare(ctx, job.asset, scene);
            if job.view.export_finished() {
                self.message = job.view.message.clone();
                completed = true;
                if job.view.message != aurora_i18n::tr!("resource-preview-exported") && self.export_error.is_none() {
                    self.export_error = Some(job.view.message.clone());
                }
                false
            } else {
                true
            }
        });
        while self.export_jobs.len() < 3 {
            let Some((id, folder, png)) = self.export_queue.pop_front() else {
                break;
            };
            let Some(item) = world
                .inventory
                .items
                .get(&id)
                .filter(|item| rules::held(&world.inventory, item) & full == full)
            else {
                continue;
            };
            let name: String = item
                .name
                .chars()
                .map(|character| {
                    if character.is_control() || "<>:\"/\\|?*".contains(character) {
                        '_'
                    } else {
                        character
                    }
                })
                .take(100)
                .collect();
            let extension = if png { "png" } else { "tga" };
            let filename = format!("{}-{id}.{extension}", name.trim().trim_end_matches('.'));
            self.export_jobs.push(BatchExport {
                item: id,
                asset: item.asset_id,
                view: texture_view::ImageView::batch_export(folder.join(filename), png),
            });
        }
        if completed && self.export_jobs.is_empty() && self.export_queue.is_empty() && self.export_folder.is_none() {
            actions.push(Action::ExportResult(
                self.export_error.take().unwrap_or_else(|| self.message.clone()),
            ));
        }
    }
    pub(crate) fn prepare_exit(&mut self, ctx: &egui::Context) -> bool {
        let Some(window) = self.windows.iter_mut().find(|window| {
            window
                .editor
                .as_ref()
                .is_some_and(|editor| editor.dirty() || editor.saving.is_some())
        }) else {
            return true;
        };
        if let Some(editor) = &mut window.editor {
            editor.confirm_close = true;
        }
        widgets::open_floater(ctx, &window_id(window.key), &mut true);
        self.focus_preview = Some(window.key);
        false
    }
    pub(crate) fn material_message(&mut self, item: Uuid, message: String) {
        if let Some(editor) = self.windows.iter_mut().find(|w| w.id == item).and_then(|w| w.editor.as_mut()) {
            editor.message = message;
        }
    }
    pub(crate) fn forget_local_asset(&mut self, id: Uuid) {
        for editor in self.windows.iter_mut().filter_map(|window| window.editor.as_mut()) {
            editor.forget_local_asset(id);
        }
    }
    pub(crate) fn demo_preview_controls(&mut self, mode: &str, world: &mut World) {
        for window in &mut self.windows {
            window.texture.display.keep_ratio = !mode.ends_with("stretch");
            if let Some(editor) = &mut window.editor {
                editor.shape = if mode.ends_with("cube") {
                    crate::imports::preview::MaterialShape::Cube
                } else {
                    crate::imports::preview::MaterialShape::Sphere
                };
                let draft = std::sync::Arc::make_mut(&mut editor.draft);
                draft.metallic_factor = 0.35;
                draft.roughness_factor = 0.6;
                draft.double_sided = true;
                if matches!(
                    mode,
                    "preview-controls-local"
                        | "preview-controls-local-picker"
                        | "preview-controls-local-apply"
                        | "preview-controls-local-narrow"
                ) {
                    editor.demo_local_map(world, mode.ends_with("-picker"));
                }
            }
        }
    }
    /// `panorama-switch` turns the 360° switch on, `panorama-full` enlarges.
    pub(crate) fn demo_panorama(&mut self, mode: &str) {
        for window in &mut self.windows {
            if mode == "panorama-switch" {
                window.pano = Some(true);
            }
            if mode == "panorama-full" {
                window.pano_view.get_or_insert_with(|| crate::ui::panorama::PanoView::new(0.0)).full = true;
            }
        }
    }
    /// `preview-controls-variants`: a saved draft, so New and the selector
    /// work at once; at frame 770 a red tint, which Duplicate then keeps.
    pub(crate) fn demo_material_variants(&mut self, red: bool) {
        for window in &mut self.windows {
            if let Some(editor) = &mut window.editor {
                if red {
                    std::sync::Arc::make_mut(&mut editor.draft).base_color_factor = [0.8, 0.05, 0.05, 1.0];
                } else {
                    editor.draft = editor.original.clone();
                }
            }
        }
    }
    pub(crate) fn track_map_upload(&mut self, entry: Uuid, item: Uuid, slot: usize) {
        self.map_uploads.retain(|_, target| *target != (item, slot));
        self.map_uploads.insert(entry, (item, slot));
    }
    pub(crate) fn map_uploaded(&mut self, entry: Uuid, item: &aurora_net::inventory::InvItem) {
        if let Some((target, slot)) = self.map_uploads.remove(&entry)
            && let Some(editor) = self.windows.iter_mut().find(|w| w.id == target).and_then(|w| w.editor.as_mut())
        {
            editor.set_map(slot, item.asset_id);
        }
    }
    pub(crate) fn close_texture(&mut self, item: Uuid) {
        self.windows.retain(|window| window.id != item || window.editor.is_some());
    }
    pub(crate) fn discard_texture(&mut self, item: Uuid) {
        for window in self.windows.iter_mut().filter(|w| w.id == item && w.editor.is_none()) {
            window.discarding = true;
        }
    }
    pub(crate) fn material_draft_dirty(&self, item: Uuid) -> bool {
        self.windows
            .iter()
            .find(|w| w.id == item)
            .and_then(|w| w.editor.as_ref())
            .is_some_and(|e| e.dirty())
    }
    pub(crate) fn material_save_pending(&self, request: Uuid) -> bool {
        self.windows
            .iter()
            .any(|window| window.editor.as_ref().is_some_and(|editor| editor.saving == Some(request)))
    }
    pub(crate) fn demo_material_draft(&self, item: Uuid) -> Option<aurora_assets::PbrMaterial> {
        self.windows
            .iter()
            .find(|window| window.id == item)?
            .editor
            .as_ref()
            .map(|editor| (*editor.draft).clone())
    }
    pub(crate) fn begin_material_save(&mut self, item: Uuid, request: Uuid) -> bool {
        let Some(editor) = self.windows.iter_mut().find(|w| w.id == item).and_then(|w| w.editor.as_mut()) else {
            return false;
        };
        if editor.saving.is_some() {
            return false;
        }
        editor.begin_save(request);
        true
    }
    pub(crate) fn material_copy_ready(&mut self, request: Uuid, copied: Uuid) -> Option<aurora_assets::PbrMaterial> {
        let window = self
            .windows
            .iter_mut()
            .find(|w| w.editor.as_ref().is_some_and(|e| e.saving == Some(request)))?;
        window.id = copied;
        let editor = window.editor.as_ref()?;
        editor
            .dirty()
            .then(|| (**editor.submitted.as_ref().unwrap_or(&editor.draft)).clone())
    }
    pub(crate) fn material_saved(
        &mut self,
        request: Uuid,
        result: &Result<aurora_net::inventory::InvItem, String>,
    ) -> Option<aurora_assets::PbrMaterial> {
        let window = self
            .windows
            .iter_mut()
            .find(|w| w.editor.as_ref().is_some_and(|e| e.saving == Some(request)))?;
        let editor = window.editor.as_mut()?;
        let material = editor.submitted.as_deref().cloned();
        editor.finish_save(result);
        material
    }
    /// Starts a variant unless one is still being created; returns the
    /// request of its copy.
    pub(crate) fn begin_material_variant(
        &mut self,
        from: Uuid,
        source: Uuid,
        root: Uuid,
        name: String,
        material: Option<aurora_assets::PbrMaterial>,
    ) -> Option<Uuid> {
        if self
            .variant_creation
            .as_ref()
            .is_some_and(|c| c.outcome == material_variants::Outcome::Pending)
        {
            return None;
        }
        let mut creation = material_variants::Creation::new(source, root, name, material);
        creation.from = from;
        creation.window = self.windows.iter().find(|w| w.id == from).map(|w| w.key);
        let request = creation.request;
        self.variant_creation = Some(creation);
        Some(request)
    }
    pub(crate) fn material_variant_pending(&self, request: Uuid) -> bool {
        self.variant_creation.as_ref().is_some_and(|c| c.pending(request))
    }
    /// What to save into the copy just made: `Some(None)` when nothing.
    pub(crate) fn material_variant(&self, request: Uuid) -> Option<Option<&aurora_assets::PbrMaterial>> {
        self.variant_creation.as_ref()?.material(request)
    }
    pub(crate) fn material_variant_copy(&mut self, request: Uuid, copy: Uuid) {
        if let Some(creation) = &mut self.variant_creation {
            creation.copied(request, copy);
        }
    }
    /// Ends the variant; returns the copy, if one was made, and the original
    /// to link it to.
    pub(crate) fn material_variant_answered(&mut self, request: Uuid, result: Result<Uuid, String>) -> Option<(Uuid, Uuid)> {
        self.variant_creation.as_mut()?.answer(request, result)
    }
    pub(crate) fn export_texture(&mut self, item: Uuid, png: bool) {
        if let Some(window) = self.windows.iter_mut().find(|w| w.id == item) {
            window.texture.export = Some(png);
        }
    }
    pub(crate) fn refresh_texture(&mut self, world: &World, asset: Uuid) {
        for window in &mut self.windows {
            if catalogue::resource(&world.inventory, window.id).is_some_and(|it| it.asset_id == asset) {
                let display = window.texture.display;
                window.texture = Default::default();
                window.texture.display = display;
            }
        }
    }
    pub fn open_preview(&mut self, ctx: &egui::Context, world: &World, id: Uuid) {
        if world
            .inventory
            .items
            .get(&id)
            .is_some_and(|it| !world.inventory.can_preview(it.asset_type))
        {
            return;
        }
        if self.agent != world.agent_id {
            self.reset();
            self.agent = world.agent_id;
        }
        let Some(item) = catalogue::resource(&world.inventory, id) else {
            return;
        };
        let key = self.windows.iter().find(|window| window.id == item.id).map(|window| window.key);
        let mut existing = key.is_some();
        let key = key.unwrap_or_else(|| self.free_key(item.id));
        if !existing {
            self.windows.push(PreviewWindow {
                id: item.id,
                key,
                carry: None,
                view: Default::default(),
                first_show: true,
                editor: None,
                texture: Default::default(),
                description: None,
                pano: None,
                pano_view: None,
                discarding: false,
            });
        }
        widgets::open_floater(ctx, &window_id(key), &mut existing);
        self.focus_preview = Some(key);
    }

    /// The key of a new window on `item`: the item, unless a window that
    /// first opened it now shows another variant and still holds that key.
    fn free_key(&self, item: Uuid) -> Uuid {
        (0..)
            .map(|n| Uuid::from_u128(item.as_u128().wrapping_add(n)))
            .find(|key| self.windows.iter().all(|w| w.key != *key))
            .unwrap_or(item)
    }

    /// Opens the variants chosen this frame in their windows. One item has
    /// one window: a variant already open elsewhere comes to the front.
    pub(super) fn switch_variants(&mut self, ctx: &egui::Context, world: &World) {
        for index in (0..self.windows.len()).rev() {
            let window = &mut self.windows[index];
            let Some(target) = window.editor.as_mut().and_then(|editor| editor.switch_to.take()) else {
                continue;
            };
            let left = window.id;
            if let Some(key) = self.windows.iter().find(|w| w.id == target).map(|w| w.key) {
                widgets::open_floater(ctx, &window_id(key), &mut true);
                self.focus_preview = Some(key);
                // (the window of a variant just deleted has nothing to show)
                if left != target && rules::in_type(&world.inventory, left, 14) {
                    self.windows.remove(index);
                }
                continue;
            }
            // the next variant's editor starts once its material is loaded
            let window = &mut self.windows[index];
            if let Some(editor) = window.editor.take() {
                window.carry = Some((editor.shape, editor.variants));
            }
            window.id = target;
        }
    }

    pub(super) fn show_previews(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        scene: &mut Scene,
        images: &HashMap<Uuid, egui::TextureHandle>,
        prefs: &mut Preferences,
        actions: &mut Vec<Action>,
    ) {
        // Keep one shared worker/GPU cache for every swatch and window.
        self.update_exports(ctx, world, scene, actions);
        let mut windows = std::mem::take(&mut self.windows);
        windows.retain_mut(|window| self.preview_window(ctx, p, world, scene, images, prefs, window, actions));
        self.windows = windows;
        self.switch_variants(ctx, world);
        self.map_uploads.retain(|_, (item, _)| self.windows.iter().any(|w| w.id == *item));
        if let Some(id) = self.focus_preview.take() {
            ctx.move_to_top(egui::LayerId::new(widgets::window_order(ctx), egui::Id::unique(window_id(id))));
        }
    }

    fn preview_window(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        scene: &mut Scene,
        images: &HashMap<Uuid, egui::TextureHandle>,
        prefs: &mut Preferences,
        window: &mut PreviewWindow,
        actions: &mut Vec<Action>,
    ) -> bool {
        let Some(item) = catalogue::resource(&world.inventory, window.id).cloned() else {
            return false;
        };
        if window.discarding && rules::in_type(&world.inventory, window.id, 14) {
            return false;
        }
        // (`open_preview` refuses @viewtexture; a preview already open stays
        // open, as RlvUIEnabler::filterFloaterViewXXX in rlvui.cpp validates
        // the opening of LLPreviewTexture alone)
        let material = item.asset_type == 57;
        let asset = catalogue::asset(&item);
        let path = super::super::inventory::inventory_path(&world.inventory, item.parent);
        let id = window_id(window.key);
        // Human-requested defaults by resource type. Only new windows inherit
        // the last manual size; visible windows retain their own geometry.
        if window.first_show {
            window.texture.display = prefs.texture_display;
            if let Some(size) = prefs.preview_size(material) {
                widgets::size_floater(ctx, &id, size);
            }
            window.first_show = false;
        }
        let mut open = true;
        let mut close_clicked = false;
        let size = prefs.preview_size(material).unwrap_or(if material {
            Vec2::new(480.0, 680.0)
        } else {
            Vec2::new(460.0, 520.0)
        });
        let mut floater = Floater::new(&id, &item.name, ctx.content_rect().center() - size * 0.5, size)
            .cascade(widgets::CascadeGroup::inventory(item.asset_type));
        floater.min_size = Vec2::new(220.0, 260.0);
        floater.steady_size = material;
        floater.show(ctx, p, &mut open, |ui| {
            if material {
                if window
                    .editor
                    .as_ref()
                    .is_none_or(|editor| editor.asset != asset && !editor.dirty() && editor.saving.is_none())
                    && let Some(value) = if item.asset_id.is_nil() {
                        Some(std::sync::Arc::new(aurora_assets::PbrMaterial::default()))
                    } else {
                        scene.materials.get(&asset)
                    }
                {
                    let mut editor = material_editor::Editor::new(asset, value);
                    if let Some((shape, variants)) = window.carry.take() {
                        editor.shape = shape;
                        editor.variants = variants;
                    }
                    window.editor = Some(editor);
                }
            } else {
                self.wanted_images.insert(asset);
                if rules::held(&world.inventory, &item) & (rules::COPY | rules::MODIFY | rules::TRANSFER)
                    != rules::COPY | rules::MODIFY | rules::TRANSFER
                {
                    window.texture.export = None;
                    window.texture.export_path = None;
                }
                window.texture.prepare(ctx, asset, scene);
                let copy_uuid = window
                    .texture
                    .copy_uuid_allowed(&world.inventory, item.asset_id, world.god_level > 0);
                let image = window.texture.image.as_ref().or_else(|| images.get(&asset));
                let dimensions = scene.textures.full_size(&asset).or(window.texture.dimensions);
                let before = window.texture.display;
                // a 2:1 texture can be looked into as a panorama; an Aurora
                // 360° upload (by its name) opens that way
                let (eligible, mut pano_on) = panorama_state(dimensions, &item.name, window.pano);
                let was_on = pano_on;
                texture_view::toolbar(
                    ui,
                    p,
                    &item,
                    &world.inventory,
                    copy_uuid,
                    dimensions,
                    &mut window.texture.display,
                    eligible.then_some(&mut pano_on),
                    actions,
                );
                if pano_on != was_on {
                    window.pano = Some(pano_on);
                }
                if !pano_on && let Some(view) = &mut window.pano_view {
                    view.full = false;
                }
                // the picture in exactly the room the description, the
                // buttons and the notes leave
                let (mut view, foot) = widgets::above_footer(ui);
                if pano_on {
                    if let Some(shown) = window.texture.shown.clone() {
                        let pano_view = window.pano_view.get_or_insert_with(|| crate::ui::panorama::PanoView::new(0.0));
                        texture_view::panorama_picture(&mut view, p, egui::Id::unique(("texture_panorama", item.id)), pano_view, &shown);
                    } else {
                        view.label(aurora_i18n::tr!("ui-inventory-dialogs-loading-image"));
                    }
                } else {
                    texture_view::picture(&mut view, p, image, dimensions, &window.texture.display, Some(item.id));
                }
                if window.texture.display != before {
                    prefs.texture_display = window.texture.display;
                }
                // (a panorama magnifies part of the image: it needs the
                // finest level)
                if window.texture.display.actual_size || window.texture.export.is_some() || pano_on {
                    scene.textures.note_usage_fixed(&asset, 16384.0);
                }
                scene.textures.note_usage_boosted(
                    &asset,
                    if window.texture.display.actual_size || window.texture.export.is_some() {
                        16384.0
                    } else {
                        view.available_width().max(view.available_height()) * ctx.pixels_per_point()
                    },
                );
                foot.show(ui, |ui| {
                    let description = window.description.get_or_insert_with(|| item.desc.clone());
                    let response = crate::ui::widgets::text_field(ui, material_editor::can_edit(world, &item), description, |b, ui| {
                        egui::TextEdit::singleline(b)
                            .hint_text(aurora_i18n::tr!("common-description"))
                            .char_limit(127)
                            .desired_width(ui.available_width())
                    });
                    if response.lost_focus() && *description != item.desc && material_editor::can_edit(world, &item) {
                        actions.push(Action::Change(Mutation {
                            operations: vec![Operation::Patch {
                                id: item.id,
                                folder: false,
                                body: aurora_llsd::llsd_map! { "desc" => description.clone() },
                            }],
                            refresh: vec![item.parent],
                            ..Default::default()
                        }));
                    }
                    if let Some(uploader) = window.texture.metadata.uploader {
                        world.social.want_name(uploader);
                        let name = world.person_name(&uploader).unwrap_or_else(|| uploader.to_string());
                        if ui
                            .small_button(aurora_i18n::tr!("resource-preview-uploader", name = name))
                            .clicked()
                        {
                            actions.push(Action::Profile(uploader));
                        }
                    }
                    if let Some(date) = &window.texture.metadata.date {
                        ui.label(
                            RichText::new(aurora_i18n::tr!("resource-preview-upload-date", date = date.clone()))
                                .small()
                                .color(p.muted),
                        );
                    }
                    if window.texture.export.is_some() {
                        ui.label(aurora_i18n::tr!("resource-preview-export-loading"));
                    }
                    if !window.texture.message.is_empty() {
                        ui.label(&window.texture.message);
                    }
                    ui.add(egui::Label::new(RichText::new(&path).size(11.0).color(p.muted)).truncate())
                        .on_hover_text(&path);
                    ui.horizontal(|ui| {
                        if ui.button(aurora_i18n::tr!("common-ok")).clicked() {
                            close_clicked = true;
                        }
                        if ui
                            .add_enabled(
                                !rules::library(&world.inventory, item.id) && !rules::in_type(&world.inventory, item.id, 14),
                                egui::Button::new(aurora_i18n::tr!("resource-preview-discard")),
                            )
                            .clicked()
                        {
                            actions.push(Action::Discard(item.id));
                        }
                    });
                    ui.label(
                        RichText::new(if rules::held(&world.inventory, &item) & rules::COPY != 0 {
                            aurora_i18n::tr!("texture-library-copy")
                        } else {
                            aurora_i18n::tr!("texture-library-no-copy")
                        })
                        .size(11.0)
                        .color(p.muted),
                    );
                });
            }
            if material {
                if let Some(editor) = &mut window.editor {
                    // A variant pointed at in the selector's list shows as
                    // saved, under its own model so the draft's stays ready.
                    let hovered = editor
                        .preview_variant
                        .filter(|(id, _)| *id != item.id)
                        .and_then(|(id, asset)| Some((saved_model_key(id), scene.materials.get(&asset)?)));
                    let (key, material) = hovered.unwrap_or((item.id, editor.draft.clone()));
                    let model = self
                        .previews
                        .material_model(key, material, editor.shape, scene, &mut self.wanted_images, ctx);
                    let thumbnails = self.previews.thumbnails(item.id);
                    let family = editor.family(world, &item);
                    // The open variant shows its draft; the others as saved,
                    // which also asks for the ones not loaded yet.
                    let swatches: HashMap<Uuid, material_variants::Swatch> = family
                        .members
                        .iter()
                        .filter_map(|m| {
                            let swatch = if m.id == item.id {
                                material_variants::Swatch::of(&editor.draft)
                            } else {
                                material_variants::Swatch::of(&*scene.materials.get(&m.asset)?)
                            };
                            Some((m.id, swatch))
                        })
                        .collect();
                    self.wanted_images.extend(swatches.values().filter_map(|s| s.texture));
                    // Each variant's saved look as a small ball, from the
                    // same cache as the library's cards.
                    let balls: HashMap<Uuid, std::sync::Arc<aurora_render::preview::Model>> = family
                        .members
                        .iter()
                        .filter_map(|m| Some((m.id, self.previews.model(m.asset, scene, &mut self.wanted_images, ctx)?)))
                        .collect();
                    let creation = self.variant_creation.as_ref();
                    editor.show(
                        ui,
                        p,
                        &item,
                        world,
                        images,
                        &thumbnails,
                        model,
                        &mut window.view,
                        &path,
                        &family,
                        &swatches,
                        &balls,
                        creation,
                        actions,
                    );
                } else {
                    ui.label(aurora_i18n::tr!("ui-inventory-dialogs-loading-image"));
                }
            }
        });
        open &= !close_clicked;
        // the enlarged panorama, over the whole window
        if let (Some(view), Some(shown)) = (&mut window.pano_view, &window.texture.shown) {
            view.show_full(ctx, p, egui::Id::unique(("texture_panorama", item.id)), shown);
        }
        // A variant opens in the window it was asked for in, like Save As
        // moves its window to the copy, unless that window went on to another
        // variant or holds edits the copy lacks: it then waits in the list.
        if let Some(editor) = &mut window.editor
            && let Some(creation) = self
                .variant_creation
                .take_if(|c| c.window == Some(window.key) && matches!(c.outcome, material_variants::Outcome::Created(_)))
            && let material_variants::Outcome::Created(id) = creation.outcome
            && creation.from == item.id
            && editor.switch_to.is_none()
            && editor.may_leave(creation.material.as_ref())
        {
            editor.switch_to = Some(id);
        }
        // (`switch_variants`, once every window is drawn)
        if window.editor.as_ref().is_some_and(|editor| editor.switch_to.is_some()) {
            return true;
        }
        if let Some(editor) = &mut window.editor {
            if editor.close_ready {
                return false;
            }
            if !open && (editor.dirty() || editor.saving.is_some()) {
                open = true;
                editor.confirm_close = true;
            }
            self.wanted_images.extend(editor.show_picker(ctx, p, world, images));
            if editor.confirm_close {
                widgets::Modal::new(egui::Id::unique(("material_close", item.id))).show(ctx, |ui| {
                    crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("ui-inventory-dialogs-this-document-has-unsaved-changes"));
                    ui.horizontal(|ui| {
                        if widgets::default_button(ui.add_enabled(
                            material_editor::can_edit(world, &item) && editor.dirty() && editor.saving.is_none(),
                            egui::Button::new(aurora_i18n::tr!("common-save")),
                        ))
                        .clicked()
                        {
                            editor.close_after_save = true;
                            editor.confirm_close = false;
                            actions.push(Action::SaveMaterial {
                                item: item.id,
                                material: (*editor.draft).clone(),
                                name: None,
                            });
                        }
                        if ui
                            .add_enabled(
                                editor.saving.is_none(),
                                egui::Button::new(aurora_i18n::tr!("ui-inventory-dialogs-discard-changes")),
                            )
                            .clicked()
                        {
                            open = false;
                        }
                        if ui.button(aurora_i18n::tr!("common-cancel")).clicked() {
                            editor.confirm_close = false;
                        }
                    });
                });
            }
        }
        if let Some(size) = widgets::take_floater_resize(ctx, &id) {
            prefs.record_preview_size(material, size);
        }
        if !open {
            widgets::closed_by_user(ctx, &id);
        }
        open
    }
}
