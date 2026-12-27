// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpreviewnotecard.cpp, newview/llpreviewnotecard.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The editor's saved interfaces: the PC's list (`saved::Library`), its
//! Save and Delete, and the two ways a notecard still comes in: "Import from
//! notecard" and "Export to notecard" (human request, 2026-12-03), plus the
//! one-time reading of an account's notecards (`migration`).
//! Native transfers follow LLPreviewNotecard::loadAsset/saveIfNeeded
//! (indra/newview/llpreviewnotecard.cpp). Reuse the shared COPY-aware picker
//! and recheck rights and the asset when a download returns.
use super::{
    ToolbarSettings, profile,
    saved::{self, Added, Library},
    selection::{Selection, Source},
};
use crate::{
    theme::Palette,
    ui::{
        inventory::context_notecards::{self, picker::Picker},
        skin::Layout,
        widgets,
    },
    world::inventory::Inventory,
};
use aurora_net::{
    NetCommand,
    inventory::{
        InvItem,
        notecard::{MAX_TEXT_BYTES, Notecard},
    },
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod library;
mod migration;
mod removal;
mod save_picker;

/// The dialog open over the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dialog {
    /// The name the bars are saved under, in the PC's list.
    Save,
    /// The inventory notecard to import.
    Import,
}

/// An export on its way: its folders first, then its notecard.
struct Export {
    name: String,
    data: Vec<u8>,
    root: Uuid,
    request: Option<Uuid>,
    attempted: bool,
    since: Instant,
}

struct Uploading {
    request: Uuid,
    item: Option<Uuid>,
}

struct Importing {
    item: Uuid,
    asset: Uuid,
}

/// The demo's `#Aurora/Aurora Interfaces` folder, made when missing: what
/// an account that saved interfaces before the list was the PC's has.
pub(crate) fn demo_folder(inv: &mut Inventory, agent: Uuid) -> Option<Uuid> {
    for _ in 0..2 {
        match library::resolve(inv).ok()? {
            library::Path::Ready(folder) => return Some(folder),
            library::Path::Loading => return None,
            library::Path::Missing { parent, brand } => {
                crate::world::inventory::actions::demo_mutate(inv, agent, library::create(parent, brand)).ok()?;
            }
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct State {
    /// The saved interfaces, shared by the accounts of the PC.
    pub(crate) library: Library,
    /// The PC's list was given (`use_library`): once per run.
    opened: bool,
    dialog: Option<Dialog>,
    name: String,
    filter: String,
    selected: Option<Uuid>,
    picker: Picker,
    completed_selection: Option<Selection>,
    last_saved: Option<Uuid>,
    /// The saved interface a click asked for.
    load_request: Option<Uuid>,
    export_request: Option<Uuid>,
    export: Option<Export>,
    uploading: Option<Uploading>,
    last_exported: Option<Uuid>,
    importing: Option<Importing>,
    removal: removal::State,
    removed: Option<Uuid>,
    message: Option<String>,
    dismissed: bool,
    catalog: library::Catalog,
    migration: migration::State,
    /// The inventory answers, and its notecards may be read (`session`).
    online: bool,
    can_preview: bool,
}

const IMPORT_ICON: &str = "file-import";
const EXPORT_ICON: &str = "file-export";

/// How "Import from notecard" and "Export to notecard" are written beside
/// Save and Delete: in full where the row has the room, else shortened, else
/// as icons, so that the selected interface's name stays readable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transfers {
    Named,
    Short,
    Icons,
}

impl Transfers {
    pub(super) const ALL: [Self; 3] = [Self::Named, Self::Short, Self::Icons];

    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Named => (
                aurora_i18n::tr!("toolbar-import-notecard"),
                aurora_i18n::tr!("toolbar-export-notecard"),
            ),
            Self::Short => (
                aurora_i18n::tr!("toolbar-import-notecard-short"),
                aurora_i18n::tr!("toolbar-export-notecard-short"),
            ),
            Self::Icons => ("", ""),
        }
    }

    /// The width of the two buttons and of the space between them.
    pub(super) fn width(self, ui: &egui::Ui) -> f32 {
        let (import, export) = self.labels();
        widgets::action_button_fit(ui, IMPORT_ICON, import)
            + ui.spacing().item_spacing.x
            + widgets::action_button_fit(ui, EXPORT_ICON, export)
    }
}

impl State {
    /// A notecard is on its way to or from the inventory.
    pub(super) fn busy(&self) -> bool {
        self.export.is_some() || self.uploading.is_some() || self.importing.is_some()
    }

    pub(crate) fn active(&self) -> bool {
        self.dialog.is_some()
            || self.busy()
            || self.removal.active()
            || self.export_request.is_some()
            || self.message.is_some() && !self.dismissed
    }

    /// The session ended: what belonged to its inventory goes, the PC's
    /// list stays.
    pub(crate) fn session_ended(&mut self) {
        *self = Self {
            library: std::mem::take(&mut self.library),
            opened: self.opened,
            ..Default::default()
        };
    }

    pub(crate) fn library_opened(&self) -> bool {
        self.opened
    }

    /// The list this run works on: the PC's file, or a demo scenario's own.
    pub(crate) fn use_library(&mut self, library: Library) {
        self.library = library;
        self.opened = true;
    }

    /// What the inventory allows this frame, for the notecard buttons.
    pub(crate) fn session(&mut self, inv: &Inventory) {
        self.online = !inv.root.is_nil();
        self.can_preview = inv.can_preview(7);
    }

    /// The saved interfaces, for the Interfaces block.
    pub(super) fn interfaces(&self) -> impl Iterator<Item = (Uuid, &str)> {
        self.library.entries().iter().map(|entry| (entry.id, entry.name.as_str()))
    }

    /// Loads the saved interface `item`, as a click on it in the editor.
    pub(super) fn request_load(&mut self, item: Uuid) {
        self.load_request = Some(item);
    }

    /// The saved interface to apply, asked by a click this frame.
    pub(crate) fn take_load(&mut self) -> Option<Uuid> {
        self.load_request.take()
    }

    /// What a load, a save, an import or an export has to say.
    pub(crate) fn notify(&mut self, reason: String) {
        self.message = Some(reason);
        self.dismissed = false;
    }

    /// Says that the last changes of the list could not be saved. Waits
    /// until nothing else is shown, or the next step would clear it unread.
    pub(crate) fn tell_refused(&mut self) {
        let shown = self.dialog.is_some() || self.removal.active() || self.busy() || self.message.is_some() && !self.dismissed;
        if !shown && self.library.take_refused() {
            self.notify(aurora_i18n::tr!("toolbar-saved-not-written").to_owned());
        }
    }

    pub(super) fn can_remove(&self, source: &Source) -> bool {
        source.personal().is_some_and(|id| self.library.get(id).is_some())
    }

    /// Asks to delete the saved interface `source` names.
    pub(crate) fn remove(&mut self, source: &Source) {
        if let Some(entry) = source.personal().and_then(|id| self.library.get(id))
            && !self.removal.active()
        {
            self.message = None;
            self.dismissed = false;
            self.removal.ask(entry.id, entry.name.clone());
        }
    }

    /// The saved interface deleted since the last call.
    pub(crate) fn take_removed(&mut self) -> Option<Uuid> {
        self.removed.take()
    }

    pub(crate) fn demo_remove(&mut self, source: &Source) {
        self.remove(source);
        if let Some(item) = self.removal.approve() {
            self.delete(item);
        }
    }

    fn delete(&mut self, item: Uuid) {
        if self.library.remove(item) {
            self.removed = Some(item);
        }
    }

    pub(crate) fn open(&mut self, dialog: Dialog) {
        if self.busy() {
            return;
        }
        self.dialog = Some(dialog);
        self.last_saved = None;
        self.name = aurora_i18n::tr!("toolbar-notecard-name").into();
        self.filter.clear();
        self.selected = None;
        self.picker = Picker::with_id("toolbar_interface_notecard_picker").labelled(|| {
            (
                aurora_i18n::tr!("toolbar-import-notecard"),
                aurora_i18n::tr!("toolbar-import-notecard-confirm"),
            )
        });
        self.message = None;
        self.dismissed = false;
        log::debug!("toolbar interface dialog opened: {dialog:?}");
    }

    pub(crate) fn take_selection(&mut self) -> Option<Selection> {
        self.completed_selection.take()
    }

    pub(crate) fn open_save(&mut self, source: Option<&Source>) {
        if self.busy() {
            return;
        }
        self.open(Dialog::Save);
        if let Some(source) = source {
            self.name = source.label().chars().take(saved::NAME_CHARS).collect();
            if let Some(entry) = source.personal().and_then(|id| self.library.get(id)) {
                self.selected = Some(entry.id);
                self.name.clone_from(&entry.name);
            }
        }
    }

    pub(super) fn preset_label<'a>(&'a self, source: &'a Source) -> &'a str {
        source
            .personal()
            .and_then(|id| self.library.get(id))
            .map_or(source.label(), |entry| &entry.name)
    }

    /// Saves the bars in the PC's list, under the dialog's name: over the
    /// interface chosen there or the one of that name, or as a new one.
    fn save(&mut self, toolbar: &ToolbarSettings, layout: &Layout, islands: bool) -> Result<(), String> {
        let target = self.library.target(&self.name, self.selected)?.map(|entry| entry.id);
        let name = saved::clean_name(&self.name).ok_or_else(|| aurora_i18n::tr!("toolbar-preset-save-unavailable").to_owned())?;
        let text = profile::write(toolbar, layout, islands)?;
        let baseline = profile::read(&text)?;
        let (item, revision) = self.library.put(target, &name, text);
        self.last_saved = Some(item);
        self.message = None;
        self.dismissed = false;
        self.completed_selection = Some(Selection {
            source: Source::Personal {
                item,
                name,
                owner: Uuid::nil(),
            },
            baseline,
            revision,
        });
        Ok(())
    }

    /// Writes the saved interface `item` to a notecard of
    /// `#Aurora/Aurora Interfaces`, under its name.
    pub(crate) fn export(&mut self, item: Uuid) {
        if !self.busy() {
            self.export_request = Some(item);
        }
    }

    fn start_export(&mut self, inv: &mut Inventory, item: Uuid) -> Result<Option<NetCommand>, String> {
        let (_, entry) = self.library.profile(item)?;
        let data = Notecard::default().encode(&entry.text)?;
        if inv.root.is_nil() {
            return Err(aurora_i18n::tr!("session-saving-is-unavailable-in-this-region").into());
        }
        self.message = None;
        self.dismissed = false;
        library::retry(inv);
        self.export = Some(Export {
            name: entry.name.clone(),
            data,
            root: inv.root,
            request: None,
            attempted: false,
            since: Instant::now(),
        });
        self.advance(inv)
    }

    fn advance(&mut self, inv: &mut Inventory) -> Result<Option<NetCommand>, String> {
        let Some(pending) = self.export.as_mut() else { return Ok(None) };
        if pending.root != inv.root || pending.since.elapsed() > Duration::from_secs(60) {
            self.export = None;
            return Err(library::unavailable());
        }
        if pending.request.is_some() {
            return Ok(None);
        }
        let path = match library::resolve(inv) {
            Ok(path) => path,
            Err(reason) => {
                self.export = None;
                return Err(reason);
            }
        };
        match path {
            library::Path::Loading => Ok(None),
            library::Path::Missing { parent, brand } => {
                if pending.attempted {
                    self.export = None;
                    return Err(library::unavailable());
                }
                let request = Uuid::new_v4();
                pending.request = Some(request);
                pending.attempted = true;
                Ok(Some(NetCommand::EditInventory {
                    request,
                    change: library::create(parent, brand),
                }))
            }
            library::Path::Ready(parent) => {
                let Some(pending) = self.export.take() else { return Ok(None) };
                self.catalog.sync(inv, parent);
                // the notecard of that name is replaced when it may be
                // (human's decision, 2026-12-03); its rights and its asset
                // are those of this frame
                let target = self.catalog.target(&pending.name)?.map(|entry| (entry.id, entry.asset));
                if target.is_some_and(|(item, asset)| !library::replaceable(inv, item, parent, asset)) {
                    return Err(aurora_i18n::tr!(
                        "toolbar-export-unavailable",
                        name = pending.name.as_str(),
                        folder = library::path()
                    ));
                }
                let request = Uuid::new_v4();
                self.uploading = Some(Uploading {
                    request,
                    item: target.map(|(id, _)| id),
                });
                Ok(Some(if let Some((item, _)) = target {
                    NetCommand::SaveInventoryContent {
                        request,
                        item,
                        asset_type: 7,
                        lua: false,
                        data: pending.data,
                    }
                } else {
                    NetCommand::CreateNotecardItem {
                        request,
                        parent,
                        name: pending.name,
                        data: pending.data,
                        permissions: None,
                    }
                }))
            }
        }
    }

    pub(crate) fn folders_created(&mut self, request: Uuid, result: &Result<aurora_net::inventory::operations::Reply, String>) -> bool {
        if !self.export.as_ref().is_some_and(|pending| pending.request == Some(request)) {
            return false;
        }
        if let Err(reason) = result {
            self.export = None;
            self.notify(reason.clone());
        } else if let Some(pending) = &mut self.export {
            pending.request = None;
        }
        true
    }

    /// The export's notecard was written, or refused.
    pub(crate) fn saved(&mut self, request: Uuid, result: &Result<InvItem, String>) -> bool {
        if !self.uploading.as_ref().is_some_and(|uploading| uploading.request == request) {
            return false;
        }
        let Some(uploading) = self.uploading.take() else { return false };
        self.dismissed = false;
        self.message = Some(match result {
            Ok(item) if item.asset_type == 7 && uploading.item.is_none_or(|expected| item.id == expected) => {
                self.last_exported = Some(item.id);
                aurora_i18n::tr!("toolbar-exported", name = item.name.as_str(), folder = library::path())
            }
            Ok(_) => aurora_i18n::tr!("toolbar-export-failed").into(),
            Err(reason) => reason.clone(),
        });
        true
    }

    pub(crate) fn demo_saved_item(&self) -> Option<Uuid> {
        self.last_saved
    }

    pub(crate) fn demo_exported_item(&self) -> Option<Uuid> {
        self.last_exported
    }

    pub(crate) fn demo_save(&mut self, toolbar: &ToolbarSettings, layout: &Layout, islands: bool) {
        self.dialog = None;
        if let Err(reason) = self.save(toolbar, layout, islands) {
            self.notify(reason);
        }
    }

    pub(crate) fn demo_import(&mut self, inv: &Inventory, item: Uuid) -> Option<NetCommand> {
        self.dialog = None;
        self.import(inv, item)
    }

    /// Reads the notecard `item`, to add its interface to the list.
    fn import(&mut self, inv: &Inventory, item: Uuid) -> Option<NetCommand> {
        if self.busy() || !inv.can_preview(7) {
            return None;
        }
        let Some(item) = context_notecards::available(inv, item).cloned() else {
            self.notify(aurora_i18n::tr!("toolbar-notecard-unavailable").into());
            return None;
        };
        self.message = None;
        self.dismissed = false;
        self.importing = Some(Importing {
            item: item.id,
            asset: item.asset_id,
        });
        Some(NetCommand::PreviewInventoryItem(item))
    }

    /// A notecard's download came back: the one-time reading's, or an
    /// import's, whose interface joins the list without replacing the bars.
    /// A name the list has for another interface gets a number, and the
    /// same interface under the same name is not added twice (human's
    /// decision, 2026-12-03). True when the download was one of those.
    pub(crate) fn loaded(&mut self, inv: &Inventory, item: Uuid, asset: Uuid, result: &Result<Vec<u8>, String>) -> bool {
        if self.migration.loaded(inv, &mut self.library, item, asset, result) {
            return true;
        }
        if !self.importing.as_ref().is_some_and(|pending| pending.item == item) {
            return false;
        }
        let Some(pending) = self.importing.take() else { return false };
        let available = context_notecards::available(inv, item).filter(|item| item.asset_id == pending.asset);
        let added = match available {
            Some(card) if inv.can_preview(7) && asset == pending.asset => result.as_ref().map_err(Clone::clone).and_then(|bytes| {
                if bytes.len() > MAX_TEXT_BYTES + 4096 {
                    return Err(aurora_i18n::tr!("toolbar-notecard-invalid").into());
                }
                let note = Notecard::decode(bytes)?;
                self.library.add(Uuid::new_v4(), &card.name, &note.text)
            }),
            _ => Err(aurora_i18n::tr!("toolbar-notecard-unavailable").into()),
        };
        let message = match added {
            Ok(Added::New(_, name)) => aurora_i18n::tr!("toolbar-imported", name = name.as_str()),
            Ok(Added::Existing(id)) => {
                let name = self.library.get(id).map_or("", |entry| entry.name.as_str());
                aurora_i18n::tr!("toolbar-import-existing", name = name)
            }
            Err(reason) => reason,
        };
        self.notify(message);
        true
    }

    /// One step of the one-time reading of the account's notecards.
    pub(crate) fn migrate(&mut self, inv: &mut Inventory, account: Uuid) -> Option<NetCommand> {
        self.migration.step(inv, &mut self.library, account)
    }

    /// Once that reading ends: the notecards whose interface the list holds
    /// under another id.
    pub(crate) fn take_migrated(&mut self) -> Option<HashMap<Uuid, Uuid>> {
        self.migration.take_finished()
    }

    /// "Import from notecard" and "Export to notecard", beside the Save and
    /// Delete of the editor's first row (human request, 2026-12-03), written
    /// as `form` says.
    pub(super) fn transfers(&mut self, ui: &mut egui::Ui, p: &Palette, active: Option<&Source>, form: Transfers) {
        let current = active.and_then(Source::personal).filter(|id| self.library.get(*id).is_some());
        let idle = self.online && !self.busy();
        let (import_label, export_label) = form.labels();
        let size = |ui: &egui::Ui, icon: &str, label: &str| egui::vec2(widgets::action_button_fit(ui, icon, label), 30.0);
        let import_size = size(ui, IMPORT_ICON, import_label);
        let import = ui
            .add_enabled_ui(idle && self.can_preview, |ui| {
                widgets::action_button(ui, p, IMPORT_ICON, import_label, widgets::ActionKind::Flat, import_size)
            })
            .inner
            .on_hover_text(aurora_i18n::tr!("toolbar-import-notecard-tip"))
            .on_disabled_hover_text(aurora_i18n::tr!("toolbar-import-notecard-tip"));
        // the saved interface in use is the one exported: a preset or
        // unsaved bars are saved first
        let export_size = size(ui, EXPORT_ICON, export_label);
        let export = ui
            .add_enabled_ui(idle && current.is_some(), |ui| {
                widgets::action_button(ui, p, EXPORT_ICON, export_label, widgets::ActionKind::Flat, export_size)
            })
            .inner
            .on_hover_text(aurora_i18n::tr!("toolbar-export-notecard-tip", folder = library::path()))
            .on_disabled_hover_text(aurora_i18n::tr!("toolbar-export-notecard-select"));
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique("toolbar_interface_import"), import.rect);
            data.insert_temp(egui::Id::unique("toolbar_interface_export"), export.rect);
        });
        if import.clicked() {
            self.open(Dialog::Import);
        }
        if export.clicked()
            && let Some(item) = current
        {
            self.export(item);
        }
    }

    /// The saved interfaces of the editor, each with its eye
    /// (`editor::interface_eye`): the eye a click opened or closed, if any.
    pub(super) fn presets(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        locked: bool,
        active: Option<&Source>,
        hidden: &std::collections::BTreeSet<String>,
    ) -> Option<(String, bool)> {
        let mut toggled = None;
        widgets::section_header(ui, p, "folder-filled", aurora_i18n::tr!("toolbar-saved-interfaces"));
        let current = active.and_then(Source::personal).filter(|id| self.library.get(*id).is_some());
        if self.library.entries().is_empty() {
            let text = if self.migration.running() {
                aurora_i18n::tr!("common-loading")
            } else {
                aurora_i18n::tr!("toolbar-saved-interfaces-empty")
            };
            ui.label(egui::RichText::new(text).color(p.muted));
        } else {
            // no scroll area of their own: the editor's interface section
            // scrolls, and one inside it hid the rows past its 100 points
            // (human report, 2026-11-26). Each place is taken in the row
            // first, which wraps it as the presets' row does: a group per
            // button (`push_id`, `add_enabled_ui`) is placed without wrapping,
            // and widened the editor past its window.
            let mut clicked = None;
            ui.horizontal_wrapped(|ui| {
                for entry in self.library.entries() {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(190.0, 30.0), egui::Sense::hover());
                    let selected = current == Some(entry.id);
                    // the interface lock never stops a change of interface
                    // (human request, 2026-11-26): only the eyes keep to it
                    let mut button = ui.new_child(egui::UiBuilder::new().id_salt(entry.id).max_rect(rect));
                    let response = widgets::action_button_trailing(
                        &mut button,
                        p,
                        "file-text-filled",
                        &entry.name,
                        if selected {
                            widgets::ActionKind::Primary
                        } else {
                            widgets::ActionKind::Flat
                        },
                        rect.size(),
                        super::editor::EYE_ROOM,
                    );
                    let key = entry.id.to_string();
                    let shown = !hidden.contains(&key);
                    let mut eye = ui.new_child(egui::UiBuilder::new().id_salt(("eye", entry.id)).max_rect(rect));
                    if locked {
                        eye.disable();
                    }
                    if let Some(shown) = super::editor::interface_eye(&mut eye, p, response.rect, &key, shown, selected) {
                        toggled = Some((key.clone(), shown));
                    }
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(egui::Id::unique(("toolbar_saved_interface", entry.id)), response.rect));
                    if response.clicked() {
                        clicked = Some(entry.id);
                    }
                }
            });
            if let Some(item) = clicked {
                self.request_load(item);
            }
        }
        toggled
    }

    /// Saved interfaces named `names`, each another built-in arrangement.
    #[cfg(test)]
    pub(super) fn test_interfaces(&mut self, names: &[&str]) -> Vec<Uuid> {
        use super::presets::Preset;
        let layout = Layout::default();
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let preset = Preset::ALL[index % Preset::ALL.len()];
                let text = profile::write(&preset.layout(&layout), &layout, preset != Preset::Legacy).expect("interface");
                self.library.put(None, name, text).0
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn importing(&self, item: Uuid) -> bool {
        self.importing.as_ref().is_some_and(|pending| pending.item == item)
    }

    /// The dialogs and the notecard transfers: the command to send, if any.
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        inv: &mut Inventory,
        toolbar: &ToolbarSettings,
        layout: &Layout,
        islands: bool,
    ) -> Option<NetCommand> {
        let step = match self.export_request.take() {
            Some(item) if !self.busy() => self.start_export(inv, item),
            _ => self.advance(inv),
        };
        let mut command = match step {
            Ok(command) => command,
            Err(reason) => {
                self.export = None;
                self.notify(reason);
                None
            }
        };
        if self.dialog == Some(Dialog::Import) {
            let (close, selected) = self
                .picker
                .show(ctx, p, inv, &mut self.filter, &mut self.selected, inv.can_preview(7));
            if let Some(item) = selected {
                command = self.import(inv, item);
            }
            if close || command.is_some() {
                log::debug!("toolbar notecard picker closed: cancel={close}, submitted={}", command.is_some());
                self.dialog = None;
            }
        } else if self.dialog == Some(Dialog::Save) {
            let (mut close, save) = save_picker::show(ctx, p, &self.library, &mut self.name, &mut self.selected);
            if save {
                if let Err(reason) = self.save(toolbar, layout, islands) {
                    self.notify(reason);
                }
                close = true;
            }
            if close {
                self.dialog = None;
            }
        }
        if let Some(item) = self.removal.show(ctx, p) {
            self.delete(item);
        }
        if self.dialog.is_none() && !self.dismissed && !self.removal.active() && (self.message.is_some() || self.busy()) {
            let mut close = false;
            let pending = self.busy();
            let modal = widgets::Modal::new(egui::Id::unique("toolbar_notecard_result")).show(ctx, |ui| {
                ui.set_width(400.0);
                crate::ui::widgets::dialog_text(
                    ui,
                    self.message.clone().unwrap_or_else(|| aurora_i18n::tr!("common-loading").into()),
                );
                if pending {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                close = widgets::default_button(ui.button(aurora_i18n::tr!("common-close"))).clicked();
            });
            if close || modal.should_close() {
                self.message = None;
                self.dismissed = true;
            }
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ui::toolbar::presets::Preset, world::inventory::actions};

    const ACCOUNT: Uuid = Uuid::from_u128(2);

    #[test]
    fn a_refused_save_is_told_once_nothing_else_is_shown() {
        let mut state = State {
            dialog: Some(Dialog::Import),
            ..Default::default()
        };
        state.library.refuse_for_test();
        state.tell_refused();
        assert!(state.message.is_none(), "the picker is open");
        state.dialog = None;
        state.notify("imported".into());
        state.tell_refused();
        assert_eq!(state.message.as_deref(), Some("imported"), "not read yet");
        state.message = None;
        state.tell_refused();
        assert_eq!(state.message.as_deref(), Some(aurora_i18n::tr!("toolbar-saved-not-written")));
    }

    fn inventory() -> (Inventory, InvItem) {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        inv.folders.insert(
            inv.root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: inv.root,
                    type_default: 8,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: crate::world::inventory::FetchState::Fetched,
                library: false,
            },
        );
        crate::world::inventory::demo::seed(&mut inv, ACCOUNT);
        let change = library::create(inv.root, true);
        actions::demo_mutate(&mut inv, ACCOUNT, change).expect("interface folders");
        let item = inv.items.values().find(|item| item.asset_type == 7).expect("demo notecard").clone();
        (inv, item)
    }

    fn folder(inv: &mut Inventory) -> Uuid {
        let library::Path::Ready(folder) = library::resolve(inv).expect("path") else {
            panic!("folder")
        };
        folder
    }

    /// A notecard named `name` in `#Aurora/Aurora Interfaces`.
    fn folder_card(inv: &mut Inventory, template: &InvItem, id: u128, name: &str) -> InvItem {
        let mut item = template.clone();
        item.id = Uuid::from_u128(id);
        item.asset_id = Uuid::from_u128(id + 10_000);
        item.parent = folder(inv);
        item.name = name.into();
        inv.add_items(vec![item.clone()]);
        item
    }

    fn interface(preset: Preset) -> String {
        let layout = Layout::default();
        profile::write(&preset.layout(&layout), &layout, preset != Preset::Legacy).expect("interface")
    }

    fn card(text: &str) -> Vec<u8> {
        Notecard::default().encode(text).expect("notecard")
    }

    fn personal(item: Uuid, name: &str) -> Source {
        Source::Personal {
            item,
            name: name.into(),
            owner: Uuid::nil(),
        }
    }

    fn ui_frame(
        ctx: &egui::Context,
        state: &mut State,
        inv: &mut Inventory,
        toolbar: &ToolbarSettings,
        events: Vec<egui::Event>,
    ) -> Option<NetCommand> {
        let p = crate::theme::Theme::default().palette();
        let mut command = None;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 720.0))),
                time: Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) as f64 * 0.1),
                events,
                ..Default::default()
            },
            |ui| {
                let mut editor = true;
                widgets::Floater::new(
                    "toolbar_editor",
                    aurora_i18n::tr!("toolbar-title"),
                    egui::pos2(150.0, 60.0),
                    egui::vec2(700.0, 550.0),
                )
                .show(ui.ctx(), &p, &mut editor, |ui| {
                    ui.label(aurora_i18n::tr!("toolbar-presets"));
                });
                if let Some(value) = state.show(ui.ctx(), &p, inv, toolbar, &Layout::default(), true) {
                    command = Some(value);
                }
            },
        )
        .textures_delta
        .clear();
        command
    }

    /// One frame of the editor's notecard buttons and of its "Interface layouts" list.
    fn list_frame(ctx: &egui::Context, state: &mut State, locked: bool, active: Option<&Source>, events: Vec<egui::Event>) {
        let p = crate::theme::Theme::default().palette();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 720.0))),
                time: Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) as f64 * 0.1),
                events,
                ..Default::default()
            },
            |ui| {
                ui.horizontal(|ui| state.transfers(ui, &p, active, Transfers::Named));
                state.presets(ui, &p, locked, active, &Default::default());
            },
        )
        .textures_delta
        .clear();
    }

    fn click_events(point: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    }

    fn rect(ctx: &egui::Context, id: impl std::hash::Hash + std::fmt::Debug) -> egui::Pos2 {
        ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(id)))
            .expect("a control of the dialog")
            .center()
    }

    fn themed() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        ctx
    }

    #[test]
    fn saving_an_interface_keeps_it_on_the_pc_and_sends_nothing() {
        let (mut inv, _) = inventory();
        let before = (inv.items.len(), inv.folders.len());
        let layout = Layout::default();
        let toolbar = Preset::OldSchool.layout(&layout);
        let ctx = themed();
        let mut state = State::default();
        state.open_save(None);
        for _ in 0..4 {
            assert!(ui_frame(&ctx, &mut state, &mut inv, &toolbar, Vec::new()).is_none());
        }
        let name = rect(&ctx, "toolbar_note_name");
        for pressed in [true, false] {
            ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(name, pressed));
        }
        ui_frame(&ctx, &mut state, &mut inv, &toolbar, vec![egui::Event::Text(" portable".into())]);
        assert!(state.name.contains("portable"));
        let expected = state.name.trim().to_string();
        let save = rect(&ctx, "toolbar_note_save");
        for pressed in [true, false] {
            assert!(
                ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(save, pressed)).is_none(),
                "a save writes no notecard"
            );
        }
        assert!(state.dialog.is_none() && !state.active(), "a save says nothing");
        let selection = state.take_selection().expect("the saved interface is the selected one");
        let id = selection.source.personal().expect("saved interface");
        assert_eq!(state.library.get(id).expect("in the list").name, expected);
        assert_eq!(selection.baseline, state.library.profile(id).expect("reads").0);
        assert_eq!(selection.revision, 0);
        // edited then saved again: the Save dialog opens on it and replaces
        // it, without a second interface
        let mut edited = toolbar.clone();
        edited.address_visible = Some(!edited.address_visible.unwrap_or(true));
        state.open_save(Some(&selection.source));
        assert_eq!((state.selected, state.name.as_str()), (Some(id), expected.as_str()));
        for _ in 0..4 {
            ui_frame(&ctx, &mut state, &mut inv, &edited, Vec::new());
        }
        let save = rect(&ctx, "toolbar_note_save");
        for pressed in [true, false] {
            assert!(ui_frame(&ctx, &mut state, &mut inv, &edited, click_events(save, pressed)).is_none());
        }
        let again = state.take_selection().expect("saved again");
        assert_eq!((again.source.personal(), again.revision), (Some(id), 1));
        assert_eq!(state.library.entries().len(), 1);
        assert_eq!(again.baseline.toolbar.address_visible, edited.address_visible);
        assert_ne!(again.baseline, selection.baseline);
        assert_eq!((inv.items.len(), inv.folders.len()), before, "the inventory is not touched");
    }

    #[test]
    fn an_exported_interface_imports_back_as_the_same_interface() {
        let (mut inv, template) = inventory();
        let destination = folder(&mut inv);
        let text = interface(Preset::Photographer);
        let mut state = State::default();
        let (id, _) = state.library.put(None, "Studio", text.clone());
        let Some(NetCommand::CreateNotecardItem {
            request,
            parent,
            name,
            data,
            permissions,
        }) = state.start_export(&mut inv, id).expect("export")
        else {
            panic!("a new notecard")
        };
        assert_eq!((parent, name.as_str()), (destination, "Studio"));
        assert!(permissions.is_none(), "the grid's default rights for a new notecard");
        assert!(state.busy());
        let mut written = template.clone();
        written.id = Uuid::from_u128(400);
        written.asset_id = Uuid::from_u128(401);
        written.parent = parent;
        written.name = name;
        assert!(!state.saved(Uuid::new_v4(), &Ok(written.clone())), "another request's reply");
        assert!(state.saved(request, &Ok(written.clone())));
        assert!(!state.busy());
        assert_eq!(
            state.message.as_deref(),
            Some(aurora_i18n::tr!("toolbar-exported", name = "Studio", folder = library::path()).as_str())
        );
        assert_eq!(state.library.entries().len(), 1, "an export changes nothing in the list");
        inv.add_items(vec![written.clone()]);
        // on a PC that does not have it: the same interface, under its name
        let mut other = State::default();
        assert!(matches!(other.import(&inv, written.id), Some(NetCommand::PreviewInventoryItem(asked)) if asked.id == written.id));
        assert!(other.importing(written.id));
        assert!(
            !other.loaded(&inv, Uuid::new_v4(), written.asset_id, &Ok(data.clone())),
            "another notecard's download"
        );
        assert!(other.loaded(&inv, written.id, written.asset_id, &Ok(data.clone())));
        let [entry] = other.library.entries() else {
            panic!("one interface imported")
        };
        assert_eq!((entry.name.as_str(), entry.text.as_str()), ("Studio", text.as_str()));
        assert_eq!(
            other.library.profile(entry.id).expect("reads").0,
            state.library.profile(id).expect("reads").0
        );
        assert_eq!(
            other.message.as_deref(),
            Some(aurora_i18n::tr!("toolbar-imported", name = "Studio").as_str())
        );
        // an import adds to the list and leaves the bars alone
        assert!(other.take_selection().is_none() && other.take_load().is_none());
        // on the PC that has it: nothing is added
        assert!(state.import(&inv, written.id).is_some());
        assert!(state.loaded(&inv, written.id, written.asset_id, &Ok(data)));
        assert_eq!(state.library.entries().len(), 1);
        assert_eq!(
            state.message.as_deref(),
            Some(aurora_i18n::tr!("toolbar-import-existing", name = "Studio").as_str())
        );
    }

    #[test]
    fn an_import_under_a_taken_name_keeps_both_interfaces() {
        let (mut inv, template) = inventory();
        let studio = folder_card(&mut inv, &template, 600, "Studio");
        let data = card(&interface(Preset::Photographer));
        let mut state = State::default();
        let (held, _) = state.library.put(None, "Studio", interface(Preset::OldSchool));
        for _ in 0..2 {
            assert!(state.import(&inv, studio.id).is_some());
            assert!(state.loaded(&inv, studio.id, studio.asset_id, &Ok(data.clone())));
            let names: Vec<_> = state.library.entries().iter().map(|entry| entry.name.as_str()).collect();
            assert_eq!(names, ["Studio", "Studio (2)"]);
        }
        assert_eq!(state.library.get(held).expect("kept").text, interface(Preset::OldSchool));
        assert_eq!(
            state.message.as_deref(),
            Some(aurora_i18n::tr!("toolbar-import-existing", name = "Studio (2)").as_str())
        );
    }

    #[test]
    fn an_import_adds_nothing_from_a_notecard_that_holds_no_interface_or_may_not_be_read() {
        let (mut inv, item) = inventory();
        let data = card(&interface(Preset::Photographer));
        for case in 0..6 {
            let mut state = State::default();
            assert!(state.import(&inv, item.id).is_some());
            let mut asset = item.asset_id;
            let mut result = Ok(data.clone());
            match case {
                0 => inv.rlva_preview_mask = 2,
                1 => asset = Uuid::new_v4(),
                2 => result = Ok(b"{}".to_vec()),
                3 => result = Err("download failed".into()),
                4 => inv.items.get_mut(&item.id).expect("card").owner_mask &= !actions::COPY,
                _ => result = Ok(card("Shopping list")),
            }
            assert!(state.loaded(&inv, item.id, asset, &result), "case {case}");
            assert!(!state.importing(item.id));
            assert!(state.library.entries().is_empty(), "case {case}");
            assert!(state.message.is_some(), "case {case}");
            inv.rlva_preview_mask = 0;
            inv.items.insert(item.id, item.clone());
        }
        // a notecard that may not be copied is not even asked for
        inv.items.get_mut(&item.id).expect("card").owner_mask &= !actions::COPY;
        let mut state = State::default();
        assert!(state.import(&inv, item.id).is_none());
        assert!(state.message.is_some() && !state.busy());
    }

    #[test]
    fn an_export_replaces_the_notecard_of_its_name_when_it_may_be_changed() {
        let (mut inv, template) = inventory();
        let held = folder_card(&mut inv, &template, 500, "Studio");
        let mut state = State::default();
        let (id, _) = state.library.put(None, "Studio", interface(Preset::Photographer));
        let Some(NetCommand::SaveInventoryContent {
            request,
            item,
            asset_type: 7,
            data,
            ..
        }) = state.start_export(&mut inv, id).expect("export")
        else {
            panic!("its notecard is updated")
        };
        assert_eq!(item, held.id);
        assert_eq!(Notecard::decode(&data).expect("notecard").text, interface(Preset::Photographer));
        // the reply of another item is not a success
        let mut wrong = held.clone();
        wrong.id = Uuid::new_v4();
        assert!(state.saved(request, &Ok(wrong)));
        assert_eq!(state.message.as_deref(), Some(aurora_i18n::tr!("toolbar-export-failed")));
        // a notecard that may not be copied or changed is never written over
        for missing in [actions::COPY, actions::MODIFY] {
            inv.items.get_mut(&held.id).expect("item").owner_mask = held.owner_mask & !missing;
            assert!(state.start_export(&mut inv, id).is_err());
            assert!(!state.busy());
        }
        inv.items.insert(held.id, held.clone());
        assert!(state.start_export(&mut inv, id).expect("allowed again").is_some());
        // nor one of two of that name: which one is not ours to guess
        let mut state = State::default();
        let (id, _) = state.library.put(None, "Studio", interface(Preset::Photographer));
        folder_card(&mut inv, &template, 501, "Studio");
        assert_eq!(
            state.start_export(&mut inv, id).err(),
            Some(aurora_i18n::tr!(
                "toolbar-export-unavailable",
                name = "Studio",
                folder = library::path()
            ))
        );
        assert!(!state.busy());
        // an interface that left the list meanwhile
        assert!(state.start_export(&mut inv, Uuid::new_v4()).is_err());
    }

    #[test]
    fn an_export_waits_for_the_inventory_and_its_confirmed_remapped_folders() {
        let (mut inv, _) = inventory();
        let destination = folder(&mut inv);
        let brand = inv.folders[&destination].info.parent;
        inv.remove(&[destination, brand]);
        inv.queue.clear();
        let root = inv.root;
        inv.folders.get_mut(&root).expect("root").state = crate::world::inventory::FetchState::Unknown;
        let mut state = State::default();
        let (id, _) = state.library.put(None, "Studio", interface(Preset::OldSchool));
        assert!(state.start_export(&mut inv, id).expect("queued").is_none());
        assert_eq!(inv.queue, vec![(root, false)]);
        assert!(state.advance(&mut inv).expect("still fetching").is_none());
        assert_eq!(inv.queue.len(), 1);
        inv.folders.get_mut(&root).expect("root").state = crate::world::inventory::FetchState::Fetched;
        let Some(NetCommand::EditInventory { request, mut change }) = state.advance(&mut inv).expect("prepare folders") else {
            panic!("folder creation")
        };
        assert_eq!(change.operations.len(), 2);
        assert!(state.advance(&mut inv).expect("waiting for acknowledgement").is_none());
        assert!(!state.folders_created(Uuid::new_v4(), &Err("unrelated".into())));
        let mut remapped = std::collections::HashMap::new();
        for operation in &mut change.operations {
            if let aurora_net::inventory::operations::Operation::Folder { id, parent, .. } = operation {
                *parent = remapped.get(parent).copied().unwrap_or(*parent);
                let actual = Uuid::new_v4();
                remapped.insert(*id, actual);
                *id = actual;
            }
        }
        change.refresh = change.refresh.iter().map(|id| remapped.get(id).copied().unwrap_or(*id)).collect();
        let mut reply = actions::demo_mutate(&mut inv, ACCOUNT, change).expect("native folder reply");
        reply.created = remapped;
        assert!(state.folders_created(request, &Ok(reply)));
        let destination = folder(&mut inv);
        let Some(NetCommand::CreateNotecardItem { parent, name, data, .. }) = state.advance(&mut inv).expect("upload") else {
            panic!("notecard creation")
        };
        assert_eq!(parent, destination);
        assert_eq!(name, "Studio");
        assert!(profile::read(&Notecard::decode(&data).expect("notecard").text).is_ok());
        assert!(state.advance(&mut inv).expect("only one upload").is_none());
    }

    #[test]
    fn an_export_is_cancelled_by_a_folder_failure_a_timeout_or_an_account_change() {
        for case in 0..3 {
            let (mut inv, _) = inventory();
            let destination = folder(&mut inv);
            inv.remove(&[destination]);
            let mut state = State::default();
            let (id, _) = state.library.put(None, "Studio", interface(Preset::OldSchool));
            let Some(NetCommand::EditInventory { request, change }) = state.start_export(&mut inv, id).expect("export") else {
                panic!("create child only")
            };
            assert_eq!(change.operations.len(), 1, "retain the existing #Aurora folder");
            if case == 0 {
                assert!(state.folders_created(request, &Err("folder rejected".into())));
                assert_eq!(state.message.as_deref(), Some("folder rejected"));
            } else {
                if case == 1 {
                    inv.root = Uuid::new_v4();
                } else {
                    state.export.as_mut().expect("pending").since = Instant::now() - Duration::from_secs(61);
                }
                assert!(state.advance(&mut inv).is_err());
            }
            assert!(!state.busy());
        }
    }

    /// What the inventory holds: its items where they are, and its folders.
    fn held(inv: &Inventory) -> (Vec<(Uuid, Uuid, String, Uuid, u32)>, usize) {
        let mut items: Vec<_> = inv
            .items
            .values()
            .map(|item| (item.id, item.parent, item.name.clone(), item.asset_id, item.owner_mask))
            .collect();
        items.sort();
        (items, inv.folders.len())
    }

    /// The reading of an account's notecards, each download answered from
    /// `contents`: what was asked for.
    fn read_folder(state: &mut State, inv: &mut Inventory, account: Uuid, contents: &HashMap<Uuid, Result<Vec<u8>, String>>) -> Vec<Uuid> {
        let mut asked = Vec::new();
        for _ in 0..32 {
            match state.migrate(inv, account) {
                Some(NetCommand::PreviewInventoryItem(item)) => {
                    asked.push(item.id);
                    assert!(state.loaded(inv, item.id, item.asset_id, &contents[&item.id]));
                }
                Some(_) => panic!("the reading only downloads notecards"),
                None => {}
            }
        }
        asked
    }

    #[test]
    fn an_accounts_notecards_are_read_into_the_list_once_and_the_inventory_is_left_alone() {
        let (mut inv, template) = inventory();
        let studio = folder_card(&mut inv, &template, 700, "Studio");
        let portrait = folder_card(&mut inv, &template, 701, "Portrait");
        let notes = folder_card(&mut inv, &template, 702, "Notes");
        let mut kept = template.clone();
        kept.owner_mask &= !actions::COPY;
        let kept = folder_card(&mut inv, &kept, 703, "No copy");
        let contents = HashMap::from([
            (studio.id, Ok(card(&interface(Preset::Photographer)))),
            (portrait.id, Ok(card(&interface(Preset::OldSchool)))),
            (notes.id, Ok(card("Shopping list"))),
        ]);
        let before = held(&inv);
        let mut state = State::default();
        let mut asked = read_folder(&mut state, &mut inv, ACCOUNT, &contents);
        asked.sort();
        assert_eq!(asked, [studio.id, portrait.id, notes.id], "never a notecard that may not be copied");
        // each interface keeps its notecard's id: what named it still does
        let names: Vec<_> = state
            .library
            .entries()
            .iter()
            .map(|entry| (entry.id, entry.name.as_str()))
            .collect();
        assert_eq!(names, [(portrait.id, "Portrait"), (studio.id, "Studio")]);
        assert!(state.library.get(kept.id).is_none());
        assert!(state.library.migrated(ACCOUNT));
        assert_eq!(state.take_migrated(), Some(HashMap::new()));
        assert!(!state.active(), "nothing is shown");
        assert_eq!(held(&inv), before, "nothing is changed in the inventory");
        // at the next login nothing is read again, even with a new notecard
        folder_card(&mut inv, &template, 704, "Later");
        let mut next = State {
            library: std::mem::take(&mut state.library),
            ..Default::default()
        };
        assert!(read_folder(&mut next, &mut inv, ACCOUNT, &contents).is_empty());
        assert!(next.take_migrated().is_none());
        assert_eq!(next.library.entries().len(), 2);
    }

    #[test]
    fn a_failed_download_leaves_the_account_to_be_read_again_without_a_duplicate() {
        let (mut inv, template) = inventory();
        let studio = folder_card(&mut inv, &template, 710, "Studio");
        let portrait = folder_card(&mut inv, &template, 711, "Portrait");
        let mut contents = HashMap::from([
            (studio.id, Ok(card(&interface(Preset::Photographer)))),
            (portrait.id, Err("timed out".to_owned())),
        ]);
        let mut state = State::default();
        assert_eq!(read_folder(&mut state, &mut inv, ACCOUNT, &contents).len(), 2);
        assert!(!state.library.migrated(ACCOUNT));
        assert_eq!(state.library.entries().len(), 1);
        assert!(state.take_migrated().is_some(), "the session's reading is over");
        // RLVa's @viewnote holds the reading back, without giving it up
        let mut next = State {
            library: std::mem::take(&mut state.library),
            ..Default::default()
        };
        inv.rlva_preview_mask = 2;
        assert!(read_folder(&mut next, &mut inv, ACCOUNT, &contents).is_empty());
        assert!(!next.library.migrated(ACCOUNT) && next.take_migrated().is_none());
        inv.rlva_preview_mask = 0;
        contents.insert(portrait.id, Ok(card(&interface(Preset::OldSchool))));
        assert_eq!(read_folder(&mut next, &mut inv, ACCOUNT, &contents).len(), 2);
        assert!(next.library.migrated(ACCOUNT));
        assert_eq!(next.library.entries().len(), 2);
        assert_eq!(next.take_migrated(), Some(HashMap::new()));
    }

    #[test]
    fn a_second_accounts_copy_of_an_interface_is_not_added_twice() {
        let (mut inv, template) = inventory();
        let first = folder_card(&mut inv, &template, 720, "Studio");
        let mut state = State::default();
        let contents = HashMap::from([(first.id, Ok(card(&interface(Preset::Photographer))))]);
        read_folder(&mut state, &mut inv, ACCOUNT, &contents);
        // the other account's folder: the same interface, and another one of
        // the same name
        let other = Uuid::from_u128(3);
        let (mut inv, template) = inventory();
        let copy = folder_card(&mut inv, &template, 730, "Studio");
        let different = folder_card(&mut inv, &template, 731, "Studio");
        let contents = HashMap::from([
            (copy.id, Ok(card(&interface(Preset::Photographer)))),
            (different.id, Ok(card(&interface(Preset::Legacy)))),
        ]);
        let mut next = State {
            library: std::mem::take(&mut state.library),
            ..Default::default()
        };
        assert_eq!(read_folder(&mut next, &mut inv, other, &contents).len(), 2);
        let names: Vec<_> = next.library.entries().iter().map(|entry| (entry.id, entry.name.as_str())).collect();
        assert_eq!(names, [(first.id, "Studio"), (different.id, "Studio (2)")]);
        assert!(next.library.migrated(ACCOUNT) && next.library.migrated(other));
        // what named the copy's notecard follows it to the interface kept
        assert_eq!(next.take_migrated(), Some(HashMap::from([(copy.id, first.id)])));
    }

    #[test]
    fn an_account_without_the_folder_has_nothing_to_read_and_gets_no_folder() {
        let (mut inv, _) = inventory();
        let destination = folder(&mut inv);
        inv.remove(&[destination]);
        let folders = inv.folders.len();
        let mut state = State::default();
        assert!(read_folder(&mut state, &mut inv, ACCOUNT, &HashMap::new()).is_empty());
        assert!(state.library.migrated(ACCOUNT));
        assert_eq!(inv.folders.len(), folders);
        // no account, no reading
        let mut state = State::default();
        assert!(state.migrate(&mut inv, Uuid::nil()).is_none());
        assert!(!state.library.migrated(Uuid::nil()));
    }

    #[test]
    fn a_click_on_a_saved_interface_asks_for_it_even_locked() {
        for locked in [false, true] {
            let ctx = themed();
            let mut state = State::default();
            let ids = state.test_interfaces(&["Studio"]);
            for _ in 0..4 {
                list_frame(&ctx, &mut state, locked, None, Vec::new());
            }
            let point = rect(&ctx, ("toolbar_saved_interface", ids[0]));
            list_frame(&ctx, &mut state, locked, None, click_events(point, true));
            assert!(state.take_load().is_none());
            list_frame(&ctx, &mut state, locked, None, click_events(point, false));
            // the interface lock never stops a change of interface (human
            // request, 2026-11-26)
            assert_eq!(state.take_load(), Some(ids[0]), "locked={locked}");
            assert!(!state.active(), "a saved interface loads without a download");
        }
    }

    #[test]
    fn the_notecard_buttons_import_any_time_and_export_the_saved_interface_in_use() {
        let (inv, _) = inventory();
        let ctx = themed();
        let mut state = State::default();
        let ids = state.test_interfaces(&["Studio"]);
        let click = |state: &mut State, active: Option<&Source>, control: &str| {
            for _ in 0..3 {
                list_frame(&ctx, state, false, active, Vec::new());
            }
            let point = rect(&ctx, control);
            for pressed in [true, false] {
                list_frame(&ctx, state, false, active, click_events(point, pressed));
            }
        };
        let studio = personal(ids[0], "Studio");
        // before the inventory answers (and outside a session): neither
        click(&mut state, Some(&studio), "toolbar_interface_export");
        click(&mut state, Some(&studio), "toolbar_interface_import");
        assert!(state.export_request.is_none() && state.dialog.is_none());
        state.session(&inv);
        // a preset, unsaved bars or an interface that left the list: nothing
        // to export
        let gone = personal(Uuid::new_v4(), "Gone");
        for active in [None, Some(&Source::Builtin(Preset::Light)), Some(&Source::Custom), Some(&gone)] {
            click(&mut state, active, "toolbar_interface_export");
            assert!(state.export_request.is_none(), "{active:?}");
        }
        click(&mut state, Some(&studio), "toolbar_interface_export");
        assert_eq!(state.export_request, Some(ids[0]));
        state.export_request = None;
        click(&mut state, None, "toolbar_interface_import");
        assert_eq!(state.dialog, Some(Dialog::Import));
        // RLVa's @viewnote: no notecard is read, an export still writes one
        let mut state = State::default();
        let ids = state.test_interfaces(&["Studio"]);
        let mut restricted = inv;
        restricted.rlva_preview_mask = 2;
        state.session(&restricted);
        click(&mut state, None, "toolbar_interface_import");
        assert!(state.dialog.is_none());
        let studio = personal(ids[0], "Studio");
        click(&mut state, Some(&studio), "toolbar_interface_export");
        assert_eq!(state.export_request, Some(ids[0]));
    }

    #[test]
    fn the_import_dialog_is_the_notecard_picker_and_waits_for_its_load_button() {
        let (mut inv, item) = inventory();
        let toolbar = Preset::OldSchool.layout(&Layout::default());
        let ctx = themed();
        let mut state = State::default();
        state.open(Dialog::Import);
        state.filter = item.name.clone();
        for _ in 0..4 {
            assert!(ui_frame(&ctx, &mut state, &mut inv, &toolbar, Vec::new()).is_none());
        }
        let row = rect(&ctx, ("menu_note_row", item.id));
        assert_eq!(
            ctx.layer_id_at(row).map(|layer| layer.id),
            Some(egui::Id::unique("toolbar_interface_notecard_picker")),
            "the inventory chooser opens above the interface editor"
        );
        for pressed in [true, false] {
            assert!(ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(row, pressed)).is_none());
        }
        assert_eq!(state.selected, Some(item.id));
        let load = rect(&ctx, "menu_note_reload");
        ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(load, true));
        assert!(
            matches!(ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(load, false)), Some(NetCommand::PreviewInventoryItem(selected)) if selected.id == item.id)
        );
        assert!(state.dialog.is_none() && state.importing(item.id));
    }

    #[test]
    fn deleting_a_saved_interface_asks_first_and_leaves_the_inventory_alone() {
        let (mut inv, template) = inventory();
        let held = folder_card(&mut inv, &template, 950, "Studio");
        let toolbar = Preset::OldSchool.layout(&Layout::default());
        let ctx = themed();
        let mut state = State::default();
        let ids = state.test_interfaces(&["Studio"]);
        let studio = personal(ids[0], "Studio");
        assert!(state.can_remove(&studio));
        state.remove(&studio);
        assert!(state.active());
        for _ in 0..4 {
            assert!(ui_frame(&ctx, &mut state, &mut inv, &toolbar, Vec::new()).is_none());
        }
        let cancel = rect(&ctx, "toolbar_interface_delete_cancel");
        for pressed in [true, false] {
            ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(cancel, pressed));
        }
        assert!(!state.active() && state.take_removed().is_none());
        assert!(state.library.get(ids[0]).is_some());
        state.remove(&studio);
        for _ in 0..4 {
            ui_frame(&ctx, &mut state, &mut inv, &toolbar, Vec::new());
        }
        let confirm = rect(&ctx, "toolbar_interface_delete_confirm");
        for pressed in [true, false] {
            assert!(
                ui_frame(&ctx, &mut state, &mut inv, &toolbar, click_events(confirm, pressed)).is_none(),
                "no notecard goes to Trash"
            );
        }
        assert_eq!(state.take_removed(), Some(ids[0]));
        assert!(state.library.get(ids[0]).is_none() && !state.active());
        assert_eq!(inv.items[&held.id].parent, held.parent);
        // what is not in the list has nothing to delete
        assert!(!state.can_remove(&studio));
        state.remove(&studio);
        assert!(!state.active());
        assert!(!state.can_remove(&Source::Builtin(Preset::Light)) && !state.can_remove(&Source::Custom));
    }

    #[test]
    fn the_end_of_a_session_keeps_the_list_and_drops_what_was_under_way() {
        let (mut inv, _) = inventory();
        let mut state = State::default();
        let ids = state.test_interfaces(&["Studio", "Portrait"]);
        state.session(&inv);
        assert!(state.start_export(&mut inv, ids[0]).expect("export").is_some());
        state.open(Dialog::Import);
        state.session_ended();
        assert!(!state.active() && !state.busy() && !state.online);
        assert_eq!(state.library.entries().len(), 2);
        assert_eq!(state.interfaces().count(), 2);
    }
}
