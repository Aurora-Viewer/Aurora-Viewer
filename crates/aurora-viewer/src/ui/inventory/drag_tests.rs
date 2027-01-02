// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfolderview.cpp, llui/llfolderview.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llui/llfolderviewitem.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Real row selection/drag/release, including nested and cross-window targets.
use super::*;
use aurora_net::inventory::operations::Operation;

struct Fixture {
    ctx: egui::Context,
    inv: Inventory,
    state: InventoryUi,
    other: InventoryUi,
    prefs: InventoryPreferences,
    facts: Facts,
    time: f64,
    actions: Vec<InvAction>,
    two_windows: bool,
    scrolling: Option<bool>,
}

impl Fixture {
    fn new() -> Self {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut inv = Inventory {
            root: id(1),
            ..Default::default()
        };
        inv.created_folders(
            [
                (1, 0, "Inventory", 8),
                (10, 1, "A Sources", -1),
                (20, 1, "B Destination", -1),
                (21, 20, "Nested", -1),
            ]
            .map(|(n, parent, name, kind)| aurora_net::inventory::InvFolder {
                id: id(n),
                parent: id(parent),
                name: name.into(),
                type_default: kind,
                ..Default::default()
            })
            .to_vec(),
        );
        for folder in inv.folders.values_mut() {
            folder.state = FetchState::Fetched;
        }
        inv.add_items(
            (100..103)
                .map(|n| aurora_net::inventory::InvItem {
                    id: id(n),
                    parent: id(10),
                    asset_type: if n == 102 { 57 } else { 0 },
                    name: format!("Item {n}"),
                    owner: id(2),
                    owner_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
                    ..Default::default()
                })
                .collect(),
        );
        let mut state = InventoryUi {
            ui_id: id(800),
            ..Default::default()
        };
        state.reveal_path.insert(id(10));
        state.reveal = Some(id(100));
        let mut f = Self {
            ctx,
            inv,
            state,
            other: InventoryUi {
                ui_id: id(801),
                ..Default::default()
            },
            prefs: InventoryPreferences::default(),
            facts: Facts {
                agent: id(2),
                worn: Default::default(),
                active_gestures: Default::default(),
                worn_labels: Default::default(),
                worn_at: Default::default(),
                points: Vec::new(),
                appearance_busy: false,
                touchable: Default::default(),
                names: Default::default(),
                ..Default::default()
            },
            time: 0.0,
            actions: Vec::new(),
            two_windows: false,
            scrolling: None,
        };
        f.settle();
        f
    }
    fn frame(&mut self, mut events: Vec<egui::Event>, ctrl: bool) -> egui::CursorIcon {
        self.time += 0.05;
        let ctx = self.ctx.clone();
        let p = crate::theme::Theme::default().palette();
        events.insert(0, egui::Event::ModifiersChanged(modifiers(ctrl)));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 900.0))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                ui.horizontal_top(|ui| {
                    draw_tree(
                        ui,
                        &p,
                        &mut self.inv,
                        &mut self.state,
                        &mut self.prefs,
                        &self.facts,
                        &mut self.actions,
                        id(1),
                        self.scrolling,
                    );
                    if self.two_windows {
                        draw_tree(
                            ui,
                            &p,
                            &mut self.inv,
                            &mut self.other,
                            &mut self.prefs,
                            &self.facts,
                            &mut self.actions,
                            id(20),
                            self.scrolling,
                        );
                    }
                });
                // Other UI is drawn after the list: resolve feedback last.
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                if let Some(cursor) = drag::cursor(ui.ctx()) {
                    ui.ctx().set_cursor_icon(cursor);
                }
                drag::badge(ui.ctx(), &p);
            },
        );
        output.textures_delta.clear();
        output.platform_output.cursor_icon
    }
    fn settle(&mut self) {
        for _ in 0..6 {
            self.frame(Vec::new(), false);
        }
    }
    fn row_in(&self, n: u128, editor: Uuid) -> egui::Pos2 {
        let rect = self
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", editor, id(n)))))
            .expect("visible row");
        rect.min + Vec2::new(25.0, rect.height() * 0.5)
    }
    fn row(&self, n: u128) -> egui::Pos2 {
        self.row_in(n, self.state.ui_id)
    }
    fn button(&mut self, pos: egui::Pos2, pressed: bool, ctrl: bool) {
        self.frame(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: modifiers(ctrl),
                },
            ],
            ctrl,
        );
    }
    fn click(&mut self, n: u128, ctrl: bool) {
        let pos = self.row(n);
        self.button(pos, true, ctrl);
        self.button(pos, false, ctrl);
    }
    fn start(&mut self, n: u128) {
        let pos = self.row(n);
        self.button(pos, true, false);
        self.frame(vec![egui::Event::PointerMoved(pos + Vec2::new(50.0, 0.0))], false);
    }
    fn hover(&mut self, pos: egui::Pos2) -> egui::CursorIcon {
        self.frame(vec![egui::Event::PointerMoved(pos)], false)
    }
    fn moved(&self) -> Vec<(Uuid, Uuid)> {
        self.actions
            .iter()
            .flat_map(|a| match a {
                InvAction::Drop(change) => change
                    .operations
                    .iter()
                    .map(|op| match op {
                        Operation::Patch { id, body, .. } => (*id, body["parent_id"].as_uuid()),
                        _ => panic!("move must retain the original item"),
                    })
                    .collect::<Vec<_>>(),
                _ => panic!("unexpected side effect"),
            })
            .collect()
    }
}

fn draw_tree(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    root: Uuid,
    scrolling: Option<bool>,
) {
    ui.push_id(st.ui_id, |ui| {
        ui.vertical(|ui| {
            ui.set_width(480.0);
            let zone = egui::Frame::new().show(ui, |ui| {
                ui.set_min_size(Vec2::new(480.0, 550.0));
                st.visible.clear();
                if scrolling == Some(true) {
                    st.view
                        .search(inv, root, "", prefs, &st.filters, 0, None, facts, facts.agent, view::now());
                    prepare_result_tree(st, inv, root);
                    search_scroll(ui, p, &Icons::default(), inv, st, prefs, facts, actions, 170.0);
                } else {
                    let height = if scrolling.is_some() { 170.0 } else { 550.0 };
                    rows::scroll(ui, p, &Icons::default(), inv, st, prefs, facts, actions, height, root, true);
                }
            });
            drag::target(ui, p, &zone.response, inv, root, st, prefs, facts, actions);
        });
    });
}
fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn modifiers(ctrl: bool) -> egui::Modifiers {
    egui::Modifiers {
        ctrl,
        command: ctrl,
        ..Default::default()
    }
}

#[path = "drag_navigation_tests.rs"]
mod navigation_tests;

#[test]
fn inventory_drag_ctrl_selection_moves_both_textures_once_without_changing_the_model_before_ack() {
    let mut f = Fixture::new();
    f.click(100, false);
    f.click(101, true);
    assert_eq!(f.state.selection, HashSet::from([id(100), id(101)]));
    f.start(100);
    assert!(
        !egui::DragAndDrop::has_payload_of_type::<InvDrag>(&f.ctx),
        "a batch must not be accepted by single-item destinations"
    );
    assert_eq!(f.state.selection.len(), 2);
    let to = f.row(20);
    assert_eq!(f.hover(to), egui::CursorIcon::Move);
    assert!(f.actions.is_empty(), "hover must not send a mutation");
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(100), id(20)), (id(101), id(20))]);
    assert_eq!(f.inv.items[&id(100)].parent, id(10));
    assert_eq!(f.inv.items[&id(101)].parent, id(10));
    f.settle();
    assert_eq!(f.actions.len(), 1, "one batch, no repeated release");
}

#[test]
fn inventory_drag_rejects_the_whole_batch_when_a_source_or_destination_is_protected_or_busy() {
    for rejection in [0, 2, 3] {
        let mut f = Fixture::new();
        f.click(100, false);
        f.click(101, true);
        f.start(100);
        let to = f.row(20);
        assert_eq!(f.hover(to), egui::CursorIcon::Move);
        match rejection {
            0 => {
                f.prefs.protected.insert(id(101));
            }
            2 => {
                f.state.pending = Some(id(999));
            }
            _ => {
                f.inv.items.remove(&id(101));
                f.inv.generation += 1;
            }
        }
        assert_eq!(f.hover(to), egui::CursorIcon::NotAllowed);
        f.button(to, false, false);
        assert!(f.actions.is_empty(), "a rejected row must not fall through to the enclosing root");
        assert!(!f.state.message.is_empty());
    }
}

#[test]
fn inventory_drag_can_move_items_into_a_protected_folder() {
    let mut f = Fixture::new();
    f.click(100, false);
    f.start(100);
    let to = f.row(20);
    f.prefs.protected.insert(id(20));
    assert_eq!(f.hover(to), egui::CursorIcon::Move);
    f.button(to, false, false);
    assert_eq!(f.actions.len(), 1);
}

#[test]
fn inventory_drag_single_and_unselected_rows_keep_single_item_world_payloads() {
    for selected in [false, true] {
        let mut f = Fixture::new();
        if selected {
            f.click(100, false);
            f.click(101, true);
        }
        f.start(102);
        assert_eq!(egui::DragAndDrop::payload::<InvDrag>(&f.ctx).expect("single cargo").0, id(102));
        assert_eq!(f.state.selection, HashSet::from([id(102)]));
        let to = f.row(20);
        f.hover(to);
        f.button(to, false, false);
        assert_eq!(f.moved(), vec![(id(102), id(20))]);
    }
}

#[test]
fn inventory_drag_moves_no_copy_items_and_links_without_copying_or_resolving_them() {
    let mut f = Fixture::new();
    f.inv.items.get_mut(&id(100)).unwrap().owner_mask = 0;
    let link = f.inv.items.get_mut(&id(101)).unwrap();
    link.asset_type = 24;
    link.asset_id = id(102);
    f.click(100, false);
    f.click(101, true);
    f.start(100);
    let to = f.row(20);
    f.hover(to);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(100), id(20)), (id(101), id(20))]);
    assert_eq!(f.inv.items[&id(102)].parent, id(10));
}

#[test]
fn inventory_drag_moves_saved_outfits_into_my_outfits_groups() {
    let mut f = Fixture::new();
    f.inv.created_folders(
        [
            (700, 1, "My Outfits", 48),
            (740, 700, "Wardrobe", -1),
            (744, 700, "Saved outfit", 47),
        ]
        .map(|(n, parent, name, kind)| aurora_net::inventory::InvFolder {
            id: id(n),
            parent: id(parent),
            name: name.into(),
            type_default: kind,
            ..Default::default()
        })
        .to_vec(),
    );
    for folder in f.inv.folders.values_mut() {
        folder.state = FetchState::Fetched;
    }
    f.state.reveal_path.insert(id(700));
    f.settle();
    f.start(744);
    assert_eq!(
        egui::DragAndDrop::payload::<FolderDrag>(&f.ctx).expect("outfit folder cargo").0,
        id(744)
    );
    let to = f.row(740);
    assert_ne!(f.hover(to), egui::CursorIcon::NotAllowed);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(744), id(740))]);
}

#[test]
fn inventory_drag_normalizes_selected_folders_and_children_and_rejects_descendant_targets() {
    let mut f = Fixture::new();
    f.click(10, false);
    f.click(100, true);
    f.start(100);
    let to = f.row(20);
    f.hover(to);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(10), id(20))]);
    let mut f = Fixture::new();
    f.state.reveal_path.insert(id(20));
    f.settle();
    f.start(20);
    assert_eq!(egui::DragAndDrop::payload::<FolderDrag>(&f.ctx).expect("folder cargo").0, id(20));
    let to = f.row(21);
    assert_eq!(f.hover(to), egui::CursorIcon::NotAllowed);
    f.button(to, false, false);
    assert!(f.actions.is_empty());
}

#[test]
fn inventory_drag_moves_a_selection_between_two_inventory_windows() {
    for background in [false, true] {
        let mut f = Fixture::new();
        f.two_windows = true;
        f.settle();
        f.click(100, false);
        f.click(101, true);
        f.start(100);
        let mut to = f.row_in(20, f.other.ui_id);
        if background {
            to += Vec2::new(80.0, 300.0);
        }
        assert_eq!(f.hover(to), egui::CursorIcon::Move);
        f.button(to, false, false);
        assert_eq!(f.moved(), vec![(id(100), id(20)), (id(101), id(20))]);
    }
}

#[test]
fn inventory_drag_shift_selection_moves_the_complete_range() {
    let mut f = Fixture::new();
    f.click(100, false);
    let pos = f.row(102);
    let modifiers = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    for pressed in [true, false] {
        f.frame(
            vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ],
            false,
        );
    }
    assert_eq!(f.state.selection, HashSet::from([id(100), id(101), id(102)]));
    f.start(101);
    let to = f.row(20);
    f.hover(to);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(100), id(20)), (id(101), id(20)), (id(102), id(20))]);
}

#[test]
fn inventory_drag_hover_opens_the_destination_and_escape_cancels_without_moving() {
    let mut f = Fixture::new();
    let nested = egui::Id::unique(("inventory_drag_row", f.state.ui_id, id(21)));
    assert!(f.ctx.data(|d| d.get_temp::<egui::Rect>(nested)).is_none());
    f.click(100, false);
    f.click(101, true);
    f.start(100);
    let to = f.row(20);
    f.hover(to);
    for _ in 0..25 {
        f.frame(Vec::new(), false);
    }
    assert!(f.ctx.data(|d| d.get_temp::<egui::Rect>(nested)).is_some());
    f.frame(
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        false,
    );
    f.button(to, false, false);
    assert!(f.actions.is_empty());
    assert!(!egui::DragAndDrop::has_any_payload(&f.ctx));
}

#[test]
fn inventory_drag_starts_only_past_the_legacy_distance_threshold() {
    // LLFolderView::isOverDragThreshold: strictly more than 3 points
    let press = egui::pos2(100.0, 100.0);
    assert!(!drag::over_threshold(press, press));
    assert!(!drag::over_threshold(press, press + Vec2::new(3.0, 0.0)));
    assert!(!drag::over_threshold(press, press + Vec2::new(2.0, 2.0)));
    assert!(drag::over_threshold(press, press + Vec2::new(0.0, -3.5)));
    assert!(drag::over_threshold(press, press + Vec2::new(3.0, 1.0)));
}

/// #4057: neither holding the button still nor slipping onto the next row by
/// a point or two moves a folder; travelling past the threshold does.
#[test]
fn inventory_drag_ignores_a_long_press_and_a_slip_onto_the_next_row() {
    let row = |f: &Fixture, n: u128| {
        f.ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", f.state.ui_id, id(n)))))
            .expect("visible row")
    };
    let mut f = Fixture::new();
    let pos = f.row(10);
    f.button(pos, true, false);
    for _ in 0..30 {
        f.frame(Vec::new(), false);
    }
    assert!(!egui::DragAndDrop::has_any_payload(&f.ctx), "a long press is not a drag");
    f.button(pos, false, false);
    assert!(f.actions.is_empty() && f.state.message.is_empty());

    // Pressed at the bottom edge of the folder's row, released two points
    // lower on the next row (the folder's first item).
    let edge = egui::pos2(pos.x, row(&f, 10).bottom() - 0.5);
    let slip = edge + Vec2::new(0.0, 2.0);
    assert!(row(&f, 100).contains(slip), "the slip ends on the next row");
    f.button(edge, true, false);
    f.hover(slip);
    assert!(
        !egui::DragAndDrop::has_any_payload(&f.ctx),
        "a slip under the threshold is not a drag"
    );
    f.button(slip, false, false);
    assert!(f.actions.is_empty() && f.state.message.is_empty());

    // Past the threshold the folder is carried; let go on its own row, it
    // stays where it is, without a message.
    f.button(edge, true, false);
    f.hover(edge + Vec2::new(0.0, 3.5));
    assert_eq!(egui::DragAndDrop::payload::<FolderDrag>(&f.ctx).expect("folder cargo").0, id(10));
    let back = edge - Vec2::new(0.0, 2.0);
    f.hover(back);
    f.button(back, false, false);
    assert!(f.actions.is_empty() && f.state.message.is_empty());
}

/// One drag per press: Escape cancels it for good, even while the press is
/// still short enough for egui to call it a click.
#[test]
fn inventory_drag_cancelled_with_escape_does_not_start_again() {
    let mut f = Fixture::new();
    let pos = f.row(10);
    f.button(pos, true, false);
    f.hover(pos + Vec2::new(0.0, 4.0));
    assert!(egui::DragAndDrop::has_any_payload(&f.ctx));
    f.frame(
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        false,
    );
    assert!(!egui::DragAndDrop::has_any_payload(&f.ctx), "Escape cancels the drag");
    // A different button can be pressed while the original left press is
    // still held. Only a new left press may re-arm this drag.
    f.frame(
        vec![egui::Event::PointerButton {
            pos: pos + Vec2::new(4.0, 0.0),
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        false,
    );
    assert!(drag::dragged_this_press(&f.ctx));
    f.frame(
        vec![egui::Event::PointerButton {
            pos: pos + Vec2::new(4.0, 0.0),
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        false,
    );
    f.hover(pos + Vec2::new(0.0, 5.0));
    assert!(!egui::DragAndDrop::has_any_payload(&f.ctx), "and it does not start again");
    let to = f.row(20);
    f.hover(to);
    f.button(to, false, false);
    assert!(f.actions.is_empty());
    // the next press drags again
    let pos = f.row(10);
    f.button(pos, true, false);
    f.hover(pos + Vec2::new(0.0, 4.0));
    assert!(egui::DragAndDrop::has_any_payload(&f.ctx));
}

/// A drop within egui's click distance is no click: the dragged selection
/// stays selected (LLFolderView keeps it after a drag).
#[test]
fn inventory_drag_short_drop_keeps_the_selection() {
    let mut f = Fixture::new();
    f.click(100, false);
    f.click(101, true);
    let pos = f.row(100);
    f.button(pos, true, false);
    let to = pos + Vec2::new(0.0, 4.0);
    f.hover(to);
    assert!(egui::DragAndDrop::has_any_payload(&f.ctx), "the selection is carried");
    f.button(to, false, false);
    assert!(f.actions.is_empty());
    assert_eq!(f.state.selection, HashSet::from([id(100), id(101)]));
}

/// An item's row takes a drop for the folder holding it, as Firestorm's
/// LLFolderViewItem::handleDragAndDrop hands it to mParentFolder
/// (indra/llui/llfolderviewitem.cpp): never into another folder.
#[test]
fn inventory_drop_on_an_item_row_goes_to_the_folder_holding_it() {
    let mut f = Fixture::new();
    f.inv.add_items(vec![aurora_net::inventory::InvItem {
        id: id(200),
        parent: id(20),
        name: "Item 200".into(),
        owner: id(2),
        owner_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
        ..Default::default()
    }]);
    f.state.reveal_path.insert(id(20));
    f.state.reveal = Some(id(200));
    f.settle();
    f.start(100);
    let to = f.row(200);
    assert_eq!(f.hover(to), egui::CursorIcon::Move);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(100), id(20))]);
}

#[test]
fn inventory_drag_same_parent_is_a_no_op_and_does_not_move_to_the_enclosing_root() {
    let mut f = Fixture::new();
    f.click(100, false);
    f.click(101, true);
    f.start(100);
    let to = f.row(10);
    assert_eq!(f.hover(to), egui::CursorIcon::NotAllowed);
    f.button(to, false, false);
    assert!(f.actions.is_empty());
}

/// Two real clicks on an object row put it on; once worn, the same
/// double-click takes it off (LLObjectBridge::openItem).
#[test]
fn inventory_double_click_attaches_an_object_then_detaches_it_once_worn() {
    use crate::world::appearance::Action as Wear;
    let mut f = Fixture::new();
    if let Some(it) = f.inv.items.get_mut(&id(101)) {
        it.asset_type = 6;
    }
    f.settle();
    let double_click = |f: &mut Fixture| {
        f.click(101, false);
        f.click(101, false);
        let actions = std::mem::take(&mut f.actions);
        // a second past the double-click delay: the next pair is no triple click
        for _ in 0..4 {
            f.settle();
        }
        actions
    };
    let attach = double_click(&mut f);
    assert!(
        matches!(&attach[..], [InvAction::Appearance(Wear::WearItem { item, replace: true, point: 0 })] if *item == id(101)),
        "not worn: attach"
    );
    f.facts.worn.insert(id(101));
    let detach = double_click(&mut f);
    assert!(
        matches!(&detach[..], [InvAction::Appearance(Wear::Remove(item))] if *item == id(101)),
        "worn: detach, got {} actions",
        detach.len()
    );
    // a single click only selects
    f.click(101, false);
    assert!(f.actions.is_empty());
}

#[test]
fn inventory_drag_with_ctrl_copies_an_item_whose_copy_has_no_operations() {
    // an item's copy is in `copies` alone: the drop must still take it
    let (inv, ids) = crate::world::inventory::undo::tests_support::fixture();
    let none = HashSet::new();
    let copy = rules::paste(&inv, &[ids.hat], ids.objects, false, false, &none, &none).expect("copy");
    assert!(copy.operations.is_empty() && !copy.copies.is_empty());
    assert!(drag::changes(&copy));
    assert!(!drag::changes(&Mutation::default()));
}

#[test]
fn copy_to_the_other_pane_is_refused_for_a_no_copy_item() {
    let (inv, ids) = crate::world::inventory::undo::tests_support::fixture();
    let prefs = InventoryPreferences::default();
    let facts = Facts::default();
    // the sword lacks Copy in the fixture; the hat has it
    assert!(!drag::would_drop(
        &inv,
        &[ids.sword],
        ids.clothes,
        drag::DropMode::Copy,
        &prefs,
        &facts
    ));
    assert!(drag::would_drop(
        &inv,
        &[ids.sword],
        ids.clothes,
        drag::DropMode::Move,
        &prefs,
        &facts
    ));
    assert!(drag::would_drop(
        &inv,
        &[ids.hat],
        ids.objects,
        drag::DropMode::Copy,
        &prefs,
        &facts
    ));
}

/// A held drag tells where the pointer is beyond the window's edges.
#[test]
fn beyond_the_viewers_window_the_pointer_is_not_over_the_world() {
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    assert!(drag::in_world(false, Some(egui::pos2(400.0, 300.0)), window));
    assert!(!drag::in_world(false, Some(egui::pos2(900.0, 300.0)), window));
    assert!(!drag::in_world(false, Some(egui::pos2(400.0, -20.0)), window));
    // over a window of the interface, as before
    assert!(!drag::in_world(true, Some(egui::pos2(400.0, 300.0)), window));
}

/// A right-button drag passes the same threshold as a left one, and is kept
/// as a right drag, whose drop in the explorer asks what to do (Windows
/// Explorer, Dolphin).
#[test]
fn inventory_right_drag_starts_past_the_threshold() {
    let mut f = Fixture::new();
    let right = |f: &mut Fixture, pos: egui::Pos2, pressed: bool| {
        f.frame(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: modifiers(false),
                },
            ],
            false,
        );
    };
    let from = f.row(100);
    right(&mut f, from, true);
    f.hover(from + Vec2::new(2.0, 0.0));
    assert!(!egui::DragAndDrop::has_any_payload(&f.ctx), "within the threshold");
    f.hover(from + Vec2::new(50.0, 0.0));
    assert!(egui::DragAndDrop::has_any_payload(&f.ctx), "past the threshold");
    assert!(drag::right_drag(&f.ctx), "held as a right drag");
    let to = f.row(20);
    f.hover(to);
    right(&mut f, to, false);
    f.settle();
    assert!(f.moved().is_empty(), "a right drop never moves on its own");
}

/// `Fixture` with a Favorites folder (30) and two landmarks, one of them
/// no-copy (110, 111), beside the textures of folder 10.
fn with_favorites() -> Fixture {
    let mut f = Fixture::new();
    f.inv.created_folders(vec![aurora_net::inventory::InvFolder {
        id: id(30),
        parent: id(1),
        name: "Favorites".into(),
        type_default: 23,
        ..Default::default()
    }]);
    f.inv.add_items(
        [(110, rules::FULL), (111, rules::TRANSFER)]
            .map(|(n, owner_mask)| aurora_net::inventory::InvItem {
                id: id(n),
                parent: id(10),
                asset_type: 3,
                asset_id: id(n + 1000),
                name: format!("Landmark {n}"),
                owner: id(2),
                owner_mask,
                ..Default::default()
            })
            .to_vec(),
    );
    f.inv.owner = id(2);
    f.settle();
    f
}

#[test]
fn a_landmark_dropped_on_favorites_is_copied_and_stays() {
    let mut f = with_favorites();
    f.start(110);
    let to = f.row(30);
    assert_eq!(f.hover(to), egui::CursorIcon::Copy);
    f.button(to, false, false);
    let [InvAction::Drop(change)] = f.actions.as_slice() else {
        panic!("one drop");
    };
    assert!(change.operations.is_empty(), "nothing moves");
    let copies: Vec<_> = change.copies.iter().map(|c| (c.item, c.parent)).collect();
    assert_eq!(copies, [(id(110), id(30))]);
}

#[test]
fn a_landmark_dropped_on_another_folder_still_moves() {
    let mut f = with_favorites();
    f.start(110);
    let to = f.row(20);
    assert_eq!(f.hover(to), egui::CursorIcon::Move);
    f.button(to, false, false);
    assert_eq!(f.moved(), vec![(id(110), id(20))]);
}

#[test]
fn favorites_refuse_a_no_copy_landmark_and_what_is_no_landmark() {
    for n in [111, 100] {
        let mut f = with_favorites();
        f.start(n);
        let to = f.row(30);
        assert_eq!(f.hover(to), egui::CursorIcon::NotAllowed, "{n}");
        f.button(to, false, false);
        assert!(f.actions.is_empty(), "{n}");
        assert!(!f.state.message.is_empty(), "{n}: the reason is said");
    }
}

/// "Move here" of the right-button drop, and the menus.
#[test]
fn a_move_asked_for_still_moves_into_favorites() {
    let mut f = with_favorites();
    let mode = drag::DropMode::Move;
    drag::drop_cargo(&f.inv, &[id(111)], id(30), mode, &mut f.state, &f.prefs, &f.facts, &mut f.actions);
    assert_eq!(f.moved(), vec![(id(111), id(30))]);
}
