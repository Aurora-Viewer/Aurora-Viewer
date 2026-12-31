// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloaterland.cpp, llinventory/llinventorytype.h,
//   newview/llmaterialeditor.cpp, newview/llpanelface.cpp,
//   newview/llpanellandmedia.cpp, newview/llpanellandmedia.h,
//   newview/lltexturectrl.cpp, newview/lltexturectrl.h, llui/lluictrl.cpp,
//   llui/lluictrl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, Transparent texture button) and
//     Chaser Zaks (patch provided, texture UUID field)
//   [Firestorm] llui/llfolderview.cpp, newview/llinventorypanel.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Choose a picture among the inventory's textures and snapshots, like
//! LLFloaterTexturePicker (floater_texture_ctrl.xml): opened by the
//! profiles (PICK_TEXTURE, inventory filter IT_TEXTURE | IT_SNAPSHOT) and
//! by the build floater, which adds the "Default", "Blank",
//! "Transparent" and "None" buttons, the UUID field, and lists
//! materials for a PBR material (PICK_MATERIAL), plus published local previews.

use super::widgets::{self, ChoiceList as _, Floater};
use crate::snapshot::gobos::{self, Gobo};
use crate::theme::Palette;
use crate::world::inventory::{Inventory, actions};
use crate::world::{LocalAssetRequest, World};
use aurora_net::inventory::InvItem;
use egui::{RichText, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
mod gobo_tiles;
mod keys;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod menu_tests;
pub(crate) mod pipette;
mod tree;

/// The tab of the gobos (`TexturePicker::source`; the others are 0 to 2).
const GOBOS: usize = 3;

/// IT_TEXTURE, IT_SNAPSHOT, IT_MATERIAL (llinventorytype.h).
const INV_TEXTURE: i32 = 0;
const INV_SNAPSHOT: i32 = 15;
const INV_MATERIAL: i32 = 26;
/// IMG_WHITE: "Blank" of a texture.
const BLANK_TEXTURE: Uuid = aurora_prim::te::BLANK_TEXTURE;
/// BLANK_OBJECT_NORMAL: "Blank" of a normal map.
const BLANK_NORMAL: Uuid = aurora_prim::te::BLANK_NORMAL;
/// UIImgTransparentUUID.
const TRANSPARENT_TEXTURE: Uuid = aurora_prim::te::TRANSPARENT_TEXTURE;
/// BLANK_MATERIAL_ASSET_ID.
const BLANK_MATERIAL: Uuid = Uuid::from_u128(0x968cbad0_4dad_d64e_71b5_72bf13ad051a);

/// LLFloaterTexturePicker::onBakeTextureSelect: keep the magic bake UUID
/// in the texture entry and show its coloured reference image while editing.
fn bom_choices() -> [(&'static str, Uuid); 11] {
    let names = [
        aurora_i18n::tr!("picker-bom-head"),
        aurora_i18n::tr!("picker-bom-upper"),
        aurora_i18n::tr!("picker-bom-lower"),
        aurora_i18n::tr!("picker-bom-eyes"),
        aurora_i18n::tr!("picker-bom-skirt"),
        aurora_i18n::tr!("picker-bom-hair"),
        aurora_i18n::tr!("picker-bom-leftarm"),
        aurora_i18n::tr!("picker-bom-leftleg"),
        aurora_i18n::tr!("picker-bom-aux1"),
        aurora_i18n::tr!("picker-bom-aux2"),
        aurora_i18n::tr!("picker-bom-aux3"),
    ];
    std::array::from_fn(|index| (names[index], crate::scene::avatar::BAKES[index].2))
}

fn inventory_asset(inv: &Inventory, id: Uuid, materials: bool) -> Option<Uuid> {
    // LLTextureCtrl: linked rows use their original asset; a material with
    // a null inventory asset is the blank material, not "no material".
    let original = actions::original(inv, id).unwrap_or(id);
    let item = inv.items.get(&original)?;
    if materials {
        (item.inv_type == INV_MATERIAL).then_some(if item.asset_id.is_nil() { BLANK_MATERIAL } else { item.asset_id })
    } else {
        (matches!(item.inv_type, INV_TEXTURE | INV_SNAPSHOT) && !item.asset_id.is_nil()).then_some(item.asset_id)
    }
}

/// Whether the item misses one of the rights `required` (agent_mask: the
/// same reading as the Texture tab's slots).
fn lacks_rights(item: &InvItem, agent: Uuid, required: u32) -> bool {
    crate::world::inventory::actions::agent_mask(item, agent) & required != required
}

/// Whether the inventory row `id` (through a link, its original) is greyed
/// out under the rights `required`. LLTextureCtrl's immediate filter hides
/// such an item, and LLInventoryPanel::setSelectionByID
/// (indra/newview/llinventorypanel.cpp) selects an item only once it
/// passedFilter(): Firestorm's list never selects it, even
/// implicitly, so its Select button never takes it.
fn row_locked(inv: &Inventory, agent: Uuid, id: Uuid, required: u32) -> bool {
    actions::original(inv, id)
        .and_then(|id| inv.items.get(&id))
        .is_some_and(|item| lacks_rights(item, agent, required))
}

/// Why a row is greyed out under the rights `required` (`row_locked`).
fn locked_text(required: u32) -> &'static str {
    if required & actions::TRANSFER == 0 {
        aurora_i18n::tr!("ui-texture-picker-copy-only")
    } else {
        aurora_i18n::tr!("build-ui-texture-drop-restricted")
    }
}

/// A drop that needs copy and transfer (`drop_target_copy_transfer`): a
/// library texture, or one whose owner may copy and transfer it.
fn copy_and_transfer(inv: &Inventory, item: &aurora_net::inventory::InvItem) -> bool {
    let both = actions::COPY | actions::TRANSFER;
    actions::library(inv, item.id) || actions::held(inv, item) & both == both
}

fn can_preview(inv: &Inventory, id: Uuid) -> bool {
    let Some(original) = actions::original(inv, id) else { return false };
    inv.items
        .get(&original)
        .is_some_and(|item| actions::held(inv, item) & actions::COPY != 0 || actions::library(inv, original))
}

/// "Multiple" over the preview of a tentative picker, like the swatch that
/// opened it (LLFloaterTexturePicker::draw's mTentativeLabel).
fn tentative_label(ui: &egui::Ui, p: &Palette, rect: egui::Rect) {
    widgets::picture_label(ui, p, rect, aurora_i18n::tr!("build-ui-common-multiple"), 12.0);
}

#[derive(Default)]
pub struct TexturePicker {
    drop_target: Option<super::resource_drop::Target>,
    drop_slot: usize,
    /// The registered drop takes only copy and transfer textures.
    drop_copy_transfer: bool,
    dropped_slot: Option<usize>,
    pub open: bool,
    pipette_id: Option<egui::Id>,
    pipette_error: bool,
    /// The eyedropper's miss is a copyable item the list greys out.
    pipette_restricted: bool,
    /// (inventory generation, sampled asset, `required_permissions`), the
    /// item the eyedropper takes, whether one was greyed out.
    pipette_lookup: Option<((u64, Uuid, u32), Option<Uuid>, bool)>,
    title: String,
    filter: String,
    /// Asset of the selected item.
    selected: Option<Uuid>,
    selected_item: Option<Uuid>,
    /// Inventory generation, asset shown and `required_permissions` the
    /// highlighted row was looked up for.
    selected_lookup: Option<(u64, Option<Uuid>, u32)>,
    reveal_selection: bool,
    /// The folder row the keyboard is on (whether it is the Local tab's
    /// header, and its id); None: the chosen item's row (`keys`).
    key_folder: Option<(bool, Uuid)>,
    /// Where the list scrolled when last drawn, for the keys that scroll it.
    key_view: keys::View,
    tree: tree::Tree,
    local_open: [bool; 2],
    source: usize,
    restore_source: bool,
    library_lookup: Option<(u64, Uuid, Option<Uuid>)>,
    uuid_error: bool,
    footer_height: f32,
    local_row_height: f32,
    footer_font_scale: f32,
    material_previews: super::texture_library::previews::Previews,
    material_model: Option<std::sync::Arc<aurora_render::preview::Model>>,
    material_view: aurora_render::preview::View,
    /// Images to stream (selected texture preview).
    pub wanted_images: HashSet<Uuid>,
    /// Build floater options: list materials, the default asset, "None".
    materials: bool,
    default: Option<Uuid>,
    allow_none: bool,
    /// What "Blank" chooses for a texture (LLTextureCtrl's mBlankImageAssetID).
    pub(crate) blank: Uuid,
    extra_buttons: bool,
    /// Only callers with a client-only application path expose local assets.
    pub(crate) allow_local: bool,
    /// The tab of the viewer's gobos (`snapshot::gobos`): for the light of a
    /// studio spot, which no one else sees.
    allow_gobos: bool,
    /// Rights an inventory item needs here. LLTextureCtrl's immediate filter
    /// hides the others; they stay listed here, greyed out (`row_locked`),
    /// and are never highlighted nor confirmed.
    pub(crate) required_permissions: u32,
    /// Rights an item dropped on the open picker needs (LLTextureCtrl's
    /// DnD filter), on top of `required_permissions`.
    pub(crate) drop_permissions: u32,
    /// The objects the choice goes on are the agent's and not for sale: a
    /// no-transfer item may be confirmed only then (setCanApply).
    pub(crate) owned_target: bool,
    /// The caller warns when a click cannot preview the item chosen (the
    /// build picker, its `warn_live_preview` setting).
    pub(crate) warn_live_preview: bool,
    /// That warning, from this input time on: once a double click could no
    /// longer follow the click (a double click confirms instead).
    live_preview_warning: Option<f64>,
    live_preview_dont_show: bool,
    /// A row's inventory menu is open: the warning waits for it to close.
    row_menu_open: bool,
    /// The warning's "Do not show again" was ticked: the caller turns its
    /// setting off.
    pub(crate) stop_warning_live_preview: bool,
    uuid_text: String,
    uuid_from_user: bool,
    /// Selection, inventory permissions and local membership used by the UUID field.
    uuid_lookup: Option<(u64, Option<Uuid>, bool)>,
    /// Intentional choices, separate from OK so callers can opt into preview.
    preview: Option<Uuid>,
    /// Single-value callers share the same reversible live-edit session.
    original: Uuid,
    live_value: Uuid,
    cancelled: bool,
    /// Cancel asked from outside the window (`ask_cancel`): the next `show`
    /// closes it as its button does.
    cancel_asked: bool,
    /// The targets hold different values and the highlighted inventory row
    /// has not been reported yet: the preview says "Multiple" and OK waits
    /// (LLUICtrl::setTentative on LLTextureCtrl and its floater,
    /// indra/newview/lltexturectrl.cpp). The row postBuild selects clears it.
    tentative: bool,
    /// `open` or `follow` showed this asset. Once its inventory row is
    /// highlighted, `tentative` clears without a preview.
    highlight_confirms: bool,
    /// The value comes from Default, Blank, Transparent or None: no
    /// inventory item stands behind it, even one that holds the same asset
    /// (LLFloaterTexturePicker::onBtnSetToDefault, onBtnBlank, onBtnNone:
    /// `setCanApply(true, true)` and the list's selection cleared).
    preset: bool,
    /// Open over the photo mode's viewfinder (`open_items`): a window of its
    /// own, kept where it is put there, over the viewfinder's controls.
    over_photo: bool,
    pub(crate) generation: u64,
}

impl TexturePicker {
    /// Register an editable thumbnail for the same choice path as this picker.
    pub(crate) fn drop_target(&mut self, ui: &egui::Ui, rect: egui::Rect, materials: bool, enabled: bool) {
        self.drop_target_slot(ui, rect, materials, enabled, 0);
    }

    /// Keep a drop's target separate from an open picker's target. A refused
    /// drop must not redirect that picker's next choice or Cancel.
    pub(crate) fn drop_target_slot(&mut self, ui: &egui::Ui, rect: egui::Rect, materials: bool, enabled: bool, slot: usize) {
        self.register_drop(ui, rect, materials, enabled, slot, false);
    }

    /// `drop_target` for a texture that leaves this viewer in what it makes
    /// (the particle editor's script): copy and transfer textures only.
    pub(crate) fn drop_target_copy_transfer(&mut self, ui: &egui::Ui, rect: egui::Rect, enabled: bool) {
        self.drop_target_slot_copy_transfer(ui, rect, enabled, 0);
    }

    /// `drop_target_slot` for a control whose DnD filter is copy and transfer
    /// (LLTextureCtrl::setDnDFilterPermMask(PERM_COPY | PERM_TRANSFER)).
    pub(crate) fn drop_target_slot_copy_transfer(&mut self, ui: &egui::Ui, rect: egui::Rect, enabled: bool, slot: usize) {
        self.register_drop(ui, rect, false, enabled, slot, true);
    }

    fn register_drop(&mut self, ui: &egui::Ui, rect: egui::Rect, materials: bool, enabled: bool, slot: usize, copy_transfer: bool) {
        let Some(target) = super::resource_drop::Target::hovered(ui, rect, materials, enabled) else {
            return;
        };
        self.drop_target = Some(target);
        self.drop_slot = slot;
        self.drop_copy_transfer = copy_transfer;
    }

    pub(crate) fn dropped_slot(&self) -> Option<usize> {
        self.dropped_slot
    }

    /// The inventory item behind the asset just chosen, when there is one.
    pub(crate) fn chosen_item(&self, asset: Uuid) -> Option<Uuid> {
        self.selected_item.filter(|_| self.selected == Some(asset))
    }

    /// Whether choosing the item `id` applies it at once (a live preview):
    /// a copyable item OK could confirm here. LLFloaterTexturePicker::
    /// onSelectionChange calls the panel's selection callback
    /// (FSPanelFace::onTextureSelectionChanged / onPbrSelectionChanged, which
    /// turn the preview off for an item that is not copy and transfer, or a
    /// material that is not full permission), then `setCanApply(true, true)`,
    /// which turns it back on; commitIfImmediateSet then only refuses a
    /// no-copy item (mNoCopyTextureSelected). Stricter than the Legacy
    /// Viewer, as for OK: no preview of a no-transfer item on an object the
    /// agent does not own or sells (`confirm_blocked`), since closing keeps
    /// a preview.
    fn previewable(&self, inv: &Inventory, agent: Uuid, id: Uuid) -> bool {
        Self::previewable_with(self.owned_target, inv, agent, id)
    }

    fn previewable_with(owned_target: bool, inv: &Inventory, agent: Uuid, id: Uuid) -> bool {
        can_preview(inv, id) && !Self::confirm_blocked_with(owned_target, Some(id), inv, agent)
    }

    /// OK is refused for a no-transfer item unless `owned_target`
    /// (LLTextureCtrl::setCanApply(false, is_object_owner && not_for_sale)).
    fn confirm_blocked(&self, inv: &Inventory, agent: Uuid) -> bool {
        Self::confirm_blocked_with(self.owned_target, self.selected_item, inv, agent)
    }

    fn confirm_blocked_with(owned_target: bool, item: Option<Uuid>, inv: &Inventory, agent: Uuid) -> bool {
        !owned_target
            && item
                .and_then(|id| actions::original(inv, id))
                .filter(|id| !actions::library(inv, *id))
                .and_then(|id| inv.items.get(&id))
                .is_some_and(|item| lacks_rights(item, agent, actions::TRANSFER))
    }

    fn preview_drop(&mut self, ui: &egui::Ui, p: &Palette, world: &World, rect: egui::Rect) {
        if let Some(target) = super::resource_drop::Target::hovered(ui, rect, self.materials, true)
            && let Some(resource) = target.receive(ui.ctx(), p, &world.inventory, |item| {
                !lacks_rights(item, world.agent_id, self.required_permissions | self.drop_permissions)
            })
        {
            self.select(
                resource.asset,
                Some(resource.item.id),
                self.previewable(&world.inventory, world.agent_id, resource.item.id),
            );
            self.tree.opened(resource.asset);
            self.reveal_selection = true;
        }
    }

    fn take_swatch_drop(&mut self, ctx: &egui::Context, p: &Palette, inv: &Inventory, agent: Uuid) -> Option<Uuid> {
        self.dropped_slot = None;
        let copy_transfer = self.drop_copy_transfer;
        let required = self.required_permissions | self.drop_permissions;
        let resource = self.drop_target.take()?.receive(ctx, p, inv, |item| {
            (!copy_transfer || copy_and_transfer(inv, item)) && !lacks_rights(item, agent, required)
        })?;
        self.selected = Some(resource.asset);
        self.selected_item = Some(resource.item.id);
        self.dropped_slot = Some(self.drop_slot);
        self.open = false;
        self.stop_pipette(ctx);
        self.cancelled = false;
        self.preview = None;
        Some(resource.asset)
    }

    pub fn open(&mut self, title: &str, current: Uuid) {
        self.open = true;
        self.pipette_id = Some(egui::Id::unique("texture_picker_session").with(Uuid::new_v4()));
        self.pipette_error = false;
        self.pipette_restricted = false;
        self.pipette_lookup = None;
        self.title = title.to_owned();
        self.filter.clear();
        self.selected = (!current.is_nil()).then_some(current);
        self.selected_item = None;
        self.selected_lookup = None;
        self.source = 0;
        self.restore_source = true;
        self.reveal_selection = true;
        self.key_folder = None;
        self.key_view = keys::View::default();
        self.tree.opened(current);
        self.local_open = [true; 2];
        self.materials = false;
        self.default = None;
        self.blank = BLANK_TEXTURE;
        self.allow_none = false;
        self.extra_buttons = false;
        self.allow_local = false;
        self.allow_gobos = false;
        self.required_permissions = 0;
        self.drop_permissions = 0;
        self.owned_target = true;
        self.warn_live_preview = false;
        self.live_preview_warning = None;
        self.live_preview_dont_show = false;
        self.uuid_text = current.to_string();
        self.uuid_from_user = false;
        self.uuid_lookup = None;
        self.uuid_error = false;
        self.footer_height = 0.0;
        self.local_row_height = 0.0;
        self.material_model = None;
        self.material_view.reset_camera();
        self.preview = None;
        self.original = current;
        self.live_value = current;
        self.cancelled = false;
        // (asked of the texture picked before)
        self.cancel_asked = false;
        self.tentative = false;
        self.highlight_confirms = !current.is_nil();
        self.preset = false;
        self.over_photo = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// `open` for a control that lists and takes copy and transfer textures
    /// only: LLTextureCtrl::setImmediateFilterPermMask and
    /// setDnDFilterPermMask with PERM_COPY | PERM_TRANSFER, as
    /// LLPanelLandOptions::postBuild (indra/newview/llfloaterland.cpp) and
    /// LLPanelLandMedia::postBuild (indra/newview/llpanellandmedia.cpp) set
    /// them. The other textures stay listed, greyed out.
    pub(crate) fn open_copy_transfer(&mut self, title: &str, current: Uuid) {
        self.open(title, current);
        self.required_permissions = actions::COPY | actions::TRANSFER;
        self.drop_permissions = actions::COPY | actions::TRANSFER;
    }

    /// The build floater's picker: "Default" (`default`), "Blank",
    /// "Transparent", "None" when `allow_none`.
    pub fn open_with_defaults(&mut self, title: &str, current: Uuid, default: Option<Uuid>, allow_none: bool) {
        self.open(title, current);
        self.default = default;
        self.allow_none = allow_none;
        self.extra_buttons = true;
    }

    /// For a normal map, once open: "Blank" is the flat one, not white
    /// (setBlankImageAssetID(BLANK_OBJECT_NORMAL) of LLPanelFace::postBuild,
    /// FSPanelFace::postBuild and LLMaterialEditor::postBuild).
    pub(crate) fn blank_is_flat_normal(&mut self) {
        self.blank = BLANK_NORMAL;
    }

    /// For the photo mode's light texture, which keeps what was chosen, not
    /// its asset: the gobos of the viewer, the inventory's textures with the
    /// rights `required`, the images of this PC, and "None". No other preset,
    /// no bake and no UUID field: nothing without a gobo, an item or a local
    /// image behind it.
    pub(crate) fn open_items(&mut self, title: &str, current: Uuid, required: u32) {
        self.open(title, current);
        self.allow_none = true;
        self.allow_local = true;
        self.allow_gobos = true;
        self.required_permissions = required;
        self.over_photo = true;
    }

    /// PICK_MATERIAL: the inventory's materials, "Blank" = blank material.
    pub fn open_materials(&mut self, title: &str, current: Uuid) {
        self.open(title, current);
        self.materials = true;
        self.allow_none = true;
        self.extra_buttons = true;
    }

    /// Terrain requires a material in every slot; Blank remains available.
    pub(crate) fn open_terrain_materials(&mut self, title: &str, current: Uuid) {
        self.open_materials(title, current);
        self.allow_none = false;
    }

    /// Demo: open on the Local tab (kept only where local assets are allowed).
    pub(crate) fn show_local_tab(&mut self) {
        self.source = 1;
    }

    pub(crate) fn take_preview(&mut self) -> Option<Uuid> {
        self.preview.take()
    }

    pub(crate) fn forget_local_asset(&mut self, id: Uuid) {
        if self.selected == Some(id) {
            self.selected = None;
            self.selected_item = None;
            self.preview = None;
            self.uuid_text.clear();
        }
    }

    /// LLTextureCtrl TEXTURE_CHANGE / SELECT / CANCEL (lltexturectrl.cpp):
    /// intentional choices apply while the picker stays open; Cancel restores
    /// the value captured on opening. Closing keeps applied choices, and OK
    /// confirms without a duplicate update (including restricted choices).
    /// Callers keep their target until `open` becomes false. Multi-face editors
    /// use `show` / `take_preview` to preserve each face's original separately.
    pub(crate) fn show_live(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        images: &HashMap<Uuid, egui::TextureHandle>,
    ) -> Option<Uuid> {
        if let Some(asset) = self.take_swatch_drop(ctx, p, &world.inventory, world.agent_id) {
            self.live_value = asset;
            return Some(asset);
        }
        let accepted = self.show(ctx, p, world, images);
        let value = accepted.or_else(|| if self.cancelled { Some(self.original) } else { self.take_preview() })?;
        if value == self.live_value {
            return None;
        }
        self.live_value = value;
        Some(value)
    }

    /// Close without a choice, its pipette included: what it changed is gone.
    pub(crate) fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        self.stop_pipette(ctx);
    }

    /// Escape is the picker's own: open, with no eyedropper in hand, which
    /// takes it itself. (So does a question over it, once it shows: the
    /// caller looks for a dialog on top.)
    pub(crate) fn takes_escape(&self, ctx: &egui::Context) -> bool {
        self.open && !pipette::armed(ctx)
    }

    /// What its Cancel button does, at the next `show`.
    pub(crate) fn ask_cancel(&mut self) {
        self.cancel_asked = true;
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled
    }

    /// The open picker shows another current value without reopening, like
    /// LLTextureCtrl::setImageAssetID when the selection changes
    /// (LLFloaterTexturePicker::setImageID, indra/newview/lltexturectrl.cpp).
    pub(crate) fn follow(&mut self, current: Uuid) {
        let selected = (!current.is_nil()).then_some(current);
        if self.selected == selected {
            return;
        }
        self.select(current, None, false);
        self.selected = selected;
        self.selected_lookup = None;
        self.highlight_confirms = selected.is_some();
        self.tree.opened(current);
        self.source = 0;
        self.reveal_selection = true;
    }

    /// LLTextureCtrl::setTentative: `current` stands for targets whose values
    /// differ (the first one's). Set after `open` or `follow`. The inventory
    /// row that highlight selects then clears it, as does any choice made in
    /// the picker (LLFloaterTexturePicker::setImageIDFromItem,
    /// onBtnSetToDefault, onBtnBlank, onBtnNone, onPipetteSelect).
    pub(crate) fn set_tentative(&mut self, tentative: bool) {
        self.tentative = tentative;
    }

    /// OK takes what the picker shows: a valid choice the item's rights allow
    /// here, and not the stand-in of a tentative control
    /// (LLFloaterTexturePicker::draw: `mSelectBtn->setEnabled(mActive &&
    /// mCanApply && valid_dims && !getTentative())`). Never an item the list
    /// greys out (`row_locked`), whatever selected it: Firestorm's
    /// list cannot select it, and Select takes the list's selection.
    fn can_confirm(&self, inv: &Inventory, agent: Uuid) -> bool {
        self.selected.is_some()
            && !self.tentative
            && !self.uuid_error
            && !self.confirm_blocked(inv, agent)
            && !self
                .selected_item
                .is_some_and(|id| row_locked(inv, agent, id, self.required_permissions))
    }

    #[cfg(test)]
    pub(crate) fn shown(&self) -> Option<Uuid> {
        self.selected
    }

    #[cfg(test)]
    pub(crate) fn tentative(&self) -> bool {
        self.tentative
    }

    /// Reuse the library's worker-built GPU preview for this selection only.
    pub(crate) fn prepare_material_preview(&mut self, ctx: &egui::Context, scene: &mut crate::scene::Scene) {
        self.material_previews.poll();
        self.material_model = if self.open && self.materials {
            self.selected
                .filter(|asset| !asset.is_nil())
                .and_then(|asset| self.material_previews.model(asset, scene, &mut self.wanted_images, ctx))
        } else {
            None
        };
    }

    fn select(&mut self, asset: Uuid, item: Option<Uuid>, preview: bool) {
        self.reveal_selection = false;
        self.pipette_error = false;
        self.uuid_text = asset.to_string();
        self.uuid_from_user = false;
        self.uuid_lookup = None;
        self.uuid_error = false;
        self.selected = Some(asset);
        self.selected_item = item;
        self.preview = preview.then_some(asset);
        self.material_model = None;
        self.tentative = false;
        self.preset = false;
        self.key_folder = None;
    }

    /// A row of the list chosen by a click or by the keyboard
    /// (LLFloaterTexturePicker::onSelectionChange with user_action, which
    /// LLFolderView::setSelection gives a click and an arrow key alike:
    /// setImageIDFromItem, then commitIfImmediateSet).
    fn pick_row(&mut self, ctx: &egui::Context, inv: &Inventory, agent: Uuid, local: bool, id: Uuid, asset: Uuid) {
        self.reveal_selection = false;
        self.key_folder = None;
        self.tentative = false;
        self.selected = Some(asset);
        self.selected_item = (!local).then_some(id);
        self.uuid_text = asset.to_string();
        self.uuid_from_user = false;
        self.uuid_lookup = None;
        self.uuid_error = false;
        let previewable = local || Self::previewable_with(self.owned_target, inv, agent, id);
        self.preview = previewable.then_some(asset);
        // FSPanelFace::onTextureSelectionChanged /
        // onPbrSelectionChanged: LivePreviewUnavailable(PBR)
        // when TextureLivePreview is on. The Legacy
        // Viewer also shows it for a no-transfer or
        // no-modify item it then previews
        // (setCanApply(true, true) follows): here only
        // for a no-copy item, which a click never
        // applies (a no-transfer one refused on this
        // object has the footer's owner-only line).
        let no_copy = !local && !can_preview(inv, id);
        self.live_preview_warning =
            (no_copy && self.warn_live_preview).then(|| ctx.input(|i| i.time) + ctx.options(|o| o.input_options.max_double_click_delay));
    }

    fn refresh_uuid_text(&mut self, world: &World) {
        if self.uuid_from_user {
            return;
        }
        let local = self.selected.is_some_and(|asset| world.local_assets.contains_key(&asset));
        let lookup = (world.inventory.generation, self.selected, local);
        if self.uuid_lookup == Some(lookup) {
            return;
        }
        // The shared rule scans the inventory: only repeat it when the choice,
        // permissions or local status changes, never on every rendered frame.
        self.uuid_lookup = Some(lookup);
        let shown = self.selected.filter(|asset| {
            local
                || [BLANK_TEXTURE, TRANSPARENT_TEXTURE, BLANK_MATERIAL].contains(asset)
                || crate::scene::avatar::BAKES.iter().any(|(_, _, magic)| magic == asset)
                || actions::asset_uuid_shown(&world.inventory, *asset)
        });
        self.uuid_text = shown.unwrap_or_default().to_string();
    }

    /// Editing windows identify a BOM channel by its coloured BAKED_* image.
    /// Only scene rendering resolves it to the wearer's current bake.
    fn preview_texture(&self) -> Option<Uuid> {
        self.selected.filter(|asset| !self.materials && !asset.is_nil())
    }

    /// The asset chosen with "OK" (the picker closes). Nil: "None".
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        images: &HashMap<Uuid, egui::TextureHandle>,
    ) -> Option<Uuid> {
        #[cfg(test)]
        ctx.data_mut(|data| data.remove::<(egui::Rect, egui::Rect)>(egui::Id::unique("picker_selected_row")));
        self.preview = None;
        self.cancelled = false;
        if let Some(asset) = self.take_swatch_drop(ctx, p, &world.inventory, world.agent_id) {
            return Some(asset);
        }
        self.pipette_input(ctx, &world.inventory, world.agent_id);
        if std::mem::take(&mut self.cancel_asked) && self.open {
            self.open = false;
            self.cancelled = true;
            self.stop_pipette(ctx);
            self.live_preview_warning = None;
        }
        if !self.open {
            return None;
        }
        let mut chosen = None;
        let mut open = true;
        let screen = ctx.content_rect();
        // The row highlighted for the asset shown: an item of that asset the
        // list does not grey out. LLInventoryPanel::setSelectionByID selects
        // an item only once it passedFilter(), so a greyed-out one is never
        // highlighted, and never confirmed below.
        let (inv, agent, required, materials, shown) = (
            &world.inventory,
            world.agent_id,
            self.required_permissions,
            self.materials,
            self.selected,
        );
        let highlights = |id: Uuid| inventory_asset(inv, id, materials) == shown && !row_locked(inv, agent, id, required);
        let lookup = (inv.generation, shown, required);
        if self.selected_lookup != Some(lookup) {
            self.selected_lookup = Some(lookup);
            if !self.preset && !self.selected_item.is_some_and(highlights) {
                self.selected_item = shown.and_then(|_| inv.items.values().map(|it| it.id).filter(|&id| highlights(id)).min());
            }
        }
        if self.highlight_confirms && self.selected_item.is_some_and(highlights) {
            // LLFloaterTexturePicker::postBuild selects the current asset with
            // TAKE_FOCUS_NO before the select callback is installed.
            // LLFolderView::update then signals that selection
            // (mSelectSignal, user_action false). onSelectionChange calls
            // setImageIDFromItem, which setTentative(false), and skips
            // commitIfImmediateSet, so the highlighted item is not previewed.
            self.tentative = false;
            self.highlight_confirms = false;
        }
        // Keep an explicit source choice between controls. Without a preference,
        // reveal the current asset as LLFloaterTexturePicker::setImageID does;
        // inventory scrolling still reveals the selected item (#2362).
        // (with a tab more, the light's picker remembers its own)
        let source_key = egui::Id::unique(if self.allow_gobos {
            "photo_light_texture_source"
        } else {
            "texture_picker_source"
        });
        let remembered_source = ctx.data_mut(|data| data.get_persisted::<usize>(source_key));
        if std::mem::take(&mut self.restore_source)
            && let Some(source) = remembered_source
        {
            self.source = match source {
                1 if !self.allow_local => 0,
                GOBOS if self.allow_gobos => GOBOS,
                other => other.min(2),
            };
        }
        if remembered_source.is_none() && self.reveal_selection && self.source == 0 {
            if self.allow_gobos && self.selected.is_none_or(|asset| gobos::find(&asset).is_some()) {
                self.source = GOBOS;
            } else if self.allow_local && self.selected.is_some_and(|asset| world.local_assets.contains_key(&asset)) {
                self.source = 1;
            } else if self
                .selected_item
                .is_some_and(|id| super::texture_library::catalogue::contains(&world.inventory, id))
            {
                self.source = 2;
            }
        }
        let size = Vec2::new(320.0, 720.0);
        // Adopt the portrait default once for layouts saved by the wider picker.
        // Later manual resizing remains part of the user's persisted layout.
        // Over the viewfinder it starts at the left: the subject is in the
        // middle, the light panel on the right.
        let (window, corner) = if self.over_photo {
            ("photo_light_texture", egui::pos2(24.0, screen.center().y - size.y * 0.5))
        } else {
            ("texture_picker", screen.center() - size * 0.5)
        };
        let layout_id = egui::Id::unique(window).with("portrait_default");
        let adopt_default = ctx.data_mut(|data| {
            let adopted = data.get_persisted::<bool>(layout_id).unwrap_or(false);
            data.insert_persisted(layout_id, true);
            !adopted
        });
        if adopt_default {
            widgets::size_floater(ctx, window, size);
        }
        let mut floater = Floater::new(window, self.title.clone(), corner, size);
        floater.min_size = Vec2::new(320.0, 480.0);
        if self.over_photo {
            floater.order = egui::Order::Foreground;
        }
        let preview_texture = self.preview_texture();
        floater.show(ctx, p, &mut open, |ui| {
            let radius = ui.visuals().window_corner_radius;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    let side = 132.0;
                    if self.materials
                        && let Some(model) = self.material_model.clone()
                    {
                        self.material_view.background = super::texture_library::previews::view(p).background;
                        let response = aurora_render::preview::paint(
                            ui,
                            ui.scope_id().with("selected_material_preview"),
                            model,
                            &mut self.material_view,
                            Vec2::splat(side),
                        );
                        // the middle-drag pans the 3D view: not the auto-scroll of
                        // Preferences › Accessibility › Scrolling in the list around it
                        crate::ui::scroll_area::claim_middle(ui, &response);
                        #[cfg(test)]
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(egui::Id::unique("picker_material_scene"), response.rect));
                        if self.selected.is_some_and(|id| world.local_assets.contains_key(&id)) {
                            widgets::local_texture::paint(ui, p, response.rect);
                        }
                        if self.tentative {
                            tentative_label(ui, p, response.rect);
                        }
                        self.preview_drop(ui, p, world, response.rect);
                        return;
                    }
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
                    ui.painter().rect_filled(rect, radius, p.field);
                    // The image's size, under it. Its line is there while
                    // the image loads too ("…", a value on its way as
                    // elsewhere), and with nothing chosen (empty): what is
                    // below the preview must not move up, then back down,
                    // each time another texture is chosen. A material has
                    // no size and no line, its sphere ready (above) or not.
                    if !self.materials {
                        let gobo = preview_texture.is_some_and(|a| gobos::find(&a).is_some());
                        let pixels = match preview_texture.map(|a| images.get(&a).map(|t| t.size())) {
                            // (its thumbnail's, which says nothing)
                            _ if gobo => " ".to_owned(),
                            Some(Some(size)) => format!("{} × {}", size[0], size[1]),
                            Some(None) => "…".to_owned(),
                            None => " ".to_owned(),
                        };
                        ui.label(RichText::new(pixels).size(11.0).color(p.muted));
                    }
                    if let Some(a) = preview_texture {
                        self.wanted_images.insert(a);
                        if let Some(t) = images.get(&a) {
                            ui.painter().image(
                                t.id(),
                                rect,
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                                widgets::PICTURE_TINT,
                            );
                        } else if a == BLANK_TEXTURE {
                            // IMG_WHITE has known content while its metadata streams.
                            // theme-guard: content — the blank texture is white
                            ui.painter().rect_filled(rect, radius, egui::Color32::WHITE);
                        } else if a == TRANSPARENT_TEXTURE {
                            let cell = 12.0;
                            for y in 0..(side / cell).ceil() as usize {
                                for x in 0..(side / cell).ceil() as usize {
                                    let tile = egui::Rect::from_min_size(
                                        rect.min + egui::vec2(x as f32 * cell, y as f32 * cell),
                                        Vec2::splat(cell),
                                    )
                                    .intersect(rect);
                                    ui.painter()
                                        .rect_filled(tile, 0.0, if (x + y) % 2 == 0 { p.field } else { p.raised });
                                }
                            }
                        } else {
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                aurora_i18n::tr!("common-loading-2"),
                                egui::FontId::proportional(11.5),
                                p.muted,
                            );
                        }
                    }

                    if self.tentative {
                        tentative_label(ui, p, rect);
                    } else if self.materials || (self.selected.is_some() && preview_texture.is_none()) {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if self.selected.is_some_and(|asset| !asset.is_nil()) {
                                aurora_i18n::tr!("common-loading-2")
                            } else {
                                aurora_i18n::tr!("common-none-2")
                            },
                            egui::FontId::proportional(11.5),
                            p.muted,
                        );
                    }
                    if self.selected.is_some_and(|id| world.local_assets.contains_key(&id)) {
                        widgets::local_texture::paint(ui, p, rect);
                    }
                    self.preview_drop(ui, p, world, rect);
                });
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-texture-picker-preview"))
                            .size(12.0)
                            .color(p.muted),
                    );
                    let name = self
                        .selected_item
                        .and_then(|id| world.inventory.items.get(&id))
                        .map(|it| it.name.as_str())
                        .or_else(|| {
                            self.selected
                                .and_then(|id| world.local_assets.get(&id))
                                .map(|(name, _)| name.as_str())
                        })
                        .or_else(|| self.selected.and_then(|id| gobos::find(&id)).map(Gobo::name))
                        .or_else(|| {
                            bom_choices()
                                .into_iter()
                                .find(|(_, asset)| Some(*asset) == self.selected)
                                .map(|(name, _)| name)
                        });
                    if let Some(name) = name {
                        ui.add(widgets::elided_label(
                            ui,
                            RichText::new(name).size(12.0).color(p.ink),
                            ui.available_width(),
                        ));
                    }
                    self.pipette_button(ui, p);
                });
            });
            ui.add_space(8.0);
            let before_source = self.source;
            let tabs = [
                (aurora_i18n::tr!("picker-inventory-tab"), true),
                (aurora_i18n::tr!("picker-local-tab"), self.allow_local),
                (aurora_i18n::tr!("picker-aurora-tab"), true),
            ];
            if self.allow_gobos {
                // the gobos first: they are at hand, with nothing to look for
                let all = [&[(aurora_i18n::tr!("picker-gobos-tab"), true)][..], &tabs].concat();
                let mut at = if self.source == GOBOS { 0 } else { self.source + 1 };
                widgets::wrapping_tabs(ui, p, &mut at, &all);
                self.source = at.checked_sub(1).unwrap_or(GOBOS);
            } else {
                widgets::tabs(ui, p, &mut self.source, &tabs);
            }
            if self.source != before_source {
                ctx.data_mut(|data| data.insert_persisted(source_key, self.source));
                self.key_folder = None;
            }
            if self.source == 1 && !self.allow_local {
                self.source = 0;
            }
            if self.source != 0 {
                self.stop_pipette(ctx);
            }
            let sort_key = egui::Id::unique("texture_picker_local_newest");
            let mut newest = ctx.data_mut(|data| data.get_persisted::<bool>(sort_key).unwrap_or(true));
            if self.source == 1 {
                let before = newest;
                ui.horizontal(|ui| {
                    widgets::radio_value(ui, p, &mut newest, true, aurora_i18n::tr!("picker-local-newest"));
                    widgets::radio_value(ui, p, &mut newest, false, aurora_i18n::tr!("picker-local-name"));
                });
                if newest != before {
                    ctx.data_mut(|data| data.insert_persisted(sort_key, newest));
                }
            }
            let inv = &world.inventory;
            if self.library_lookup.map(|(generation, root, _)| (generation, root)) != Some((inv.generation, inv.root)) {
                self.library_lookup = Some((inv.generation, inv.root, super::texture_library::catalogue::root(inv)));
            }
            let library = self.library_lookup.and_then(|(_, _, root)| root);
            let root = if self.source == 2 {
                library.unwrap_or(Uuid::nil())
            } else {
                world.inventory.root
            };
            // the tabs that list a tree of the inventory
            let tree_tab = matches!(self.source, 0 | 2);
            let hint = if self.source == GOBOS {
                aurora_i18n::tr!("picker-gobos-filter")
            } else if self.materials {
                aurora_i18n::tr!("ui-texture-picker-filter-materials")
            } else {
                aurora_i18n::tr!("common-filter-textures")
            };
            let was_filtering = !self.filter.trim().is_empty();
            let width = ui.available_width();
            let search = ui
                .horizontal(|ui| widgets::clearable_search_box(ui, p, &mut self.filter, hint, width))
                .inner;
            let cleared = search.changed() && was_filtering && self.filter.trim().is_empty();
            #[cfg(test)]
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique("picker_search_field"), (search.id, search.rect)));
            if cleared {
                // LLFloaterTexturePicker::onFilterEdit restores browsing and
                // opens the selected item's ancestors before scrolling to it.
                self.reveal_selection = true;
                if self.source == 1 {
                    self.local_open[0] = true;
                }
            }
            self.tree.prepare_root(
                &mut world.inventory,
                world.agent_id,
                self.materials,
                &self.filter,
                root,
                super::inventory::view::picker_sort(ctx),
            );
            if cleared
                && tree_tab
                && let Some(item) = self.selected_item
            {
                self.tree.state.reveal(&world.inventory, item, 0);
                self.tree.state.prepare(&self.tree.view, root, 0, true);
            }
            ui.add_space(6.0);
            let font_scale = super::fonts::scale(ui.ctx());
            let footer = if self.footer_height > 0.0 && self.footer_font_scale == font_scale {
                self.footer_height
            } else {
                // Keep the first frame within its saved height before the
                // scaled controls' actual footer has been measured, including
                // reopening or a live text-size change.
                let base = if self.extra_buttons {
                    if self.materials { 200.0 } else { 240.0 }
                } else if self.allow_none {
                    122.0
                } else {
                    90.0
                };
                base * font_scale.max(1.0)
            };
            let local_tab = self.allow_local && self.source == 1;
            // The Local tab's buttons sit under its list, outside the footer
            // shared by every tab.
            let local_row = if !local_tab {
                0.0
            } else if self.local_row_height > 0.0 && self.footer_font_scale == font_scale {
                self.local_row_height
            } else {
                32.0 * font_scale.max(1.0)
            };
            let (body, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), (ui.available_height() - footer - local_row).max(48.0)),
                egui::Sense::hover(),
            );
            let mut list = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("texture_list", self.source))
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            list.spacing_mut().item_spacing.y = 0.0;
            let owned_target = self.owned_target;
            let filter = self.filter.trim().to_lowercase();
            let mut locals: Vec<_> = world
                .local_assets
                .iter()
                .filter(|(_, (name, material))| {
                    self.allow_local && *material == self.materials && (filter.is_empty() || name.to_lowercase().contains(&filter))
                })
                .collect();
            locals.sort_by(|a, b| {
                let order = if newest {
                    world.local_asset_order.get(b.0).cmp(&world.local_asset_order.get(a.0))
                } else {
                    std::cmp::Ordering::Equal
                };
                order
                    .then_with(|| super::inventory::view::picker_name_cmp(&a.1.0, &b.1.0))
                    .then_with(|| a.0.cmp(b.0))
            });
            let tab = usize::from(!self.filter.trim().is_empty());
            let local_count = if self.allow_local && self.source == 1 {
                1 + if self.local_open[tab] { locals.len() } else { 0 }
            } else {
                0
            };
            // The keyboard in the list (`keys`): Down or Enter in the filter
            // field hands it over, as LLFloaterTexturePicker::handleKeyHere
            // does (`mInventoryPanel->setFocus`).
            // (the gobos are tiles, not rows: no key walks them)
            let from_filter = self.source != GOBOS
                && ((search.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)))
                    || (search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))));
            let list_keys = self.source != GOBOS && keys::list_focus(ui, body);
            let mut pressed = if list_keys { keys::presses(ui) } else { Vec::new() };
            let mut key_scroll = None;
            if from_filter || !pressed.is_empty() {
                let (materials, required, agent) = (self.materials, self.required_permissions, world.agent_id);
                let header = (local_count > 0).then_some(keys::Row {
                    local: true,
                    id: Uuid::nil(),
                    depth: 0,
                    folder: true,
                    open: self.local_open[tab],
                    branches: true,
                });
                let files = locals.iter().take(local_count.saturating_sub(1)).map(|(id, _)| keys::Row {
                    local: true,
                    id: **id,
                    depth: 1,
                    folder: false,
                    open: false,
                    branches: false,
                });
                let listed = self.tree.state.rows.iter().filter(|_| tree_tab).map(|row| keys::Row {
                    local: false,
                    id: row.id,
                    depth: row.depth,
                    folder: row.folder,
                    open: row.open,
                    branches: row.branches,
                });
                let key_rows: Vec<keys::Row> = header.into_iter().chain(files).chain(listed).collect();
                let inv = &world.inventory;
                let asset_of = |row: &keys::Row| {
                    if row.local {
                        Some(row.id)
                    } else {
                        inventory_asset(inv, row.id, materials)
                    }
                };
                // the rows a click takes: a folder, or an item the list
                // does not grey out
                let usable = |index: usize| {
                    let row = &key_rows[index];
                    row.folder || asset_of(row).is_some() && (row.local || !row_locked(inv, agent, row.id, required))
                };
                let place = |picker: &Self| {
                    let folder = picker
                        .key_folder
                        .and_then(|(local, id)| key_rows.iter().position(|row| row.folder && row.local == local && row.id == id));
                    folder.or_else(|| {
                        key_rows.iter().position(|row| {
                            !row.folder
                                && if row.local {
                                    picker.selected == Some(row.id)
                                } else {
                                    picker.selected_item == Some(row.id)
                                }
                        })
                    })
                };
                if from_filter {
                    keys::take(ctx);
                    match place(self) {
                        // with no row yet the first one takes the keyboard,
                        // as the reference viewers select the root folder
                        None => pressed.insert(0, keys::Key::Down),
                        Some(index) => key_scroll = self.key_view.show_row(index),
                    }
                }
                for key in pressed {
                    if matches!(key, keys::Key::Home | keys::Key::End | keys::Key::PageUp | keys::Key::PageDown) {
                        if let Some(offset) = self.key_view.scroll(key) {
                            self.key_view.offset = offset;
                            key_scroll = Some(offset);
                        }
                        continue;
                    }
                    match keys::step(&key_rows, place(self), key, usable) {
                        Some(keys::Move::To(index)) => {
                            let row = key_rows[index];
                            if row.folder {
                                self.key_folder = Some((row.local, row.id));
                            } else if let Some(asset) = asset_of(&row) {
                                self.pick_row(ctx, inv, agent, row.local, row.id, asset);
                            }
                            if let Some(offset) = self.key_view.show_row(index) {
                                self.key_view.offset = offset;
                                key_scroll = Some(offset);
                            }
                        }
                        Some(keys::Move::Fold(index)) => {
                            let row = key_rows[index];
                            self.key_folder = Some((row.local, row.id));
                            if row.local {
                                self.local_open[tab] = !row.open;
                            } else {
                                self.tree.state.toggle(row.id, tab);
                            }
                            // the rows change at the next frame: the keys
                            // left of this one would step through the old
                            break;
                        }
                        Some(keys::Move::Filter) => {
                            search.request_focus();
                            break;
                        }
                        None => {}
                    }
                }
                ctx.request_repaint();
            }
            let list_keys = list_keys || from_filter;
            let rows = &self.tree.state.rows;
            let row_count = local_count + if tree_tab { rows.len() } else { 0 };
            let mut toggle = None;
            let mut toggle_local = false;
            let radius = ui.visuals().window_corner_radius;
            // The inventory's menu on the Inventory and Aurora Library rows
            // (`inventory::picker_menu`); the Local list has none.
            // (the session id is unique to this opening, whichever caller's)
            let session = self.pipette_id.map_or(0, |id| id.value());
            let mut menu = tree_tab.then(|| super::inventory::picker_menu::Rows::begin(ctx, session));
            let mut menu_open = false;
            let demo_rows = demo_menu_input() || demo_keys_input();
            let mut scroll = crate::ui::scroll_area::ScrollArea::vertical();
            if self.reveal_selection {
                let row = if self.source == 1 {
                    locals.iter().position(|(id, _)| Some(**id) == self.selected).map(|index| index + 1)
                } else {
                    rows.iter().position(|row| Some(row.id) == self.selected_item)
                };
                if let Some(index) = row {
                    scroll = scroll.vertical_scroll_offset((index as f32 * 22.0 - (body.height() - 22.0) * 0.5).max(0.0));
                    self.reveal_selection = false;
                }
            }
            if let Some(offset) = key_scroll {
                scroll = scroll.vertical_scroll_offset(offset);
            }
            let key_folder = self.key_folder;
            let mut picked = None;
            let mut gobo = None;
            let mut confirmed = false;
            // where the rows start on screen, scrolled: the list's offset
            let mut rows_top = None;
            if self.source == GOBOS {
                let selected = self.selected.and_then(|id| gobos::find(&id));
                let wanted = &mut self.wanted_images;
                gobo = gobo_tiles::show(&mut list, p, images, wanted, &filter, selected, body.height());
            } else {
                scroll
                    .auto_shrink([false, false])
                    .max_height(body.height())
                    .show_rows(&mut list, keys::ROW, row_count, |ui, range| {
                        rows_top = Some(ui.max_rect().top() - range.start as f32 * keys::ROW);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for index in range {
                            let inv = &world.inventory;
                            let agent = world.agent_id;
                            let local = index < local_count;
                            let (id, depth, folder, row_open, name, asset) = if local {
                                if index == 0 {
                                    (
                                        Uuid::nil(),
                                        0,
                                        true,
                                        self.local_open[tab],
                                        aurora_i18n::tr!("ui-texture-picker-local-files").to_owned(),
                                        None,
                                    )
                                } else {
                                    let (id, (name, _)) = locals[index - 1];
                                    (*id, 1, false, false, name.clone(), Some(*id))
                                }
                            } else {
                                let row = &rows[index - local_count];
                                let name = if row.id == inv.root {
                                    aurora_i18n::tr!("common-my-inventory").to_owned()
                                } else if row.id == inv.lib_root {
                                    aurora_i18n::tr!("common-library").to_owned()
                                } else {
                                    actions::name(inv, row.id)
                                };
                                (
                                    row.id,
                                    row.depth,
                                    row.folder,
                                    row.open,
                                    name,
                                    (!row.folder).then(|| inventory_asset(inv, row.id, self.materials)).flatten(),
                                )
                            };
                            let selected = !folder
                                && if local {
                                    self.selected == asset
                                } else {
                                    self.selected_item == Some(id)
                                };
                            let locked = !local && !folder && row_locked(inv, agent, id, self.required_permissions);
                            let enabled = folder || asset.is_some() && !locked;
                            // Keyed on the row's item, not its place: its menu
                            // stays open while the list scrolls or changes.
                            let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 22.0));
                            let response = ui.interact(
                                rect,
                                ui.scope_id().with(("picker_row", local, id)),
                                if enabled { egui::Sense::click() } else { egui::Sense::hover() },
                            );
                            #[cfg(test)]
                            if selected {
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(egui::Id::unique("picker_selected_row"), (rect, ui.clip_rect())));
                            }
                            if demo_rows && enabled && !local && !folder {
                                demo_row(ui.ctx(), rect, selected);
                            }
                            if local && !folder && wearable_demo_input() {
                                ui.ctx()
                                    .data_mut(|data| data.insert_temp(egui::Id::unique(("wearable_picker_row", id)), rect));
                            }
                            if selected || response.hovered() {
                                ui.painter().rect_filled(rect, radius, if selected { p.violet } else { p.raised });
                            }
                            // the keyboard's place on a folder row, as the
                            // inventory draws its own (`aurora::rows::focus_ring`)
                            if folder && list_keys && key_folder == Some((local, id)) {
                                ui.painter().rect_stroke(
                                    rect.shrink(0.5),
                                    radius,
                                    egui::Stroke::new(1.0, p.violet),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let mut x = rect.left() + 4.0 + depth.min(16) as f32 * 12.0;
                            if folder {
                                let c = egui::pos2(x + 5.0, rect.center().y);
                                let points = if row_open {
                                    vec![c + egui::vec2(-3.5, -2.0), c + egui::vec2(3.5, -2.0), c + egui::vec2(0.0, 2.5)]
                                } else {
                                    vec![c + egui::vec2(-2.0, -3.5), c + egui::vec2(2.5, 0.0), c + egui::vec2(-2.0, 3.5)]
                                };
                                ui.painter().add(egui::Shape::convex_polygon(points, p.muted, egui::Stroke::NONE));
                            }
                            x += 12.0;
                            // a system folder (the Trash, My Suitcase) keeps its
                            // inventory icon
                            let icon = if folder {
                                let kind = if local {
                                    -1
                                } else {
                                    inv.folders.get(&id).map_or(-1, |f| f.info.type_default)
                                };
                                super::inventory::tree::folder_icon(kind, row_open)
                            } else if self.materials {
                                "droplet-filled"
                            } else {
                                "photo-filled"
                            };
                            if let Some(icon) = super::icons::global(icon) {
                                ui.painter().image(
                                    icon.id(),
                                    egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), Vec2::splat(14.0)),
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                                    match (selected, enabled) {
                                        (true, _) => p.on_accent,
                                        (false, true) => p.violet_light,
                                        (false, false) => p.muted_dim,
                                    },
                                );
                            }
                            x += 20.0;
                            // the menu's Rename edits the name in its row, as
                            // in the inventory
                            let label = egui::Rect::from_min_max(
                                egui::pos2(x - 3.0, rect.top() + 1.0),
                                egui::pos2(rect.right() - 4.0, rect.bottom() - 1.0),
                            );
                            let renaming = !local && menu.as_mut().is_some_and(|menu| menu.row(ui, p, &world.inventory, id, label));
                            let cut = !renaming
                                && widgets::paint_elided(
                                    ui,
                                    &name,
                                    egui::pos2(x, rect.center().y),
                                    rect.right() - x - 4.0,
                                    egui::FontId::proportional(12.0),
                                    match (selected, enabled) {
                                        (true, _) => p.on_accent,
                                        (false, true) => p.ink,
                                        (false, false) => p.muted_dim,
                                    },
                                );
                            let response = if cut { response.on_hover_text(&name) } else { response };
                            let response = if locked {
                                response.on_hover_text(locked_text(required))
                            } else {
                                response
                            };
                            // LLFolderViewItem::handleRightMouseDown: a right-click
                            // on a row not selected selects it first, with the
                            // keyboard focus (LLFolderView::setSelection), so
                            // onSelectionChange takes it as the user's choice
                            // (user_action: setImageIDFromItem, then
                            // commitIfImmediateSet) exactly as a click does; a
                            // selected row stays as it is. A folder's menu leaves
                            // the picker's choice alone (Aurora's picker selects
                            // no folder), and the Local list has no menu
                            // (l_name_list, MENU_NONE: LLScrollListCtrl::
                            // handleRightMouseDown neither selects nor opens).
                            let right_pick = response.secondary_clicked() && !local && !folder && !selected;
                            if response.clicked() || right_pick {
                                // LLFolderView::setSelection: the clicked row
                                // takes the keyboard, a folder's included
                                // (`keys`).
                                keys::take(ui.ctx());
                                if folder {
                                    self.key_folder = Some((local, id));
                                    if local {
                                        toggle_local = true;
                                    } else {
                                        toggle = Some(id);
                                    }
                                } else if let Some(asset) = asset {
                                    picked = Some((local, id, asset));
                                }
                            }
                            confirmed |= !folder && response.double_clicked();
                            if !local && let Some(menu) = menu.as_mut() {
                                menu_open |= menu.menu(&response, p, world, id);
                            }
                        }
                    });
            }
            if let Some((gobo, twice)) = gobo {
                // (no item of the inventory stands for it)
                self.select(gobo.asset(), None, true);
                self.preset = true;
                confirmed |= twice;
            }
            self.key_view = keys::View {
                offset: rows_top.map_or(0.0, |top| (body.top() - top).max(0.0)),
                height: body.height(),
                content: row_count as f32 * keys::ROW,
            };
            if let Some((local, id, asset)) = picked {
                self.pick_row(ctx, &world.inventory, world.agent_id, local, id, asset);
            }
            if confirmed
                && !self.tentative
                && !Self::confirm_blocked_with(owned_target, self.selected_item, &world.inventory, world.agent_id)
            {
                chosen = self.selected;
            }
            self.row_menu_open = menu_open;
            let menu_message = menu.as_ref().map(|menu| menu.message().to_owned()).filter(|text| !text.is_empty());
            if let Some(menu) = menu {
                menu.finish(ctx, &world.inventory);
            }
            if let Some(id) = toggle {
                self.tree.state.toggle(id, tab);
            }
            if toggle_local {
                self.local_open[tab] = !self.local_open[tab];
            }
            let local_top = ui.cursor().top();
            if local_tab {
                // LLFloaterTexturePicker's local mode: Add, Remove, Upload.
                // (no Upload over the photo mode, which hides the importer it
                // opens)
                let upload = !self.over_photo;
                ui.add_space(6.0);
                let chosen_local = self.selected.filter(|asset| world.local_assets.contains_key(asset));
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let buttons = if upload { 3.0 } else { 2.0 };
                    let size = Vec2::new((ui.available_width() - (buttons - 1.0) * gap) / buttons, 26.0);
                    let flat = widgets::ActionKind::Flat;
                    if widgets::action_button(ui, p, "plus", aurora_i18n::tr!("common-add"), flat, size)
                        .on_hover_text(aurora_i18n::tr!("ui-texture-picker-local-add-tip"))
                        .clicked()
                    {
                        world
                            .local_asset_requests
                            .push(LocalAssetRequest::Add { materials: self.materials });
                    }
                    let enabled = chosen_local.is_some();
                    if widgets::action_button_if(ui, p, "trash-filled", aurora_i18n::tr!("common-remove"), flat, size, enabled).clicked()
                        && let Some(id) = chosen_local
                    {
                        world.local_asset_requests.push(LocalAssetRequest::Remove(id));
                        self.selected = None;
                        self.uuid_text.clear();
                    }
                    if upload
                        && widgets::action_button_if(ui, p, "file-upload-filled", aurora_i18n::tr!("import-upload"), flat, size, enabled)
                            .on_hover_text(aurora_i18n::tr!("ui-texture-picker-local-upload-tip"))
                            .clicked()
                        && let Some(id) = chosen_local
                    {
                        world.local_asset_requests.push(LocalAssetRequest::Upload(id));
                    }
                });
            }
            let local_bottom = ui.cursor().top();

            ui.add_space(6.0);
            if self.extra_buttons {
                let presets = [
                    (aurora_i18n::tr!("common-default"), self.default),
                    (
                        aurora_i18n::tr!("common-blank"),
                        Some(if self.materials { BLANK_MATERIAL } else { self.blank }),
                    ),
                    (
                        aurora_i18n::tr!("common-transparent"),
                        (!self.materials).then_some(TRANSPARENT_TEXTURE),
                    ),
                    (aurora_i18n::tr!("common-none-2"), self.allow_none.then_some(Uuid::nil())),
                ];
                for row in presets.chunks(2) {
                    ui.horizontal(|ui| {
                        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                        for &(label, asset) in row {
                            if ui
                                .add_enabled_ui(asset.is_some(), |ui| {
                                    widgets::flat_button_sized(ui, p, label, Vec2::new(width, 26.0))
                                })
                                .inner
                                .clicked()
                                && let Some(asset) = asset
                            {
                                self.select(asset, None, true);
                                self.preset = true;
                            }
                        }
                    });
                }
                if !self.materials {
                    let choices = bom_choices();
                    let current = choices.iter().find(|(_, asset)| Some(*asset) == self.selected);
                    let label = current.map_or(aurora_i18n::tr!("picker-bom"), |(name, _)| *name);
                    egui::ComboBox::from_id_salt("picker_bom")
                        .width(ui.available_width())
                        .selected_text(RichText::new(label).size(12.0))
                        .show_choices(ui, |ui| {
                            for (name, asset) in choices {
                                if widgets::choice_label(ui, self.selected == Some(asset), RichText::new(name).size(12.0)).clicked() {
                                    self.select(asset, None, true);
                                }
                            }
                        });
                }
                ui.add_space(5.0);
                self.refresh_uuid_text(world);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-texture-picker-uuid")).size(11.0).color(p.muted));
                    let response = ui.add_sized(
                        [ui.available_width(), 24.0],
                        egui::TextEdit::singleline(&mut self.uuid_text)
                            .font(egui::FontId::monospace(10.0))
                            .align(egui::Align2::LEFT_CENTER),
                    );
                    if response.changed() {
                        match Uuid::parse_str(self.uuid_text.trim()) {
                            Ok(asset) if !asset.is_nil() || self.allow_none => self.select(asset, None, true),
                            _ => self.uuid_error = true,
                        }
                        // Preserve only text the user supplied, including partial input.
                        self.uuid_from_user = true;
                    }
                });
            } else if self.allow_none {
                let size = Vec2::new(ui.available_width(), 26.0);
                if widgets::flat_button_sized(ui, p, aurora_i18n::tr!("common-none-2"), size).clicked() {
                    self.select(Uuid::nil(), None, true);
                    self.preset = true;
                }
            }
            let message = if self.pipette_error {
                // the greyed-out rows' own reason
                if self.pipette_restricted {
                    locked_text(self.required_permissions)
                } else if self.materials {
                    aurora_i18n::tr!("picker-pipette-no-material")
                } else {
                    aurora_i18n::tr!("picker-pipette-no-texture")
                }
            } else if self.uuid_error {
                aurora_i18n::tr!("ui-texture-picker-invalid-uuid")
            } else if let Some(text) = menu_message.as_deref() {
                // what the inventory's menu answered, in the inventory's
                // colour for it
                text
            } else if self.confirm_blocked(&world.inventory, world.agent_id) {
                aurora_i18n::tr!("ui-texture-picker-owner-only")
            } else if self
                .selected_item
                .is_some_and(|id| !self.previewable(&world.inventory, world.agent_id, id))
            {
                aurora_i18n::tr!("ui-texture-picker-confirm-no-copy")
            } else if self.source == 2 && library.is_none() {
                aurora_i18n::tr!("picker-empty-library")
            } else if self.source != GOBOS && self.tree.loading {
                aurora_i18n::tr!("common-loading-2")
            } else {
                ""
            };
            let (status, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), egui::Sense::hover());
            widgets::paint_elided(
                ui,
                message,
                status.left_center(),
                status.width(),
                egui::FontId::proportional(11.0),
                if self.uuid_error || self.pipette_error {
                    p.danger
                } else if menu_message.is_some() {
                    p.warn
                } else {
                    p.muted
                },
            );
            ui.interact(status, ui.scope_id().with("picker_status"), egui::Sense::hover())
                .on_hover_text(message);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 26.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .add_enabled_ui(self.can_confirm(&world.inventory, world.agent_id), |ui| {
                            widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-ok"), Vec2::new(72.0, 26.0))
                        })
                        .inner
                        .clicked()
                    {
                        chosen = self.selected;
                    }
                    let cancel = widgets::flat_button_sized(ui, p, aurora_i18n::tr!("common-cancel"), Vec2::new(84.0, 26.0));
                    if wearable_demo_input() {
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(egui::Id::unique("wearable_picker_cancel"), cancel.rect));
                    }
                    if cancel.clicked() {
                        self.open = false;
                        self.cancelled = true;
                    }
                },
            );
            if local_tab {
                self.local_row_height = (local_bottom - local_top).max(1.0);
            }
            self.footer_height = (ui.cursor().top() - body.bottom() - (local_bottom - local_top)).max(1.0);
            self.footer_font_scale = font_scale;
        });
        if !open || chosen.is_some() {
            self.open = false;
        }
        if !self.open {
            self.stop_pipette(ctx);
            self.live_preview_warning = None;
        }
        self.live_preview_alert(ctx, p);
        chosen
    }

    /// LivePreviewUnavailable / LivePreviewUnavailablePBR (notifications.xml,
    /// "okignore"): the chosen item is no-copy, only OK applies it.
    fn live_preview_alert(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(at) = self.live_preview_warning else {
            return;
        };
        let now = ctx.input(|i| i.time);
        if now < at {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
            return;
        }
        // A right-click's choice warns too (FSPanelFace's callback follows
        // every selection), but once its inventory menu is closed: the
        // Legacy Viewer's alert is not modal and leaves the menu usable,
        // this dialog would take its clicks.
        if self.row_menu_open {
            return;
        }
        let mut done = false;
        let modal = widgets::Modal::new(egui::Id::unique("texture_picker_live_preview")).show(ctx, |ui| {
            ui.set_width(380.0);
            let text = if self.materials {
                aurora_i18n::tr!("ui-texture-picker-live-preview-material")
            } else {
                aurora_i18n::tr!("ui-texture-picker-live-preview-texture")
            };
            ui.add(
                egui::Label::new(RichText::new(text).size(13.0).color(p.ink))
                    .wrap()
                    .selectable(true),
            );
            ui.add_space(8.0);
            widgets::checkbox(
                ui,
                p,
                &mut self.live_preview_dont_show,
                aurora_i18n::tr!("ui-context-do-not-show-again"),
            );
            ui.add_space(8.0);
            let size = Vec2::new(0.0, 26.0);
            done = widgets::action_button(ui, p, "check", aurora_i18n::tr!("common-ok"), widgets::ActionKind::Primary, size).clicked();
        });
        if done || modal.should_close() {
            self.live_preview_warning = None;
            self.stop_warning_live_preview |= std::mem::take(&mut self.live_preview_dont_show);
        }
    }
}

/// `AURORA_DEMO_BUILD=faces-picker…,<part>` (docs/TESTING.md).
fn demo_part(part: &str) -> bool {
    std::env::var("AURORA_DEMO").as_deref() == Ok("1")
        && std::env::var("AURORA_DEMO_BUILD")
            .is_ok_and(|script| script.starts_with("faces-picker") && script.split(',').any(|listed| listed.trim() == part))
}

/// `AURORA_DEMO_BUILD=faces-picker…,menu` (docs/TESTING.md): the build
/// picker's row the demo right-clicks. Its capture keeps the window's
/// focus, without which the inventory's menus close.
pub(crate) fn demo_menu_input() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| demo_part("menu"))
}

/// `AURORA_DEMO_BUILD=faces-picker…,keys` (docs/TESTING.md): the demo
/// clicks the build picker's row, then presses Up twice and Left
/// (`keys`). Its capture keeps the window's focus, which egui's keyboard
/// focus needs.
pub(crate) fn demo_keys_input() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| demo_part("keys"))
}

/// The row the demo clicks: the selected one, else the first item
/// shown; `frames` counts the passes that drew the list.
#[derive(Clone, Copy)]
struct DemoRow {
    rect: egui::Rect,
    selected: bool,
    frame: u64,
    frames: u32,
}

fn demo_row(ctx: &egui::Context, rect: egui::Rect, selected: bool) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let id = egui::Id::unique("texture_picker_demo_row");
    ctx.data_mut(|data| {
        let mut row = data.get_temp::<DemoRow>(id).unwrap_or(DemoRow {
            rect,
            selected,
            frame,
            frames: 0,
        });
        if row.frame != frame {
            row = DemoRow {
                rect,
                selected,
                frame,
                frames: row.frames + 1,
            };
        } else if selected && !row.selected {
            row.rect = rect;
            row.selected = true;
        }
        data.insert_temp(id, row);
    });
}

/// The demo's click on the picker's row, once its list has been shown for
/// 40 frames: a right-click for `,menu` (the row's inventory menu opens
/// there), a left click then Up, Up and Left for `,keys`.
pub(crate) fn demo_events(ctx: &egui::Context) -> Vec<egui::Event> {
    let keys = demo_keys_input();
    if !keys && !demo_menu_input() {
        return Vec::new();
    }
    let Some(row) = ctx.data(|data| data.get_temp::<DemoRow>(egui::Id::unique("texture_picker_demo_row"))) else {
        return Vec::new();
    };
    let pos = row.rect.left_center() + egui::vec2(90.0, 0.0);
    let press = |key| {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    match row.frames {
        40 => vec![egui::Event::PointerMoved(pos)],
        41 | 43 => vec![egui::Event::PointerButton {
            pos,
            button: if keys {
                egui::PointerButton::Primary
            } else {
                egui::PointerButton::Secondary
            },
            pressed: row.frames == 41,
            modifiers: egui::Modifiers::NONE,
        }],
        60 | 75 if keys => press(egui::Key::ArrowUp),
        90 if keys => press(egui::Key::ArrowLeft),
        _ => Vec::new(),
    }
}

fn wearable_demo_input() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("AURORA_DEMO").as_deref() == Ok("1")
            && std::env::var("AURORA_DEMO_WEARABLE").is_ok_and(|mode| mode.contains(":picker-"))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn ok_waits_for_a_choice_while_the_picker_is_tentative() {
        let inv = Inventory::default();
        let agent = Uuid::from_u128(0xd0);
        let (first, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut picker = TexturePicker::default();
        picker.open("Texture", first);
        assert!(picker.can_confirm(&inv, agent));
        picker.set_tentative(true);
        assert!(!picker.can_confirm(&inv, agent), "the first target's value is not a choice");
        // a choice made in the picker ends it
        picker.select(other, None, true);
        assert!(!picker.tentative() && picker.can_confirm(&inv, agent));
        // the caller's targets change: tentative again, whatever was chosen
        picker.follow(first);
        picker.set_tentative(true);
        assert!(!picker.can_confirm(&inv, agent));
        // "None" shown for targets that differ is no choice either
        picker.follow(Uuid::nil());
        picker.set_tentative(true);
        assert!(!picker.can_confirm(&inv, agent));
        // a new opening starts clean
        picker.open("Texture", first);
        assert!(!picker.tentative() && picker.can_confirm(&inv, agent));
    }

    #[test]
    fn a_highlighted_inventory_texture_enables_ok_without_a_click() {
        // LLFloaterTexturePicker::postBuild selects the current asset with
        // TAKE_FOCUS_NO. LLFolderView::update then signals onSelectionChange
        // with user_action false, and setImageIDFromItem calls
        // setTentative(false) without previewing. OK applies that row.
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let agent = Uuid::from_u128(0xd0);
        world.agent_id = agent;
        let root = Uuid::from_u128(0x4199_0001);
        world.inventory.root = root;
        world.inventory.created_folders(vec![aurora_net::inventory::InvFolder {
            id: root,
            name: "Inventory".into(),
            type_default: -1,
            ..Default::default()
        }]);
        let full = actions::FULL;
        let asset = Uuid::from_u128(0x4199_000a);
        let item = Uuid::from_u128(0x4199_0010);
        world.inventory.add_items(vec![InvItem {
            id: item,
            parent: root,
            asset_id: asset,
            name: "Wood".into(),
            inv_type: INV_TEXTURE,
            asset_type: 0,
            owner: agent,
            owner_mask: full,
            base_mask: full,
            everyone_mask: full,
            next_owner_mask: full,
            group_mask: full,
            ..Default::default()
        }]);
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("Texture", asset, None, false);
        picker.set_tentative(true);
        let mut ui = PickerUi::new();
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        assert_eq!(picker.selected_item, Some(item), "the current texture is highlighted");
        assert!(!picker.tentative(), "the highlighted row enables OK");
        assert!(picker.can_confirm(&world.inventory, agent));
        assert!(picker.take_preview().is_none(), "highlighting is not a click");

        // A no-transfer item on an object the agent does not own stays refused.
        let restricted_asset = Uuid::from_u128(0x4199_000b);
        let restricted = Uuid::from_u128(0x4199_0011);
        world.inventory.add_items(vec![InvItem {
            id: restricted,
            parent: root,
            asset_id: restricted_asset,
            name: "No transfer".into(),
            inv_type: INV_TEXTURE,
            asset_type: 0,
            owner: agent,
            owner_mask: actions::COPY | actions::MODIFY,
            base_mask: actions::COPY | actions::MODIFY,
            ..Default::default()
        }]);
        picker.open_with_defaults("Texture", restricted_asset, None, false);
        picker.owned_target = false;
        picker.set_tentative(true);
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        assert_eq!(picker.selected_item, Some(restricted));
        assert!(!picker.tentative());
        assert!(picker.confirm_blocked(&world.inventory, agent));
        assert!(!picker.can_confirm(&world.inventory, agent), "no-transfer still has no OK");
    }

    #[test]
    fn a_greyed_out_texture_is_never_highlighted_nor_confirmed() {
        // LLInventoryPanel::setSelectionByID (indra/newview/llinventorypanel.cpp)
        // selects an item only once it passedFilter(), and LLTextureCtrl's
        // immediate filter (`required_permissions`) hides the others: the
        // implicit selection of postBuild never reaches onSelectionChange for
        // them. A picker opened on targets that differ stays tentative, and
        // OK off, when the first target's value is held only by such an item.
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let agent = Uuid::from_u128(0xd0);
        world.agent_id = agent;
        world.inventory.owner = agent;
        let other = Uuid::from_u128(0xd1);
        let library_root = Uuid::from_u128(0x4200_0002);
        world.inventory.folders.insert(
            library_root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: library_root,
                    ..Default::default()
                },
                state: crate::world::inventory::FetchState::Fetched,
                children: Vec::new(),
                items: Vec::new(),
                library: true,
            },
        );
        let (copy, modify, transfer, full) = (actions::COPY, actions::MODIFY, actions::TRANSFER, actions::FULL);
        let asset = Uuid::from_u128(0x4200_000a);
        let (item, second) = (Uuid::from_u128(0x4200_0010), Uuid::from_u128(0x4200_0011));
        let texture = |id: Uuid, owner: Uuid, group_owned: bool, owner_mask: u32, everyone_mask: u32, library: bool| InvItem {
            id,
            parent: if library { library_root } else { Uuid::nil() },
            asset_id: asset,
            name: "Stone".into(),
            inv_type: INV_TEXTURE,
            asset_type: 0,
            owner,
            group_owned,
            owner_mask,
            base_mask: full,
            everyone_mask,
            ..Default::default()
        };
        // (case, owner, group-owned, owner mask, everyone mask, in the Library, taken)
        let cases = [
            ("full permissions", agent, false, full, 0, false, true),
            ("no modify", agent, false, copy | transfer, 0, false, true),
            ("no copy", agent, false, modify | transfer, 0, false, false),
            ("no transfer", agent, false, copy | modify, 0, false, false),
            ("group-owned", other, true, full, copy, false, false),
            ("someone else's", other, false, full, copy, false, false),
            (
                "someone else's, copy and transfer",
                other,
                false,
                full,
                copy | transfer,
                false,
                true,
            ),
            ("a Library texture", other, false, full, copy | transfer, true, true),
            ("a Library texture without transfer", other, false, full, copy, true, false),
        ];
        let mut ui = PickerUi::new();
        let mut picker = TexturePicker::default();
        let mut settle = |picker: &mut TexturePicker, world: &mut World| {
            ui.settle(|ctx, p| {
                picker.show(ctx, p, world, &HashMap::new());
            })
        };
        for (case, owner, group_owned, owner_mask, everyone_mask, library, taken) in cases {
            world.inventory.items.clear();
            world
                .inventory
                .items
                .insert(item, texture(item, owner, group_owned, owner_mask, everyone_mask, library));
            world.inventory.generation += 1;
            // the build picker of a PBR map on objects the agent owns and
            // does not sell: only the control's filter stands in the way
            picker.open_with_defaults("Texture", asset, None, false);
            picker.required_permissions = copy | transfer;
            picker.set_tentative(true);
            settle(&mut picker, &mut world);
            if taken {
                assert_eq!(picker.selected_item, Some(item), "{case}: highlighted");
                assert!(!picker.tentative(), "{case}: the highlighted row ends Multiple");
                assert!(picker.can_confirm(&world.inventory, agent), "{case}: OK takes it");
            } else {
                assert_eq!(picker.selected_item, None, "{case}: a greyed-out row is not highlighted");
                assert!(picker.tentative(), "{case}: still Multiple");
                assert!(!picker.can_confirm(&world.inventory, agent), "{case}: OK stays off");
                assert_eq!(picker.chosen_item(asset), None, "{case}");
                // and OK refuses it, whatever selected it
                picker.selected_item = Some(item);
                picker.set_tentative(false);
                assert!(!picker.can_confirm(&world.inventory, agent), "{case}: never confirmed");
                // one target: OK keeps its value, with no item behind it
                picker.open_with_defaults("Texture", asset, None, false);
                picker.required_permissions = copy | transfer;
                settle(&mut picker, &mut world);
                assert_eq!(picker.selected_item, None, "{case}");
                assert!(picker.can_confirm(&world.inventory, agent), "{case}: the value as it is");
                assert_eq!(picker.chosen_item(asset), None, "{case}: no item applied");
            }
            // a control without that filter takes them all
            picker.open_with_defaults("Texture", asset, None, false);
            picker.set_tentative(true);
            settle(&mut picker, &mut world);
            assert_eq!(picker.selected_item, Some(item), "{case}: unfiltered");
            assert!(
                !picker.tentative() && picker.can_confirm(&world.inventory, agent),
                "{case}: unfiltered"
            );
        }

        // Two items of that value: the one the control takes is highlighted,
        // even when a greyed-out one comes first.
        world.inventory.items.clear();
        world
            .inventory
            .items
            .insert(item, texture(item, agent, false, copy | modify, 0, false));
        world.inventory.items.insert(second, texture(second, agent, false, full, 0, false));
        world.inventory.generation += 1;
        picker.open_with_defaults("Texture", asset, None, false);
        picker.required_permissions = copy | transfer;
        picker.set_tentative(true);
        settle(&mut picker, &mut world);
        assert_eq!(picker.selected_item, Some(second));
        assert!(!picker.tentative() && picker.can_confirm(&world.inventory, agent));

        // A filter that changes under an open picker (the build selection
        // now holds a worn object) takes the highlight off the row it greys
        // out at once.
        world.inventory.items.remove(&second);
        world.inventory.generation += 1;
        picker.open_with_defaults("Texture", asset, None, false);
        settle(&mut picker, &mut world);
        assert_eq!(picker.selected_item, Some(item), "no filter yet");
        picker.required_permissions = copy | transfer;
        settle(&mut picker, &mut world);
        assert_eq!(picker.selected_item, None, "greyed out now");
        assert_eq!(picker.chosen_item(asset), None);
    }

    #[test]
    fn a_worn_object_greys_out_a_texture_without_copy_and_transfer() {
        let agent = Uuid::from_u128(0xd0);
        let both = actions::COPY | actions::TRANSFER;
        let item = |owner_mask| aurora_net::inventory::InvItem {
            owner: agent,
            owner_mask,
            ..Default::default()
        };
        assert!(!lacks_rights(&item(both), agent, both), "no-modify is enough");
        assert!(lacks_rights(&item(actions::COPY), agent, both));
        assert!(lacks_rights(&item(actions::TRANSFER), agent, both));
        assert!(!lacks_rights(&item(0), agent, 0), "nothing required off a worn object");
    }

    #[test]
    fn a_click_applies_what_ok_could_confirm_and_never_a_no_copy_item() {
        let mut inv = Inventory::default();
        let agent = Uuid::from_u128(0xd0);
        inv.owner = agent;
        let other = Uuid::from_u128(0xd1);
        let library_root = Uuid::from_u128(0x11b);
        inv.folders.insert(
            library_root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: library_root,
                    ..Default::default()
                },
                state: crate::world::inventory::FetchState::Fetched,
                children: Vec::new(),
                items: Vec::new(),
                library: true,
            },
        );
        let (copy, modify, transfer) = (actions::COPY, actions::MODIFY, actions::TRANSFER);
        // (item, owner, group-owned, owner mask, everyone mask, in the Library)
        let items = [
            (1u128, agent, false, actions::FULL, 0, false), // full permissions
            (2, agent, false, copy | transfer, 0, false),   // no modify
            (3, agent, false, copy | modify, 0, false),     // no transfer
            (4, agent, false, modify | transfer, 0, false), // no copy
            (5, other, true, actions::FULL, 0, false),      // group-owned
            (6, other, false, actions::FULL, copy, false),  // someone else's: no transfer for us
            (7, other, false, 0, 0, true),                  // a Library item
        ];
        for (n, owner, group_owned, owner_mask, everyone_mask, library) in items {
            let id = Uuid::from_u128(n);
            inv.items.insert(
                id,
                aurora_net::inventory::InvItem {
                    id,
                    parent: if library { library_root } else { Uuid::nil() },
                    owner,
                    group_owned,
                    owner_mask,
                    everyone_mask,
                    ..Default::default()
                },
            );
        }
        let id = Uuid::from_u128;
        // On an object the agent owns and does not sell, OK takes them all;
        // a click applies everything but the no-copy item
        // (LLFloaterTexturePicker::onSelectionChange, commitIfImmediateSet).
        let mut picker = TexturePicker {
            owned_target: true,
            ..Default::default()
        };
        for n in [1, 2, 3, 6, 7] {
            assert!(picker.previewable(&inv, agent, id(n)), "item {n} applies on a click");
        }
        for n in [4, 5] {
            assert!(!picker.previewable(&inv, agent, id(n)), "item {n} cannot be copied: OK only");
        }
        for n in 1..=7 {
            picker.selected_item = Some(id(n));
            assert!(!picker.confirm_blocked(&inv, agent), "item {n} is confirmed with OK");
        }
        // Elsewhere a no-transfer item is refused, by a click as by OK.
        picker.owned_target = false;
        for n in [1, 2, 7] {
            assert!(picker.previewable(&inv, agent, id(n)), "item {n} applies on a click");
            picker.selected_item = Some(id(n));
            assert!(!picker.confirm_blocked(&inv, agent));
        }
        for n in [3, 5, 6] {
            assert!(!picker.previewable(&inv, agent, id(n)), "no-transfer item {n} is not applied");
            picker.selected_item = Some(id(n));
            assert!(picker.confirm_blocked(&inv, agent), "no-transfer item {n} has no OK");
        }
        assert!(!picker.previewable(&inv, agent, id(4)));
    }

    #[test]
    fn a_preset_button_stands_for_no_inventory_item() {
        // LLFloaterTexturePicker::onBtnBlank: setCanApply(true, true), and no
        // item of the list stays selected, even one that holds this asset.
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let item = Uuid::from_u128(0xb1a0);
        world.inventory.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                asset_id: BLANK_TEXTURE,
                asset_type: 0,
                inv_type: 0,
                owner_mask: actions::COPY,
                ..Default::default()
            },
        );
        let mut ui = PickerUi::new();
        let mut picker = TexturePicker::default();
        let mut chosen = Vec::new();
        for current in [Uuid::from_u128(77), BLANK_TEXTURE] {
            picker.open_with_defaults("Texture", current, None, true);
            picker.owned_target = false;
            ui.settle(|ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            if current == BLANK_TEXTURE {
                // the value the picker opened on is this item's
                assert_eq!(picker.selected_item, Some(item));
                assert!(picker.confirm_blocked(&world.inventory, world.agent_id));
            }
            // the live choice, which OK then keeps
            ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
                chosen.extend(picker.show_live(ctx, p, &mut world, &HashMap::new()));
            });
            ui.settle(|ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            assert_eq!(picker.selected_item, None);
            assert!(picker.can_confirm(&world.inventory, world.agent_id));
            ui.click(aurora_i18n::tr!("common-ok"), |ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            assert!(!picker.open && !picker.cancelled(), "OK confirms Blank");
        }
        assert!(!chosen.is_empty() && chosen.iter().all(|asset| *asset == BLANK_TEXTURE));
    }

    #[test]
    fn blank_is_the_flat_map_for_a_normal_map_only() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut ui = PickerUi::new();
        let mut picker = TexturePicker::default();
        // the picker is one for every slot: the next one opened is white again
        for (normal, blank) in [(false, BLANK_TEXTURE), (true, BLANK_NORMAL), (false, BLANK_TEXTURE)] {
            picker.open_with_defaults("Texture", Uuid::from_u128(77), None, true);
            if normal {
                picker.blank_is_flat_normal();
            }
            ui.settle(|ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            ui.settle(|ctx, p| {
                picker.show_live(ctx, p, &mut world, &HashMap::new());
            });
            assert_eq!(picker.selected, Some(blank), "normal map: {normal}");
            assert_eq!(picker.uuid_text, blank.to_string(), "a built-in id is shown");
        }
    }

    #[test]
    fn direct_thumbnail_drops_apply_the_same_asset_to_each_slot_without_opening_a_picker() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let item = Uuid::from_u128(0xd001);
        let asset = Uuid::from_u128(0xd002);
        world.inventory.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                asset_id: asset,
                asset_type: 0,
                inv_type: 0,
                owner_mask: actions::COPY,
                ..Default::default()
            },
        );
        let mut picker = TexturePicker::default();
        let mut ui = PickerUi::new();
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0));
        let mut choices = Vec::new();
        let draw = |picker: &mut TexturePicker, world: &mut World, choices: &mut Vec<Uuid>, ctx: &egui::Context, p: &Palette| {
            egui::Area::new(egui::Id::unique("thumbnail_drop_test"))
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
                    picker.drop_target(ui, rect, false, true);
                });
            if let Some(asset) = picker.show_live(ctx, p, world, &HashMap::new()) {
                choices.push(asset);
            }
        };
        ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p));
        for _ in 0..2 {
            egui::DragAndDrop::set_payload(&ui.ctx, super::super::inventory::InvDrag(item));
            ui.frame(vec![egui::Event::PointerMoved(rect.center())], |ctx, p| {
                draw(&mut picker, &mut world, &mut choices, ctx, p)
            });
            ui.frame(
                vec![egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
                |ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p),
            );
            assert!(!picker.open);
        }
        assert_eq!(
            choices,
            vec![asset, asset],
            "each slot gets its own commit, even when a previous slot chose the same asset"
        );
    }

    #[test]
    fn a_copy_and_transfer_drop_target_takes_only_such_textures() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(0xa9e7);
        world.inventory.owner = world.agent_id;
        let (copy_only, open) = (Uuid::from_u128(0xd011), Uuid::from_u128(0xd012));
        for (item, mask) in [(copy_only, actions::COPY), (open, actions::COPY | actions::TRANSFER)] {
            world.inventory.items.insert(
                item,
                aurora_net::inventory::InvItem {
                    owner: Uuid::from_u128(0xa9e7),
                    id: item,
                    asset_id: Uuid::from_u128(item.as_u128() + 0x100),
                    asset_type: 0,
                    inv_type: 0,
                    owner_mask: mask,
                    ..Default::default()
                },
            );
        }
        let mut picker = TexturePicker::default();
        let mut ui = PickerUi::new();
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0));
        let mut choices = Vec::new();
        let draw = |picker: &mut TexturePicker, world: &mut World, choices: &mut Vec<Uuid>, ctx: &egui::Context, p: &Palette| {
            egui::Area::new(egui::Id::unique("copy_transfer_drop_test"))
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
                    picker.drop_target_copy_transfer(ui, rect, true);
                });
            if let Some(asset) = picker.show_live(ctx, p, world, &HashMap::new()) {
                choices.push(asset);
            }
        };
        ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p));
        for item in [copy_only, open] {
            egui::DragAndDrop::set_payload(&ui.ctx, super::super::inventory::InvDrag(item));
            ui.frame(vec![egui::Event::PointerMoved(rect.center())], |ctx, p| {
                draw(&mut picker, &mut world, &mut choices, ctx, p)
            });
            ui.frame(
                vec![egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
                |ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p),
            );
        }
        assert_eq!(
            choices,
            vec![Uuid::from_u128(open.as_u128() + 0x100)],
            "copy without transfer is refused"
        );
    }

    #[test]
    fn a_copy_and_transfer_control_filters_its_list_and_each_of_its_slots() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let agent = Uuid::from_u128(0xa9e);
        world.agent_id = agent;
        world.inventory.owner = agent;
        let both = actions::COPY | actions::TRANSFER;
        let item = |n: u128, owner: Uuid, group_owned: bool, owner_mask: u32, everyone_mask: u32| {
            let id = Uuid::from_u128(0xd100 + n);
            (
                id,
                aurora_net::inventory::InvItem {
                    id,
                    asset_id: Uuid::from_u128(0xd200 + n),
                    asset_type: 0,
                    inv_type: 0,
                    owner,
                    group_owned,
                    owner_mask,
                    everyone_mask,
                    ..Default::default()
                },
            )
        };
        let other = Uuid::from_u128(0x07e2);
        // (item, taken)
        let cases = [
            (item(0, agent, false, actions::FULL, 0), true),
            (item(1, agent, false, both, 0), true),                                 // no modify
            (item(2, agent, false, actions::COPY | actions::MODIFY, 0), false),     // no transfer
            (item(3, agent, false, actions::MODIFY | actions::TRANSFER, 0), false), // no copy
            (item(4, other, false, actions::FULL, actions::COPY), false),           // someone else's
            (item(5, other, false, actions::FULL, both), true),
            (item(6, agent, true, actions::FULL, actions::COPY), false), // group-owned
        ];
        for ((id, item), _) in &cases {
            world.inventory.items.insert(*id, item.clone());
        }
        let mut picker = TexturePicker::default();
        let mut ui = PickerUi::new();
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(100.0, 100.0));
        let mut choices = Vec::new();
        let draw =
            |picker: &mut TexturePicker, world: &mut World, choices: &mut Vec<(Uuid, Option<usize>)>, ctx: &egui::Context, p: &Palette| {
                egui::Area::new(egui::Id::unique("copy_transfer_slot_test"))
                    .fixed_pos(rect.min)
                    .show(ctx, |ui| {
                        let (rect, _) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
                        picker.drop_target_slot_copy_transfer(ui, rect, true, 1);
                    });
                if let Some(asset) = picker.show_live(ctx, p, world, &HashMap::new()) {
                    choices.push((asset, picker.dropped_slot()));
                }
            };
        ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p));
        for ((id, _), _) in &cases {
            egui::DragAndDrop::set_payload(&ui.ctx, super::super::inventory::InvDrag(*id));
            ui.frame(vec![egui::Event::PointerMoved(rect.center())], |ctx, p| {
                draw(&mut picker, &mut world, &mut choices, ctx, p)
            });
            ui.frame(
                vec![egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
                |ctx, p| draw(&mut picker, &mut world, &mut choices, ctx, p),
            );
        }
        let taken: Vec<_> = cases
            .iter()
            .filter(|(_, taken)| *taken)
            .map(|((_, item), _)| (item.asset_id, Some(1)))
            .collect();
        assert_eq!(choices, taken);

        // The picker of such a control greys out the same items, and takes
        // the same drops on its preview.
        picker.open_copy_transfer("Picture", Uuid::nil());
        assert_eq!((picker.required_permissions, picker.drop_permissions), (both, both));
        for ((_, item), taken) in &cases {
            assert_eq!(!lacks_rights(item, agent, picker.required_permissions), *taken);
        }
        picker.open("Picture", Uuid::nil());
        assert_eq!((picker.required_permissions, picker.drop_permissions), (0, 0));
    }

    use super::*;

    /// The live preview's question waits for a double click: Escape is still
    /// the picker's meanwhile.
    #[test]
    fn a_question_not_shown_yet_leaves_escape_to_the_picker() {
        let ctx = egui::Context::default();
        let mut picker = TexturePicker::default();
        assert!(!picker.takes_escape(&ctx), "closed");
        picker.open("Texture", Uuid::nil());
        picker.live_preview_warning = Some(1e9);
        assert!(picker.takes_escape(&ctx));
    }

    #[test]
    fn pipette_is_shared_by_plain_build_and_material_pickers_and_restores_on_cancel() {
        for mode in 0..3 {
            let mut ui = PickerUi::new();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.agent_id = Uuid::from_u128(0xa9e7);
            world.inventory.owner = world.agent_id;
            let mut picker = TexturePicker::default();
            let original = Uuid::from_u128(70);
            let asset = Uuid::from_u128(71);
            let item = Uuid::from_u128(72);
            world.inventory.items.insert(
                item,
                aurora_net::inventory::InvItem {
                    owner: Uuid::from_u128(0xa9e7),
                    id: item,
                    asset_id: asset,
                    inv_type: if mode == 2 { INV_MATERIAL } else { INV_TEXTURE },
                    owner_mask: actions::COPY,
                    name: "Sampled asset".into(),
                    ..Default::default()
                },
            );
            match mode {
                0 => picker.open("Profile texture", original),
                1 => picker.open_with_defaults("Object texture", original, None, true),
                _ => picker.open_materials("Material", original),
            }
            let mut changes = Vec::new();
            let draw = |picker: &mut TexturePicker, world: &mut World, changes: &mut Vec<Uuid>, ctx: &egui::Context, p: &Palette| {
                if let Some(value) = picker.show_live(ctx, p, world, &HashMap::new()) {
                    changes.push(value);
                }
            };
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert!(pipette::armed(&ui.ctx));
            assert_eq!(pipette::needs_sample(&ui.ctx, (10.0, 20.0)), Some(mode == 2));
            assert_eq!(pipette::needs_sample(&ui.ctx, (10.0, 20.0)), None);
            pipette::sample(&ui.ctx, Some((Uuid::from_u128(80), 3, asset)));
            // A fast press/release must survive until the next UI frame.
            pipette::release(&ui.ctx);
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            assert_eq!(picker.selected, Some(asset));
            assert_eq!(picker.selected_item, Some(item));
            assert_eq!(changes, [asset]);
            assert!(!pipette::armed(&ui.ctx));
            assert!(picker.open);
            ui.click(aurora_i18n::tr!("common-cancel"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert_eq!(changes, [asset, original]);
        }
    }

    #[test]
    fn the_pipette_takes_only_a_texture_the_control_lists() {
        // Stricter than Firestorm's onPipetteSelect: the eyedropper
        // takes what a click on a row could, never a greyed-out row.
        let mut ui = PickerUi::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let agent = Uuid::from_u128(0xd0);
        world.agent_id = agent;
        world.inventory.owner = world.agent_id;
        let (original, asset) = (Uuid::from_u128(93), Uuid::from_u128(94));
        let (restricted, taken) = (Uuid::from_u128(95), Uuid::from_u128(96));
        let texture = |id: Uuid, owner_mask: u32| aurora_net::inventory::InvItem {
            id,
            asset_id: asset,
            inv_type: INV_TEXTURE,
            owner: agent,
            owner_mask,
            ..Default::default()
        };
        // copyable, without transfer: greyed out in a copy and transfer control
        world
            .inventory
            .items
            .insert(restricted, texture(restricted, actions::COPY | actions::MODIFY));
        let draw = |picker: &mut TexturePicker, world: &mut World, ctx: &egui::Context, p: &Palette| {
            picker.show(ctx, p, world, &HashMap::new());
        };
        let mut picker = TexturePicker::default();
        picker.open_copy_transfer("Picture", original);
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            draw(&mut picker, &mut world, ctx, p)
        });
        pipette::sample(&ui.ctx, Some((Uuid::from_u128(100), 0, asset)));
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        assert!(picker.pipette_error && pipette::failed(&ui.ctx));
        assert!(picker.pipette_restricted, "the status says the greyed-out rows' reason");
        assert_eq!((picker.selected, picker.selected_item), (Some(original), None));
        assert_eq!(picker.take_preview(), None);
        // a copy and transfer item of the same asset is taken
        world.inventory.items.insert(taken, texture(taken, actions::FULL));
        world.inventory.generation += 1;
        pipette::sample(&ui.ctx, Some((Uuid::from_u128(100), 0, asset)));
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        assert!(!picker.pipette_error);
        assert_eq!((picker.selected, picker.selected_item), (Some(asset), Some(taken)));
        assert!(picker.can_confirm(&world.inventory, agent));
        // an unfiltered control takes the first copyable one
        world.inventory.items.remove(&taken);
        world.inventory.generation += 1;
        picker.open("Picture", original);
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            draw(&mut picker, &mut world, ctx, p)
        });
        pipette::sample(&ui.ctx, Some((Uuid::from_u128(100), 0, asset)));
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        assert!(!picker.pipette_error);
        assert_eq!(picker.selected_item, Some(restricted));
    }

    #[test]
    fn pipette_rejects_missing_and_no_copy_assets_and_stops_on_escape_close_or_source_change() {
        let mut ui = PickerUi::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut picker = TexturePicker::default();
        let original = Uuid::from_u128(90);
        let asset = Uuid::from_u128(91);
        let item = Uuid::from_u128(92);
        picker.open("Texture", original);
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        for present in [false, true] {
            if present {
                world.inventory.items.insert(
                    item,
                    aurora_net::inventory::InvItem {
                        id: item,
                        asset_id: asset,
                        inv_type: INV_TEXTURE,
                        ..Default::default()
                    },
                );
                world.inventory.generation += 1;
            }
            pipette::sample(&ui.ctx, Some((Uuid::from_u128(100), 0, asset)));
            ui.settle(|ctx, p| {
                picker.show(ctx, p, &mut world, &HashMap::new());
            });
            assert!(picker.pipette_error);
            assert!(pipette::failed(&ui.ctx));
            assert_eq!(picker.selected, Some(original));
            assert_eq!(picker.take_preview(), None);
        }
        ui.frame(
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            |ctx, p| {
                picker.show(ctx, p, &mut world, &HashMap::new());
            },
        );
        assert!(!pipette::armed(&ui.ctx));
        assert!(picker.open);
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        picker.allow_local = true;
        picker.show_local_tab();
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        assert!(!pipette::armed(&ui.ctx));
        picker.source = 0;
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        ui.close(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        assert!(!pipette::armed(&ui.ctx));
    }

    #[test]
    fn pipette_accepts_blank_material_and_does_not_deliver_to_a_reopened_picker() {
        let mut picker = TexturePicker::default();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        picker.open_materials("Material", Uuid::from_u128(110));
        // Exercise the same owner routing with a sample after release.
        let mut ui = PickerUi::new();
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        pipette::sample(&ui.ctx, Some((Uuid::nil(), 0, BLANK_MATERIAL)));
        pipette::release(&ui.ctx);
        picker.pipette_input(&ui.ctx, &world.inventory, world.agent_id);
        assert_eq!(picker.take_preview(), Some(BLANK_MATERIAL));
        assert!(!picker.pipette_error);
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        ui.click(aurora_i18n::tr!("color-picker-pipette"), |ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        pipette::sample(&ui.ctx, Some((Uuid::nil(), 0, BLANK_MATERIAL)));
        picker.open("Other caller", Uuid::nil());
        ui.settle(|ctx, p| {
            picker.show(ctx, p, &mut world, &HashMap::new());
        });
        assert_eq!(picker.selected, None);
        assert!(!pipette::armed(&ui.ctx));
    }

    pub(crate) struct PickerUi {
        ctx: egui::Context,
        time: f64,
        labels: HashMap<String, egui::Pos2>,
        /// The first text of each name: a tab before the folder it shows,
        /// which has the same name in Russian.
        firsts: HashMap<String, egui::Pos2>,
        copied: Vec<String>,
    }

    impl PickerUi {
        pub(crate) fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            Self {
                ctx,
                time: 0.0,
                labels: HashMap::new(),
                firsts: HashMap::new(),
                copied: Vec::new(),
            }
        }

        pub(crate) fn frame(&mut self, events: Vec<egui::Event>, mut draw: impl FnMut(&egui::Context, &Palette)) {
            self.time += 1.0 / 60.0;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |_| draw(&self.ctx, &crate::theme::Theme::default().palette()),
            );
            for command in &output.platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    self.copied.push(text.clone());
                }
            }
            output.textures_delta.clear();
            self.labels.clear();
            self.firsts.clear();
            let mut nested = Vec::new();
            for shape in output.shapes {
                match shape.shape {
                    egui::Shape::Text(text) => {
                        let (name, at) = (text.galley.text().to_owned(), text.pos + text.galley.size() * 0.5);
                        self.firsts.entry(name.clone()).or_insert(at);
                        self.labels.insert(name, at);
                    }
                    egui::Shape::Vec(shapes) => nested.extend(shapes),
                    _ => {}
                }
            }
            // texts grouped in a shape (a menu's rows), after the others
            while let Some(shape) = nested.pop() {
                match shape {
                    egui::Shape::Text(text) => {
                        self.labels
                            .entry(text.galley.text().to_owned())
                            .or_insert(text.pos + text.galley.size() * 0.5);
                    }
                    egui::Shape::Vec(shapes) => nested.extend(shapes),
                    _ => {}
                }
            }
        }

        pub(crate) fn ctx(&self) -> &egui::Context {
            &self.ctx
        }

        pub(crate) fn has(&self, label: &str) -> bool {
            self.labels.contains_key(label)
        }

        pub(crate) fn copied(&self) -> &[String] {
            &self.copied
        }

        /// A right-click on `label`, pressed and released.
        pub(crate) fn right_click(&mut self, label: &str, mut draw: impl FnMut(&egui::Context, &Palette)) {
            let pos = *self
                .labels
                .get(label)
                .unwrap_or_else(|| panic!("missing picker label {label:?}: {:?}", self.labels.keys()));
            self.time += 1.0;
            for pressed in [true, false] {
                self.frame(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Secondary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    &mut draw,
                );
            }
        }

        pub(crate) fn settle(&mut self, mut draw: impl FnMut(&egui::Context, &Palette)) {
            for _ in 0..5 {
                self.frame(vec![], &mut draw);
            }
        }

        pub(crate) fn close(&mut self, draw: impl FnMut(&egui::Context, &Palette)) {
            let rect = self
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("texture_picker")))
                .expect("picker");
            self.labels
                .insert("picker close".into(), egui::pos2(rect.right() - 18.0, rect.top() + 18.0));
            self.click("picker close", draw);
        }

        pub(crate) fn click(&mut self, label: &str, draw: impl FnMut(&egui::Context, &Palette)) {
            let pos = *self
                .labels
                .get(label)
                .unwrap_or_else(|| panic!("missing picker label {label:?}: {:?}", self.labels.keys()));
            self.click_at(pos, draw);
        }

        /// Clicks the tab `label`.
        pub(crate) fn click_tab(&mut self, label: &str, draw: impl FnMut(&egui::Context, &Palette)) {
            self.click_at(self.firsts[label], draw);
        }

        pub(crate) fn click_at(&mut self, pos: egui::Pos2, mut draw: impl FnMut(&egui::Context, &Palette)) {
            self.time += 1.0;
            for pressed in [true, false] {
                self.frame(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    &mut draw,
                );
            }
        }
    }

    #[test]
    fn live_picker_applies_repeated_choices_restores_on_cancel_and_confirms_once() {
        for materials in [false, true] {
            let mut ui = PickerUi::new();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let mut picker = TexturePicker::default();
            let original = Uuid::from_u128(77);
            let open = |picker: &mut TexturePicker, current| {
                if materials {
                    picker.open_materials("Material", current);
                } else {
                    picker.open_with_defaults("Texture", current, None, true);
                }
            };
            let blank = if materials { BLANK_MATERIAL } else { BLANK_TEXTURE };
            let mut changes = Vec::new();
            open(&mut picker, original);
            let draw = |picker: &mut TexturePicker, world: &mut World, changes: &mut Vec<Uuid>, ctx: &egui::Context, p: &Palette| {
                if let Some(value) = picker.show_live(ctx, p, world, &HashMap::new()) {
                    changes.push(value);
                }
            };
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            assert!(changes.is_empty(), "opening is not an intentional edit");
            ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert_eq!(changes, [blank]);
            assert!(picker.open);
            ui.click(aurora_i18n::tr!("common-none-2"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert_eq!(changes, [blank, Uuid::nil()]);
            assert!(picker.open);
            ui.click(aurora_i18n::tr!("common-cancel"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert_eq!(changes, [blank, Uuid::nil(), original]);
            assert!(!picker.open);
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            assert_eq!(changes.len(), 3, "a closed picker cannot repeat the rollback");

            // Opening another control captures its own baseline.
            changes.clear();
            open(&mut picker, Uuid::nil());
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            ui.click(aurora_i18n::tr!("common-ok"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            assert_eq!(changes, [blank], "OK does not resend the live edit");
            assert!(!picker.open);
            assert!(!picker.cancelled());

            changes.clear();
            open(&mut picker, original);
            ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            ui.click(aurora_i18n::tr!("common-blank"), |ctx, p| {
                draw(&mut picker, &mut world, &mut changes, ctx, p)
            });
            ui.close(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
            assert_eq!(changes, [blank], "closing keeps the live choice without another edit");
            assert!(!picker.open);
            assert!(!picker.cancelled());
        }
    }

    #[test]
    fn live_picker_requires_confirmation_for_a_noncopyable_inventory_choice() {
        let mut ui = PickerUi::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let root = Uuid::from_u128(1);
        let item = Uuid::from_u128(2);
        let asset = Uuid::from_u128(3);
        world.inventory.root = root;
        world.inventory.folders.insert(
            root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: root,
                    ..Default::default()
                },
                state: crate::world::inventory::FetchState::Fetched,
                children: Vec::new(),
                items: vec![item],
                library: false,
            },
        );
        world.inventory.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                parent: root,
                asset_id: asset,
                name: "Restricted texture".into(),
                inv_type: INV_TEXTURE,
                ..Default::default()
            },
        );
        let mut picker = TexturePicker::default();
        picker.open("Texture", Uuid::nil());
        let mut changes = Vec::new();
        let draw = |picker: &mut TexturePicker, world: &mut World, changes: &mut Vec<Uuid>, ctx: &egui::Context, p: &Palette| {
            if let Some(asset) = picker.show_live(ctx, p, world, &HashMap::new()) {
                changes.push(asset);
            }
        };
        ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
        ui.click("Restricted texture", |ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
        assert!(changes.is_empty(), "a noncopyable choice must not preview");
        assert!(picker.open);
        ui.close(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
        assert!(changes.is_empty(), "closing does not apply a restricted unconfirmed choice");
        picker.open("Texture", Uuid::nil());
        ui.settle(|ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
        ui.click("Restricted texture", |ctx, p| draw(&mut picker, &mut world, &mut changes, ctx, p));
        ui.click(aurora_i18n::tr!("common-ok"), |ctx, p| {
            draw(&mut picker, &mut world, &mut changes, ctx, p)
        });
        assert_eq!(changes, [asset]);
        assert!(!picker.open);
    }

    #[test]
    fn a_click_that_applies_nothing_warns_once_a_double_click_is_out_of_reach() {
        // FSPanelFace::onTextureSelectionChanged: LivePreviewUnavailable,
        // "okignore"; only for a build picker (the caller's setting).
        let mut ui = PickerUi::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(0xa9e7);
        let root = Uuid::from_u128(1);
        world.inventory.root = root;
        let items = [
            (2u128, "No-copy texture", actions::MODIFY | actions::TRANSFER),
            (3, "Full texture", actions::FULL),
            (4, "No-transfer texture", actions::COPY | actions::MODIFY),
        ];
        for (n, name, owner_mask) in items {
            let id = Uuid::from_u128(n);
            world.inventory.items.insert(
                id,
                aurora_net::inventory::InvItem {
                    id,
                    parent: root,
                    asset_id: Uuid::from_u128(n + 100),
                    name: name.into(),
                    inv_type: INV_TEXTURE,
                    owner: world.agent_id,
                    owner_mask,
                    ..Default::default()
                },
            );
        }
        world.inventory.owner = world.agent_id;
        world.inventory.folders.insert(
            root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: root,
                    ..Default::default()
                },
                state: crate::world::inventory::FetchState::Fetched,
                children: Vec::new(),
                items: vec![Uuid::from_u128(2), Uuid::from_u128(3), Uuid::from_u128(4)],
                library: false,
            },
        );
        let warning = aurora_i18n::tr!("ui-texture-picker-live-preview-texture");
        let mut picker = TexturePicker::default();
        let draw = |picker: &mut TexturePicker, world: &mut World, ctx: &egui::Context, p: &Palette| {
            picker.show(ctx, p, world, &HashMap::new());
        };
        for warn in [false, true] {
            picker.open("Texture", Uuid::nil());
            picker.warn_live_preview = warn;
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            ui.click("Full texture", |ctx, p| draw(&mut picker, &mut world, ctx, p));
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert!(!ui.labels.contains_key(warning), "a click that applies warns of nothing");
            ui.click("No-copy texture", |ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert!(picker.take_preview().is_none());
            assert!(!ui.labels.contains_key(warning), "a double click could still confirm");
            for _ in 0..6 {
                ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            }
            assert_eq!(ui.labels.contains_key(warning), warn, "only a picker that asks for it warns");
        }
        ui.click(aurora_i18n::tr!("ui-context-do-not-show-again"), |ctx, p| {
            draw(&mut picker, &mut world, ctx, p)
        });
        assert!(!picker.stop_warning_live_preview, "the box is kept for the answer");
        ui.click(aurora_i18n::tr!("common-ok"), |ctx, p| draw(&mut picker, &mut world, ctx, p));
        ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        assert!(!ui.labels.contains_key(warning));
        assert!(picker.stop_warning_live_preview, "the caller turns its setting off");
        assert!(picker.open, "the warning leaves the picker open, OK still applies the item");
        // a no-transfer item refused on this object: the footer says why, no alert
        picker.stop_warning_live_preview = false;
        picker.owned_target = false;
        ui.click("No-transfer texture", |ctx, p| draw(&mut picker, &mut world, ctx, p));
        for _ in 0..6 {
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
        }
        assert!(picker.take_preview().is_none());
        assert!(!ui.labels.contains_key(warning), "only a no-copy item is warned of");
    }

    fn frame(
        ctx: &egui::Context,
        picker: &mut TexturePicker,
        world: &mut World,
        time: f64,
        events: Vec<egui::Event>,
    ) -> HashMap<String, egui::Pos2> {
        let mut labels = HashMap::new();
        for (text, pos) in texts(ctx, picker, world, time, events) {
            labels.entry(text).or_insert(pos);
        }
        labels
    }

    /// A frame's texts and their centres, in the order they are painted.
    fn texts(
        ctx: &egui::Context,
        picker: &mut TexturePicker,
        world: &mut World,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Pos2)> {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |_| {
                picker.show(ctx, &crate::theme::Theme::default().palette(), world, &HashMap::new());
            },
        );
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos + text.galley.size() * 0.5)),
                _ => None,
            })
            .collect()
    }

    fn click(ctx: &egui::Context, picker: &mut TexturePicker, world: &mut World, time: f64, pos: egui::Pos2) {
        for (step, pressed) in [true, false].into_iter().enumerate() {
            frame(
                ctx,
                picker,
                world,
                time + step as f64 / 60.0,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn construction_material_picker_previews_only_the_selected_material() {
        let ctx = egui::Context::default();
        let avatars = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), avatars);
        let assets = [Uuid::from_u128(101), Uuid::from_u128(102)];
        let maps = [Uuid::from_u128(201), Uuid::from_u128(202)];
        for (index, asset) in assets.into_iter().enumerate() {
            scene.materials.insert(
                asset,
                aurora_assets::PbrMaterial {
                    base_color_texture: Some(maps[index]),
                    metallic_factor: index as f32,
                    ..Default::default()
                },
            );
        }
        // the preview job runs on this thread: the model is there on the
        // next poll, whatever the load of the machine
        let _inline = crate::scene::jobs::execute_inline_on_this_thread();
        let mut picker = TexturePicker::default();
        picker.open_materials("Material", assets[0]);
        for (index, asset) in assets.into_iter().enumerate() {
            picker.wanted_images.clear();
            picker.select(asset, None, false);
            let ready = (0..3).any(|_| {
                picker.prepare_material_preview(&ctx, &mut scene);
                picker.material_model.is_some()
            });
            assert!(ready, "material preview not built");
            let model = picker.material_model.as_ref().unwrap();
            assert_eq!(model.parts[0].material.metallic, index as f32);
            assert_eq!(picker.wanted_images, HashSet::from([maps[index]]));
            for frame in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                        ..Default::default()
                    },
                    |_| {
                        picker.show(&ctx, &crate::theme::Theme::default().palette(), &mut world, &HashMap::new());
                    },
                );
                output.textures_delta.clear();
                if frame == 2 {
                    assert!(
                        output.shapes.iter().any(|shape| matches!(shape.shape, egui::Shape::Callback(_))),
                        "GPU material preview missing"
                    );
                }
            }
            let image = ctx
                .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("picker_material_scene")))
                .unwrap();
            let window = ctx.memory(|memory| memory.area_rect(egui::Id::unique("texture_picker"))).unwrap();
            let camera = picker.material_view;
            let start = image.center();
            let target = start + egui::vec2(35.0, 18.0);
            let time = 1.0 + index as f64 * 2.0;
            frame(&ctx, &mut picker, &mut world, time, vec![egui::Event::PointerMoved(start)]);
            frame(
                &ctx,
                &mut picker,
                &mut world,
                time + 0.02,
                vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                }],
            );
            frame(&ctx, &mut picker, &mut world, time + 0.04, vec![egui::Event::PointerMoved(target)]);
            frame(
                &ctx,
                &mut picker,
                &mut world,
                time + 0.06,
                vec![egui::Event::PointerButton {
                    pos: target,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
            );
            assert_ne!(picker.material_view.yaw, camera.yaw, "dragging the material must orbit the preview");
            assert_ne!(picker.material_view.pitch, camera.pitch);
            let after = ctx.memory(|memory| memory.area_rect(egui::Id::unique("texture_picker"))).unwrap();
            assert!(
                (after.min - window.min).length() < 0.5,
                "orbit moved the picker: {window:?} -> {after:?}"
            );
            assert!((after.size() - window.size()).length() < 0.5, "orbit resized the picker");
            assert_eq!(picker.selected, Some(asset));
            assert_eq!(picker.take_preview(), None, "orbiting must not apply the material");
        }
    }

    #[test]
    fn construction_bom_selector_keeps_the_magic_uuid_and_resets_for_an_ordinary_texture() {
        let ctx = egui::Context::default();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("Texture", BLANK_TEXTURE, None, true);
        let mut labels = HashMap::new();
        for n in 0..5 {
            labels = frame(&ctx, &mut picker, &mut world, n as f64 / 60.0, vec![]);
        }
        click(&ctx, &mut picker, &mut world, 1.0, labels[aurora_i18n::tr!("picker-bom")]);
        labels = frame(&ctx, &mut picker, &mut world, 1.1, vec![]);
        let (name, magic) = bom_choices()[0];
        click(&ctx, &mut picker, &mut world, 1.2, labels[name]);
        assert_eq!(picker.selected, Some(magic));
        assert_eq!(picker.take_preview(), Some(magic));
        assert_eq!(picker.uuid_text, magic.to_string());
        assert_eq!(
            picker.preview_texture(),
            Some(magic),
            "editing previews show the coloured BAKED_* reference image"
        );
        labels = frame(&ctx, &mut picker, &mut world, 1.3, vec![]);
        assert!(labels.contains_key(name));
        assert!(
            picker.wanted_images.contains(&magic),
            "request the BAKED_* image, including without an avatar bake"
        );
        click(&ctx, &mut picker, &mut world, 1.4, labels[aurora_i18n::tr!("common-blank")]);
        labels = frame(&ctx, &mut picker, &mut world, 1.5, vec![]);
        assert!(labels.contains_key(aurora_i18n::tr!("picker-bom")));
        assert_eq!(picker.selected, Some(BLANK_TEXTURE));
    }

    #[test]
    fn local_tab_filters_by_type_collapses_and_previews_a_real_click() {
        for materials in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let root = Uuid::from_u128(1);
            world.inventory.root = root;
            world.inventory.folders.insert(
                root,
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id: root,
                        ..Default::default()
                    },
                    state: crate::world::inventory::FetchState::Fetched,
                    children: Vec::new(),
                    items: vec![Uuid::from_u128(20)],
                    library: false,
                },
            );
            world.inventory.items.insert(
                Uuid::from_u128(20),
                aurora_net::inventory::InvItem {
                    id: Uuid::from_u128(20),
                    parent: root,
                    asset_id: Uuid::from_u128(21),
                    inv_type: if materials { INV_MATERIAL } else { INV_TEXTURE },
                    name: "Inventory asset".into(),
                    owner_mask: actions::COPY,
                    ..Default::default()
                },
            );
            for (id, name, material) in [
                (10, "A texture", false),
                (11, "B texture", false),
                (12, "A material", true),
                (13, "B material", true),
            ] {
                world.local_assets.insert(Uuid::from_u128(id), (name.into(), material));
            }
            let mut picker = TexturePicker::default();
            if materials {
                picker.open_materials("Material", Uuid::nil());
            } else {
                picker.open_with_defaults("Texture", Uuid::nil(), None, false);
            }
            picker.allow_local = true;
            picker.source = 1;
            let folder = aurora_i18n::tr!("ui-texture-picker-local-files");
            let inventory = aurora_i18n::tr!("common-my-inventory");
            let (first, second, excluded, asset) = if materials {
                ("A material", "B material", "A texture", 12)
            } else {
                ("A texture", "B texture", "A material", 10)
            };
            let mut labels = HashMap::new();
            for n in 0..5 {
                labels = frame(&ctx, &mut picker, &mut world, n as f64 / 60.0, vec![]);
            }
            // the lower one: the tab has the folder's name in some languages
            let folder_at = texts(&ctx, &mut picker, &mut world, 0.5, vec![])
                .into_iter()
                .filter(|(text, _)| text == folder)
                .map(|(_, pos)| pos)
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .expect("the folder's row");
            assert!(folder_at.y < labels[first].y);
            assert!(labels[first].y < labels[second].y);
            assert!(!labels.contains_key(inventory));
            assert!(!labels.contains_key(excluded));
            click(&ctx, &mut picker, &mut world, 1.0, labels[first]);
            assert_eq!(picker.selected, Some(Uuid::from_u128(asset)));
            assert_eq!(picker.selected_item, None);
            assert_eq!(picker.take_preview(), Some(Uuid::from_u128(asset)));
            assert!(picker.open);
            click(&ctx, &mut picker, &mut world, 2.0, folder_at);
            labels = frame(&ctx, &mut picker, &mut world, 2.1, vec![]);
            assert!(!labels.contains_key(second));
            assert!(!labels.contains_key(inventory));
            picker.filter = "B".into();
            labels = frame(&ctx, &mut picker, &mut world, 3.0, vec![]);
            assert!(labels.contains_key(second));
            assert!(!labels.contains_key(excluded));
            picker.filter.clear();
            labels = frame(&ctx, &mut picker, &mut world, 4.0, vec![]);
            assert!(!labels.contains_key(second));
            world.local_assets.clear();
            labels = frame(&ctx, &mut picker, &mut world, 5.0, vec![]);
            assert!(!labels.contains_key(inventory));
            picker.allow_local = false;
            // only the tab may still say the folder's name
            let left = texts(&ctx, &mut picker, &mut world, 6.0, vec![]);
            assert_eq!(
                left.iter().filter(|(text, _)| text == folder).count(),
                usize::from(folder == aurora_i18n::tr!("picker-local-tab"))
            );
        }
    }

    #[test]
    fn local_tab_buttons_add_remove_and_upload_local_files() {
        for materials in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let local = Uuid::from_u128(10);
            world.local_assets.insert(local, ("Local file".into(), materials));
            let mut picker = TexturePicker::default();
            if materials {
                picker.open_materials("Material", Uuid::nil());
            } else {
                picker.open_with_defaults("Texture", Uuid::nil(), None, false);
            }
            picker.allow_local = true;
            picker.source = 1;
            let (add, remove, upload) = (
                aurora_i18n::tr!("common-add"),
                aurora_i18n::tr!("common-remove"),
                aurora_i18n::tr!("import-upload"),
            );
            let mut labels = HashMap::new();
            for n in 0..5 {
                labels = frame(&ctx, &mut picker, &mut world, n as f64 / 60.0, vec![]);
            }
            // Remove and Upload wait for a local file to be chosen.
            assert!(labels["Local file"].y < labels[add].y);
            click(&ctx, &mut picker, &mut world, 1.0, labels[remove]);
            click(&ctx, &mut picker, &mut world, 1.1, labels[upload]);
            assert!(world.local_asset_requests.is_empty());
            click(&ctx, &mut picker, &mut world, 1.2, labels[add]);
            assert_eq!(world.local_asset_requests, vec![LocalAssetRequest::Add { materials }]);
            world.local_asset_requests.clear();
            click(&ctx, &mut picker, &mut world, 2.0, labels["Local file"]);
            assert_eq!(picker.selected, Some(local));
            click(&ctx, &mut picker, &mut world, 3.0, labels[upload]);
            assert_eq!(world.local_asset_requests, vec![LocalAssetRequest::Upload(local)]);
            world.local_asset_requests.clear();
            click(&ctx, &mut picker, &mut world, 4.0, labels[remove]);
            assert_eq!(world.local_asset_requests, vec![LocalAssetRequest::Remove(local)]);
            assert_eq!(picker.selected, None);
            // The other tabs keep the list's full height.
            picker.source = 0;
            labels = frame(&ctx, &mut picker, &mut world, 5.0, vec![]);
            assert!(!labels.contains_key(add));
        }
    }

    #[test]
    fn texture_uuid_uses_the_shared_asset_rule_and_resolves_links() {
        let mut inv = Inventory::default();
        let agent = Uuid::from_u128(91);
        inv.owner = agent;
        let item = Uuid::from_u128(92);
        let link = Uuid::from_u128(93);
        let asset = Uuid::from_u128(96);
        let full = actions::COPY | actions::MODIFY | actions::TRANSFER;
        inv.items.insert(
            item,
            aurora_net::inventory::InvItem {
                id: item,
                owner: agent,
                asset_id: asset,
                owner_mask: full,
                ..Default::default()
            },
        );
        inv.items.insert(
            link,
            aurora_net::inventory::InvItem {
                owner: agent,
                id: link,
                asset_type: 24,
                asset_id: item,
                owner_mask: full,
                ..Default::default()
            },
        );
        assert_eq!(inventory_asset(&inv, link, false), Some(asset));
        assert!(actions::asset_uuid_shown(&inv, asset));
        for missing in [actions::COPY, actions::MODIFY, actions::TRANSFER] {
            inv.items.get_mut(&item).unwrap().owner_mask = full & !missing;
            assert!(!actions::asset_uuid_shown(&inv, asset));
        }
        let original = inv.items.get_mut(&item).unwrap();
        original.owner_mask = full;
        original.owner = Uuid::from_u128(94);
        assert!(!actions::asset_uuid_shown(&inv, asset), "someone else's item");
        inv.items.get_mut(&item).unwrap().everyone_mask = full;
        assert!(actions::asset_uuid_shown(&inv, asset));
        inv.items.remove(&item);
        assert!(!actions::asset_uuid_shown(&inv, asset));
    }

    #[test]
    fn texture_uuid_masks_unknown_assets_without_changing_selection_or_user_input() {
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let hidden = Uuid::from_u128(95);
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("test", hidden, None, true);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string());
        assert_eq!(picker.selected, Some(hidden));
        picker.uuid_text = "user supplied".into();
        picker.uuid_from_user = true;
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, "user supplied");
        picker.select(hidden, None, false);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string());
        picker.select(BLANK_TEXTURE, None, true);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, BLANK_TEXTURE.to_string());
    }

    #[test]
    fn texture_uuid_refreshes_permissions_without_applying_or_replacing_the_selection() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(0xa9e7);
        world.inventory.owner = world.agent_id;
        let asset = Uuid::from_u128(0x1943);
        let mut item = aurora_net::inventory::InvItem {
            owner: Uuid::from_u128(0xa9e7),
            id: Uuid::from_u128(0x1944),
            asset_id: asset,
            owner_mask: actions::FULL,
            ..Default::default()
        };
        world.inventory.add_items(vec![item.clone()]);
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("Texture", asset, None, true);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, asset.to_string());
        for missing in [actions::COPY, actions::MODIFY, actions::TRANSFER] {
            item.owner_mask = actions::FULL & !missing;
            world.inventory.add_items(vec![item.clone()]);
            picker.refresh_uuid_text(&world);
            assert_eq!(picker.uuid_text, Uuid::nil().to_string());
            assert_eq!(picker.selected, Some(asset));
            assert_eq!(picker.take_preview(), None, "masking cannot apply a different texture");
            item.owner_mask = actions::FULL;
            world.inventory.add_items(vec![item.clone()]);
            picker.refresh_uuid_text(&world);
            assert_eq!(picker.uuid_text, asset.to_string());
        }
        world.inventory.remove(&[item.id]);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string());
        assert_eq!(picker.selected, Some(asset));
    }

    #[test]
    fn texture_uuid_builtin_and_local_exceptions_do_not_authorize_other_assets() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let local = Uuid::from_u128(0x1945);
        let unknown = Uuid::from_u128(0x1946);
        let mut picker = TexturePicker::default();
        picker.open_materials("Material", local);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string());
        world.local_assets.insert(local, ("Local preview".into(), true));
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, local.to_string());
        world.local_assets.remove(&local);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string(), "local removal needs no inventory change");
        for asset in [BLANK_TEXTURE, TRANSPARENT_TEXTURE, BLANK_MATERIAL, aurora_prim::te::DEFAULT_TEXTURE]
            .into_iter()
            .chain(crate::scene::avatar::BAKES.iter().map(|(_, _, id)| *id))
        {
            picker.select(asset, None, true);
            picker.refresh_uuid_text(&world);
            assert_eq!(picker.uuid_text, asset.to_string());
            assert_eq!(picker.take_preview(), Some(asset));
        }
        picker.select(unknown, None, false);
        picker.refresh_uuid_text(&world);
        assert_eq!(picker.uuid_text, Uuid::nil().to_string());
        assert_eq!(picker.selected, Some(unknown));
    }

    #[test]
    fn texture_uuid_field_copies_zeros_and_preserves_user_input_until_a_new_choice() {
        for materials in [false, true] {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let hidden = Uuid::from_u128(0x1947);
            let pasted = Uuid::from_u128(0x1948);
            let mut picker = TexturePicker::default();
            if materials {
                picker.open_materials("Material", hidden);
            } else {
                picker.open_with_defaults("Texture", hidden, None, true);
            }
            let mut ui = PickerUi::new();
            let draw = |picker: &mut TexturePicker, world: &mut World, ctx: &egui::Context, p: &Palette| {
                picker.show(ctx, p, world, &HashMap::new());
            };
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            let zeros = Uuid::nil().to_string();
            assert!(ui.labels.contains_key(&zeros));
            assert!(!ui.labels.contains_key(&hidden.to_string()));
            assert_eq!(picker.selected, Some(hidden));
            ui.click(&zeros, |ctx, p| draw(&mut picker, &mut world, ctx, p));
            let select_all = || egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                },
            };
            ui.frame(vec![select_all(), egui::Event::Copy], |ctx, p| {
                draw(&mut picker, &mut world, ctx, p)
            });
            assert_eq!(ui.copied.last(), Some(&zeros));
            ui.frame(vec![egui::Event::Paste(pasted.to_string())], |ctx, p| {
                draw(&mut picker, &mut world, ctx, p)
            });
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert_eq!(picker.uuid_text, pasted.to_string());
            assert_eq!(picker.selected, Some(pasted));
            ui.frame(vec![select_all(), egui::Event::Paste("partial uuid".into())], |ctx, p| {
                draw(&mut picker, &mut world, ctx, p)
            });
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert_eq!(picker.uuid_text, "partial uuid");
            assert!(picker.uuid_error);
            assert_eq!(picker.selected, Some(pasted));
            picker.select(pasted, None, false);
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert_eq!(picker.uuid_text, zeros, "reselecting the same asset clears the manual exception");
            picker.open_with_defaults("Reopened", hidden, None, true);
            ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
            assert_eq!(picker.uuid_text, zeros);
        }
    }

    #[test]
    fn inventory_links_resolve_assets_and_a_null_material_is_blank() {
        let mut inv = Inventory {
            owner: Uuid::from_u128(0xa9e7),
            ..Default::default()
        };
        let texture = Uuid::from_u128(1);
        let asset = Uuid::from_u128(2);
        let link = Uuid::from_u128(3);
        let material = Uuid::from_u128(4);
        for item in [
            aurora_net::inventory::InvItem {
                owner: Uuid::from_u128(0xa9e7),
                id: texture,
                asset_id: asset,
                inv_type: INV_TEXTURE,
                ..Default::default()
            },
            aurora_net::inventory::InvItem {
                owner: Uuid::from_u128(0xa9e7),
                id: link,
                asset_id: texture,
                asset_type: 24,
                inv_type: INV_TEXTURE,
                ..Default::default()
            },
            aurora_net::inventory::InvItem {
                owner: Uuid::from_u128(0xa9e7),
                id: material,
                inv_type: INV_MATERIAL,
                ..Default::default()
            },
        ] {
            inv.items.insert(item.id, item);
        }
        assert_eq!(inventory_asset(&inv, link, false), Some(asset));
        assert_eq!(inventory_asset(&inv, material, true), Some(BLANK_MATERIAL));
        assert_eq!(inventory_asset(&inv, material, false), None);
        inv.items.get_mut(&texture).unwrap().asset_id = Uuid::nil();
        assert_eq!(inventory_asset(&inv, link, false), None);
        // Firestorm defers no-copy inventory textures until OK; links must
        // check the original item's rights, and library textures can preview.
        assert!(!can_preview(&inv, link));
        inv.items.get_mut(&texture).unwrap().owner_mask = actions::COPY;
        assert!(can_preview(&inv, link));
        inv.items.get_mut(&texture).unwrap().owner_mask = 0;
        let library = Uuid::from_u128(5);
        inv.items.get_mut(&texture).unwrap().parent = library;
        inv.folders.insert(
            library,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: library,
                    ..Default::default()
                },
                children: vec![],
                items: vec![texture],
                state: crate::world::inventory::FetchState::Fetched,
                library: true,
            },
        );
        assert!(can_preview(&inv, link));
    }

    #[test]
    fn current_picker_item_is_visible_after_reopening_from_another_source() {
        for materials in [false, true] {
            for source in [0, 2] {
                let mut ui = PickerUi::new();
                let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
                world.inventory.root = Uuid::from_u128(1);
                world.inventory.created_folders(
                    [(1, 0, "Inventory"), (2, 1, "#Aurora"), (3, 2, "Aurora Library")]
                        .into_iter()
                        .map(|(id, parent, name)| aurora_net::inventory::InvFolder {
                            id: Uuid::from_u128(id),
                            parent: Uuid::from_u128(parent),
                            name: name.into(),
                            type_default: -1,
                            ..Default::default()
                        })
                        .collect(),
                );
                for folder in world.inventory.folders.values_mut() {
                    folder.state = crate::world::inventory::FetchState::Fetched;
                }
                let parent = Uuid::from_u128(if source == 0 { 1 } else { 3 });
                world.inventory.add_items(
                    (0..100)
                        .map(|i| aurora_net::inventory::InvItem {
                            id: Uuid::from_u128(100 + i),
                            asset_id: Uuid::from_u128(1000 + i),
                            parent,
                            inv_type: if materials { INV_MATERIAL } else { INV_TEXTURE },
                            asset_type: if materials { 57 } else { 0 },
                            name: format!("Resource {i:03}"),
                            owner_mask: actions::COPY,
                            ..Default::default()
                        })
                        .collect(),
                );
                let mut picker = TexturePicker::default();
                for i in [99, 0] {
                    // Reopening must reveal a row outside the old viewport,
                    // even after the previous session used the Local tab.
                    picker.source = 1;
                    let asset = Uuid::from_u128(1000 + i);
                    if materials {
                        picker.open_materials("Material", asset);
                    } else {
                        picker.open("Texture", asset);
                    }
                    ui.settle(|ctx, p| {
                        assert_eq!(picker.show_live(ctx, p, &mut world, &HashMap::new()), None);
                    });
                    assert_eq!(picker.source, source);
                    assert_eq!(picker.selected_item, Some(Uuid::from_u128(100 + i)));
                    let (row, clip) = ui
                        .ctx
                        .data(|data| data.get_temp::<(egui::Rect, egui::Rect)>(egui::Id::unique("picker_selected_row")))
                        .expect("current item must be drawn and selected");
                    assert!(clip.contains(row.center()), "current item must be inside the picker viewport");
                    assert!(picker.take_preview().is_none(), "revealing a value must not edit the face");
                }
            }
        }
    }

    #[test]
    fn clearing_picker_search_keeps_the_clicked_resource_visible() {
        for materials in [false, true] {
            for source in [0, 1, 2] {
                for key in [Some(egui::Key::Delete), Some(egui::Key::Backspace), None] {
                    let mut ui = PickerUi::new();
                    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
                    world.agent_id = Uuid::from_u128(0xa9e7);
                    world.inventory.owner = world.agent_id;
                    world.inventory.root = Uuid::from_u128(1);
                    let parent = if source == 2 { 3 } else { 1 };
                    world.inventory.created_folders(
                        [
                            (1, 0, "Inventory"),
                            (2, 1, "#Aurora"),
                            (3, 2, "Aurora Library"),
                            (4, parent, "Resources"),
                            (5, parent, "Unrelated"),
                            (6, 4, "Nested"),
                        ]
                        .into_iter()
                        .map(|(id, parent, name)| aurora_net::inventory::InvFolder {
                            id: Uuid::from_u128(id),
                            parent: Uuid::from_u128(parent),
                            name: name.into(),
                            type_default: -1,
                            ..Default::default()
                        })
                        .collect(),
                    );
                    for folder in world.inventory.folders.values_mut() {
                        folder.state = crate::world::inventory::FetchState::Fetched;
                    }
                    world.inventory.add_items(
                        (0..100)
                            .map(|i| aurora_net::inventory::InvItem {
                                owner: Uuid::from_u128(0xa9e7),
                                id: Uuid::from_u128(100 + i),
                                asset_id: Uuid::from_u128(1000 + i),
                                parent: Uuid::from_u128(6),
                                inv_type: if materials { INV_MATERIAL } else { INV_TEXTURE },
                                asset_type: if materials { 57 } else { 0 },
                                name: format!("Resource {i:03}"),
                                owner_mask: actions::COPY,
                                ..Default::default()
                            })
                            .collect(),
                    );
                    // A second inventory item for the same asset must not
                    // replace the exact row chosen in the search results.
                    let mut duplicate = world.inventory.items[&Uuid::from_u128(199)].clone();
                    duplicate.id = Uuid::from_u128(10);
                    duplicate.parent = Uuid::from_u128(parent);
                    duplicate.name = "Duplicate asset".into();
                    world.inventory.add_items(vec![duplicate]);
                    if source == 1 {
                        world
                            .local_assets
                            .extend((0..100).map(|i| (Uuid::from_u128(2000 + i), (format!("Resource {i:03}"), materials))));
                    }
                    let mut picker = TexturePicker::default();
                    if materials {
                        picker.open_materials("Material", Uuid::nil());
                    } else {
                        picker.open("Texture", Uuid::nil());
                    }
                    picker.allow_local = true;
                    picker.source = source;
                    picker.local_open[0] = false;
                    let applied = std::cell::RefCell::new(Vec::new());
                    let draw = |picker: &mut TexturePicker, world: &mut World, ctx: &egui::Context, p: &Palette| {
                        if let Some(asset) = picker.show_live(ctx, p, world, &HashMap::new()) {
                            applied.borrow_mut().push(asset);
                        }
                    };
                    ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
                    let (field, rect) = ui.ctx.data(|data| {
                        data.get_temp::<(egui::Id, egui::Rect)>(egui::Id::unique("picker_search_field"))
                            .unwrap()
                    });
                    ui.ctx.memory_mut(|memory| memory.request_focus(field));
                    ui.frame(vec![egui::Event::Text("Resource 099".into())], |ctx, p| {
                        draw(&mut picker, &mut world, ctx, p)
                    });
                    ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
                    assert_eq!(picker.filter, "Resource 099");
                    assert!(!picker.tree.state.is_open(Uuid::from_u128(4), 0));
                    ui.click("Resource 099", |ctx, p| draw(&mut picker, &mut world, ctx, p));
                    ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
                    let selected = Uuid::from_u128(if source == 1 { 2099 } else { 1099 });
                    assert_eq!(picker.selected, Some(selected));
                    assert_eq!(*applied.borrow(), vec![selected]);
                    if let Some(key) = key {
                        ui.ctx.memory_mut(|memory| memory.request_focus(field));
                        ui.frame(
                            vec![
                                egui::Event::Key {
                                    key: egui::Key::A,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers {
                                        ctrl: true,
                                        command: true,
                                        ..Default::default()
                                    },
                                },
                                egui::Event::Key {
                                    key,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ],
                            |ctx, p| draw(&mut picker, &mut world, ctx, p),
                        );
                    } else {
                        assert!(
                            ui.ctx.read_response(field.with("clear")).is_some(),
                            "filled search has a clear button"
                        );
                        ui.labels.insert("clear search".into(), rect.right_center() - Vec2::new(10.0, 0.0));
                        ui.click("clear search", |ctx, p| draw(&mut picker, &mut world, ctx, p));
                    }
                    ui.settle(|ctx, p| draw(&mut picker, &mut world, ctx, p));
                    assert!(picker.filter.is_empty(), "source={source}, key={key:?}");
                    assert!(
                        ui.ctx.read_response(field.with("clear")).is_none(),
                        "empty search has no clear button"
                    );
                    assert_eq!(picker.source, source);
                    assert_eq!(picker.selected, Some(selected));
                    assert_eq!(picker.selected_item, (source != 1).then_some(Uuid::from_u128(199)));
                    let (row, clip) = ui.ctx.data(|data| {
                        data.get_temp::<(egui::Rect, egui::Rect)>(egui::Id::unique("picker_selected_row"))
                            .expect("the selected resource must still be drawn")
                    });
                    assert!(
                        clip.contains(row.center()),
                        "source={source}, key={key:?}: {row:?} outside {clip:?}"
                    );
                    assert!(
                        !picker.tree.state.is_open(Uuid::from_u128(5), 0),
                        "unrelated folders stay collapsed"
                    );
                    assert_eq!(
                        *applied.borrow(),
                        vec![selected],
                        "clearing the filter must not apply another resource"
                    );
                }
            }
        }
    }

    #[test]
    fn open_texture_and_material_selectors_follow_live_inventory_sort_in_search_and_aurora() {
        use super::super::inventory::view::{Sort, set_picker_sort};
        for (materials, source) in [false, true]
            .into_iter()
            .flat_map(|materials| [0, 2].map(move |source| (materials, source)))
        {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let root = Uuid::from_u128(1);
            world.inventory.root = root;
            let parent = if source == 0 { root } else { Uuid::from_u128(3) };
            world.inventory.created_folders(
                [(1, 0, "Inventory"), (2, 1, "#Aurora"), (3, 2, "Aurora Library")]
                    .into_iter()
                    .map(|(id, parent, name)| aurora_net::inventory::InvFolder {
                        id: Uuid::from_u128(id),
                        parent: Uuid::from_u128(parent),
                        name: name.into(),
                        type_default: -1,
                        ..Default::default()
                    })
                    .collect(),
            );
            for folder in world.inventory.folders.values_mut() {
                folder.state = crate::world::inventory::FetchState::Fetched;
            }
            world.inventory.add_items(
                [("Texture 10", 200), ("texture 2", 100)]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, date))| aurora_net::inventory::InvItem {
                        id: Uuid::from_u128(10 + i as u128),
                        asset_id: Uuid::from_u128(110 + i as u128),
                        parent,
                        name: name.into(),
                        created_at: date,
                        inv_type: if materials { INV_MATERIAL } else { INV_TEXTURE },
                        ..Default::default()
                    })
                    .collect(),
            );
            let mut picker = TexturePicker::default();
            if materials {
                picker.open_materials("Material", Uuid::nil());
            } else {
                picker.open("Texture", Uuid::nil());
            }
            picker.source = source;
            // Exercise the same picker while open, both filtered and browsing.
            for (i, (by_date, query)) in [(false, ""), (true, ""), (true, "texture"), (false, "texture"), (true, "")]
                .into_iter()
                .enumerate()
            {
                set_picker_sort(
                    &ctx,
                    Sort {
                        by_date,
                        ..Default::default()
                    },
                );
                picker.filter = query.into();
                let mut labels = HashMap::new();
                for pass in 0..3 {
                    labels = frame(&ctx, &mut picker, &mut world, (i * 3 + pass) as f64 / 60.0, vec![]);
                }
                assert_eq!(
                    labels["Texture 10"].y < labels["texture 2"].y,
                    by_date,
                    "materials={materials}, query={query}"
                );
            }
        }
    }

    #[test]
    fn portrait_picker_stays_bounded_with_long_names_empty_inventory_and_material_controls() {
        let p = crate::theme::Theme::default().palette();
        for (mode, font_scale) in (0..3).flat_map(|mode| [1.0, 2.0].map(move |scale| (mode, scale))) {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, font_scale);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let asset = Uuid::from_u128(1);
            let root = Uuid::from_u128(2);
            world.inventory.root = root;
            world.inventory.folders.insert(
                root,
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id: root,
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: vec![asset],
                    state: crate::world::inventory::FetchState::Fetched,
                    library: false,
                },
            );
            if mode != 0 {
                world.inventory.items.insert(
                    asset,
                    aurora_net::inventory::InvItem {
                        id: asset,
                        parent: root,
                        asset_id: asset,
                        inv_type: if mode == 2 { INV_MATERIAL } else { INV_TEXTURE },
                        name: "A very long texture name with many details ".repeat(30),
                        ..Default::default()
                    },
                );
            }
            let mut picker = TexturePicker::default();
            if mode == 2 {
                picker.open_materials("Material", asset);
            } else {
                picker.open_with_defaults("Texture", asset, Some(asset), true);
            }
            picker.allow_local = true;
            if mode != 0 {
                world
                    .local_assets
                    .insert(Uuid::from_u128(3), ("A very long local file name ".repeat(30), mode == 2));
            }
            let mut initial = None;
            for frame in 0..180 {
                if frame == 60 || frame == 120 {
                    world.inventory.folders.get_mut(&root).unwrap().state = if frame == 60 {
                        crate::world::inventory::FetchState::Fetching
                    } else {
                        crate::world::inventory::FetchState::Fetched
                    };
                    world.inventory.generation += 1;
                }
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |_| {
                        picker.show(&ctx, &p, &mut world, &HashMap::new());
                    },
                );
                output.textures_delta.clear();
                let rect = ctx.memory(|m| m.area_rect(egui::Id::unique("texture_picker"))).unwrap();
                assert!(rect.width() < 350.0, "mode {mode}, frame {frame}: {rect:?}");
                assert!(rect.height() < 790.0, "mode {mode}, frame {frame}: {rect:?}");
                if frame == 20 {
                    assert!(rect.height() >= 720.0, "portrait default: mode {mode}: {rect:?}");
                    initial = Some(rect);
                }
                if frame > 20 {
                    assert!(
                        (rect.height() - initial.unwrap().height()).abs() < 0.5,
                        "unstable height: mode {mode}, frame {frame}: {rect:?}"
                    );
                    assert!(
                        (rect.width() - initial.unwrap().width()).abs() < 0.5,
                        "mode {mode}, frame {frame}: {rect:?}"
                    );
                }
            }

            // A user can still resize the portrait picker and reopen it without
            // having the new default applied over their choice again.
            widgets::size_floater(&ctx, "texture_picker", Vec2::new(400.0, 600.0));
            for n in 180..190 {
                frame(&ctx, &mut picker, &mut world, n as f64 / 60.0, vec![]);
            }
            let resized = ctx.memory(|m| m.area_rect(egui::Id::unique("texture_picker"))).unwrap();
            assert!(resized.width() > initial.unwrap().width());
            assert!(resized.height() < initial.unwrap().height());
            if mode == 2 {
                picker.open_materials("Material", asset);
            } else {
                picker.open_with_defaults("Texture", asset, Some(asset), true);
            }
            for n in 190..200 {
                frame(&ctx, &mut picker, &mut world, n as f64 / 60.0, vec![]);
            }
            let reopened = ctx.memory(|m| m.area_rect(egui::Id::unique("texture_picker"))).unwrap();
            assert!((reopened.width() - resized.width()).abs() < 0.5, "resized width lost: {reopened:?}");
            assert!(
                (reopened.height() - resized.height()).abs() < 0.5,
                "resized height lost: {reopened:?}"
            );
        }
    }

    #[test]
    fn creator_picker_remembers_local_across_instances_and_respects_disallowed_local() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("Texture", Uuid::nil(), None, false);
        picker.allow_local = true;
        let mut labels = HashMap::new();
        for i in 0..5 {
            labels = frame(&ctx, &mut picker, &mut world, i as f64 / 60.0, vec![]);
        }
        click(&ctx, &mut picker, &mut world, 1.0, labels[aurora_i18n::tr!("picker-local-tab")]);
        assert_eq!(picker.source, 1);
        for (cycle, (materials, allowed, expected)) in [(false, true, 1), (false, false, 0), (true, true, 1)].into_iter().enumerate() {
            let mut reopened = TexturePicker::default();
            if materials {
                reopened.open_materials("Material", Uuid::nil());
            } else {
                reopened.open("Texture", Uuid::nil());
            }
            reopened.allow_local = allowed;
            for i in 0..4 {
                frame(&ctx, &mut reopened, &mut world, 2.0 + cycle as f64 + i as f64 / 60.0, vec![]);
            }
            assert_eq!(reopened.source, expected);
            assert!(reopened.take_preview().is_none());
        }
    }

    #[test]
    fn creator_picker_newest_sort_is_independent_of_names_and_can_switch_to_name() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for (n, name) in [(1, "A old"), (2, "Z new")] {
            let id = Uuid::from_u128(n);
            world.local_assets.insert(id, (name.into(), false));
            world.local_asset_order.insert(id, n as usize);
        }
        let mut picker = TexturePicker::default();
        picker.open_with_defaults("Texture", Uuid::nil(), None, false);
        picker.allow_local = true;
        picker.source = 1;
        let mut labels = HashMap::new();
        for i in 0..5 {
            labels = frame(&ctx, &mut picker, &mut world, i as f64 / 60.0, vec![]);
        }
        assert!(labels["Z new"].y < labels["A old"].y);
        click(&ctx, &mut picker, &mut world, 1.0, labels[aurora_i18n::tr!("picker-local-name")]);
        labels = frame(&ctx, &mut picker, &mut world, 1.2, vec![]);
        assert!(labels["A old"].y < labels["Z new"].y);
    }
}
