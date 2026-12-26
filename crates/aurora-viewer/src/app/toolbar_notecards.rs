//! The saved interfaces in the app: the PC's list (`ui::toolbar::saved`),
//! the account's own bars and choice (`settings::interface_account`), and
//! the inventory notecards an import, an export or the one-time reading of
//! an account's folder goes through.
use super::App;
use crate::{
    theme::Palette,
    ui::{
        self,
        toolbar::{
            ToolbarSettings,
            notecards::Dialog,
            presets::Preset,
            profile, saved,
            selection::{Selection, Source},
        },
    },
};
use aurora_net::inventory::{InvItem, notecard::Notecard};
use uuid::Uuid;

/// `AURORA_DEMO_TOOLBAR=notecard-…`: the scenarios of the saved interfaces.
fn demo_mode() -> Option<String> {
    std::env::var("AURORA_DEMO_TOOLBAR")
        .ok()
        .filter(|mode| mode.starts_with("notecard-"))
}

impl App {
    /// Opens the PC's list, once per run. The demo scenarios keep theirs in
    /// memory: a capture shows only what its scenario saved, and leaves
    /// nothing in the demo's profile.
    fn saved_interfaces_ready(&mut self) {
        if self.toolbar_ui.notecards.library_opened() {
            return;
        }
        let library = if self.demo && demo_mode().is_some() {
            saved::Library::memory()
        } else {
            saved::Library::open(crate::settings::config_dir().join(saved::FILE))
        };
        self.toolbar_ui.notecards.use_library(library);
    }

    /// At login: the account's own bars and selected interface, brought in
    /// step with the PC's list as it is now. An interface another account
    /// saved over since comes in here, unless this account has changes of
    /// its own (`saved::reconcile`).
    pub(super) fn interface_account_login(&mut self, account: Uuid) {
        self.saved_interfaces_ready();
        self.toolbar_ui.notecards.library.reread();
        let mut replaced = false;
        if !self.demo {
            replaced = self
                .settings
                .select_interface_account(crate::settings::account_dir(&account).join(crate::settings::interface_account::FILE));
        }
        let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides()).clone();
        let reconciled = saved::reconcile(&mut self.settings, &self.toolbar_ui.notecards.library, &layout, true);
        if reconciled == saved::Reconciled::Updated {
            log::info!("saved interfaces: the selected interface was saved again since this account used it, its new version is in place");
        }
        if replaced || reconciled == saved::Reconciled::Updated {
            self.toolbar_ui.profile_applied(&self.egui_ctx);
        }
    }

    /// The account's notecards are read into the list once. In the demo
    /// only its scenario does, on the folder it made.
    fn interfaces_migrate(&self) -> bool {
        !self.demo || self.frame_count >= 300 && demo_mode().as_deref() == Some("notecard-migration")
    }

    pub(super) fn toolbar_notecard_ui(&mut self, ctx: &egui::Context, p: &Palette) {
        self.saved_interfaces_ready();
        self.demo_toolbar_notecards();
        self.toolbar_ui.notecards.session(&self.world.inventory);
        // another viewer of the PC changed the list
        let mut check = self.toolbar_ui.notecards.library.refresh();
        if self.toolbar_ui.notecards.library.take_refused() {
            self.toolbar_ui
                .notecards
                .notify(aurora_i18n::tr!("toolbar-saved-not-written").to_owned());
        }
        let mut changed = false;
        if self.interfaces_migrate() {
            if let Some(command) = self.toolbar_ui.notecards.migrate(&mut self.world.inventory, self.world.agent_id) {
                self.send(command);
            }
            if let Some(renamed) = self.toolbar_ui.notecards.take_migrated() {
                changed |= saved::follow(&mut self.settings, &renamed);
                check = true;
            }
        }
        if self.toolbar_ui.notecards.active() {
            let default = ToolbarSettings::default();
            let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides());
            let command = self.toolbar_ui.notecards.show(
                ctx,
                p,
                &mut self.world.inventory,
                self.settings.toolbar.as_ref().unwrap_or(&default),
                layout,
                !self.settings.classic_bars,
            );
            if let Some(command) = command {
                self.send(command);
            }
        }
        if let Some(item) = self.toolbar_ui.notecards.take_load() {
            self.load_saved_interface(item);
        }
        // the bars saved as an interface are that interface
        if let Some(selection) = self.toolbar_ui.notecards.take_selection() {
            self.settings.toolbar_selection = Some(selection);
            changed = true;
        }
        // deleted here: the bars stay, as a custom interface
        if let Some(item) = self.toolbar_ui.notecards.take_removed()
            && let Some(selection) = self.settings.toolbar_selection.as_mut()
            && selection.removed(item)
        {
            changed = true;
        }
        if check {
            let before = self.settings.toolbar_selection.clone();
            let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides()).clone();
            saved::reconcile(&mut self.settings, &self.toolbar_ui.notecards.library, &layout, false);
            changed |= self.settings.toolbar_selection != before;
        }
        if changed {
            self.settings.save();
        }
    }

    /// A click on a saved interface: its bars and their base replace the
    /// ones in place, like a preset's. Nothing is downloaded: the list is on
    /// the PC.
    fn load_saved_interface(&mut self, item: Uuid) {
        let (loaded, name, revision) = match self.toolbar_ui.notecards.library.profile(item) {
            Ok((loaded, entry)) => (loaded, entry.name.clone(), entry.revision),
            Err(reason) => {
                self.toolbar_ui.notecards.notify(reason);
                return;
            }
        };
        let was = self.settings.clone();
        profile::apply(loaded, &mut self.settings);
        let default = ToolbarSettings::default();
        let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides());
        let baseline = profile::snapshot(
            self.settings.toolbar.as_ref().unwrap_or(&default),
            layout,
            !self.settings.classic_bars,
        );
        self.settings.toolbar_selection = Some(Selection {
            source: Source::Personal {
                item,
                name,
                owner: Uuid::nil(),
            },
            baseline,
            revision,
        });
        self.toolbar_ui.interface_loaded(&was, &self.settings);
        self.toolbar_ui.profile_applied(&self.egui_ctx);
        self.settings.save();
        self.egui_ctx.request_repaint();
    }

    /// A notecard's download: an import's, or the one-time reading's.
    pub(super) fn toolbar_notecard_preview(&mut self, item: Uuid, asset: Uuid, result: &Result<Vec<u8>, String>) {
        if self.toolbar_ui.notecards.loaded(&self.world.inventory, item, asset, result) {
            self.egui_ctx.request_repaint();
        }
    }

    /// A demo notecard named `name` in `parent`, holding `text`.
    fn demo_interface_notecard(&mut self, id: u128, parent: Uuid, name: &str, text: &str) {
        let Ok(data) = Notecard::default().encode(text) else { return };
        let item = InvItem {
            id: Uuid::from_u128(id),
            asset_id: Uuid::from_u128(id + 100),
            parent,
            name: name.into(),
            asset_type: 7,
            inv_type: 7,
            owner: self.world.agent_id,
            creator: self.world.agent_id,
            base_mask: crate::world::inventory::actions::FULL,
            owner_mask: crate::world::inventory::actions::FULL,
            next_owner_mask: crate::world::inventory::actions::FULL,
            ..Default::default()
        };
        self.demo_documents.insert(item.id, data);
        self.world.inventory.add_items(vec![item]);
    }

    fn demo_toolbar_notecards(&mut self) {
        if !self.demo {
            return;
        }
        let Some(mode) = demo_mode() else { return };
        if !matches!(self.frame_count, 300 | 310 | 340 | 360 | 380) {
            return;
        }
        let stage = egui::Id::unique(("toolbar_notecard_demo_stage", self.frame_count));
        if self.egui_ctx.data_mut(|data| {
            let done = data.get_temp::<bool>(stage).unwrap_or(false);
            data.insert_temp(stage, true);
            done
        }) {
            return;
        }
        let saves_first = matches!(mode.as_str(), "notecard-readable" | "notecard-export")
            || mode.starts_with("notecard-roundtrip")
            || mode.starts_with("notecard-library");
        if self.frame_count == 300 {
            crate::world::inventory::demo::seed(&mut self.world.inventory, self.world.agent_id);
            self.world.inventory.owner = self.world.agent_id;
            let preset = if mode == "notecard-roundtrip-legacy" {
                Preset::Legacy
            } else {
                Preset::OldSchool
            };
            preset.apply(&mut self.settings, &self.skin.layout);
            self.toolbar_ui.open = true;
            let interface =
                |preset: Preset, layout: &ui::skin::Layout| profile::write(&preset.layout(layout), layout, preset != Preset::Legacy);
            let Ok(text) = interface(Preset::Photographer, &self.skin.layout) else {
                return;
            };
            let parent = self
                .world
                .inventory
                .folders
                .values()
                .find(|folder| !folder.library && folder.info.type_default == 7)
                .map_or(self.world.inventory.root, |folder| folder.info.id);
            self.demo_interface_notecard(90_001, parent, aurora_i18n::tr!("toolbar-notecard-demo-valid"), &text);
            self.demo_interface_notecard(90_002, parent, aurora_i18n::tr!("toolbar-notecard-demo-invalid"), "{}");
            // an account that saved interfaces before the list was the PC's:
            // its folder holds two of them, and another notecard
            if mode == "notecard-migration"
                && let Some(folder) = ui::toolbar::notecards::demo_folder(&mut self.world.inventory, self.world.agent_id)
            {
                self.demo_interface_notecard(90_011, folder, aurora_i18n::tr!("toolbar-notecard-demo-valid"), &text);
                if let Ok(text) = interface(Preset::Legacy, &self.skin.layout) {
                    self.demo_interface_notecard(90_012, folder, Preset::Legacy.label(), &text);
                }
                self.demo_interface_notecard(90_013, folder, aurora_i18n::tr!("toolbar-notecard-demo-invalid"), "{}");
            }
        }
        // Let the editor finish opening before its dialog takes focus.
        if self.frame_count == 310 {
            if mode == "notecard-save" || saves_first {
                self.toolbar_ui.notecards.open(Dialog::Save);
            } else if mode == "notecard-import-picker" {
                self.toolbar_ui.notecards.session(&self.world.inventory);
                self.toolbar_ui.notecards.open(Dialog::Import);
            }
        }
        if self.frame_count == 340 && mode.starts_with("notecard-preset-") {
            if mode == "notecard-preset-dirty" {
                if let Some(toolbar) = &mut self.settings.toolbar {
                    toolbar.address_visible = Some(false);
                }
            } else if matches!(
                mode.as_str(),
                "notecard-preset-selector" | "notecard-preset-personal" | "notecard-preset-delete"
            ) {
                self.toolbar_ui
                    .notecards
                    .open_save(self.settings.toolbar_selection.as_ref().map(|selection| &selection.source));
                if let Some(toolbar) = self.settings.toolbar.as_ref() {
                    // the layout the editor's own Save and its unsaved mark read
                    let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides());
                    self.toolbar_ui.notecards.demo_save(toolbar, layout, !self.settings.classic_bars);
                }
            }
        }
        if self.frame_count == 360 && mode == "notecard-preset-selector" && self.toolbar_ui.notecards.demo_saved_item().is_some() {
            if let Some(toolbar) = &mut self.settings.toolbar {
                toolbar.address_visible = Some(false);
            }
            self.toolbar_ui
                .notecards
                .open_save(self.settings.toolbar_selection.as_ref().map(|selection| &selection.source));
        }
        if self.frame_count == 360
            && mode == "notecard-preset-delete"
            && let Some(selection) = self.settings.toolbar_selection.as_ref()
        {
            self.toolbar_ui.notecards.demo_remove(&selection.source);
        }
        if self.frame_count == 340
            && saves_first
            && let Some(toolbar) = self.settings.toolbar.as_ref()
        {
            let layout = self.dock_layout.of(&self.skin.layout, self.settings.chat_bar.hides());
            self.toolbar_ui.notecards.demo_save(toolbar, layout, !self.settings.classic_bars);
        }
        if self.frame_count == 360 && mode == "notecard-library-load" && self.toolbar_ui.notecards.demo_saved_item().is_some() {
            self.settings.classic_bars = true;
            self.settings.toolbar = Some(Preset::Photographer.layout(&self.skin.layout));
        }
        if self.frame_count == 360
            && mode.starts_with("notecard-roundtrip")
            && let Some(item) = self.toolbar_ui.notecards.demo_saved_item()
        {
            self.settings.classic_bars = !self.settings.classic_bars;
            self.settings.toolbar = Some(Preset::Photographer.layout(&self.skin.layout));
            self.toolbar_ui.interface_clicked(&item.to_string());
        }
        if self.frame_count == 360
            && matches!(mode.as_str(), "notecard-export" | "notecard-readable")
            && let Some(item) = self.toolbar_ui.notecards.demo_saved_item()
        {
            self.toolbar_ui.notecards.export(item);
        }
        if self.frame_count == 380
            && mode == "notecard-readable"
            && let Some(item) = self.toolbar_ui.notecards.demo_exported_item()
        {
            self.toolbar_ui.open = false;
            self.toolbar_ui.notecards.session_ended();
            self.inventory_ui.preview = Some(item);
            self.apply_inventory_action(ui::inventory::InvAction::Preview(item, None));
        }
        if self.frame_count == 340 && matches!(mode.as_str(), "notecard-import" | "notecard-invalid") {
            let id = Uuid::from_u128(if mode == "notecard-invalid" { 90_002 } else { 90_001 });
            if let Some(command) = self.toolbar_ui.notecards.demo_import(&self.world.inventory, id) {
                self.send(command);
            }
        }
    }
}
