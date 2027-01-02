// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llui/llfolderviewitem.cpp, llui/llfolderviewitem.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Real inspector selection, focus routing and task-inventory commands.
use super::*;
use aurora_net::{
    NetCommand,
    build::{BuildCmd, TaskItem},
};
use std::collections::HashSet;

fn fixture() -> (Inspector, uuid::Uuid, Vec<uuid::Uuid>) {
    let mut inspector = Inspector::new();
    inspector.settings.transform_expanded = false;
    inspector.tool.tab = 4;
    let object = inspector
        .world
        .objects
        .get(inspector.tool.contents_target(&inspector.world).unwrap())
        .unwrap()
        .full_id;
    let ids = (0..4).map(|i| uuid::Uuid::from_u128(97000 + i)).collect::<Vec<_>>();
    let items = ids
        .iter()
        .enumerate()
        .map(|(i, id)| TaskItem {
            item_id: *id,
            parent_id: object,
            owner_id: inspector.world.agent_id,
            name: format!("Entry {i:03}"),
            asset_type: 10,
            inv_type: 10,
            owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
            ..Default::default()
        })
        .collect();
    inspector.tool.on_task_inventory(&inspector.world, object, Some(1), items);
    for _ in 0..4 {
        inspector.show(vec![]);
    }
    inspector.tool.out.clear();
    // the keyboard routing below deletes at once; the DeleteItems question
    // has its own tests (contents_delete_asks_first…)
    inspector.tool.confirm_contents_delete = false;
    (inspector, object, ids)
}

fn pointer(inspector: &mut Inspector, pos: egui::Pos2, mods: egui::Modifiers, button: egui::PointerButton) {
    inspector.show(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        inspector.show(vec![egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: mods,
        }]);
    }
}

fn click_text(inspector: &mut Inspector, name: &str, mods: egui::Modifiers, button: egui::PointerButton) {
    let texts = inspector.show(vec![]).1;
    let point = texts
        .iter()
        .find(|(text, _)| text.starts_with(name))
        .unwrap_or_else(|| panic!("Missing {name}"))
        .1
        .center();
    pointer(inspector, point, mods, button);
}

fn click(inspector: &mut Inspector, i: usize, mods: egui::Modifiers) {
    click_text(inspector, &format!("Entry {i:03}"), mods, egui::PointerButton::Primary);
}

fn key(inspector: &mut Inspector, key: egui::Key, modifiers: egui::Modifiers) {
    inspector.show(
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            })
            .collect(),
    );
}

fn removed(inspector: &Inspector) -> Vec<uuid::Uuid> {
    inspector
        .tool
        .out
        .iter()
        .filter_map(|cmd| match cmd {
            NetCommand::Build(BuildCmd::RemoveTaskInventory { item_id, .. }) => Some(*item_id),
            _ => None,
        })
        .collect()
}

fn renamed(inspector: &Inspector) -> Vec<&TaskItem> {
    inspector
        .tool
        .out
        .iter()
        .filter_map(|cmd| match cmd {
            NetCommand::Build(BuildCmd::UpdateTaskInventory { item, .. }) => Some(&**item),
            _ => None,
        })
        .collect()
}

fn assert_no_object_delete(inspector: &Inspector) {
    assert!(
        inspector.tool.ui.object_delete.is_none(),
        "Contents Delete asked about the world object"
    );
    assert!(
        !inspector
            .tool
            .out
            .iter()
            .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::DeRez { .. }))),
        "Contents Delete reached the world object"
    );
}

#[test]
fn contents_cmt_menu_selects_each_display_without_editing_or_sending_commands() {
    use crate::ui::inventory::permissions::Rights;
    let (mut inspector, object, _) = fixture();
    let original = inspector.tool.contents.objects[&object].items.clone();
    let before = inspector.show(vec![]).1;
    assert!(
        before
            .iter()
            .any(|(text, _)| text.starts_with("Entry 000") && text.contains("CMT") && !text.contains('→'))
    );
    let texts = inspector.show(vec![]).1;
    let text_rect = |label| texts.iter().find(|(text, _)| text == aurora_i18n::text(label)).unwrap().1;
    let new_script = text_rect("common-new-script");
    let reset = text_rect("build-ui-contents-reset-scripts");
    let refresh = text_rect("build-ui-contents-refresh");
    assert!(new_script.right() < reset.left());
    assert!(reset.right() < refresh.left());
    assert!((new_script.center().y - reset.center().y).abs() < 1.0);
    assert!((refresh.center().y - reset.center().y).abs() < 1.0);
    // New notecard opens the second row, under New script (floater_tools.xml)
    let notecard = text_rect("common-new-notecard");
    let rights = text_rect("common-rights");
    assert!(notecard.right() < rights.left());
    assert!((notecard.center().y - rights.center().y).abs() < 1.0);
    assert!(notecard.top() > new_script.bottom());
    for (choice, key, count) in [
        (Rights::Both, "inventory-rights-both", 2),
        (Rights::Next, "inventory-rights-next", 1),
        (Rights::Hidden, "inventory-rights-hidden", 0),
        (Rights::Mine, "inventory-rights-mine", 1),
    ] {
        let rect = inspector
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("contents-rights-button")))
            .unwrap();
        let rights = text_rect("common-rights");
        assert!(rights.right() < rect.left());
        assert!((rights.center().y - rect.center().y).abs() < 1.0);
        let search = inspector
            .ctx
            .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("contents-search-field")))
            .unwrap();
        assert!(rect.right() < search.left());
        assert!((search.center().y - rect.center().y).abs() < 1.0);
        pointer(&mut inspector, rect.center(), egui::Modifiers::NONE, egui::PointerButton::Primary);
        click_text(
            &mut inspector,
            aurora_i18n::text(key),
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        assert_eq!(inspector.tool.ui.contents_rights, choice);
        let shown = inspector.show(vec![]).1;
        let entry = &shown.iter().find(|(text, _)| text.starts_with("Entry 000")).unwrap().0;
        assert_eq!(entry.matches("CMT").count(), count);
        assert_eq!(entry.contains('→'), choice.shows_next());
    }
    assert!(
        inspector.tool.out.is_empty(),
        "Display must not emit task-inventory or permission commands"
    );
    for (before, after) in original.iter().zip(&inspector.tool.contents.objects[&object].items) {
        assert_eq!(
            (before.owner_mask, before.next_owner_mask),
            (after.owner_mask, after.next_owner_mask)
        );
    }
}

/// On a region with Lua scripts the choice of the language stands among the
/// buttons: with large text they go on to a second line, never one letter wide.
/// How much room they need depends on the language, which every test of a
/// process shares: each language in turn, in a process of its own.
#[test]
fn contents_buttons_stay_whole_beside_the_script_language() {
    const ALONE: &str = "AURORA_TEST_CONTENTS_BUTTONS_LANGUAGES_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let path = concat!(module_path!(), "::contents_buttons_stay_whole_beside_the_script_language");
        let (_, name) = path.split_once("::").expect("test module path");
        let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([name, "--exact", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .expect("the test binary starts");
        let stdout = String::from_utf8_lossy(&run.stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "the run in each language failed:\n{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "the run in each language ran this test:\n{stdout}");
        return;
    }
    for (language, _) in aurora_i18n::available_languages() {
        aurora_i18n::select(language, None);
        assert_eq!(aurora_i18n::language(), language);
        contents_buttons_stay_whole_in_the_current_language();
    }
}

fn contents_buttons_stay_whole_in_the_current_language() {
    let language = aurora_i18n::language();
    let (mut inspector, _, _) = fixture();
    let target = inspector.tool.contents_target(&inspector.world).unwrap();
    let region = inspector.world.objects.get(target).unwrap().key.region;
    inspector.world.regions.get_mut(&region).unwrap().lua_scripts = true;
    // tall enough for the tab under the rest of the window, also at twice the size
    inspector.screen = egui::vec2(1280.0, 1800.0);
    resize_inspector(&mut inspector, egui::vec2(344.0, 1700.0));
    for scale in [1.0, 1.5, 2.0] {
        crate::theme::Theme::default().apply(&inspector.ctx, scale);
        for _ in 0..3 {
            inspector.show(vec![]);
        }
        let (window, texts) = inspector.show(vec![]);
        let rects = ["common-new-script", "build-ui-contents-reset-scripts", "build-ui-contents-refresh"].map(|label| {
            let label = aurora_i18n::text(label);
            let rect = texts
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("{language}: no {label} at {scale} in {window}: {texts:?}"))
                .1;
            assert!(rect.height() < 20.0 * scale, "{language}, {label} at {scale}: {rect}");
            assert!(rect.right() <= window.right(), "{language}, {label} at {scale}: {rect} in {window}");
            rect
        });
        for (i, rect) in rects.iter().enumerate() {
            assert!(
                rects[i + 1..].iter().all(|other| !rect.intersects(*other)),
                "{language} at {scale}: {rects:?}"
            );
        }
    }
}

#[test]
fn contents_ctrl_shift_and_context_selection_follow_the_visible_order() {
    let (mut inspector, _, ids) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    click(&mut inspector, 2, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.ui.contents_selection.items, HashSet::from([ids[0], ids[2]]));
    click(&mut inspector, 0, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.ui.contents_selection.items, HashSet::from([ids[2]]));
    click(&mut inspector, 1, egui::Modifiers::NONE);
    click(&mut inspector, 3, egui::Modifiers::SHIFT);
    assert_eq!(
        inspector.tool.ui.contents_selection.items,
        ids[1..].iter().copied().collect::<HashSet<_>>()
    );
    click(&mut inspector, 0, egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
    assert_eq!(
        inspector.tool.ui.contents_selection.items,
        ids.iter().copied().collect::<HashSet<_>>()
    );
    click_text(&mut inspector, "Entry 002", egui::Modifiers::NONE, egui::PointerButton::Secondary);
    assert_eq!(
        inspector.tool.ui.contents_selection.items.len(),
        4,
        "Right click preserves the selected batch"
    );
}

#[test]
fn contents_context_copy_keeps_selected_mixed_types_in_one_request_in_both_layouts() {
    for legacy in [false, true] {
        for selected in [1, 2] {
            let (mut inspector, object, ids) = fixture();
            inspector.settings.legacy_window = legacy;
            let items = &mut inspector.tool.contents.objects.get_mut(&object).unwrap().items;
            items[0].asset_type = 7;
            items[0].inv_type = 7;
            items[2].asset_type = 6;
            items[2].inv_type = 6;
            resize_inspector(&mut inspector, vec2(400.0, 820.0));
            inspector.tool.ui.requests.clear();
            click(&mut inspector, 0, egui::Modifiers::NONE);
            if selected == 2 {
                click(&mut inspector, 2, egui::Modifiers::CTRL);
            }
            click_text(&mut inspector, "Entry 000", egui::Modifiers::NONE, egui::PointerButton::Secondary);
            click_text(
                &mut inspector,
                aurora_i18n::tr!("build-ui-contents-copy-to-inventory"),
                egui::Modifiers::NONE,
                egui::PointerButton::Primary,
            );
            let expected = if selected == 1 { vec![ids[0]] } else { vec![ids[0], ids[2]] };
            assert!(
                matches!(&inspector.tool.ui.requests[..],
                    [crate::build::ui::Request::CopyContents { object: source, items }]
                    if *source == object && items.iter().map(|item| item.item_id).collect::<Vec<_>>() == expected
                ),
                "legacy={legacy}, selected={selected}: one folder request, with only the selection"
            );
            assert!(
                !inspector
                    .tool
                    .out
                    .iter()
                    .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::MoveTaskInventory { .. }))),
                "the menu must wait for the common folder and move confirmation"
            );
        }
    }
}

#[test]
fn legacy_contents_delete_targets_items_in_every_tool_mode_with_visible_tabs() {
    for mode in [Tool::Edit, Tool::Focus, Tool::Grab, Tool::Create] {
        let (mut inspector, _, ids) = fixture();
        inspector.settings.legacy_window = true;
        inspector.tool.set_tool(mode);
        resize_inspector(&mut inspector, vec2(400.0, 820.0));
        click(&mut inspector, 0, egui::Modifiers::NONE);
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert_eq!(removed(&inspector), [ids[0]], "Tool: {mode:?}");
        assert_no_object_delete(&inspector);
    }
}

#[test]
fn contents_delete_removes_only_selected_items_and_repeated_keys_never_delete_the_object() {
    let (mut inspector, object, ids) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    click(&mut inspector, 2, egui::Modifiers::CTRL);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector), [ids[0], ids[2]]);
    assert_eq!(
        inspector.tool.contents.objects[&object]
            .items
            .iter()
            .map(|it| it.item_id)
            .collect::<Vec<_>>(),
        [ids[1], ids[3]]
    );
    inspector.show(vec![egui::Event::Key {
        key: egui::Key::Delete,
        physical_key: Some(egui::Key::Delete),
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::NONE,
    }]);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector).len(), 2);
    assert_no_object_delete(&inspector);
}

/// LLInventoryAction::doToSelected "delete": the DeleteItems question
/// before anything leaves the object, then only the confirmed items go.
#[test]
fn contents_delete_asks_first_and_removes_the_items_only_once_confirmed() {
    let (mut inspector, object, ids) = fixture();
    inspector.tool.confirm_contents_delete = true;
    click(&mut inspector, 0, egui::Modifiers::NONE);
    click(&mut inspector, 2, egui::Modifiers::CTRL);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty(), "nothing removed before the answer");
    assert_no_object_delete(&inspector);
    let pending = inspector.tool.ui.contents_delete.clone().expect("the question is asked");
    assert_eq!(
        (pending.object, pending.items.clone(), pending.open_window),
        (object, vec![ids[0], ids[2]], false)
    );
    // the context menu's Delete asks the same question, never deletes directly
    inspector.tool.ui.contents_delete = None;
    click(&mut inspector, 1, egui::Modifiers::NONE);
    click_text(&mut inspector, "Entry 001", egui::Modifiers::NONE, egui::PointerButton::Secondary);
    click_text(
        &mut inspector,
        aurora_i18n::tr!("common-delete"),
        egui::Modifiers::NONE,
        egui::PointerButton::Primary,
    );
    assert!(removed(&inspector).is_empty());
    let single = inspector.tool.ui.contents_delete.take().expect("the menu asks too");
    assert_eq!((single.items.clone(), single.name.as_str()), (vec![ids[1]], "Entry 001"));
    // confirmed: only the items still listed go, and the selection empties
    inspector
        .tool
        .contents
        .objects
        .get_mut(&object)
        .unwrap()
        .items
        .retain(|it| it.item_id != ids[2]);
    assert_eq!(
        super::super::super::contents_delete::delete_now(&mut inspector.tool, &inspector.world, object, &pending.items),
        Ok(())
    );
    assert_eq!(removed(&inspector), [ids[0]]);
    assert!(inspector.tool.ui.contents_selection.items.is_empty());
    assert_no_object_delete(&inspector);
}

/// Escape under the question is its Cancel: the build window (and a
/// detached Contents window) stays open with its selection, and Enter then
/// confirms (DeleteItems' default button), in the tab and the detached
/// window alike.
#[test]
fn contents_delete_escape_cancels_the_question_and_keeps_the_build_window() {
    for detached in [false, true] {
        let (mut inspector, object, ids) = fixture();
        inspector.tool.confirm_contents_delete = true;
        inspector.contents_delete_dialog = true;
        if detached {
            inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
            inspector.tool.tab = 1;
            for _ in 0..4 {
                inspector.show(vec![]);
            }
            assert!(!inspector.tool.ui.detached_shown.is_empty(), "Contents is in its own window");
        }
        click(&mut inspector, 0, egui::Modifiers::NONE);
        click(&mut inspector, 2, egui::Modifiers::CTRL);
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert!(
            inspector.tool.ui.contents_delete.is_some(),
            "the question is asked (detached: {detached})"
        );
        inspector.show(vec![]);
        key(&mut inspector, egui::Key::Escape, egui::Modifiers::NONE);
        assert!(
            inspector.tool.ui.contents_delete.is_none(),
            "Escape answers the question (detached: {detached})"
        );
        assert!(inspector.tool.open, "Escape does not close the build window (detached: {detached})");
        assert_eq!(inspector.tool.ui.detached_shown.is_empty(), !detached, "the detached window stays");
        assert!(removed(&inspector).is_empty(), "Escape is Cancel: nothing removed");
        assert_eq!(
            inspector.tool.ui.contents_selection.items,
            HashSet::from([ids[0], ids[2]]),
            "Cancel keeps the selection"
        );
        // the list gets the keyboard back (once egui no longer holds the
        // closed dialog as the top modal), so Delete asks again
        inspector.show(vec![]);
        inspector.show(vec![]);
        assert_eq!(
            inspector.ctx.memory(|m| m.focused()),
            Some(super::super::super::contents_selection::focus_id(object)),
            "detached: {detached}"
        );
        // asked again, Enter clicks Delete
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert!(inspector.tool.ui.contents_delete.is_some());
        inspector.show(vec![]);
        key(&mut inspector, egui::Key::Enter, egui::Modifiers::NONE);
        assert!(inspector.tool.ui.contents_delete.is_none(), "Enter answers (detached: {detached})");
        assert_eq!(removed(&inspector), [ids[0], ids[2]], "detached: {detached}");
        assert!(inspector.tool.open);
        assert!(inspector.tool.contents.objects[&object].items.iter().all(|it| it.item_id != ids[0]));
        assert_no_object_delete(&inspector);
    }
}

/// Right after Cancel the list does not hold the keyboard yet (egui still
/// holds the closed dialog as the top modal): a Delete in those passes is
/// swallowed, never the build tools' object delete, which would send the
/// selected objects to the Trash without asking.
#[test]
fn contents_delete_key_right_after_cancel_never_deletes_the_object() {
    let (mut inspector, object, ids) = fixture();
    inspector.tool.confirm_contents_delete = true;
    inspector.contents_delete_dialog = true;
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.contents_delete.is_some(), "the question is asked");
    inspector.show(vec![]);
    key(&mut inspector, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.contents_delete.is_none(), "Escape is Cancel");
    // the passes after Cancel, before the list has the keyboard back: the
    // dialog's own widget still holds it on the first, nothing on the second
    for pass in 1..=2 {
        assert_ne!(
            inspector.ctx.memory(|m| m.focused()),
            Some(super::super::super::contents_selection::focus_id(object)),
            "pass {pass}"
        );
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert_no_object_delete(&inspector);
        assert!(removed(&inspector).is_empty(), "pass {pass}");
        assert!(inspector.tool.ui.contents_delete.is_none(), "pass {pass}");
    }
    // once the list has it, Delete asks again
    assert_eq!(
        inspector.ctx.memory(|m| m.focused()),
        Some(super::super::super::contents_selection::focus_id(object))
    );
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(
        inspector.tool.ui.contents_delete.as_ref().map(|d| d.items.clone()),
        Some(vec![ids[0]])
    );
    assert_no_object_delete(&inspector);
}

/// The Aurora main window shows Edit's sections, and a detached Contents
/// window with them, while Camera is the tool in use from its own window
/// (`BuildTool::main_tool`): the list's Delete asks there too, and the
/// question stays over the shown list.
#[test]
fn contents_delete_asks_in_a_detached_contents_window_while_camera_is_in_use() {
    let (mut inspector, object, ids) = fixture();
    inspector.tool.confirm_contents_delete = true;
    inspector.contents_delete_dialog = true;
    inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
    inspector.tool.tab = 1;
    for _ in 0..4 {
        inspector.show(vec![]);
    }
    click(&mut inspector, 1, egui::Modifiers::NONE);
    inspector.tool.open_build(Tool::Focus);
    inspector.show(vec![]);
    assert_eq!(inspector.tool.tool, Tool::Focus);
    assert_eq!(inspector.tool.main_tool(), Some(Tool::Edit));
    assert!(!inspector.tool.ui.detached_shown.is_empty(), "Contents is still in its own window");
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    inspector.show(vec![]);
    inspector.show(vec![]);
    let pending = inspector.tool.ui.contents_delete.clone().expect("the question is asked and stays");
    assert_eq!((pending.object, pending.items), (object, vec![ids[1]]));
    assert!(removed(&inspector).is_empty());
    assert_no_object_delete(&inspector);
}

/// The question goes with its window: closing the build window, or the
/// tab no longer showing Contents, drops it without deleting anything.
#[test]
fn contents_delete_question_does_not_outlive_its_window() {
    for how in ["build closed", "another tab", "detached window hidden"] {
        let (mut inspector, _, _) = fixture();
        inspector.tool.confirm_contents_delete = true;
        inspector.contents_delete_dialog = true;
        if how == "detached window hidden" {
            inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
            inspector.tool.tab = 1;
            for _ in 0..4 {
                inspector.show(vec![]);
            }
        }
        click(&mut inspector, 1, egui::Modifiers::NONE);
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert!(inspector.tool.ui.contents_delete.is_some(), "Case: {how}");
        match how {
            "build closed" => inspector.tool.open = false,
            "another tab" => inspector.tool.tab = 1,
            _ => {
                inspector.settings.detached.insert(crate::build::layout::Block::Contents, false);
            }
        }
        inspector.show(vec![]);
        assert!(inspector.tool.ui.contents_delete.is_none(), "Case: {how}");
        assert!(removed(&inspector).is_empty(), "Case: {how}");
    }
}

/// No modify right on the object: a confirmed question removes nothing.
#[test]
fn contents_confirmed_delete_still_needs_the_right_to_modify_the_object() {
    let (mut inspector, object, ids) = fixture();
    inspector.tool.props.get_mut(&object).unwrap().owner_mask &= !perm::MODIFY;
    let idx = inspector.world.objects.index_of_uuid(&object).unwrap();
    inspector.world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
    assert_eq!(
        super::super::super::contents_delete::delete_now(&mut inspector.tool, &inspector.world, object, &ids),
        Err(super::super::super::contents_delete::CantModify),
        "refused, with Firestorm's CantModifyContentInNoModTask alert"
    );
    assert!(removed(&inspector).is_empty());
}

#[test]
fn contents_readonly_and_filtered_selection_do_not_fall_back_to_object_delete() {
    let (mut inspector, object, _) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::A, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.ui.contents_selection.items.len(), 4);
    // The Contents panel uses the inventory search syntax, including unordered terms.
    inspector.tool.ui.contents_filter = "003 + eNtRy".into();
    inspector.show(vec![]);
    assert_eq!(inspector.tool.ui.contents_selection.items.len(), 1);
    inspector.tool.props.get_mut(&object).unwrap().owner_mask &= !perm::MODIFY;
    let idx = inspector.world.objects.index_of_uuid(&object).unwrap();
    inspector.world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    assert_no_object_delete(&inspector);
}

/// Someone else's object they let us modify (#3701): the object and its
/// items are theirs, its flags give us Modify.
fn friends_object(inspector: &mut Inspector, object: uuid::Uuid) -> uuid::Uuid {
    let friend = uuid::Uuid::from_u128(4242);
    let props = inspector.tool.props.get_mut(&object).unwrap();
    props.owner_id = friend;
    props.group_id = uuid::Uuid::nil();
    for item in &mut inspector.tool.contents.objects.get_mut(&object).unwrap().items {
        item.owner_id = friend;
    }
    let idx = inspector.world.objects.index_of_uuid(&object).unwrap();
    let flags = &mut inspector.world.objects.get_mut(idx).unwrap().update_flags;
    *flags |= crate::ui::context::flags::OBJECT_MODIFY;
    *flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
    assert!(!inspector.tool.contents_editable(&inspector.world, idx), "New Script stays theirs");
    friend
}

#[test]
fn contents_delete_works_on_a_modifiable_object_someone_else_owns() {
    let (mut inspector, object, ids) = fixture();
    friends_object(&mut inspector, object);
    click(&mut inspector, 1, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector), [ids[1]]);
    assert_no_object_delete(&inspector);
}

#[test]
fn contents_rename_on_a_friends_object_needs_their_modify_grant() {
    let (mut inspector, object, ids) = fixture();
    let friend = friends_object(&mut inspector, object);
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.rename.is_none(), "their item, no grant: everyone's mask");
    inspector.world.social.friends.push(crate::world::social::Friend {
        id: friend,
        online: true,
        rights_given: 0,
        rights_has: crate::world::social::rights::MODIFY_OBJECTS,
    });
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert_eq!(inspector.tool.ui.rename.as_ref().unwrap().item, ids[0]);
    inspector.show(vec![egui::Event::Text("Renamed".into())]);
    key(&mut inspector, egui::Key::Enter, egui::Modifiers::NONE);
    let sent = renamed(&inspector);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].item_id, sent[0].name.as_str()), (ids[0], "Renamed"));
}

#[test]
fn contents_f2_renames_one_item_and_enter_commits_without_deleting_text_as_an_item() {
    let (mut inspector, object, ids) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert_eq!(inspector.tool.ui.rename.as_ref().unwrap().item, ids[0]);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    inspector.show(vec![egui::Event::Text("Renamed script".into())]);
    key(&mut inspector, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.rename.is_none());
    let sent = renamed(&inspector);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].item_id, ids[0]);
    assert_eq!(sent[0].name, "Renamed script");
    assert!(
        inspector
            .ctx
            .memory(|m| m.has_focus(super::super::super::contents_selection::focus_id(object))),
        "Enter returns focus to the list"
    );
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector), [ids[0]]);
    assert_no_object_delete(&inspector);
}

#[test]
fn contents_context_rename_commits_on_blur_or_tab_change_and_escape_cancels() {
    for action in 0..4 {
        let (mut inspector, _, ids) = fixture();
        click_text(&mut inspector, "Entry 000", egui::Modifiers::NONE, egui::PointerButton::Secondary);
        click_text(
            &mut inspector,
            aurora_i18n::tr!("common-rename"),
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        inspector.show(vec![]);
        assert!(inspector.tool.ui.rename.is_some());
        inspector.show(vec![egui::Event::Text("New name".into())]);
        assert!(
            inspector.tool.ui.rename.is_some(),
            "Typing must keep rename active for action {action}"
        );
        match action {
            0 => click(&mut inspector, 2, egui::Modifiers::NONE),
            1 => {
                inspector.tool.tab = 6;
                inspector.show(vec![]);
            }
            2 => key(&mut inspector, egui::Key::Escape, egui::Modifiers::NONE),
            _ => click_text(
                &mut inspector,
                aurora_i18n::tr!("build-ui-contents-enter-filter-text"),
                egui::Modifiers::NONE,
                egui::PointerButton::Primary,
            ),
        }
        inspector.show(vec![]);
        assert!(inspector.tool.ui.rename.is_none(), "Renamer retained focus for action {action}");
        let sent = renamed(&inspector);
        if action == 2 {
            assert!(sent.is_empty());
        } else {
            assert_eq!(sent.len(), 1, "Commit for action {action}");
            assert_eq!((sent[0].item_id, sent[0].name.as_str()), (ids[0], "New name"));
        }
    }
}

#[test]
fn contents_f2_requires_one_modifiable_item_and_world_click_releases_the_list_focus() {
    let (mut inspector, object, _) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    click(&mut inspector, 1, egui::Modifiers::CTRL);
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.rename.is_none());
    click(&mut inspector, 3, egui::Modifiers::NONE);
    inspector.tool.contents.objects.get_mut(&object).unwrap().items[3].owner_mask &= !perm::MODIFY;
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert!(inspector.tool.ui.rename.is_none());
    key(&mut inspector, egui::Key::Num1, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.tool, Tool::Focus, "List focus must retain Ctrl+1 tool navigation");
    assert!(
        list_focused(&inspector, object),
        "Ctrl+1 selects the tool and leaves the list keyboard in place"
    );
    key(&mut inspector, egui::Key::Num3, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.tool, Tool::Edit);
    assert!(list_focused(&inspector, object), "Ctrl+3 back to Edit keeps the list keyboard");
    click(&mut inspector, 0, egui::Modifiers::NONE);
    pointer(
        &mut inspector,
        egui::pos2(1000.0, 800.0),
        egui::Modifiers::NONE,
        egui::PointerButton::Primary,
    );
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    assert!(
        inspector
            .tool
            .out
            .iter()
            .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::DeRez { .. }))),
        "World focus must retain object Delete"
    );
}

/// AZERTY Ctrl+4 is logical Quote with physical Num4. The build tools still
/// take that chord (menu_viewer.xml control|4), and the list keeps the
/// keyboard so the next Delete removes the item.
#[test]
fn azerty_ctrl_4_keeps_contents_focus_and_opens_create() {
    let (mut inspector, object, ids) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    assert_eq!(inspector.tool.tool, Tool::Edit);
    let modifiers = egui::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    inspector.show(vec![egui::Event::Key {
        key: egui::Key::Quote,
        physical_key: Some(egui::Key::Num4),
        pressed: true,
        repeat: false,
        modifiers,
    }]);
    assert_eq!(inspector.tool.tool, Tool::Create);
    assert!(inspector.tool.open);
    assert!(list_focused(&inspector, object));
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector), [ids[0]]);
    assert_no_object_delete(&inspector);
}

fn list_focused(inspector: &Inspector, object: uuid::Uuid) -> bool {
    inspector
        .ctx
        .memory(|m| m.has_focus(super::super::super::contents_selection::focus_id(object)))
}

/// Filled while the list has the keyboard, outline once it does not.
/// `LLFolderViewItem::draw` (Firestorm, indra/llui/llfolderviewitem.cpp).
fn row_highlight(inspector: &Inspector, label: egui::Rect) -> (bool, bool) {
    let violet = crate::theme::Theme::default().palette().violet;
    let mut filled = false;
    let mut outline = false;
    fn walk(shape: &egui::Shape, label: egui::Rect, violet: egui::Color32, filled: &mut bool, outline: &mut bool) {
        match shape {
            egui::Shape::Rect(rect) if rect.rect.contains(label.center()) && rect.rect.height() <= 28.0 && rect.rect.width() > 40.0 => {
                if rect.fill == violet {
                    *filled = true;
                }
                if rect.stroke.color == violet && rect.stroke.width > 0.0 && rect.fill != violet {
                    *outline = true;
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, label, violet, filled, outline);
                }
            }
            _ => {}
        }
    }
    for shape in &inspector.last_shapes {
        walk(shape, label, violet, &mut filled, &mut outline);
    }
    (filled, outline)
}

fn entry_rect(texts: &[(String, egui::Rect)]) -> egui::Rect {
    texts.iter().find(|(text, _)| text.starts_with("Entry 000")).unwrap().1
}

#[test]
fn contents_tool_shortcuts_keep_list_focus_so_delete_removes_the_item() {
    // Aurora style: Camera, Move, Create and Land open beside the main
    // window, so Contents stays on screen and keeps the keyboard.
    for (chord, tool) in [
        (egui::Key::Num1, Tool::Focus),
        (egui::Key::Num2, Tool::Grab),
        (egui::Key::Num4, Tool::Create),
        (egui::Key::Num5, Tool::Land),
    ] {
        let (mut inspector, object, ids) = fixture();
        click(&mut inspector, 0, egui::Modifiers::NONE);
        assert!(list_focused(&inspector, object));
        key(&mut inspector, chord, egui::Modifiers::CTRL);
        assert_eq!(inspector.tool.tool, tool, "{chord:?}");
        assert!(inspector.tool.open && inspector.tool.main_open, "{chord:?}");
        assert!(list_focused(&inspector, object), "{chord:?} kept the list keyboard");
        inspector.tool.out.clear();
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert_eq!(removed(&inspector), [ids[0]], "{chord:?}");
        assert_no_object_delete(&inspector);
    }
    // The single legacy window keeps the Contents tab while the tool changes,
    // except Land, which replaces that panel.
    for (chord, tool) in [
        (egui::Key::Num1, Tool::Focus),
        (egui::Key::Num2, Tool::Grab),
        (egui::Key::Num4, Tool::Create),
    ] {
        let (mut inspector, object, ids) = fixture();
        inspector.settings.legacy_window = true;
        resize_inspector(&mut inspector, vec2(400.0, 820.0));
        click(&mut inspector, 0, egui::Modifiers::NONE);
        key(&mut inspector, chord, egui::Modifiers::CTRL);
        assert_eq!(inspector.tool.tool, tool, "legacy {chord:?}");
        assert!(inspector.tool.open, "legacy {chord:?}");
        assert!(list_focused(&inspector, object), "legacy {chord:?} kept the list keyboard");
        inspector.tool.out.clear();
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        assert_eq!(removed(&inspector), [ids[0]], "legacy {chord:?}");
        assert_no_object_delete(&inspector);
    }
}

/// F2 stays in rename after a tool chord that leaves the Contents list on
/// screen. `finish_if_hidden_or_blurred` uses the same visibility as the
/// keyboard, so Focus, Grab, Create and Land do not clear it before the
/// row is drawn. Firestorm's `LLToolsSelectTool`
/// (indra/newview/llviewermenu.cpp) only selects the tool.
#[test]
fn contents_f2_rename_stays_after_tool_chords_while_the_list_is_shown() {
    for (chord, tool) in [
        (egui::Key::Num1, Tool::Focus),
        (egui::Key::Num2, Tool::Grab),
        (egui::Key::Num4, Tool::Create),
        (egui::Key::Num5, Tool::Land),
    ] {
        let (mut inspector, _, ids) = fixture();
        click(&mut inspector, 0, egui::Modifiers::NONE);
        key(&mut inspector, chord, egui::Modifiers::CTRL);
        assert_eq!(inspector.tool.tool, tool, "{chord:?}");
        assert!(inspector.tool.open && inspector.tool.main_open, "{chord:?}");
        key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
        assert_eq!(
            inspector.tool.ui.rename.as_ref().map(|edit| edit.item),
            Some(ids[0]),
            "{chord:?} left the list up, so F2 stays in rename"
        );
        inspector.show(vec![egui::Event::Text("Kept".into())]);
        let edit = inspector
            .tool
            .ui
            .rename
            .as_ref()
            .unwrap_or_else(|| panic!("{chord:?} cleared the rename"));
        assert_eq!(edit.item, ids[0], "{chord:?}");
        assert_eq!(edit.text, "Kept", "{chord:?}");
    }
    for (chord, tool) in [
        (egui::Key::Num1, Tool::Focus),
        (egui::Key::Num2, Tool::Grab),
        (egui::Key::Num4, Tool::Create),
    ] {
        let (mut inspector, _, ids) = fixture();
        inspector.settings.legacy_window = true;
        resize_inspector(&mut inspector, vec2(400.0, 820.0));
        click(&mut inspector, 0, egui::Modifiers::NONE);
        key(&mut inspector, chord, egui::Modifiers::CTRL);
        assert_eq!(inspector.tool.tool, tool, "legacy {chord:?}");
        key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
        assert_eq!(
            inspector.tool.ui.rename.as_ref().map(|edit| edit.item),
            Some(ids[0]),
            "legacy {chord:?} left the list up, so F2 stays in rename"
        );
        inspector.show(vec![]);
        assert_eq!(
            inspector.tool.ui.rename.as_ref().map(|edit| edit.item),
            Some(ids[0]),
            "legacy {chord:?} keeps the rename on the next frame"
        );
    }
}

#[test]
fn contents_tool_chords_that_hide_the_list_release_its_keyboard() {
    let (mut inspector, object, _) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    assert_eq!(inspector.tool.tool, Tool::Edit);
    key(&mut inspector, egui::Key::Num3, egui::Modifiers::CTRL);
    assert!(!inspector.tool.main_open, "Ctrl+3 while Edit is shown closes the main window");
    assert!(!list_focused(&inspector, object));
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty(), "a hidden list must not take Delete");

    let (mut inspector, object, _) = fixture();
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::B, egui::Modifiers::CTRL);
    assert!(!inspector.tool.open, "Ctrl+B closes Build");
    assert!(!list_focused(&inspector, object));
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    assert_no_object_delete(&inspector);

    let (mut inspector, object, _) = fixture();
    inspector.settings.legacy_window = true;
    resize_inspector(&mut inspector, vec2(400.0, 820.0));
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::Num5, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.tool, Tool::Land);
    assert!(!list_focused(&inspector, object), "Land replaces the Contents panel");
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    assert!(
        inspector
            .tool
            .out
            .iter()
            .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::DeRez { .. }))),
        "with the list gone, Delete removes the object"
    );
}

#[test]
fn contents_unfocused_selection_is_an_outline() {
    let (mut inspector, object, ids) = fixture();
    inspector.capture_shapes = true;
    click(&mut inspector, 0, egui::Modifiers::NONE);
    inspector.show(vec![egui::Event::PointerMoved(egui::pos2(0.0, 0.0))]);
    let (_, texts) = inspector.show(vec![]);
    let (filled, outline) = row_highlight(&inspector, entry_rect(&texts));
    assert!(list_focused(&inspector, object));
    assert!(filled, "a focused selection is filled");
    assert!(!outline, "a focused selection is not drawn as an outline");
    // A press outside the list, the same path as a click on another window.
    pointer(
        &mut inspector,
        egui::pos2(2.0, 2.0),
        egui::Modifiers::NONE,
        egui::PointerButton::Primary,
    );
    let (_, texts) = inspector.show(vec![]);
    let (filled, outline) = row_highlight(&inspector, entry_rect(&texts));
    assert!(!list_focused(&inspector, object));
    assert!(inspector.tool.ui.contents_selection.items.contains(&ids[0]));
    assert!(!filled, "an unfocused selection is not filled");
    assert!(outline, "an unfocused selection stays visible as an outline");
    inspector.tool.out.clear();
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert!(removed(&inspector).is_empty());
    assert!(
        inspector
            .tool
            .out
            .iter()
            .any(|cmd| matches!(cmd, NetCommand::Build(BuildCmd::DeRez { .. }))),
        "without the list keyboard, Delete removes the object"
    );
}

/// The simulator lists the object again while the editor is open: the cached
/// order is rebuilt and the rows follow the new listing.
#[test]
fn contents_refresh_when_the_listing_changes_while_the_editor_is_open() {
    let (mut inspector, object, _) = fixture();
    assert!(inspector.show(vec![]).1.iter().any(|(t, _)| t.starts_with("Entry 003")));
    let items = ["Alpha", "Beta"]
        .iter()
        .enumerate()
        .map(|(i, name)| TaskItem {
            item_id: uuid::Uuid::from_u128(98000 + i as u128),
            parent_id: object,
            owner_id: inspector.world.agent_id,
            name: (*name).into(),
            asset_type: 10,
            inv_type: 10,
            owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
            ..Default::default()
        })
        .collect();
    inspector.tool.on_task_inventory(&inspector.world, object, Some(2), items);
    let texts = inspector.show(vec![]).1;
    assert!(texts.iter().any(|(t, _)| t.starts_with("Alpha")), "the new listing shows");
    assert!(texts.iter().any(|(t, _)| t.starts_with("Beta")));
    assert!(!texts.iter().any(|(t, _)| t.starts_with("Entry ")), "the old listing is gone");
}

#[test]
fn contents_delete_works_in_the_detached_contents_window() {
    let (mut inspector, object, ids) = fixture();
    inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
    inspector.tool.tab = 1;
    for _ in 0..4 {
        inspector.show(vec![]);
    }
    assert!(!inspector.tool.ui.detached_shown.is_empty(), "Contents is in its own window");
    click(&mut inspector, 1, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(removed(&inspector), [ids[1]]);
    assert!(!inspector.tool.contents.objects[&object].items.iter().any(|it| it.item_id == ids[1]));
    assert_no_object_delete(&inspector);
}

/// The detached window asks the same rights as the tab: the object's modify
/// right (#3701), so no Delete on a no-modify object nor on someone else's
/// object we may not modify, and Delete on someone else's object we may.
#[test]
fn detached_contents_delete_keeps_the_object_rights() {
    for case in ["no modify", "someone else's, not modifiable", "someone else's, modifiable"] {
        let (mut inspector, object, ids) = fixture();
        inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
        inspector.tool.tab = 1;
        for _ in 0..4 {
            inspector.show(vec![]);
        }
        click(&mut inspector, 0, egui::Modifiers::NONE);
        let idx = inspector.world.objects.index_of_uuid(&object).unwrap();
        match case {
            "no modify" => {
                inspector.tool.props.get_mut(&object).unwrap().owner_mask &= !perm::MODIFY;
                inspector.world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
            }
            "someone else's, not modifiable" => {
                let stranger = uuid::Uuid::from_u128(0x5eed);
                inspector.tool.props.get_mut(&object).unwrap().owner_id = stranger;
                let obj = inspector.world.objects.get_mut(idx).unwrap();
                obj.owner_id = stranger;
                obj.update_flags &= !(crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_YOU_OWNER);
            }
            _ => {
                friends_object(&mut inspector, object);
            }
        }
        key(&mut inspector, egui::Key::Delete, egui::Modifiers::NONE);
        if case == "someone else's, modifiable" {
            assert_eq!(removed(&inspector), [ids[0]], "Case: {case}");
        } else {
            assert!(removed(&inspector).is_empty(), "Case: {case}");
        }
        assert_no_object_delete(&inspector);
    }
}

/// Ctrl+A and F2 reach the list in the detached window too.
#[test]
fn detached_contents_select_all_and_rename_work() {
    let (mut inspector, _, ids) = fixture();
    inspector.settings.detached.insert(crate::build::layout::Block::Contents, true);
    inspector.tool.tab = 1;
    for _ in 0..4 {
        inspector.show(vec![]);
    }
    click(&mut inspector, 0, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::A, egui::Modifiers::CTRL);
    assert_eq!(inspector.tool.ui.contents_selection.items.len(), ids.len());
    click(&mut inspector, 2, egui::Modifiers::NONE);
    key(&mut inspector, egui::Key::F2, egui::Modifiers::NONE);
    assert_eq!(inspector.tool.ui.rename.as_ref().map(|edit| edit.item), Some(ids[2]));
    inspector.show(vec![egui::Event::Text("Renamed here".into())]);
    key(&mut inspector, egui::Key::Enter, egui::Modifiers::NONE);
    let sent = renamed(&inspector);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].item_id, sent[0].name.as_str()), (ids[2], "Renamed here"));
    assert_no_object_delete(&inspector);
}
