//! Inventory items as buttons (`toolbar::items`), through the bars as they
//! are drawn: the click, the drop of an inventory drag, the shortcut.

use super::*;
use crate::ui::toolbar::items;

fn item() -> uuid::Uuid {
    uuid::Uuid::from_u128(0x17e4)
}

fn item_button() -> ToolButton {
    ToolButton {
        command: items::command(item()),
        icon: "Inv_Landmark".into(),
        tooltip: "Home".into(),
    }
}

/// What the app says of the item's button: its item there or not, RLVa
/// refusing its teleport or not.
fn publish(bench: &Bench, usable: bool, locked: bool) {
    items::publish(
        &bench.ctx,
        std::collections::BTreeMap::from([(
            items::command(item()),
            items::Live {
                usable,
                locked,
                loading: false,
            },
        )]),
    );
}

fn click(bench: &mut Bench, pos: egui::Pos2) {
    bench.pointer(pos, true, false);
    bench.pointer(pos, false, false);
}

#[test]
fn a_click_on_an_items_button_asks_for_its_item_when_it_is_there_and_allowed() {
    for islands in [false, true] {
        let mut bench = Bench {
            islands,
            ..Default::default()
        };
        let key = items::command(item());
        bench.settings.buttons = Some(vec![button("inventory"), item_button()]);
        bench.settings.sanitize();
        assert_eq!(bench.settings.item_names.get(&key).map(String::as_str), Some("Home"));
        bench.frame(vec![]);
        bench.frame(vec![]);
        let pos = bench.pos(&key);
        // its item is not in the inventory logged in: the button does nothing
        click(&mut bench, pos);
        assert!(matches!(bench.action, bars::BarAction::None), "islands {islands}");
        publish(&bench, true, false);
        click(&mut bench, pos);
        assert!(
            matches!(bench.action, bars::BarAction::InventoryItem(id) if id == item()),
            "islands {islands}"
        );
        // RLVa refuses the landmark's teleport
        publish(&bench, true, true);
        click(&mut bench, pos);
        assert!(matches!(bench.action, bars::BarAction::None), "islands {islands}");
        assert_eq!(bench.saves, 0, "a click edits nothing");
    }
}

#[test]
fn an_item_dragged_from_the_inventory_lands_on_a_bar_as_a_button() {
    for islands in [false, true] {
        let mut bench = Bench {
            islands,
            ..Default::default()
        };
        let key = items::command(item());
        bench.settings.buttons = Some(vec![button("inventory"), button("people")]);
        bench.frame(vec![]);
        bench.frame(vec![]);
        let carry = |bench: &mut Bench| {
            bench
                .state
                .carry_item(&bench.ctx, Some((item(), item_button())), bench.settings.locked);
        };
        // taken before the pointer is over anything of the viewer
        crate::ui::inventory::drag::demo_carry(&bench.ctx, vec![item()]);
        carry(&mut bench);
        assert!(!ToolbarUi::dragging(&bench.ctx), "islands {islands}");
        assert!(!items::claims(&bench.ctx));
        let target = bench.pos("people") + Vec2::new(12.0, 0.0);
        for _ in 0..4 {
            bench.frame(vec![egui::Event::PointerMoved(target)]);
            carry(&mut bench);
        }
        assert!(ToolbarUi::dragging(&bench.ctx), "islands {islands}");
        assert!(items::claims(&bench.ctx), "the bar takes it: the world behind does not");
        assert_eq!(bench.saves, 0, "nothing lands before the button is let go");
        bench.pointer(target, false, false);
        assert_eq!(bench.saves, 1, "islands {islands}");
        let placed = items::placed(&bench.settings, &key).expect("the item's button");
        assert_eq!(placed, &item_button());
        assert_eq!(bench.settings.item_names.get(&key).map(String::as_str), Some("Home"));
        assert!(
            egui::DragAndDrop::payload::<crate::ui::inventory::InvDrag>(&bench.ctx).is_none(),
            "the drop is taken: nothing behind the bar gets the item"
        );
    }
}

#[test]
fn locked_bars_leave_an_inventory_drag_alone() {
    let mut bench = Bench::default();
    bench.settings.buttons = Some(vec![button("inventory"), button("people")]);
    bench.settings.locked = true;
    bench.frame(vec![]);
    bench.frame(vec![]);
    crate::ui::inventory::drag::demo_carry(&bench.ctx, vec![item()]);
    let target = bench.pos("people") + Vec2::new(12.0, 0.0);
    for _ in 0..4 {
        bench
            .state
            .carry_item(&bench.ctx, Some((item(), item_button())), bench.settings.locked);
        bench.frame(vec![egui::Event::PointerMoved(target)]);
    }
    assert!(!ToolbarUi::dragging(&bench.ctx) && !items::claims(&bench.ctx));
    bench.pointer(target, false, false);
    assert_eq!(bench.saves, 0);
    assert!(items::placed(&bench.settings, &items::command(item())).is_none());
}

#[test]
fn an_items_shortcut_clicks_its_button_or_is_handed_to_the_app() {
    let mut bench = Bench::default();
    let layout = layout();
    let key = items::command(item());
    bench.settings.buttons = Some(vec![button("inventory"), item_button()]);
    bench.settings.sanitize();
    let binding = crate::keybinds::Binding {
        input: crate::keybinds::Input::Key("KeyK".into()),
        ctrl: true,
        shift: false,
        alt: true,
    };
    bench.settings.shortcuts.insert(key.clone(), binding.clone());
    publish(&bench, true, false);
    bench.frame(vec![]);
    bench.frame(vec![]);
    assert_eq!(shortcuts::target(&bench.settings, &layout, &binding), Some(key.clone()));
    assert_eq!(shortcuts::name(&bench.settings, &layout, &key), "Home");
    // drawn, its button takes it as a click
    shortcuts::press(&bench.ctx, key.clone());
    bench.frame(vec![]);
    assert!(matches!(bench.action, bars::BarAction::InventoryItem(id) if id == item()));
    assert_eq!(shortcuts::fallback(&bench.ctx, &mut bench.settings), shortcuts::Fallback::None);
    // in a closed drawer, the frame hands it to the app
    let drawer = drawers::create(&mut bench.settings, Bar::Bottom, &layout);
    let mut bottom = bench.settings.buttons(&layout).to_vec();
    bottom.retain(|button| button.command != key);
    bench.settings.buttons = Some(bottom);
    bench.settings.drawers.get_mut(&drawer).expect("drawer").buttons = vec![item_button()];
    bench.settings.sanitize();
    assert!(bench.settings.shortcuts.contains_key(&key), "the button moved: its shortcut stays");
    for _ in 0..3 {
        bench.frame(vec![]);
    }
    shortcuts::press(&bench.ctx, key.clone());
    bench.frame(vec![]);
    assert!(matches!(bench.action, bars::BarAction::None));
    assert_eq!(
        shortcuts::fallback(&bench.ctx, &mut bench.settings),
        shortcuts::Fallback::Item(item())
    );
}
