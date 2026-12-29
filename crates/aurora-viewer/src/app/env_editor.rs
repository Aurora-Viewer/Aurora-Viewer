// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatereditenvironmentbase.cpp,
//   newview/llfloatereditenvironmentbase.h,
//   newview/llfloaterfixedenvironment.cpp,
//   newview/llfloaterfixedenvironment.h, newview/llinventorybridge.cpp,
//   newview/llinventorybridge.h, llinventory/llinventorysettings.cpp,
//   llinventory/llinventorysettings.h, newview/llsettingsvo.cpp,
//   newview/llviewerinventory.cpp, newview/llviewerinventory.h
//     Copyright (C) 2011-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The sky and water editors' work outside the window: opening on a
//! snapshot or an item, loading its asset, saving to the inventory and
//! applying (LLFloaterFixedEnvironment and LLFloaterEditEnvironmentBase,
//! newview/llfloaterfixedenvironment.cpp, llfloatereditenvironmentbase.cpp,
//! originally LGPL 2.1).

use super::App;
use crate::ui::env_editor::{self, EditorAction};
use crate::world::eep_env::SourceRights;
use crate::world::env_edit::{self, FLAG_NOSAVE, Rights, SettingsDoc};
use crate::world::env_select::SettingsKind;
use aurora_net::NetCommand;
use uuid::Uuid;

impl App {
    /// "new" editors start from what is shown (onOpen without an item),
    /// with the rights of the settings shown (`Rights::of_source`).
    /// "New sky / water / day cycle…" (World.EnvPreset, Phototools): a day
    /// cycle starts empty, the others from what is shown.
    pub(super) fn open_new_environment(&mut self, kind: SettingsKind) {
        match kind {
            SettingsKind::Day => self.open_new_day_editor(),
            kind => self.open_env_editor_snapshot(kind),
        }
    }

    pub(super) fn open_env_editor_snapshot(&mut self, kind: SettingsKind) {
        // env_fixed_environmentent_sky / _water are filtered under @setenv
        // (RlvBehaviourToggleHandler<RLV_BHVR_SETENV>, rlvhandler.cpp)
        if self.rlva_environment_windows_locked() {
            return;
        }
        let (sky, water) = self.world.eep.current();
        // an open editor of the same kind shows its own settings
        let source = match &self.env_editor.doc {
            Some(doc) if self.env_editor.open && doc.kind() == kind => self.env_editor.rights.source_flags(doc.flags()),
            _ => self.source_flags(self.world.eep.current_rights(kind)),
        };
        let mut doc = if kind == SettingsKind::Water {
            SettingsDoc::snapshot_water(&water, aurora_i18n::tr!("ui-env-editor-snapshot-water"))
        } else {
            SettingsDoc::snapshot_sky(&sky, aurora_i18n::tr!("ui-env-editor-snapshot-sky"))
        };
        let rights = Rights::of_source(source);
        // the copy keeps them: applied to a parcel, they go with it
        doc.set_flags(rights.flags(source.unwrap_or(0) & FLAG_NOSAVE));
        log::info!("environment editor: snapshot of the {kind:?} shown, source flags {source:?}");
        self.env_editor.start(doc, None, rights);
        self.env_editor.message = source_notice(rights).map(|text| (text.to_owned(), false));
        self.env_editor_scan();
        self.show_env_edit();
    }

    /// The settings flags `rights` stand for, None when they are not
    /// known. An asset applied from the inventory has the rights of the
    /// items holding it (the most open of them: any of them could be opened
    /// in the editor); the inventory is only read here, on a user action.
    fn source_flags(&self, rights: SourceRights) -> Option<u32> {
        match rights {
            SourceRights::Flags(flags) => Some(flags),
            SourceRights::Asset(asset) => self
                .world
                .inventory
                .items
                .values()
                .filter(|it| it.asset_type == 56 && it.asset_id == asset)
                .map(|it| Rights::from_item(crate::world::inventory::actions::held(&self.world.inventory, it), 0).flags(0))
                .reduce(|a, b| a & b),
            SourceRights::Unknown => None,
        }
    }

    /// The rights the editor's settings keep once applied to oneself.
    fn env_editor_source_rights(&self) -> SourceRights {
        let flags = self.env_editor.doc.as_ref().map_or(0, SettingsDoc::flags);
        self.env_editor
            .rights
            .source_flags(flags)
            .map_or(SourceRights::Unknown, SourceRights::Flags)
    }

    /// The Load list needs the settings items: the selector's folder scan.
    fn env_editor_scan(&mut self) {
        if !self.env_scan {
            self.env_scan = true;
            self.env_ui.scan_left = usize::MAX;
        }
    }

    /// loadInventoryItem: the item's asset is fetched, then edited.
    pub(super) fn env_editor_load(&mut self, item: Uuid) {
        if self.rlva_environment_windows_locked() {
            return;
        }
        let Some(it) = self.world.inventory.items.get(&item).cloned() else {
            self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-item-not-found").into(), true));
            return;
        };
        let Some(kind) = SettingsKind::from_flags(it.flags) else {
            return;
        };
        if kind == SettingsKind::Day {
            self.day_editor_load(item);
            return;
        }
        if it.asset_id.is_nil() {
            // UnableEditItem
            self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-unable-to-edit").into(), true));
            return;
        }
        if self.env_editor.resume(item) {
            self.show_env_edit();
            return;
        }
        self.env_editor.start_loading(kind, item);
        self.env_editor_scan();
        self.send(NetCommand::PreviewInventoryItem(it));
    }

    /// onAssetLoaded: the item's settings, its name and permissions.
    pub(super) fn env_editor_asset(&mut self, item: Uuid, result: Result<Vec<u8>, String>) {
        self.env_editor.loading = None;
        let it = self.world.inventory.items.get(&item).cloned();
        let doc = result.ok().and_then(|data| SettingsDoc::from_asset(&data));
        let (Some(it), Some(mut doc)) = (it, doc) else {
            // FailedToFindSettings (Firestorm closes the editor; the window
            // stays to say why, the previous settings with it if any)
            let name = self.world.inventory.items.get(&item).map(|it| it.name.clone()).unwrap_or_default();
            log::warn!("environment settings of item {item} could not be loaded");
            self.env_editor.load_failed();
            self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-load-failed", name = name), true));
            return;
        };
        let rights = Rights::from_item(crate::world::inventory::actions::held(&self.world.inventory, &it), doc.flags());
        if rights.save {
            doc.set_name(&it.name);
            rights.apply(&mut doc);
        }
        self.env_editor.start(doc, Some(item), rights);
        self.show_env_edit();
    }

    /// updateEditEnvironment: the edit slot shows the document.
    fn show_env_edit(&mut self) {
        let Some(doc) = &self.env_editor.doc else {
            return;
        };
        match env_editor::frames(doc) {
            (Some(sky), _) => self.world.eep.set_edit_sky(sky),
            (_, Some(water)) => self.world.eep.set_edit_water(water),
            _ => {}
        }
    }

    pub(super) fn draw_env_editor(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        self.env_apply_answers();
        self.env_beacons_frame();
        if let Some(item) = self.env_editor.wait_item
            && self.world.inventory.items.contains_key(&item)
        {
            self.env_editor.wait_item = None;
            self.env_editor_load(item);
        }
        if let Some(rx) = &self.env_import
            && let Ok(file) = rx.try_recv()
        {
            self.env_import = None;
            self.env_editor_imported(file);
        }
        if !self.env_editor.open {
            return;
        }
        let access = self.env_editor_access();
        self.env_editor.beacons = [self.settings.sun_beacon, self.settings.moon_beacon];
        let actions = self.env_editor.show(ctx, p, &self.world.inventory, &self.ui_images, access);
        if self.env_editor.open {
            self.set_env_beacons(self.env_editor.beacons);
        }
        if self.env_editor.show_picker(ctx, p, &mut self.world, &self.ui_images) {
            self.show_env_edit();
        }
        for action in actions {
            // onButtonApply: nothing leaves with a local texture
            let checked = matches!(
                action,
                EditorAction::Save
                    | EditorAction::SaveAsAsk
                    | EditorAction::ApplyLocal
                    | EditorAction::ApplyParcel
                    | EditorAction::ApplyRegion
            );
            if checked && !self.env_editor_settings_ok() {
                continue;
            }
            // settings that may not be saved (a snapshot of settings whose
            // rights are not known, or that forbid saving) are not applied
            // to a parcel or a region either: they would be saved there
            if matches!(action, EditorAction::ApplyParcel | EditorAction::ApplyRegion)
                && self.env_editor.item.is_none()
                && !self.env_editor.rights.save
            {
                let notice = source_notice(self.env_editor.rights).unwrap_or_default();
                self.env_editor.message = Some((notice.to_owned(), true));
                continue;
            }
            match action {
                EditorAction::Changed => self.show_env_edit(),
                EditorAction::Load(item) => self.env_editor_load(item),
                EditorAction::Import => self.env_editor_import(),
                EditorAction::Save => self.env_editor_save(None),
                EditorAction::SaveAsAsk => self.env_editor.ask_save_as(),
                EditorAction::SaveAs(name) => self.env_editor_save(Some(name)),
                EditorAction::ApplyParcel => self.env_editor_apply(false),
                EditorAction::ApplyRegion => self.env_editor_apply(true),
                EditorAction::ApplyLocal => {
                    // doApplyEnvironment(ACTION_APPLY_LOCAL): ENV_LOCAL, at once
                    // shown once the editor closes
                    if let Some(doc) = &self.env_editor.doc {
                        let rights = self.env_editor_source_rights();
                        match env_editor::frames(doc) {
                            (Some(sky), _) => {
                                self.world.eep.apply_local_sky(sky, rights);
                            }
                            (_, Some(water)) => self.world.eep.apply_local_water(water, rights),
                            _ => {}
                        }
                        self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-applied").into(), false));
                    }
                }
                EditorAction::Closed => self.world.eep.clear_edit(),
            }
        }
    }

    /// "Import": a Windlight XML file chosen on disk (doImportFromDisk).
    fn env_editor_import(&mut self) {
        if self.env_import.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.env_import = Some(rx);
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new()
                .set_title(aurora_i18n::tr!("ui-env-editor-import-tip"))
                .add_filter("XML", &["xml"])
                .pick_file()
                .and_then(|path| {
                    let name = path.file_stem()?.to_string_lossy().into_owned();
                    let data = std::fs::read(&path)
                        .map_err(|e| log::warn!("windlight import {}: {e}", path.display()))
                        .ok()?;
                    Some((data, env_edit::legacy_preset_name(&name)))
                });
            let _ = tx.send(file);
        });
    }

    /// loadSkySettingFromFile / loadWaterSettingFromFile: the converted
    /// preset is edited as new settings, unsaved.
    fn env_editor_imported(&mut self, file: Option<(Vec<u8>, String)>) {
        let Some((data, name)) = file else {
            return;
        };
        let kind = self.env_editor.kind.unwrap_or(SettingsKind::Sky);
        let doc = if kind == SettingsKind::Water {
            SettingsDoc::import_legacy_water(&data, &name)
        } else {
            SettingsDoc::import_legacy_sky(&data, &name)
        };
        let Some(doc) = doc else {
            self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-import-failed").into(), true));
            return;
        };
        log::info!("windlight preset imported: {name}");
        self.env_editor.start(doc, None, Rights::FREE);
        self.env_editor.dirty = true;
        self.show_env_edit();
    }

    /// Save (doApplyUpdateInventory) or Save As (doApplyCreateNewInventory).
    fn env_editor_save(&mut self, new_name: Option<String>) {
        let Some(mut doc) = self.env_editor.doc.clone() else {
            return;
        };
        if let Some(name) = new_name.as_deref()
            && let Err(reason) = crate::text_validation::require(crate::text_validation::Policy::Ascii, name)
        {
            self.env_editor.message = Some((reason, true));
            return;
        }
        if self.env_editor.saving.is_some() {
            return;
        }
        let request = Uuid::new_v4();
        let item = self.env_editor.item.and_then(|id| self.world.inventory.items.get(&id).cloned());
        match (new_name, item) {
            // onSaveAsCommit without modify rights: the item is copied as it
            // is (copy_inventory_item), never re-uploaded with new permissions
            (Some(name), Some(it)) if !self.env_editor.rights.modify => {
                let inv = &self.world.inventory;
                let settings_folder = crate::world::inventory::actions::system(inv, 56).unwrap_or(inv.root);
                let parent = if crate::world::inventory::actions::library(inv, it.id) {
                    settings_folder
                } else {
                    it.parent
                };
                self.send(NetCommand::CopyInventoryItems(vec![aurora_net::inventory::operations::CopyItem {
                    item: it.id,
                    owner: it.owner,
                    parent,
                    name,
                }]));
                self.env_editor.message = Some((aurora_i18n::tr!("ui-env-editor-copied").into(), false));
            }
            (None, Some(it)) => {
                // Save over the item with a new name: the item is renamed
                // too, as LLSettingsVOBase::updateInventoryItem does
                // (update_name, true for the editors' Save;
                // indra/newview/llsettingsvo.cpp); the port kept the old name
                // and put it back over the one typed
                self.rename_settings_item(&it, doc.name());
                self.env_editor.save_sent(request, Some(it.id), doc.name());
                self.send(NetCommand::SaveInventoryContent {
                    request,
                    item: it.id,
                    asset_type: 56,
                    lua: false,
                    data: doc.to_asset(),
                });
            }
            (name, it) => {
                let rights = self.env_editor.rights;
                if !(rights.save && rights.copy) {
                    // new settings from a source that may not be copied or
                    // saved (the menu entry is off: a direct call stops here)
                    let notice = source_notice(rights).unwrap_or_default();
                    self.env_editor.message = Some((notice.to_owned(), true));
                    return;
                }
                // the edited item's folder, else the Settings folder (a library
                // or Marketplace item goes to the Settings folder)
                let inv = &self.world.inventory;
                let settings_folder = crate::world::inventory::actions::system(inv, 56).unwrap_or(inv.root);
                let own = it.as_ref().filter(|it| !crate::world::inventory::actions::library(inv, it.id));
                let parent = own.map_or(settings_folder, |it| it.parent);
                // without transfer at the source, the new item's next owner
                // gets none either (the defaults otherwise)
                let next_owner_mask = match own {
                    Some(it) => Some(rights.next_owner_mask(it.next_owner_mask)),
                    None if !rights.transfer => self
                        .settings
                        .inventory
                        .creation_permissions
                        .for_item(aurora_net::inventory::operations::NewItem::Settings(subtype_of(&doc)))
                        .map(|p| rights.next_owner_mask(p.next_owner)),
                    None => None,
                };
                let name = name.unwrap_or_else(|| doc.name().to_owned());
                doc.set_name(&name);
                let subtype = subtype_of(&doc);
                self.env_editor.save_sent(request, None, &name);
                self.send(NetCommand::CreateSettingsItem {
                    request,
                    parent,
                    name,
                    subtype,
                    next_owner_mask,
                    data: doc.to_asset(),
                });
            }
        }
    }

    /// A settings item saved over with another name: renamed as the
    /// inventory renames (an AIS patch of its name).
    pub(super) fn rename_settings_item(&mut self, it: &aurora_net::inventory::InvItem, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == it.name {
            return;
        }
        // the inventory's own rule (LLItemBridge::isItemRenameable): what
        // the agent may not modify keeps its name, whatever the editor shows
        if !crate::world::inventory::actions::renameable(&self.world.inventory, it.id) {
            log::warn!("settings item not renamed: no right to rename it");
            return;
        }
        match crate::world::inventory::actions::patch(&self.world.inventory, it.id, aurora_llsd::llsd_map! { "name" => name }) {
            Ok(change) => self.apply_inventory_action(crate::ui::inventory::InvAction::Edit(change)),
            Err(e) => log::warn!("settings item not renamed: {e}"),
        }
    }

    /// onInventoryCreated / onInventoryUpdated: the editor follows the
    /// saved item, clean.
    pub(super) fn env_editor_saved(&mut self, result: Result<aurora_net::inventory::InvItem, String>) {
        self.env_editor.saving = None;
        match result {
            Ok(mut it) => {
                let rights = Rights::from_item(crate::world::inventory::actions::agent_mask(&it, self.world.agent_id), 0);
                // saved over the item: it keeps the name given (renamed
                // alongside), not the one the answer still carries
                if self.env_editor.item == Some(it.id)
                    && let Some(name) = self.env_editor.sent_name()
                {
                    // (trimmed, as the rename sent it)
                    it.name = name.trim().to_owned();
                }
                self.world.inventory.add_items(vec![it.clone()]);
                self.env_editor.saved(it.id, &it.name, rights);
                log::info!("environment settings saved: {} ({})", it.name, it.asset_id);
            }
            Err(e) => {
                log::warn!("environment settings not saved: {e}");
                if self.env_editor.loading.is_some() {
                    self.settings_not_saved(self.env_editor.sent_name().unwrap_or_default().to_owned(), &e);
                }
                self.env_editor.save_refused(e);
            }
        }
    }

    /// A save refused once its settings left their editor, or while another
    /// item loads over them: no window says it, so a notice does.
    pub(super) fn settings_not_saved(&mut self, name: String, error: &str) {
        self.world.notifications.push(
            crate::world::notifications::Kind::Alert,
            aurora_i18n::tr!("common-environment"),
            aurora_i18n::tr!("ui-env-editor-away-not-saved", name = name, error = error.to_owned()),
            crate::world::notifications::Data::None,
        );
    }

    /// `AURORA_DEMO_ENV_EDITOR=item-save`: brightness raised and saved over
    /// the item (frame 900), then saved as a new item (frame 1100).
    pub(super) fn demo_env_editor_step(&mut self, frame: u64) {
        match frame {
            900 => {
                if let Some(doc) = &mut self.env_editor.doc {
                    let before = doc.sky();
                    let after = crate::world::eep::SkyFrame { gamma: 1.6, ..before };
                    doc.edit_sky(&before, &after);
                    self.env_editor.dirty = true;
                }
                self.show_env_edit();
                self.env_editor_save(None);
            }
            1100 => self.env_editor_save(Some(aurora_i18n::tr!("demo-env-my-purple-sky-copy").into())),
            _ => {}
        }
    }

    /// `AURORA_DEMO_ENV_EDITOR`.
    pub(super) fn demo_env_editor(&mut self, scenario: &str) {
        log::info!("demo environment editor: {scenario}");
        match scenario {
            "water" => self.open_env_editor_snapshot(SettingsKind::Water),
            "item" | "item-save" => {
                let item = crate::demo::env::editor_item();
                let folder = Uuid::from_u128(item.as_u128() & !0xFFFF | crate::demo::env::USER_SETTINGS);
                self.world.inventory.request(folder);
                self.env_editor.wait_item = Some(item);
            }
            other => {
                self.open_env_editor_snapshot(SettingsKind::Sky);
                self.env_editor.set_tab(match other {
                    "clouds" | "clouds-picker" => 1,
                    "sun" | "beacons" => 2,
                    _ => 0,
                });
                if other == "clouds-picker" {
                    self.env_editor.demo_cloud_picker();
                }
                // beacons: both beacons shown (off again once the editor closes)
                if other == "beacons" {
                    self.env_beacons_frame();
                    self.set_env_beacons([true, true]);
                }
            }
        }
    }
}

/// The settings item subtype of a document (LLSettingsType: sky 0, water 1).
fn subtype_of(doc: &SettingsDoc) -> u8 {
    if doc.kind() == SettingsKind::Water { 1 } else { 0 }
}

/// What the editor says of a source's rights when it opens on a snapshot
/// (the save entries it turns off), None when they allow everything.
fn source_notice(rights: Rights) -> Option<&'static str> {
    if rights == Rights::PREVIEW_ONLY {
        Some(aurora_i18n::tr!("ui-env-editor-source-unknown"))
    } else if !rights.save {
        Some(aurora_i18n::tr!("ui-env-editor-source-no-save"))
    } else if !rights.copy {
        Some(aurora_i18n::tr!("ui-env-editor-source-no-copy"))
    } else if !rights.transfer {
        Some(aurora_i18n::tr!("ui-env-editor-source-no-transfer"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::env_edit::{FLAG_NOCOPY, FLAG_NOTRANS};

    #[test]
    fn a_snapshot_says_which_save_entries_its_source_turns_off() {
        assert_eq!(source_notice(Rights::FREE), None);
        assert_eq!(
            source_notice(Rights::of_source(None)),
            Some(aurora_i18n::tr!("ui-env-editor-source-unknown"))
        );
        assert_eq!(
            source_notice(Rights::of_source(Some(FLAG_NOSAVE))),
            Some(aurora_i18n::tr!("ui-env-editor-source-no-save"))
        );
        assert_eq!(
            source_notice(Rights::of_source(Some(FLAG_NOCOPY | FLAG_NOTRANS))),
            Some(aurora_i18n::tr!("ui-env-editor-source-no-copy"))
        );
        assert_eq!(
            source_notice(Rights::of_source(Some(FLAG_NOTRANS))),
            Some(aurora_i18n::tr!("ui-env-editor-source-no-transfer"))
        );
    }
}
