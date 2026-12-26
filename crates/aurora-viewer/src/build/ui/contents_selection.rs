// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llui/llfolderview.cpp, llui/llfolderview.h,
//   llui/llfolderviewitem.cpp, llui/llfolderviewitem.h,
//   llwindow/llkeyboardwin32.cpp, llwindow/llkeyboardwin32.h,
//   newview/llpanelobjectinventory.cpp, newview/llpanelobjectinventory.h,
//   newview/llviewermenu.cpp, newview/llviewermenu.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/menu_viewer.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Focus, multiple selection and in-place rename for task inventory.
//! LLPanelObjectInventory::handleKeyHere and LLFolderView selection/renamer
//! (Firestorm llpanelobjectinventory.cpp / llfolderview.cpp, LGPL 2.1).

use crate::build::contents::item_renameable;
use crate::build::{BuildTool, Tool};
use crate::world::World;
use aurora_net::build::TaskItem;
use egui::{Id, Key};
use std::collections::HashMap;
use uuid::Uuid;

pub use crate::ui::inventory::task_selection::Selection;
pub(super) use crate::ui::inventory::task_selection::focus_id;

pub struct Rename {
    pub object: Uuid,
    pub item: Uuid,
    pub text: String,
    focus: bool,
}

fn rename_id(edit: &Rename) -> Id {
    Id::unique(("task_contents_rename", edit.object, edit.item))
}

pub(super) fn begin_rename(tool: &mut BuildTool, world: &World, object: Uuid, item: Uuid) {
    let Some(idx) = world.objects.index_of_uuid(&object) else { return };
    if !tool.contents_items_editable(world, idx) || tool.ui.contents_selection.items.len() != 1 {
        return;
    }
    if tool.ui.contents_selection.object != Some(object) || !tool.ui.contents_selection.items.contains(&item) {
        return;
    }
    let Some(item) = tool
        .contents
        .objects
        .get(&object)
        .and_then(|inv| inv.items.iter().find(|it| it.item_id == item && item_renameable(world, it)))
    else {
        return;
    };
    tool.ui.rename = Some(Rename {
        object,
        item: item.item_id,
        text: item.name.clone(),
        focus: true,
    });
}

impl BuildTool {
    pub(crate) fn begin_contents_rename(&mut self, world: &World, object: Uuid, item: Uuid) {
        begin_rename(self, world, object, item);
    }
}

pub(super) fn finish_rename(tool: &mut BuildTool, world: &World) {
    let Some(edit) = tool.ui.rename.take() else { return };
    let Some(idx) = world.objects.index_of_uuid(&edit.object) else {
        return;
    };
    if !tool.contents_items_editable(world, idx) {
        return;
    }
    let Some(item) = tool
        .contents
        .objects
        .get(&edit.object)
        .and_then(|inv| inv.items.iter().find(|it| it.item_id == edit.item && item_renameable(world, it)))
    else {
        return;
    };
    let Ok(name) = crate::world::inventory::actions::clean_name(&edit.text) else {
        return;
    };
    if name != item.name {
        tool.rename_item(world, idx, edit.item, &name);
    }
}

/// Whether the build window shows a panel that has the Contents section:
/// the Legacy style's single window on any tool but Land; the Aurora
/// style's main window while it stays open, even while Focus, Grab, Create
/// or Land is the tool in use from its own window.
fn contents_tool_shown(tool: &BuildTool) -> bool {
    tool.open
        && if tool.ui.legacy_window {
            tool.tool != Tool::Land
        } else {
            tool.main_open
        }
}

/// The Contents list is drawn this frame: a panel that has the Contents
/// section is open, and that section is the one on screen (the build
/// window's own, its second section or a detached Contents window).
fn contents_list_shown(tool: &BuildTool) -> bool {
    contents_tool_shown(tool) && tool.section_visible(4)
}

/// Whether Build › Contents shows `object`'s contents this frame: the list
/// is drawn and listing that object.
pub(super) fn contents_shown(tool: &BuildTool, world: &World, object: Uuid) -> bool {
    contents_list_shown(tool)
        && tool
            .contents_target(world)
            .and_then(|idx| world.objects.get(idx))
            .is_some_and(|o| o.full_id == object)
}

/// Runs after the panel too: clicking a later row/widget can remove focus
/// after the renamer's own response has already been evaluated this pass.
pub(super) fn finish_if_hidden_or_blurred(ctx: &egui::Context, tool: &mut BuildTool, world: &World) {
    let Some(edit) = tool.ui.rename.as_ref() else { return };
    // egui can release a text editor's focus at the start of an Escape frame,
    // before the build shortcut dispatcher or the row runs. Cancel first.
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        let object = edit.object;
        tool.ui.rename = None;
        ctx.memory_mut(|m| m.request_focus(focus_id(object)));
        return;
    }
    // Same visibility as the keyboard. Focus, Grab, Create and Land keep
    // the list on screen in the Aurora style, and the single legacy window
    // does too except for Land. A rename started there must survive until
    // the row is drawn.
    let visible = contents_shown(tool, world, edit.object);
    if !visible || (!edit.focus && !ctx.memory(|m| m.has_focus(rename_id(edit)))) {
        finish_rename(tool, world);
    }
}
pub(super) fn rename_row(ui: &mut egui::Ui, tool: &mut BuildTool, world: &World, object: Uuid, item: Uuid) -> bool {
    let Some(edit) = tool.ui.rename.as_mut().filter(|edit| edit.object == object && edit.item == item) else {
        return false;
    };
    let id = rename_id(edit);
    // TextEdit consumes Escape/Enter while changing focus. Keep the user's
    // intent before adding it, so Escape cannot become a blur commit.
    let cancel = super::common::escape_pressed(ui);
    let enter = ui.input(|i| i.key_pressed(Key::Enter));
    let r = crate::ui::widgets::restricted_text_field(ui, true, &mut edit.text, crate::ui::widgets::TextPolicy::PrintableNoPipe, |b, _| {
        egui::TextEdit::singleline(b).id(id).desired_width(160.0).char_limit(63)
    });
    if cancel {
        tool.ui.rename = None;
        ui.memory_mut(|m| m.request_focus(focus_id(object)));
    } else if edit.focus && !enter {
        r.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(edit.text.chars().count()),
            )));
            state.store(ui.ctx(), id);
        }
        edit.focus = false;
    } else if enter || !r.has_focus() {
        finish_rename(tool, world);
        if enter {
            ui.memory_mut(|m| m.request_focus(focus_id(object)));
        }
    }
    true
}

/// The items a drag or "Copy to inventory" of `item` acts on: the whole
/// selection, in list order, when `item` is part of it; `item` alone otherwise.
pub(super) fn acted_on(tool: &BuildTool, object: Uuid, item: &TaskItem) -> Vec<TaskItem> {
    let selection = &tool.ui.contents_selection;
    if selection.object != Some(object) || selection.items.len() < 2 || !selection.items.contains(&item.item_id) {
        return vec![item.clone()];
    }
    let Some(inv) = tool.contents.objects.get(&object) else {
        return vec![item.clone()];
    };
    let by_id: HashMap<Uuid, &TaskItem> = inv.items.iter().map(|it| (it.item_id, it)).collect();
    selection
        .order
        .iter()
        .filter(|id| selection.items.contains(id))
        .filter_map(|id| by_id.get(id).map(|it| (*it).clone()))
        .collect()
}

pub(super) fn delete_selected(tool: &mut BuildTool, world: &World) {
    let selection = &tool.ui.contents_selection;
    let Some(object) = selection.object else { return };
    let Some(idx) = world.objects.index_of_uuid(&object) else { return };
    if !tool.contents_removable(world, idx) {
        return;
    }
    let ids: Vec<_> = selection.order.iter().filter(|id| selection.items.contains(id)).copied().collect();
    let valid = tool
        .contents
        .objects
        .get(&object)
        .is_some_and(|inv| ids.iter().all(|id| inv.items.iter().any(|it| it.item_id == *id && !it.is_folder)));
    if !valid {
        return;
    }
    // LLInventoryAction::doToSelected "delete": the DeleteItems question first
    let name = match &ids[..] {
        [one] => tool
            .contents
            .objects
            .get(&object)
            .and_then(|inv| inv.items.iter().find(|it| it.item_id == *one))
            .map(|it| it.name.clone())
            .unwrap_or_default(),
        _ => String::new(),
    };
    let delete = super::contents_delete::ContentsDelete::new(object, ids, name, false);
    if let Some(now) = super::contents_delete::ask(tool, delete) {
        // checked above: the object can be modified
        let _ = super::contents_delete::delete_now(tool, world, now.object, &now.items);
    }
}
/// What the Contents list did with this frame's keys.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ListKeys {
    /// Delete, F2 or Ctrl+A was taken, so it must not reach the object.
    Taken,
    /// Ctrl+1 to Ctrl+5 or Ctrl+B. The caller runs the chord. Focus stays
    /// while the list remains on screen.
    ToolChord,
    /// The list is not handling the keyboard.
    Idle,
}
/// Ctrl+1 to Ctrl+5 follow the key position (LLKeyboardWin32 constructor,
/// llkeyboardwin32.cpp; menu_viewer.xml control|1 to control|5). AZERTY
/// Digit4 arrives as logical Quote. Ctrl+B stays the typed letter.
fn tool_chord(event: &egui::Event) -> bool {
    let egui::Event::Key {
        key,
        physical_key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return false;
    };
    if !(modifiers.command || modifiers.ctrl) || modifiers.shift || modifiers.alt {
        return false;
    }
    matches!(
        super::keyboard::position_key(*key, *physical_key),
        Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::B
    )
}

/// After a tool chord: keep the keyboard when the list is still on screen,
/// and give it up when the chord hid the list (Ctrl+3 while Edit is already
/// the tool of the main window, Ctrl+B while Build is open, Land on the
/// single legacy window). A hidden list that kept focus would swallow the
/// next Delete.
pub(super) fn restore_focus_after_tool_shortcut(ctx: &egui::Context, tool: &BuildTool, world: &World) {
    let Some(object) = tool.ui.contents_selection.object else {
        return;
    };
    let id = focus_id(object);
    let still = contents_list_shown(tool)
        && tool
            .contents_target(world)
            .and_then(|idx| world.objects.get(idx))
            .is_some_and(|object_ref| object_ref.full_id == object);
    ctx.memory_mut(|memory| {
        if still {
            memory.request_focus(id);
        } else {
            memory.surrender_focus(id);
        }
    });
}

/// The list owns Delete even when empty/read-only. Dispatch before global
/// object shortcuts, and consume repeated presses so none reaches ObjectDelete.
///
/// Firestorm's LLToolsSelectTool (indra/newview/llviewermenu.cpp) only
/// selects the tool. Those chords do not take the keyboard from the
/// contents list, so the next Delete still removes the highlighted item
/// while the list stays on screen.
pub(super) fn shortcuts(ctx: &egui::Context, tool: &mut BuildTool, world: &World) -> ListKeys {
    finish_if_hidden_or_blurred(ctx, tool, world);
    if !contents_list_shown(tool) || ctx.text_edit_focused() {
        return ListKeys::Idle;
    }
    let selection = &tool.ui.contents_selection;
    let Some(object) = selection.object else {
        return ListKeys::Idle;
    };
    if !ctx.memory(|m| m.has_focus(focus_id(object))) {
        return ListKeys::Idle;
    }
    let allowed = !egui::Popup::is_any_open(ctx)
        && selection.layer.is_some_and(|layer| ctx.memory(|m| m.allows_interaction(layer)))
        && tool
            .contents_target(world)
            .and_then(|idx| world.objects.get(idx))
            .is_some_and(|o| o.full_id == object);
    let tool_chord = allowed && ctx.input(|i| i.events.iter().any(tool_chord));
    let mut keys = Vec::new();
    let mut handled = false;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
                && ((modifiers.is_none() && matches!(key, Key::Delete | Key::F2))
                    || (*key == Key::A && (modifiers.command || modifiers.ctrl) && !modifiers.shift && !modifiers.alt))
            {
                handled = true;
                if !repeat {
                    keys.push(*key);
                }
                false
            } else {
                true
            }
        })
    });
    if allowed {
        for key in keys {
            match key {
                Key::Delete => delete_selected(tool, world),
                Key::F2 => {
                    if let Some(item) = tool.ui.contents_selection.items.iter().next().copied()
                        && tool.ui.contents_selection.items.len() == 1
                    {
                        begin_rename(tool, world, object, item);
                    }
                }
                Key::A => tool
                    .ui
                    .contents_selection
                    .items
                    .extend(tool.ui.contents_selection.order.iter().copied()),
                _ => {}
            }
        }
    }
    if tool_chord {
        ListKeys::ToolChord
    } else if handled {
        ListKeys::Taken
    } else {
        ListKeys::Idle
    }
}
