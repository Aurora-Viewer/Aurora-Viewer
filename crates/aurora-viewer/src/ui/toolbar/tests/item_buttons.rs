//! Inventory items as buttons (`toolbar::items`), through the bars as they
//! are drawn: the click, the drop of an inventory drag, the shortcut.

use super::*;
use crate::ui::toolbar::items;

/// The inventory entry dragged.
fn item() -> uuid::Uuid {
    uuid::Uuid::from_u128(0x17e4)
}

/// What its button does: a teleport to its landmark.
fn kind() -> items::Kind {
    items::Kind::Landmark(uuid::Uuid::from_u128(0xa55e7))
}

fn item_button() -> ToolButton {
    ToolButton {
        command: items::command(kind()),
        icon: "Inv_Landmark".into(),
        tooltip: "Home".into(),
    }
}

/// What the app says of the items' buttons: RLVa refusing the teleports to
/// a landmark or not.
fn publish(bench: &Bench, locked: bool) {
    items::publish(
        &bench.ctx,
        items::Locks {
            landmarks: locked,
            environments: false,
        },
    );
}

fn click(bench: &mut Bench, pos: egui::Pos2) {
    bench.pointer(pos, true, false);
    bench.pointer(pos, false, false);
}

#[test]
fn a_click_on_an_items_button_asks_for_what_it_does_unless_rlva_locks_it() {
    for islands in [false, true] {
        let mut bench = Bench {
            islands,
            ..Default::default()
        };
        let key = items::command(kind());
        bench.settings.buttons = Some(vec![button("inventory"), item_button()]);
        bench.settings.sanitize();
        assert_eq!(bench.settings.item_names.get(&key).map(String::as_str), Some("Home"));
        bench.frame(vec![]);
        bench.frame(vec![]);
        let pos = bench.pos(&key);
        // it stands on its own: no inventory is asked
        click(&mut bench, pos);
        assert!(
            matches!(&bench.action, bars::BarAction::InventoryItem(command) if *command == key),
            "islands {islands}"
        );
        // RLVa refuses the landmark's teleport
        publish(&bench, true);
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
        let key = items::command(kind());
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

/// The bars are unlocked, and would make a button of the landmark.
#[test]
fn a_landmark_dropped_on_the_favorites_button_is_a_favorite() {
    use crate::world::favorites::incoming::{Incoming, Step};
    for islands in [false, true] {
        let mut bench = Bench {
            islands,
            ..Default::default()
        };
        bench.settings.buttons = Some(vec![button("inventory"), button("favorites")]);
        bench.favorites.incoming = Incoming::Landmarks(vec![Step::Copy(item())]);
        bench.frame(vec![]);
        bench.frame(vec![]);
        let target = bench.pos("favorites");
        crate::ui::inventory::drag::demo_carry(&bench.ctx, vec![item()]);
        for _ in 0..4 {
            bench.state.carry_item(&bench.ctx, Some((item(), item_button())), false);
            bench.frame(vec![egui::Event::PointerMoved(target)]);
        }
        assert!(ToolbarUi::dragging(&bench.ctx), "islands {islands}");
        bench.pointer(target, false, false);
        assert!(
            matches!(&bench.action, bars::BarAction::Favorite(bars::favorites::FavAction::Add(steps, 0)) if *steps == [Step::Copy(item())]),
            "islands {islands}"
        );
        assert_eq!(bench.saves, 0, "islands {islands}: no button is made");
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
    assert!(items::placed(&bench.settings, &items::command(kind())).is_none());
}

#[test]
fn an_items_shortcut_clicks_its_button_or_is_handed_to_the_app() {
    let mut bench = Bench::default();
    let layout = layout();
    let key = items::command(kind());
    bench.settings.buttons = Some(vec![button("inventory"), item_button()]);
    bench.settings.sanitize();
    let binding = crate::keybinds::Binding {
        input: crate::keybinds::Input::Key("KeyK".into()),
        ctrl: true,
        shift: false,
        alt: true,
    };
    bench.settings.shortcuts.insert(key.clone(), binding.clone());
    bench.frame(vec![]);
    bench.frame(vec![]);
    assert_eq!(shortcuts::target(&bench.settings, &layout, &binding), Some(key.clone()));
    assert_eq!(shortcuts::name(&bench.settings, &layout, &key), "Home");
    // drawn, its button takes it as a click
    shortcuts::press(&bench.ctx, key.clone());
    bench.frame(vec![]);
    assert!(matches!(&bench.action, bars::BarAction::InventoryItem(command) if *command == key));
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
    assert_eq!(shortcuts::fallback(&bench.ctx, &mut bench.settings), shortcuts::Fallback::Item(key));
}

/// A button that names a place (`items::place`): clicked while its item is
/// at that place in the account's inventory, dimmed and left alone while it
/// is not.
#[test]
fn a_button_that_names_a_place_is_clicked_only_while_its_item_is_there() {
    use crate::world::inventory::{FetchState, Inventory};
    use aurora_net::inventory::{InvFolder, InvItem};
    let root = uuid::Uuid::from_u128(0x1);
    let mut inv = Inventory {
        owner: uuid::Uuid::from_u128(0xa6e),
        root,
        ..Default::default()
    };
    inv.add_folders(
        vec![InvFolder {
            id: root,
            type_default: 8,
            ..Default::default()
        }],
        false,
    );
    // a landmark the account may not transfer
    let full = crate::world::inventory::actions::FULL;
    inv.add_items(vec![InvItem {
        id: item(),
        parent: root,
        name: "Home".into(),
        asset_type: 3,
        asset_id: kind().asset(),
        owner: inv.owner,
        base_mask: full,
        owner_mask: full & !crate::world::inventory::actions::TRANSFER,
        ..Default::default()
    }]);
    let read = |inv: &mut Inventory| {
        let items = inv.items.values().map(|item| item.id).collect();
        let folder = inv.folders.get_mut(&root).expect("root");
        folder.items = items;
        folder.state = FetchState::Fetched;
    };
    read(&mut inv);
    let items::Offer { button: made, place } = items::offer(&inv, item()).expect("its button");
    let key = made.command.clone();
    assert!(items::target(&key).is_none(), "{key}");
    for islands in [false, true] {
        let mut bench = Bench {
            islands,
            ..Default::default()
        };
        bench.settings.buttons = Some(vec![button("inventory"), made.clone()]);
        bench.settings.item_places.insert(key.clone(), place.clone().expect("its place"));
        bench.settings.sanitize();
        assert!(bench.settings.item_places.contains_key(&key));
        bench.state.seek_items(&bench.ctx, &bench.settings, &inv);
        bench.frame(vec![]);
        bench.frame(vec![]);
        let pos = bench.pos(&key);
        click(&mut bench, pos);
        assert!(
            matches!(&bench.action, bars::BarAction::InventoryItem(command) if *command == key),
            "islands {islands}"
        );
        assert_eq!(
            items::resolve(&bench.settings, &inv, &key),
            Some(items::place::Found::Item(kind())),
            "the account's own item"
        );
        // another account's inventory, without the landmark
        let mut other = Inventory {
            owner: uuid::Uuid::from_u128(0xb0b),
            root,
            ..Default::default()
        };
        other.add_folders(
            vec![InvFolder {
                id: root,
                type_default: 8,
                ..Default::default()
            }],
            false,
        );
        read(&mut other);
        bench.state.seek_items(&bench.ctx, &bench.settings, &other);
        bench.frame(vec![]);
        click(&mut bench, pos);
        assert!(matches!(bench.action, bars::BarAction::None), "islands {islands}: dimmed");
        assert_eq!(items::unavailable(&bench.ctx, &key), Some(items::place::Found::Missing));
        // its shortcut is handed to the app, which says why
        assert_eq!(items::resolve(&bench.settings, &other, &key), Some(items::place::Found::Missing));
    }
}
