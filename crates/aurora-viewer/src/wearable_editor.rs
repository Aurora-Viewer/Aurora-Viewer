// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llappearance/llavatarappearance.cpp, llappearance/llavatarappearance.h,
//   llappearance/llwearable.cpp, llappearance/llwearable.h,
//   newview/lllocalbitmaps.cpp, newview/llpaneleditwearable.cpp,
//   newview/llpaneleditwearable.h, newview/lltexturectrl.cpp,
//   newview/lltexturectrl.h, newview/llviewerwearable.cpp,
//   newview/llviewerwearable.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Chaser Zaks (FS:Chaser, patch provided, textures
//     applied by UUID)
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

/// The layer's tint as sRGB, from its three `color_params` channels.
pub fn tint_rgb(draft: &Draft) -> Option<crate::ui::color_picker::Rgb> {
    let channels = color_params(draft.edited.kind)?;
    Some([
        draft.edited.params.get(&channels[0]).copied().unwrap_or(1.0).clamp(0.0, 1.0),
        draft.edited.params.get(&channels[1]).copied().unwrap_or(1.0).clamp(0.0, 1.0),
        draft.edited.params.get(&channels[2]).copied().unwrap_or(1.0).clamp(0.0, 1.0),
    ])
}

/// Write the three tint channels, returning whether any value changed.
fn write_tint(draft: &mut Draft, channels: [i32; 3], rgb: crate::ui::color_picker::Rgb) -> bool {
    let mut changed = false;
    for (value, id) in rgb.into_iter().zip(channels) {
        if draft.edited.params.get(&id) != Some(&value) {
            draft.edited.params.insert(id, value);
            changed = true;
        }
    }
    changed
}

fn texture_allowed(world: &World, texture: Uuid) -> bool {
    // LLPanelEditWearable / LLWearable::exportStream permit saving local
    // bitmap references too. Saving a wearable does not upload its images.
    // A local material file is no texture, so it never fits a slot.
    if let Some((_, material)) = world.local_assets.get(&texture) {
        return !material;
    }
    // Any other id fits, like Firestorm. init_texture_ctrl
    // (indra/newview/llpaneleditwearable.cpp) sets both filter masks of the
    // wearable swatches to PERM_NONE, so LLTextureCtrl::allowDrop takes any
    // texture the agent has, whatever its Copy, Modify or Transfer rights:
    // worn layers routinely use no-copy or no-transfer textures. A UUID typed
    // in the picker (LLFloaterTexturePicker::onBtnApplyTexture,
    // indra/newview/lltexturectrl.cpp) reaches LLTextureCtrl::onFloaterCommit
    // as PICKER_UNKNOWN, which keeps the id even with no inventory item, and
    // LLPanelEditWearable::onTexturePickerCommit applies it unchecked: the
    // UUIDs creators hand out in a notecard for a bake-on-mesh layer. The id
    // is only stored in the wearable; the picker shows a typed id because the
    // user typed it, and an inventory one only when
    // `actions::asset_uuid_shown` allows it, so no asset id is revealed. Drops
    // still carry only inventory textures and snapshots (`dragged_texture`).
    true
}

/// The texture an inventory entry dragged onto a texture swatch carries: a
/// texture or a snapshot, through its link (LLTextureCtrl::handleDragAndDrop,
/// indra/newview/lltexturectrl.cpp, takes DAD_TEXTURE cargo). Folders and
/// other assets give nothing.
pub fn dragged_texture(world: &World, item: Uuid) -> Option<Uuid> {
    crate::world::inventory::actions::texture_asset(&world.inventory, item)
}

/// Whether a swatch accepts `texture` now: the same rules as the picker
/// (LLTextureCtrl::allowDrop refuses a disabled control), so the drop
/// highlight never promises what `State::set_texture` then refuses.
pub fn accepts_texture(world: &World, draft: &Draft, slot: u32, texture: Uuid) -> bool {
    draft.pending.is_none() && draft.can_modify(world) && slots(draft.edited.kind).contains(&slot) && texture_allowed(world, texture)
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

pub struct State {
    pub open: bool,
    pub suspended_for_shape: bool,
    pub draft: Option<Draft>,
    pub loading: Option<(Uuid, Uuid)>,
    pub message: String,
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
    /// Full color picker for the layer tint (kinds 4-16), named so it does
    /// not fight the build editor's picker over the same window id. Its
    /// Apply/palette preferences live in `Settings::wearable_color_picker`,
    /// apart from the build picker's (`settings.build.color_picker`), so the
    /// two editors do not fight over one shared set and the preferences
    /// survive a logout.
    pub color_picker: crate::ui::color_picker::ColorPicker,
    color_session: Option<ColorSession>,
}

struct ColorSession {
    kind: u8,
    channels: [i32; 3],
    original: crate::ui::color_picker::Rgb,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            suspended_for_shape: false,
            draft: None,
            loading: None,
            message: String::new(),
            copy_name: None,
            close_confirmation: false,
            close_after_save: false,
            picker: Default::default(),
            picker_slot: None,
            picker_before: None,
            wanted_images: HashSet::new(),
            group: String::new(),
            camera_pending: false,
            alpha_previous: HashMap::new(),
            local_textures: HashSet::new(),
            preview: Default::default(),
            xml: Default::default(),
            xml_export: Default::default(),
            color_picker: crate::ui::color_picker::ColorPicker::named("wearable_color_picker".into()),
            color_session: None,
        }
    }
}

struct TextureSnapshot {
    item: Uuid,
    asset: Uuid,
    texture: Option<Uuid>,
    local: bool,
}

impl State {
    pub fn open_item(&mut self, world: &mut World, item: Uuid) -> Option<NetCommand> {
        self.cancel_color_picker(world);
        self.dismiss_picker();
        if self.draft.as_ref().is_some_and(|draft| draft.pending.is_some() || draft.dirty()) {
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
        self.copy_name = None;
        self.color_picker.close();
        self.color_session = None;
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
        self.color_picker.close();
        if let Some(session) = self.color_session.take()
            && let Some(draft) = &mut self.draft
            && draft.edited.kind == session.kind
            && write_tint(draft, session.channels, session.original)
        {
            // Shape keeps this draft and its bake (Target::Shape below), and
            // the tint is one of the wearable's owned params: without a new
            // generation the completed bake would keep the canceled tint.
            self.preview.invalidate();
        }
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
            self.message = aurora_i18n::tr!("wearable-texture-not-material").into();
            return false;
        }
        draft.edited.textures.insert(slot, texture);
        if world.local_assets.contains_key(&texture) {
            self.local_textures.insert(texture);
        }
        self.message.clear();
        true
    }

    /// LLColorSwatchCtrl / LLFloaterColorPicker for the layer tint
    /// (indra/newview/llpaneleditwearable.cpp's tint controls, the build
    /// editor's color transaction in `build/ui/color.rs`): a repeated click
    /// on the same kind closes and restores the original tint instead of
    /// opening a fresh draft.
    pub fn toggle_color_picker(&mut self, world: &mut World, rgb: crate::ui::color_picker::Rgb) {
        let (kind, channels, can_modify, pending) = {
            let Some(draft) = self.draft.as_ref() else { return };
            let Some(channels) = color_params(draft.edited.kind) else { return };
            (draft.edited.kind, channels, draft.can_modify(world), draft.pending.is_some())
        };
        if self.color_picker.is_open() {
            if self.color_session.as_ref().is_some_and(|session| session.kind == kind) {
                self.cancel_color_picker(world);
                return;
            }
            self.color_picker.close();
            self.color_session = None;
        }
        // An import in flight writes the same tint channels the picker
        // previews, so the picker does not open until it lands; closing an
        // already-open picker still works (above).
        if pending || !can_modify || self.xml.busy() {
            return;
        }
        self.color_picker.open_from(rgb, false, egui::Id::unique("wearable_editor"));
        self.color_session = Some(ColorSession {
            kind,
            channels,
            original: rgb,
        });
    }

    pub fn cancel_color_picker(&mut self, world: &mut World) {
        self.color_picker.close();
        let Some(session) = self.color_session.take() else { return };
        // Restoring the captured tint needs no Modify permission: it only
        // writes back the local snapshot the picker opened with, as the
        // texture picker's cancellation does. Modify stays checked on Preview,
        // Accept and Save.
        if let Some(draft) = &mut self.draft
            && draft.pending.is_none()
            && draft.edited.kind == session.kind
            && write_tint(draft, session.channels, session.original)
        {
            self.changed(world);
        }
    }

    pub fn color_event(&mut self, world: &mut World, event: crate::ui::color_picker::Event) {
        if event == crate::ui::color_picker::Event::Cancel {
            self.cancel_color_picker(world);
            return;
        }
        let Some(session) = self.color_session.take() else { return };
        match event {
            crate::ui::color_picker::Event::Preview(rgb) => {
                if let Some(draft) = &mut self.draft
                    && draft.pending.is_none()
                    && draft.can_modify(world)
                    && draft.edited.kind == session.kind
                    && write_tint(draft, session.channels, rgb)
                {
                    // Dirty on every change: the avatar previews live, no
                    // OK click needed before the new tint is visible.
                    self.changed(world);
                }
                self.color_session = Some(session);
            }
            crate::ui::color_picker::Event::Accept(rgb) => {
                if let Some(draft) = &mut self.draft
                    && draft.pending.is_none()
                    && draft.can_modify(world)
                    && draft.edited.kind == session.kind
                    && write_tint(draft, session.channels, rgb)
                {
                    self.changed(world);
                }
                self.color_picker.close();
            }
            crate::ui::color_picker::Event::Cancel => {}
        }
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
        if self.picker_slot.is_some() || self.color_picker.is_open() {
            return None;
        }
        let draft = self.draft.as_mut()?;
        let valid = if name.is_some() {
            draft.can_copy(world) && (draft.can_modify(world) || !draft.dirty())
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
        if draft
            .edited
            .textures
            .iter()
            .any(|(slot, texture)| draft.original.textures.get(slot) != Some(texture) && !texture_allowed(world, *texture))
        {
            self.message = aurora_i18n::tr!("wearable-texture-not-material").into();
            return None;
        }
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
