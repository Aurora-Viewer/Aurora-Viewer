// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llinventoryfunctions.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, delete confirmation counts)
//   [Firestorm] newview/llpanelobjectinventory.cpp, llui/llfolderview.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (FS:Ansariel, delete confirmation counts)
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

/// A confirmed delete refused because the object can no longer be modified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CantModify;

impl CantModify {
    /// Firestorm's alert (notifications.xml CantModifyContentInNoModTask).
    pub fn text(self) -> &'static str {
        aurora_i18n::tr!("build-contents-cant-modify-content")
    }
}

/// Removes items of Build › Contents once confirmed (or without asking):
/// its contents must still be removable (`contents_removable`), and only
/// the items still listed go.
/// Firestorm's confirmed path (LLInventoryAction::onItemsRemovalConfirmation
/// → LLFolderView::removeSelectedItems → LLTaskInvFVBridge::removeItem /
/// removeBatch, llpanelobjectinventory.cpp) finds the object again and
/// checks permModify() before removing, with the
/// CantModifyContentInNoModTask alert when it fails.
pub fn delete_now(tool: &mut BuildTool, world: &World, object: Uuid, items: &[Uuid]) -> Result<(), CantModify> {
    let Some(idx) = world.objects.index_of_uuid(&object) else {
        return Ok(());
    };
    if !tool.contents_removable(world, idx) {
        return Err(CantModify);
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
    Ok(())
}

/// `delete_now` for the Open window (`open`: its listing, if it is open):
/// the same re-check of the object (`contents_removable`), then only the
/// items that window still lists go, from the simulator and from its list.
/// `Ok(true)` once that window's list is reached, for its selection to empty
/// (`App::remove_open_contents`); a Cancel never gets here, so it keeps the
/// selection, as in Firestorm.
pub fn delete_open_now(
    tool: &mut BuildTool,
    world: &World,
    open: Option<&mut crate::interaction::Contents>,
    object: Uuid,
    items: &[Uuid],
) -> Result<bool, CantModify> {
    let Some(idx) = world.objects.index_of_uuid(&object) else {
        return Ok(false);
    };
    if !tool.contents_removable(world, idx) {
        return Err(CantModify);
    }
    let Some(contents) = open.filter(|c| c.target.object == object) else {
        return Ok(false);
    };
    let Some(Ok(shown)) = &mut contents.result else {
        return Ok(false);
    };
    let listed: Vec<Uuid> = items
        .iter()
        .filter(|id| shown.iter().any(|item| item.id == **id))
        .copied()
        .collect();
    for id in &listed {
        tool.remove_item(world, idx, *id);
    }
    shown.retain(|item| !listed.contains(&item.id));
    Ok(true)
}

/// Drops a question whose window is gone: Build › Contents (its section,
/// second section or detached window) no longer showing that object's
/// contents, or the Open window closed or opened on another object
/// (`open_window`: the object the Open window lists, if it is open).
/// Firestorm's DeleteItems answers through its folder view's handle and
/// does nothing once that view is dead (onItemsRemovalConfirmation's
/// `root.isDead()`); here the question goes with its window instead of
/// staying over the world with no list behind it.
pub fn drop_if_window_gone(tool: &mut BuildTool, world: &World, open_window: Option<Uuid>) {
    let Some(pending) = &tool.ui.contents_delete else { return };
    let shown = if pending.open_window {
        open_window == Some(pending.object)
    } else {
        super::contents_selection::contents_shown(tool, world, pending.object)
    };
    if !shown {
        tool.ui.contents_delete = None;
    }
}

/// The DeleteItems dialog. Returns the deletion once confirmed; the app
/// does it (and turns the confirmation off when "Do not show again" was
/// ticked).
pub fn show(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool) -> Option<ContentsDelete> {
    // The keyboard goes back to the list that asked, so Delete, Ctrl+A and
    // F2 still reach it after a Cancel, as Firestorm's panel keeps its
    // focus. Not on the pass after the answer: egui still holds the closed
    // dialog as the top modal there, and drops a focus given below it.
    if tool.ui.contents_delete.is_none()
        && ctx.memory(|m| m.top_modal_layer()).is_none()
        && let Some(list) = tool.ui.contents_delete_refocus.take()
    {
        ctx.memory_mut(|m| m.request_focus(list));
    }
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
    let answered = answer?;
    tool.ui.contents_delete_refocus = Some(if pending.open_window {
        crate::ui::object_actions::contents_focus_id(pending.object)
    } else {
        super::contents_selection::focus_id(pending.object)
    });
    match answered {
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
