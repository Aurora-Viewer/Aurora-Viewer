// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventoryfunctions.cpp, newview/llpanelobjectinventory.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/notifications.xml,
//   newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The question asked before items leave an object's contents, from
//! Build › Contents or the Open window. Firestorm sends both the Delete key
//! (LLPanelObjectInventory::handleKeyHere) and the menu's Delete
//! (LLPanelObjectInventory::doToSelected) through
//! LLInventoryAction::doToSelected "delete", which asks the "DeleteItems"
//! notification first: the same question, and the same "Confirm before
//! deleting items" ignore box, as a delete in the inventory
//! (`settings.inventory.confirm_delete`). An item removed from an object
//! never goes to the Trash, so the dialog says the deletion is permanent.

use crate::build::BuildTool;
use crate::theme::Palette;
use crate::world::World;
use egui::{RichText, Vec2};
use uuid::Uuid;

/// Items of an object's contents waiting for the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentsDelete {
    pub object: Uuid,
    /// In list order.
    pub items: Vec<Uuid>,
    /// The name the question shows for a single item.
    pub name: String,
    /// Asked from the Open window (LLFloaterOpenObject), whose list the app
    /// keeps, rather than from Build › Contents.
    pub open_window: bool,
    /// "Do not show again" ticked (the DeleteItems ignore box).
    pub dont_ask: bool,
}

impl ContentsDelete {
    pub fn new(object: Uuid, items: Vec<Uuid>, name: String, open_window: bool) -> Self {
        Self {
            object,
            items,
            name,
            open_window,
            dont_ask: false,
        }
    }
}

/// Asks first when deletes are confirmed, and returns the deletion to do
/// at once otherwise. A question already open is replaced, like the
/// notification's `<unique/>`.
pub fn ask(tool: &mut BuildTool, delete: ContentsDelete) -> Option<ContentsDelete> {
    if delete.items.is_empty() {
        return None;
    }
    if tool.confirm_contents_delete {
        tool.ui.contents_delete = Some(delete);
        None
    } else {
        Some(delete)
    }
}

/// Removes items of Build › Contents once confirmed (or without asking):
/// the object must still be editable, and only the items still listed go
/// (remove_task_inventory_callback, llpanelobjectinventory.cpp, finds the
/// object again before removing).
pub fn delete_now(tool: &mut BuildTool, world: &World, object: Uuid, items: &[Uuid]) {
    let Some(idx) = world.objects.index_of_uuid(&object) else { return };
    if !tool.contents_editable(world, idx) {
        return;
    }
    let listed: Vec<Uuid> = tool.contents.objects.get(&object).map_or_else(Vec::new, |inv| {
        items
            .iter()
            .filter(|id| inv.items.iter().any(|it| it.item_id == **id && !it.is_folder))
            .copied()
            .collect()
    });
    for id in listed {
        tool.remove_item(world, idx, id);
    }
    if tool.ui.contents_selection.object == Some(object) {
        tool.ui.contents_selection.items.clear();
    }
}

/// The DeleteItems dialog. Returns the deletion once confirmed; the app
/// does it (and turns the confirmation off when "Do not show again" was
/// ticked).
pub fn show(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool) -> Option<ContentsDelete> {
    let pending = tool.ui.contents_delete.as_mut()?;
    let mut answer = None;
    let response = crate::ui::widgets::Modal::new(egui::Id::unique("build_contents_delete")).show(ctx, |ui| {
        ui.set_max_width(340.0);
        let question = if pending.items.len() == 1 {
            aurora_i18n::tr!("ui-inventory-dialogs-delete", value0 = pending.name.clone())
        } else {
            aurora_i18n::tr!(
                "ui-inventory-dialogs-delete-the-selected-items",
                value0 = format!("{}", pending.items.len())
            )
        };
        ui.label(RichText::new(question).size(14.0).strong().color(p.ink));
        ui.add_space(4.0);
        ui.label(RichText::new(aurora_i18n::tr!("ui-inventory-dialogs-this-deletion-is-permanent")).color(p.ink));
        ui.add_space(8.0);
        crate::ui::widgets::checkbox(
            ui,
            p,
            &mut pending.dont_ask,
            RichText::new(aurora_i18n::tr!("ui-context-do-not-show-again"))
                .size(12.5)
                .color(p.muted),
        );
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // notifications.xml DeleteItems: OK is default="true", Enter clicks it
                let delete = aurora_i18n::tr!("common-delete");
                if crate::ui::widgets::default_button_sized(ui, p, delete, Vec2::new(110.0, 28.0)).clicked() {
                    answer = Some(true);
                }
                let cancel = aurora_i18n::tr!("common-cancel");
                if crate::ui::widgets::flat_button_sized(ui, p, cancel, Vec2::new(96.0, 28.0)).clicked() {
                    answer = Some(false);
                }
            });
        });
    });
    if response.should_close() && answer.is_none() {
        answer = Some(false);
    }
    match answer? {
        true => tool.ui.contents_delete.take(),
        false => {
            tool.ui.contents_delete = None;
            None
        }
    }
}

#[cfg(test)]
#[path = "contents_delete_tests.rs"]
mod tests;
