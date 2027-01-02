//! Real Open-window pointer/keyboard regressions for issue #1410.
use super::*;
use crate::build::BuildTool;
use crate::build::task_inventory::Rule;
use crate::interaction::{Contents, Target};
use aurora_net::build::perm;
use aurora_net::inventory::InvItem;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use uuid::Uuid;

struct Window {
    ctx: egui::Context,
    icons: super::super::icons::Icons,
    state: Interactions,
    world: World,
    build: BuildTool,
    actions: Vec<ContentsAction>,
    object: Uuid,
    ids: Vec<Uuid>,
    frame: u32,
}

impl Window {
    fn new() -> Self {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let icons = super::super::icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let idx = world.objects.iter().find(|(_, o)| o.key.local_id == 118).unwrap().0;
        let agent = world.agent_id;
        let o = world.objects.get_mut(idx).unwrap();
        o.owner_id = agent;
        o.update_flags = crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_YOU_OWNER;
        let object = o.full_id;
        let key = o.key;
        let ids: Vec<_> = (0..4).map(|n| Uuid::from_u128(99000 + n)).collect();
        let items = ids
            .iter()
            .enumerate()
            .map(|(n, id)| InvItem {
                id: *id,
                parent: object,
                owner: agent,
                name: format!("Entry {n:03}"),
                asset_type: 7,
                inv_type: 7,
                owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
                ..Default::default()
            })
            .collect();
        let mut state = Interactions::default();
        state.contents = Some(Contents {
            target: Target {
                action: Action::Open,
                clicked: key,
                clicked_id: object,
                key,
                object,
                root: object,
                menu: false,
            },
            result: Some(Ok(items)),
            opened: std::time::Instant::now(),
        });
        let mut window = Self {
            ctx,
            icons,
            state,
            world,
            build: BuildTool::default(),
            actions: Vec::new(),
            object,
            ids,
            frame: 0,
        };
        for _ in 0..5 {
            window.show(Vec::new());
        }
        window
    }

    fn show(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
        self.frame += 1;
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 800.0))),
                time: Some(self.frame as f64 * 0.1),
                focused: true,
                events,
                ..Default::default()
            },
            |_| {
                self.actions.extend(contents_shortcuts(&ctx, &self.state, &self.world, &self.build));
                self.actions.extend(show_contents(
                    &ctx,
                    &crate::theme::Theme::default().palette(),
                    &self.icons,
                    &mut self.state,
                    &self.world,
                    &self.build,
                ));
            },
        );
        let mut texts = Vec::new();
        fn visit(shape: &egui::epaint::Shape, texts: &mut Vec<(String, Rect)>) {
            match shape {
                egui::epaint::Shape::Text(t) => texts.push((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size()))),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| visit(s, texts)),
                _ => {}
            }
        }
        for shape in &output.shapes {
            visit(&shape.shape, &mut texts);
        }
        output.textures_delta.clear();
        texts
    }

    fn position(&mut self, text: &str) -> Pos2 {
        let texts = self.show(Vec::new());
        let mut matches: Vec<_> = texts.iter().filter(|(s, _)| s.starts_with(text)).collect();
        if egui::Popup::is_any_open(&self.ctx) {
            matches.reverse();
        }
        matches.first().unwrap_or_else(|| panic!("missing {text}")).1.center()
    }

    fn click(&mut self, text: &str, modifiers: Modifiers, button: PointerButton) {
        let pos = self.position(text);
        self.show(vec![Event::PointerMoved(pos), Event::ModifiersChanged(modifiers)]);
        for pressed in [true, false] {
            self.show(vec![Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            }]);
        }
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        self.show(vec![
            Event::ModifiersChanged(modifiers),
            Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat,
                modifiers,
            },
        ]);
        assert!(
            !self.ctx.input(|i| i
                .events
                .iter()
                .any(|e| matches!(e, Event::Key { key: k, pressed: true, .. } if *k == key))),
            "the contents list must consume its keys before object shortcuts"
        );
    }

    fn drag(&mut self, text: &str) {
        let pos = self.position(text);
        self.show(vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        self.show(vec![Event::PointerMoved(pos + egui::vec2(20.0, 0.0))]);
    }

    fn selection(&self) -> std::collections::HashSet<Uuid> {
        self.ctx.data(|d| {
            d.get_temp::<super::super::inventory::task_selection::Selection>(contents_list::state_id())
                .unwrap()
                .items
        })
    }
}

#[test]
fn open_contents_ctrl_shift_and_right_click_keep_the_batch_in_list_order() {
    let mut w = Window::new();
    w.click("Entry 000", Modifiers::NONE, PointerButton::Primary);
    w.click("Entry 002", Modifiers::CTRL, PointerButton::Primary);
    assert_eq!(w.selection(), std::collections::HashSet::from([w.ids[0], w.ids[2]]));
    w.click("Entry 000", Modifiers::NONE, PointerButton::Secondary);
    w.show(Vec::new());
    assert_eq!(w.selection().len(), 2);
    w.click(
        aurora_i18n::tr!("build-ui-contents-copy-to-inventory"),
        Modifiers::NONE,
        PointerButton::Primary,
    );
    assert!(
        matches!(&w.actions[..], [ContentsAction::Take(object, items)] if *object == w.object && items.iter().map(|i| i.item_id).collect::<Vec<_>>() == [w.ids[0], w.ids[2]])
    );
    w.actions.clear();
    w.click("Entry 001", Modifiers::NONE, PointerButton::Primary);
    w.click("Entry 003", Modifiers::SHIFT, PointerButton::Primary);
    assert_eq!(w.selection(), std::collections::HashSet::from([w.ids[1], w.ids[2], w.ids[3]]));
    w.drag("Entry 002");
    let drag = egui::DragAndDrop::payload::<super::super::inventory::task_drop::TaskDrag>(&w.ctx).unwrap();
    assert_eq!(
        drag.requests.iter().map(|r| r.item.item_id).collect::<Vec<_>>(),
        [w.ids[1], w.ids[2], w.ids[3]]
    );
}

#[test]
fn selected_contents_copy_uses_the_open_buttons_name_and_permissions_without_unselected_items() {
    use crate::build::task_inventory;
    use aurora_net::build::ObjectProps;

    for worn in [false, true] {
        let mut w = Window::new();
        let idx = w.world.objects.index_of_uuid(&w.object).unwrap();
        if worn {
            let object = w.world.objects.get_mut(idx).unwrap();
            object.parent_id = 1;
            object.state = 0x10;
        }
        let props = ObjectProps {
            name: "Packed outfit".into(),
            ..Default::default()
        };
        let c = w.state.contents.as_mut().unwrap();
        let listing = c.result.as_mut().unwrap().as_mut().unwrap();
        listing[0].asset_type = 5;
        listing[0].inv_type = 18;
        listing[2].asset_type = 6;
        listing[2].inv_type = 6;
        let items = [0, 2]
            .into_iter()
            .map(|i| task_inventory::from_inventory(w.object, &listing[i]))
            .collect::<Vec<_>>();
        let full = copy_request(c, Some(&props), &w.world).unwrap();
        let selected = task_copy_request(w.object, items.clone(), Some(&props), &w.world, Rule::Item).unwrap();
        assert_eq!(selected.name, full.name);
        assert_eq!(selected.object, full.object);
        assert_eq!(selected.items, items);
        assert_eq!(selected.items.len(), 2);
        assert!(selected.wear.is_none());
        assert_eq!(selected.transfer, full.transfer);

        let mut no_copy = items;
        no_copy[1].owner_mask &= !perm::COPY;
        // A selection follows the item rule: LLTaskInvFVBridge::startDrag refuses a no-copy item
        // of any attachment, owned or not. The whole-contents rule is the Open button's.
        let selected = task_copy_request(w.object, no_copy.clone(), Some(&props), &w.world, Rule::Item);
        if worn {
            assert!(selected.is_err(), "a selection cannot take a no-copy item out of a worn object");
            let whole = task_copy_request(w.object, no_copy.clone(), Some(&props), &w.world, Rule::Contents).unwrap();
            assert_eq!(
                whole.transfer.moved,
                [w.ids[2]],
                "the whole-contents rule moves it from our own worn object"
            );
            assert_eq!(whole.rule, Rule::Contents);
            let idx = w.world.objects.index_of_uuid(&w.object).unwrap();
            let object = w.world.objects.get_mut(idx).unwrap();
            object.owner_id = Uuid::nil();
            object.update_flags &= !crate::ui::context::flags::OBJECT_YOU_OWNER;
            for rule in [Rule::Item, Rule::Contents] {
                let foreign = task_copy_request(w.object, no_copy.clone(), Some(&props), &w.world, rule);
                assert!(
                    foreign.is_err(),
                    "someone else's worn attachment refuses a no-copy item under either rule"
                );
            }
        } else {
            let selected = selected.unwrap();
            assert_eq!(selected.transfer.moved, [w.ids[2]], "one shared move warning");
            assert_eq!(selected.rule, Rule::Item);
        }
    }
}

#[test]
fn open_contents_select_all_delete_is_scoped_and_readonly_and_repeats_are_safe() {
    for editable in [false, true] {
        let mut w = Window::new();
        if !editable {
            let idx = w.world.objects.index_of_uuid(&w.object).unwrap();
            w.world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
        }
        w.click("Entry 000", Modifiers::NONE, PointerButton::Primary);
        w.key(Key::A, Modifiers::CTRL, false);
        assert_eq!(w.selection().len(), 4);
        // A stale row cannot be deleted after the simulator removes it.
        w.state
            .contents
            .as_mut()
            .unwrap()
            .result
            .as_mut()
            .unwrap()
            .as_mut()
            .unwrap()
            .remove(1);
        w.key(Key::Delete, Modifiers::NONE, false);
        if editable {
            assert!(
                matches!(&w.actions[..], [ContentsAction::Remove(object, ids)] if *object == w.object && ids == &vec![w.ids[0], w.ids[2], w.ids[3]])
            );
            // the DeleteItems question comes next: the selection stays until
            // it is confirmed, so a Cancel keeps it (Firestorm's
            // onItemsRemovalConfirmation does nothing on Cancel)
            w.show(Vec::new());
            assert_eq!(w.selection(), std::collections::HashSet::from([w.ids[0], w.ids[2], w.ids[3]]));
            contents_list::deselect(&w.ctx, Uuid::from_u128(0xdead));
            assert_eq!(w.selection().len(), 3, "another object's confirmation leaves it");
            contents_list::deselect(&w.ctx, w.object);
            assert!(w.selection().is_empty(), "confirmed: the selection empties");
        } else {
            assert!(w.actions.is_empty());
        }
        w.actions.clear();
        w.key(Key::Delete, Modifiers::NONE, true);
        assert!(w.actions.is_empty());
    }
}

#[test]
fn open_contents_drag_is_all_or_nothing_for_no_copy_worn_items_and_whole_copy_ignores_selection() {
    for worn in [false, true] {
        let mut w = Window::new();
        w.state.contents.as_mut().unwrap().result.as_mut().unwrap().as_mut().unwrap()[2].owner_mask &= !perm::COPY;
        if worn {
            let idx = w.world.objects.index_of_uuid(&w.object).unwrap();
            let o = w.world.objects.get_mut(idx).unwrap();
            o.parent_id = 1;
            o.state = 0x10;
        }
        w.click("Entry 000", Modifiers::NONE, PointerButton::Primary);
        w.click("Entry 002", Modifiers::CTRL, PointerButton::Primary);
        // The Open button copies the whole contents: our own worn object moves its no-copy item.
        let request = copy_request(w.state.contents.as_ref().unwrap(), None, &w.world).unwrap();
        assert_eq!(request.items.len(), 4, "Copy to inventory still unpacks the whole box");
        assert_eq!(request.rule, Rule::Contents);
        assert_eq!(request.transfer.moved.len(), 1);
        // A dragged selection follows the item rule.
        w.drag("Entry 000");
        let drag = egui::DragAndDrop::payload::<super::super::inventory::task_drop::TaskDrag>(&w.ctx);
        if worn {
            assert!(drag.is_none(), "one refused no-copy item refuses the batch");
        } else {
            let drag = drag.unwrap();
            assert_eq!(drag.requests.len(), 2);
            assert!(drag.requests.iter().all(|request| request.rule == Rule::Item));
            assert!(matches!(drag.kind, crate::build::task_inventory::TransferKind::Move { .. }));
        }
    }
}

#[test]
fn open_contents_accepts_a_multi_item_drop_into_an_empty_object_and_refuses_a_bad_batch() {
    for rejected in [false, true] {
        let mut w = Window::new();
        w.state.contents.as_mut().unwrap().result = Some(Ok(Vec::new()));
        let items: Vec<_> = (0..2)
            .map(|n| InvItem {
                id: Uuid::from_u128(99500 + n),
                parent: w.world.inventory.root,
                owner: w.world.agent_id,
                asset_type: if rejected && n == 1 { 24 } else { 7 },
                inv_type: 7,
                owner_mask: perm::COPY | perm::MODIFY | perm::TRANSFER,
                ..Default::default()
            })
            .collect();
        let ids = items.iter().map(|i| i.id).collect::<Vec<_>>();
        w.world.inventory.add_items(items);
        let pos = w.position(aurora_i18n::tr!("ui-object-actions-this-object-is-empty"));
        super::super::inventory::drag::demo_carry(&w.ctx, ids.clone());
        w.show(vec![Event::PointerMoved(pos)]);
        w.show(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        if rejected {
            assert!(w.actions.is_empty());
        } else {
            assert!(matches!(&w.actions[..], [ContentsAction::Drop(object, dropped, false)] if *object == w.object && dropped == &ids));
        }
    }
}

/// The Open window's Delete, asked then confirmed, follows the object's
/// modify right alone, as Build › Contents does since #3701 (#5702's
/// `contents_removable`): Firestorm's LLTaskInvFVBridge::isItemRemovable and
/// removeItem ask `permModify()` (llpanelobjectinventory.cpp), never who owns
/// the object nor the item's own rights, so the item deleted here goes
/// with full, no copy, no transfer, no modify or no rights alike.
/// A friend's object they let us modify (someone else owns it and its items)
/// gives up the item through `contents_delete::delete_open_now`, the path of
/// `App::remove_open_contents`; an object without modify, someone else's we
/// may not modify, and one worn by another avatar (`worn_by_other`, even
/// with the modify flag) offer no Delete, and a confirmation that comes
/// anyway is refused with nothing sent. A confirmation for a window that
/// lists another object, or is still loading, sends nothing either. RLVa's
/// locked attachment:
/// `world::rlva::tests::rlva_locked_attachment_refuses_a_confirmed_contents_delete`.
#[test]
fn open_contents_confirmed_delete_follows_the_object_modify_right() {
    use crate::build::ui::contents_delete::{CantModify, delete_open_now};
    use crate::ui::context::flags::{OBJECT_GROUP_OWNED, OBJECT_MODIFY, OBJECT_YOU_OWNER};
    use aurora_net::NetCommand;
    use aurora_net::build::BuildCmd;
    let friend = Uuid::from_u128(4242);
    let group = Uuid::from_u128(0x6409);
    let masks = [
        ("full", perm::COPY | perm::MODIFY | perm::TRANSFER),
        ("no copy", perm::MODIFY | perm::TRANSFER),
        ("no transfer", perm::COPY | perm::MODIFY),
        ("no modify", perm::COPY | perm::TRANSFER),
        ("none", 0),
    ];
    let cases = [
        ("our own", true),
        ("group-owned, modifiable", true),
        ("someone else's, modifiable", true),
        ("no modify", false),
        ("someone else's, not modifiable", false),
        ("worn by someone else, modify flag", false),
    ];
    for ((case, removable), (item_rights, mask)) in cases.into_iter().flat_map(|case| masks.map(|mask| (case, mask))) {
        let case = format!("{case}, item {item_rights}");
        let case = case.as_str();
        let mut w = Window::new();
        let idx = w.world.objects.index_of_uuid(&w.object).unwrap();
        let theirs = |w: &mut Window, owner: Uuid| {
            for item in w.state.contents.as_mut().unwrap().result.as_mut().unwrap().as_mut().unwrap() {
                item.owner = owner;
            }
            w.world.objects.get_mut(idx).unwrap().owner_id = owner;
        };
        match case.split(", item").next().unwrap() {
            "our own" => {}
            "group-owned, modifiable" => {
                theirs(&mut w, group);
                for item in w.state.contents.as_mut().unwrap().result.as_mut().unwrap().as_mut().unwrap() {
                    (item.group_id, item.group_owned) = (group, true);
                }
                w.world.objects.get_mut(idx).unwrap().update_flags = OBJECT_MODIFY | OBJECT_GROUP_OWNED;
            }
            "someone else's, modifiable" => {
                theirs(&mut w, friend);
                w.world.objects.get_mut(idx).unwrap().update_flags = OBJECT_MODIFY;
                assert!(!w.build.contents_editable(&w.world, idx), "New Script stays theirs");
            }
            "no modify" => w.world.objects.get_mut(idx).unwrap().update_flags = OBJECT_YOU_OWNER,
            "someone else's, not modifiable" => {
                theirs(&mut w, friend);
                w.world.objects.get_mut(idx).unwrap().update_flags = 0;
            }
            _ => {
                // on the avatar who wears the demo's hat
                let hat = w.world.objects.iter().find(|(_, o)| o.key.local_id == 9100).unwrap().1;
                let wearer = w.world.objects.parent_of(hat).and_then(|i| w.world.objects.get(i)).unwrap();
                let (wearer_id, wearer_local) = (wearer.full_id, wearer.key.local_id);
                theirs(&mut w, wearer_id);
                let o = w.world.objects.get_mut(idx).unwrap();
                o.parent_id = wearer_local;
                o.update_flags = OBJECT_MODIFY;
                assert!(crate::build::worn_by_other(&w.world, idx), "worn by the hat's avatar");
            }
        }
        w.state.contents.as_mut().unwrap().result.as_mut().unwrap().as_mut().unwrap()[1].owner_mask = mask;
        assert_eq!(w.build.contents_removable(&w.world, idx), removable, "{case}");
        w.click("Entry 001", Modifiers::NONE, PointerButton::Primary);
        w.key(Key::Delete, Modifiers::NONE, false);
        let target = (w.object, vec![w.ids[1]]);
        if removable {
            assert!(
                matches!(&w.actions[..], [ContentsAction::Remove(object, ids)] if (*object, ids.clone()) == target),
                "{case}: Delete asks"
            );
        } else {
            assert!(w.actions.is_empty(), "{case}: no Delete");
        }
        let done = delete_open_now(&mut w.build, &w.world, w.state.contents.as_mut(), w.object, &target.1);
        let sent: Vec<Uuid> = w
            .build
            .out
            .iter()
            .filter_map(|cmd| match cmd {
                NetCommand::Build(BuildCmd::RemoveTaskInventory { item_id, .. }) => Some(*item_id),
                _ => None,
            })
            .collect();
        let listed: Vec<Uuid> = w
            .state
            .contents
            .as_ref()
            .unwrap()
            .result
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .iter()
            .map(|item| item.id)
            .collect();
        if removable {
            assert_eq!(done, Ok(true), "{case}");
            assert_eq!(sent, [w.ids[1]], "{case}");
            assert_eq!(listed, [w.ids[0], w.ids[2], w.ids[3]], "{case}: the window drops it");
        } else {
            assert_eq!(done, Err(CantModify), "{case}: Firestorm's CantModifyContentInNoModTask");
            assert!(sent.is_empty(), "{case}");
            assert_eq!(listed, w.ids, "{case}");
        }
    }
    // a confirmation for a window on another object, or one still loading,
    // removes nothing (`App::remove_open_contents` then leaves the selection)
    for loading in [false, true] {
        let mut w = Window::new();
        let listing = w.state.contents.as_mut().unwrap();
        if loading {
            listing.result = None;
        } else {
            listing.target.object = Uuid::from_u128(0xdead);
        }
        let done = delete_open_now(&mut w.build, &w.world, w.state.contents.as_mut(), w.object, &[w.ids[1]]);
        assert_eq!(done, Ok(false), "loading: {loading}");
        assert!(w.build.out.is_empty(), "loading: {loading}");
    }
}
