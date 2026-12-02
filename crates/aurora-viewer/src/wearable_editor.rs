// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h,
//   llappearance/llwearable.cpp, llappearance/llwearable.h,
//   llinventory/llinventory.cpp, newview/llagentwearables.cpp,
//   newview/lllocalbitmaps.cpp, newview/llpaneleditwearable.cpp,
//   newview/llpaneleditwearable.h, newview/lltexturectrl.cpp,
//   newview/lltexturectrl.h, newview/llviewerwearable.cpp,
//   newview/llviewerwearable.h, newview/llwearablelist.cpp
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/panel_edit_wearable.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Skin, hair, eyes and system clothing editing. Behaviour follows
//! LLPanelEditWearable / LLViewerWearable (indra/newview): edit a worn
//! original, preserve its complete asset and acknowledge saves before rewearing.
pub(crate) mod bake;
pub mod catalog;
mod masks;
pub mod preview;
#[cfg(test)]
pub(crate) mod tests;
use crate::{shape_editor::Draft, world::World};
use aurora_assets::wearable::Wearable;
use aurora_net::{NetCommand, inventory::InvItem};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

pub fn supported(item: &InvItem) -> bool {
    matches!((item.asset_type, item.flags & 0xff), (13, 1..=3) | (5, 4..=14 | 16))
}

pub fn worn(world: &World, item: Uuid) -> bool {
    crate::world::appearance::cof(&world.inventory).is_some_and(|cof| {
        crate::world::appearance::folder_links(&world.inventory, cof)
            .iter()
            .any(|link| !link.folder && link.target == item)
    })
}

pub fn slots(kind: u8) -> &'static [u32] {
    match kind {
        1 => &[0, 5, 6],
        2 => &[4],
        3 => &[3],
        4 => &[1],
        5 => &[2],
        6 => &[7],
        7 => &[12],
        8 => &[13, 14],
        9 => &[15],
        10 => &[16],
        11 => &[17],
        12 => &[18],
        13 => &[21, 22, 23, 24, 25],
        14 => &[26, 27, 28],
        16 => &[29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39],
        _ => &[],
    }
}

pub fn color_params(kind: u8) -> Option<[i32; 3]> {
    // LLAvatarAppearance::teToColorParams. A jacket, tattoo or universal
    // layer shares one tint across its texture slots.
    Some(match kind {
        4 => [803, 804, 805],
        5 => [806, 807, 808],
        6 => [812, 813, 817],
        7 => [818, 819, 820],
        8 => [834, 835, 836],
        9 => [827, 829, 830],
        10 => [821, 822, 823],
        11 => [824, 825, 826],
        12 => [921, 922, 923],
        14 => [1071, 1072, 1073],
        16 => [1238, 1239, 1240],
        _ => return None,
    })
}

fn texture_allowed(world: &World, draft: &Draft, texture: Uuid) -> bool {
    // LLPanelEditWearable / LLWearable::exportStream permit saving local
    // bitmap references too. Saving a wearable does not upload its images.
    if let Some((_, material)) = world.local_assets.get(&texture) {
        return !material;
    }
    // Predefined built-in textures (LLFloaterTexturePicker::onBtnBlank, onBtnTransparent,
    // get_is_predefined_texture, indra/newview/lltexturectrl.cpp) are available to any wearable
    // without requiring an inventory item.
    if texture == aurora_prim::te::BLANK_TEXTURE || texture == aurora_prim::te::TRANSPARENT_TEXTURE {
        return true;
    }
    // init_texture_ctrl (indra/newview/llpaneleditwearable.cpp) sets both
    // filter masks of the wearable swatches to PERM_NONE, so
    // LLTextureCtrl::allowDrop takes any texture the agent has, whatever
    // its Copy, Modify or Transfer rights: worn layers routinely use no-copy
    // or no-transfer textures. The texture must still be an inventory
    // texture or snapshot (never a typed id), and its asset id is only
    // stored in the wearable, never shown.
    let kind = draft.edited.kind;
    texture == crate::world::inventory::wearable::default_texture(kind)
        || texture.is_nil() && matches!(kind, 1 | 13 | 14 | 16)
        || texture == crate::scene::avatar::IMG_INVISIBLE && kind == 13
        || world
            .inventory
            .items
            .values()
            .any(|item| matches!(item.asset_type, 0 | 15) && item.asset_id == texture)
}

/// The texture an inventory entry dragged onto a texture swatch carries: a
/// texture or a snapshot, through its link (LLTextureCtrl::handleDragAndDrop,
/// indra/newview/lltexturectrl.cpp, takes DAD_TEXTURE cargo). Folders and
/// other assets give nothing.
pub fn dragged_texture(world: &World, item: Uuid) -> Option<Uuid> {
    let id = crate::world::inventory::actions::original(&world.inventory, item)?;
    world
        .inventory
        .items
        .get(&id)
        .filter(|item| matches!(item.asset_type, 0 | 15))
        .map(|item| item.asset_id)
}

/// Whether a swatch accepts `texture` now: the same rules as the picker
/// (LLTextureCtrl::allowDrop refuses a disabled control), so the drop
/// highlight never promises what `State::set_texture` then refuses.
pub fn accepts_texture(world: &World, draft: &Draft, slot: u32, texture: Uuid) -> bool {
    draft.pending.is_none() && draft.can_modify(world) && slots(draft.edited.kind).contains(&slot) && texture_allowed(world, draft, texture)
}

/// The bytes an inventory item's name keeps: DB_INV_ITEM_NAME_STR_LEN
/// (LLInventoryObject::correctInventoryName), the `max_length_bytes` of the
/// editor's name field (panel_edit_wearable.xml).
pub const NAME_BYTES: usize = 63;

/// Whether the name field may rename the edited item. Firestorm's editor
/// asks for the modify right (LLPermissions::allowModifyBy, read here by
/// `Draft::can_modify`); Aurora also asks for the inventory's own Rename
/// rule (`actions::renameable`, after LLItemBridge::isItemRenameable,
/// indra/newview/llinventorybridge.cpp), so the editor is no side route
/// around it. Stricter than Firestorm: a Library item, or one still in
/// Received Items, keeps its name whatever its rights.
pub fn can_rename(world: &World, draft: &Draft) -> bool {
    draft.can_modify(world) && crate::world::inventory::actions::renameable(&world.inventory, draft.item.id)
}

/// The item's name now: the inventory's, which a rename there changes
/// while the editor is open; the loaded item's when it is gone.
pub fn current_name<'a>(world: &'a World, draft: &'a Draft) -> &'a str {
    world
        .inventory
        .items
        .get(&draft.item.id)
        .map_or(&draft.item.name, |item| &item.name)
}

/// The name Save gives the item, from what the name field holds.
/// LLAgentWearables::saveWearable renames when the new name is not empty
/// and not the current one (`name_changed`), and the item update corrects
/// it (LLInventoryObject::correctInventoryName, indra/llinventory/
/// llinventory.cpp): trimmed, within [`NAME_BYTES`] bytes. `Ok(None)` keeps
/// the name. A character the inventory's Rename refuses (Aurora's rule for
/// inventory names, `Policy::PrintableNoPipe`, where Firestorm's field takes
/// any ASCII and turns `|` into a space) is refused; one the name already
/// had may stay.
pub fn new_name(current: &str, typed: &str) -> Result<Option<String>, String> {
    crate::text_validation::require_edit(crate::text_validation::Policy::PrintableNoPipe, current, typed)?;
    if typed.trim().is_empty() {
        return Ok(None);
    }
    let mut name = crate::world::inventory::actions::clean_name(typed)?;
    name.truncate(name.floor_char_boundary(NAME_BYTES));
    let name = name.trim_end();
    Ok((name != current).then(|| name.to_owned()))
}

/// Changes Save would keep (LLPanelEditWearable::isDirty): the draft's
/// values, or a name field (`typed`) that would rename the item. Only this
/// editor has a name field: the shape and physics editors keep
/// `Draft::dirty`.
pub fn unsaved(world: &World, draft: &Draft, typed: Option<&str>) -> bool {
    draft.dirty() || typed.is_some_and(|typed| !matches!(new_name(current_name(world, draft), typed), Ok(None)))
}

pub fn has_local_textures(world: &World, draft: &Draft) -> bool {
    draft
        .edited
        .textures
        .values()
        .any(|texture| world.local_assets.contains_key(texture))
}

pub fn slot_label(slot: u32) -> &'static str {
    match slot {
        0 | 23 | 26 | 29 => aurora_i18n::tr!("picker-bom-head"),
        1 | 5 | 13 | 15 | 16 | 22 | 27 | 30 => aurora_i18n::tr!("picker-bom-upper"),
        2 | 6 | 7 | 12 | 14 | 17 | 21 | 28 | 31 => aurora_i18n::tr!("picker-bom-lower"),
        3 | 24 | 34 => aurora_i18n::tr!("picker-bom-eyes"),
        4 | 25 | 33 => aurora_i18n::tr!("picker-bom-hair"),
        18 | 32 => aurora_i18n::tr!("picker-bom-skirt"),
        35 => aurora_i18n::tr!("picker-bom-leftarm"),
        36 => aurora_i18n::tr!("picker-bom-leftleg"),
        37 => aurora_i18n::tr!("picker-bom-aux1"),
        38 => aurora_i18n::tr!("picker-bom-aux2"),
        39 => aurora_i18n::tr!("picker-bom-aux3"),
        _ => aurora_i18n::tr!("common-texture"),
    }
}

pub fn slot_bake(slot: u32) -> Option<usize> {
    Some(match slot {
        0 | 23 | 26 | 29 => 8,
        1 | 5 | 13 | 15 | 16 | 22 | 27 | 30 => 9,
        2 | 6 | 7 | 12 | 14 | 17 | 21 | 28 | 31 => 10,
        3 | 24 | 34 => 11,
        18 | 32 => 19,
        4 | 25 | 33 => 20,
        35 => 40,
        36 => 41,
        37 => 42,
        38 => 43,
        39 => 44,
        _ => return None,
    })
}

pub fn affected_bakes(kind: u8) -> &'static [usize] {
    match kind {
        1 | 14 => &[8, 9, 10],
        2 => &[8, 20],
        3 => &[11],
        4 | 9 | 10 => &[9],
        5 | 6 | 7 | 11 => &[10],
        8 => &[9, 10],
        12 => &[19],
        13 => &[8, 9, 10, 11, 20],
        16 => &[8, 9, 10, 11, 19, 20, 40, 41, 42, 43, 44],
        _ => &[],
    }
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    pub suspended_for_shape: bool,
    pub draft: Option<Draft>,
    pub loading: Option<(Uuid, Uuid)>,
    pub message: String,
    /// What the name field holds once typed in (LLPanelEditWearable's
    /// `description` editor); `None` shows the item's own name.
    pub name: Option<String>,
    pub copy_name: Option<String>,
    pub close_confirmation: bool,
    pub close_after_save: bool,
    pub picker: crate::ui::texture_picker::TexturePicker,
    pub picker_slot: Option<u32>,
    picker_before: Option<TextureSnapshot>,
    pub wanted_images: HashSet<Uuid>,
    pub group: String,
    pub camera_pending: bool,
    pub alpha_previous: HashMap<u32, Uuid>,
    local_textures: HashSet<Uuid>,
    pub preview: preview::Preview,
    /// Import of an appearance XML into the draft.
    pub xml: crate::shape_editor::xml_import::Import,
    /// Export of the draft to an appearance XML.
    pub xml_export: crate::shape_editor::xml_export::Export,
}

struct TextureSnapshot {
    item: Uuid,
    asset: Uuid,
    texture: Option<Uuid>,
    local: bool,
}

impl State {
    /// The rename Save would send: what the name field holds, through
    /// [`new_name`]; `Ok(None)` when it holds the item's name (or nothing).
    pub fn renamed(&self, world: &World) -> Result<Option<String>, String> {
        match (&self.draft, &self.name) {
            (Some(draft), Some(typed)) => new_name(current_name(world, draft), typed),
            _ => Ok(None),
        }
    }

    /// [`unsaved`] for this editor's draft and name field.
    pub fn unsaved(&self, world: &World) -> bool {
        self.draft.as_ref().is_some_and(|draft| unsaved(world, draft, self.name.as_deref()))
    }

    pub fn open_item(&mut self, world: &mut World, item: Uuid) -> Option<NetCommand> {
        self.dismiss_picker();
        if self.draft.as_ref().is_some_and(|draft| draft.pending.is_some()) || self.unsaved(world) {
            self.open = true;
            self.close_confirmation = true;
            return None;
        }
        self.close(world);
        self.open = true;
        self.camera_pending = true;
        let Some(item) = world
            .inventory
            .items
            .get(&item)
            .filter(|item| supported(item) && worn(world, item.id))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("wearable-not-worn").into();
            return None;
        };
        self.message.clear();
        self.loading = Some((item.id, item.asset_id));
        Some(NetCommand::PreviewInventoryItem(item))
    }

    pub fn loaded(&mut self, world: &mut World, item: Uuid, asset: Uuid, result: &Result<Vec<u8>, String>) -> bool {
        self.preview.loaded(item, asset, result);
        if self.loading != Some((item, asset)) {
            return false;
        }
        self.loading = None;
        let Some(item) = world
            .inventory
            .items
            .get(&item)
            .filter(|item| item.asset_id == asset && supported(item) && worn(world, item.id))
            .cloned()
        else {
            self.message = aurora_i18n::tr!("wearable-changed").into();
            return true;
        };
        match result
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|bytes| Wearable::parse(bytes).map_err(|_| aurora_i18n::tr!("wearable-error").to_owned()))
        {
            Ok(mut original) if u32::from(original.kind) == item.flags & 0xff => {
                self.preview.cache(item.id, asset, original.clone());
                for param in catalog::PARAMS.iter().filter(|param| param.kind == original.kind) {
                    original.params.entry(param.id).or_insert(param.default);
                }
                if let Some(channels) = color_params(original.kind) {
                    for channel in channels {
                        original.params.entry(channel).or_insert(1.0);
                    }
                }
                self.group = catalog::PARAMS
                    .iter()
                    .find(|param| param.kind == original.kind)
                    .map_or(String::new(), |param| param.group.into());
                self.local_textures.extend(
                    original
                        .textures
                        .values()
                        .filter(|texture| world.local_assets.contains_key(texture))
                        .copied(),
                );
                self.draft = Some(Draft {
                    item,
                    edited: original.clone(),
                    original,
                    pending: None,
                });
                self.name = None;
                self.camera_pending = true;
                self.changed(world);
            }
            Ok(_) => self.message = aurora_i18n::tr!("wearable-error").into(),
            Err(reason) => self.message = reason,
        }
        true
    }

    pub fn changed(&mut self, world: &mut World) {
        self.preview.invalidate();
        if self.open
            && let Some(draft) = &self.draft
        {
            // Only this wearable's editable controls may affect the avatar.
            // Preserve every other parameter and unknown asset field on disk.
            let values: BTreeMap<_, _> = catalog::PARAMS
                .iter()
                .filter(|param| param.kind == draft.edited.kind)
                .filter_map(|param| draft.edited.params.get(&param.id).map(|value| (param.id, *value)))
                .collect();
            let preview = world.avatar_lib.shape_params.edit_values(world.server_visual_params(), &values);
            world.preview_shape(Some(preview));
        }
    }

    pub fn camera_group(&self) -> usize {
        let kind = self.draft.as_ref().map(|draft| draft.edited.kind);
        match (kind, self.group.as_str()) {
            (Some(1), "skin_bodydetail") => 0,
            (Some(1 | 2), _) => 1,
            (Some(3), _) => 2,
            (Some(4 | 8 | 9 | 10), _) => 7,
            (Some(5 | 6 | 7 | 11 | 12), _) => 8,
            _ => 0,
        }
    }

    pub fn close(&mut self, world: &mut World) {
        self.preview.cancel(world);
        self.close_controls(world);
    }

    pub fn close_controls(&mut self, world: &mut World) {
        if self.open {
            world.preview_shape(None);
        }
        self.open = false;
        self.suspended_for_shape = false;
        self.loading = None;
        self.draft = None;
        self.close_confirmation = false;
        self.close_after_save = false;
        self.name = None;
        self.copy_name = None;
        self.picker.open = false;
        self.picker_slot = None;
        self.picker_before = None;
        self.wanted_images.clear();
        self.alpha_previous.clear();
        self.local_textures.clear();
    }

    /// Keep the layer draft and its bake while Shape owns the sliders.
    /// Returning to the layer lets the user save or discard the edit.
    pub fn suspend_for_shape(&mut self, world: &World) -> bool {
        if !self.open
            || self.close_confirmation
            || self.copy_name.is_some()
            || !self
                .draft
                .as_ref()
                .is_some_and(|d| d.pending.is_none() && d.dirty() && has_local_textures(world, d))
        {
            return false;
        }
        self.dismiss_picker();
        self.open = false;
        self.suspended_for_shape = true;
        true
    }

    pub fn resume_layer(&mut self, world: &mut World) {
        if self.suspended_for_shape {
            self.suspended_for_shape = false;
            self.open = true;
            self.camera_pending = true;
            self.changed(world);
        }
    }

    pub fn update(&mut self, world: &mut World) {
        let mut changed = false;
        // Keep the serialized draft intact until the save reply. Removing a
        // local file meanwhile is reconciled with the acknowledged asset next.
        if let Some(draft) = &mut self.draft
            && draft.pending.is_none()
        {
            // LLLocalBitmap::updateUserLayers replaces removed local maps.
            // Restore this slot's original instead of fetching a private ID.
            draft.edited.textures.retain(|slot, texture| {
                if self.local_textures.contains(texture) && !world.local_assets.contains_key(texture) {
                    changed = true;
                    let Some(original) = draft.original.textures.get(slot) else {
                        return false;
                    };
                    *texture = if *original == *texture {
                        crate::world::inventory::wearable::default_texture(draft.edited.kind)
                    } else {
                        *original
                    };
                }
                true
            });
            self.alpha_previous.retain(|slot, texture| {
                if self.local_textures.contains(texture) && !world.local_assets.contains_key(texture) {
                    let Some(original) = draft.original.textures.get(slot) else {
                        return false;
                    };
                    *texture = if *original == *texture {
                        crate::world::inventory::wearable::default_texture(draft.edited.kind)
                    } else {
                        *original
                    };
                }
                true
            });
            self.local_textures.retain(|id| {
                draft
                    .edited
                    .textures
                    .values()
                    .chain(self.alpha_previous.values())
                    .any(|texture| texture == id)
            });
        }
        if changed {
            self.changed(world);
        }
        if (self.open || self.suspended_for_shape)
            && self.draft.as_ref().is_some_and(|draft| {
                draft.pending.is_none()
                    && (!worn(world, draft.item.id)
                        || world
                            .inventory
                            .items
                            .get(&draft.item.id)
                            .is_none_or(|item| item.asset_id != draft.item.asset_id))
            })
        {
            let show_message = self.open;
            self.close(world);
            self.message = aurora_i18n::tr!("wearable-changed").into();
            self.open = show_message;
        }
    }

    pub fn set_texture(&mut self, world: &World, slot: u32, texture: Uuid) -> bool {
        let Some(draft) = self
            .draft
            .as_mut()
            .filter(|draft| draft.pending.is_none() && draft.can_modify(world))
        else {
            return false;
        };
        if !slots(draft.edited.kind).contains(&slot) {
            return false;
        }
        if !accepts_texture(world, draft, slot, texture) {
            self.message = aurora_i18n::tr!("wearable-texture-inventory").into();
            return false;
        }
        draft.edited.textures.insert(slot, texture);
        if world.local_assets.contains_key(&texture) {
            self.local_textures.insert(texture);
        }
        self.message.clear();
        true
    }

    /// Each choice previews; closing or switching slots keeps it in the
    /// unsaved draft. Only the picker's explicit Cancel restores the slot.
    pub fn open_picker(&mut self, world: &World, slot: u32) {
        self.dismiss_picker();
        let Some(draft) = &self.draft else { return };
        if draft.pending.is_some() || !draft.can_modify(world) || !slots(draft.edited.kind).contains(&slot) {
            return;
        }
        let texture = draft.edited.textures.get(&slot).copied();
        self.picker_before = Some(TextureSnapshot {
            item: draft.item.id,
            asset: draft.item.asset_id,
            texture,
            local: texture.is_some_and(|id| world.local_assets.contains_key(&id)),
        });
        self.picker_slot = Some(slot);
        self.picker.open_with_defaults(
            aurora_i18n::tr!("wearable-choose-texture"),
            texture.unwrap_or_default(),
            None,
            matches!(draft.edited.kind, 1 | 13 | 14 | 16),
        );
        self.picker.allow_local = true;
    }

    pub fn dismiss_picker(&mut self) {
        self.picker.open = false;
        self.picker_slot = None;
        self.picker_before = None;
    }

    pub fn preview_picker(&mut self, world: &World, texture: Uuid) -> bool {
        self.picker_slot.is_some_and(|slot| self.set_texture(world, slot, texture))
    }

    pub fn finish_picker(&mut self, world: &World, accepted: Option<Uuid>) -> bool {
        self.picker.open = false;
        let before = self.picker_before.take();
        let Some(slot) = self.picker_slot.take() else { return false };
        if let Some(texture) = accepted {
            let previous = self.draft.as_ref().and_then(|draft| draft.edited.textures.get(&slot)).copied();
            if self.set_texture(world, slot, texture) {
                return previous != Some(texture);
            }
        } else {
            self.message.clear();
        }
        let Some(before) = before else { return false };
        let Some(draft) = self
            .draft
            .as_mut()
            .filter(|draft| draft.item.id == before.item && draft.item.asset_id == before.asset)
        else {
            return false;
        };
        let texture = if before.local && before.texture.is_some_and(|id| !world.local_assets.contains_key(&id)) {
            draft.original.textures.get(&slot).copied()
        } else {
            before.texture
        };
        let changed = draft.edited.textures.get(&slot).copied() != texture;
        if let Some(texture) = texture {
            draft.edited.textures.insert(slot, texture);
            if world.local_assets.contains_key(&texture) {
                self.local_textures.insert(texture);
            }
        } else {
            draft.edited.textures.remove(&slot);
        }
        changed
    }

    pub fn save(&mut self, world: &World, name: Option<String>) -> Option<NetCommand> {
        if self.picker_slot.is_some() {
            return None;
        }
        // Save renames the item in place (LLPanelEditWearable::saveChanges
        // passes the name field to saveWearable); Save As copies it under
        // the name asked for and leaves the original's (saveWearableAs).
        let rename = if name.is_some() { Ok(None) } else { self.renamed(world) };
        let unsaved = self.unsaved(world);
        let draft = self.draft.as_mut()?;
        let valid = if name.is_some() {
            draft.can_copy(world) && (draft.can_modify(world) || !unsaved)
        } else {
            draft.can_modify(world)
        };
        if draft.pending.is_some() {
            return None;
        }
        let current = world.inventory.items.get(&draft.item.id)?;
        if !valid || current.asset_id != draft.item.asset_id || !worn(world, current.id) {
            self.message = aurora_i18n::tr!("wearable-save-denied").into();
            return None;
        }
        let rename = match rename {
            Ok(Some(_)) if !can_rename(world, draft) => {
                self.message = aurora_i18n::tr!("wearable-save-denied").into();
                return None;
            }
            Ok(rename) => rename,
            Err(reason) => {
                self.message = reason;
                return None;
            }
        };
        if draft
            .edited
            .textures
            .iter()
            .any(|(slot, texture)| draft.original.textures.get(slot) != Some(texture) && !texture_allowed(world, draft, *texture))
        {
            self.message = aurora_i18n::tr!("wearable-texture-inventory").into();
            return None;
        }
        // A rename leaves the asset's own name as it was: saveWearable copies
        // the worn wearable without a new name (LLWearableList::createCopy,
        // indra/newview/llwearablelist.cpp) and gives it to the item only.
        let data = match draft.edited.encode(name.as_deref().unwrap_or(&current.name)) {
            Ok(data) => data,
            Err(_) => {
                self.message = aurora_i18n::tr!("wearable-error").into();
                return None;
            }
        };
        let request = Uuid::new_v4();
        draft.pending = Some(request);
        self.message.clear();
        Some(NetCommand::SaveWearable {
            request,
            item: Box::new(current.clone()),
            data,
            copy_name: name,
            rename,
        })
    }

    pub fn saved(&mut self, world: &mut World, request: Uuid, result: Result<InvItem, String>) -> Option<(Uuid, Uuid)> {
        let draft = self.draft.as_mut().filter(|draft| draft.pending == Some(request))?;
        draft.pending = None;
        match result {
            Ok(item) => {
                if item.asset_type != draft.item.asset_type
                    || item.flags & 0xff != u32::from(draft.edited.kind)
                    || item.owner != draft.item.owner
                {
                    self.message = aurora_i18n::tr!("wearable-changed").into();
                    return None;
                }
                let old = draft.item.id;
                let new = item.id;
                draft.item = item.clone();
                draft.original = draft.edited.clone();
                self.preview.cache(item.id, item.asset_id, draft.edited.clone());
                world.inventory.add_items(vec![item]);
                // the field shows the name the grid read back
                self.name = None;
                self.copy_name = None;
                self.message = aurora_i18n::tr!("wearable-saved").into();
                if old != new || self.close_after_save {
                    self.close(world);
                }
                Some((old, new))
            }
            Err(reason) => {
                self.message = reason;
                self.close_after_save = false;
                None
            }
        }
    }
}
