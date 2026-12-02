use super::*;
use crate::ui::skin::Layout;
use crate::ui::toolbar::Edit;
use crate::ui::toolbar::appearance::Appearance;
use crate::world::inventory::actions::{COPY, FULL, MODIFY, TRANSFER};
use aurora_net::inventory::InvFolder;

const AGENT: u128 = 0xa6e;
const SOMEONE: u128 = 0x50e;
const ROOT: u128 = 0x1;
const TRASH_FOLDER: u128 = 0x2;
const LIBRARY: u128 = 0x3;
const LANDMARK: u128 = 0x10;
const SKY: u128 = 0x11;
const WATER: u128 = 0x12;
const DAY: u128 = 0x13;
const NOTECARD: u128 = 0x14;
const BINNED: u128 = 0x15;
const LINK: u128 = 0x16;
const NO_ASSET: u128 = 0x17;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// The asset of the item `n`.
fn asset(n: u128) -> Uuid {
    id(n + 0x100)
}

/// An item of the agent's, held with full permissions.
fn entry(n: u128, parent: u128, name: &str, asset_type: i32, flags: u32) -> InvItem {
    InvItem {
        id: id(n),
        parent: id(parent),
        name: name.into(),
        asset_type,
        asset_id: asset(n),
        flags,
        owner: id(AGENT),
        base_mask: FULL,
        owner_mask: FULL,
        ..Default::default()
    }
}

/// A landmark, the three kinds of environment, a notecard, a landmark in
/// the Trash, a link to the landmark and a landmark without an asset.
fn inventory() -> Inventory {
    let mut inv = Inventory {
        owner: id(AGENT),
        ..Default::default()
    };
    inv.add_folders(
        vec![
            InvFolder {
                id: id(ROOT),
                type_default: 8,
                ..Default::default()
            },
            InvFolder {
                id: id(TRASH_FOLDER),
                parent: id(ROOT),
                type_default: 14,
                ..Default::default()
            },
        ],
        false,
    );
    inv.add_folders(
        vec![InvFolder {
            id: id(LIBRARY),
            ..Default::default()
        }],
        true,
    );
    inv.add_items(vec![
        entry(LANDMARK, ROOT, "Home", 3, 0),
        entry(SKY, ROOT, "Dusk", 56, 0),
        entry(WATER, ROOT, "Lagoon", 56, 1),
        entry(DAY, ROOT, "Long day", 56, 2),
        entry(NOTECARD, ROOT, "Notes", 7, 0),
        entry(BINNED, TRASH_FOLDER, "Old place", 3, 0),
        InvItem {
            asset_id: id(LANDMARK),
            ..entry(LINK, ROOT, "Home", 24, 0)
        },
        InvItem {
            asset_id: Uuid::nil(),
            ..entry(NO_ASSET, ROOT, "Nowhere", 3, 0)
        },
    ]);
    inv
}

fn landmark_command(n: u128) -> String {
    command(Kind::Landmark(asset(n)))
}

fn placed_button(n: u128, name: &str) -> ToolButton {
    ToolButton {
        command: landmark_command(n),
        icon: "Inv_Landmark".into(),
        tooltip: name.into(),
    }
}

/// The button the entry `n` makes.
fn made(inv: &Inventory, n: u128) -> ToolButton {
    match offer(inv, id(n)) {
        Some(Offer::Button(button)) => button,
        other => panic!("{n:#x} makes no button: {other:?}"),
    }
}

#[test]
fn a_command_names_its_kind_and_its_asset_and_nothing_else_is_one() {
    let kinds = [
        Kind::Landmark(asset(LANDMARK)),
        Kind::Environment(asset(SKY), SettingsKind::Sky),
        Kind::Environment(asset(WATER), SettingsKind::Water),
        Kind::Environment(asset(DAY), SettingsKind::Day),
    ];
    for kind in kinds {
        let key = command(kind);
        assert!(is_item(&key), "{key}");
        assert_eq!(target(&key), Some(kind), "{key}");
    }
    assert_eq!(command(kinds[0]), format!("item:landmark:{}", asset(LANDMARK)));
    let plain = Uuid::from_u128(0xabcd_ef01_2345);
    assert!(target(&format!("item:landmark:{plain}")).is_some());
    for stray in [
        "inventory".to_owned(),
        "item:not-an-id".to_owned(),
        // an item's id alone: no kind, no asset
        format!("item:{plain}"),
        format!("item:gesture:{plain}"),
        format!("item:landmark:{}", Uuid::nil()),
        // one asset has one command: its id written the usual way only
        format!("item:landmark:{}", plain.simple()),
        format!("item:landmark:{}", plain.to_string().to_uppercase()),
    ] {
        assert_eq!(target(&stray), None, "{stray}");
    }
    assert!(!is_item("menu:common-world"));
}

#[test]
fn only_landmarks_and_environments_with_an_asset_have_a_button() {
    let inv = inventory();
    let of = |n: u128| kind(&inv.items[&id(n)]);
    assert_eq!(of(LANDMARK), Some(Kind::Landmark(asset(LANDMARK))));
    assert_eq!(of(SKY), Some(Kind::Environment(asset(SKY), SettingsKind::Sky)));
    assert_eq!(of(WATER), Some(Kind::Environment(asset(WATER), SettingsKind::Water)));
    assert_eq!(of(DAY), Some(Kind::Environment(asset(DAY), SettingsKind::Day)));
    assert_eq!(of(NOTECARD), None);
    assert_eq!(of(NO_ASSET), None);
    // an environment of a kind the viewer does not know
    assert_eq!(kind(&entry(0x30, ROOT, "Odd", 56, 3)), None);
}

#[test]
fn the_button_made_names_the_asset_with_the_inventorys_icon_and_the_items_name() {
    let inv = inventory();
    let landmark = made(&inv, LANDMARK);
    assert_eq!(landmark.command, landmark_command(LANDMARK));
    assert_eq!(landmark.tooltip, "Home");
    let it = &inv.items[&id(LANDMARK)];
    assert_eq!(landmark.icon, crate::ui::inventory::item_icon(it.asset_type, it.inv_type, it.flags));
    // a link stands for its original: one button for both
    assert_eq!(made(&inv, LINK), landmark);
    let sky = made(&inv, SKY);
    assert_eq!(sky.tooltip, "Dusk");
    assert_eq!(target(&sky.command), Some(Kind::Environment(asset(SKY), SettingsKind::Sky)));
    // nothing for a folder, another kind, an item of the Trash or one that
    // is not there: those are not the bars' to answer for
    for none in [ROOT, NOTECARD, BINNED, NO_ASSET, 0x999] {
        assert_eq!(offer(&inv, id(none)), None, "{none:#x}");
    }
}

/// The bars keep the asset's id in settings every account shares and an
/// interface exports: only an asset the agent holds with copy, modify and
/// transfer makes a button (`actions::asset_uuid_shown`'s rule).
#[test]
fn only_an_asset_held_with_full_permissions_makes_a_button() {
    let with = |n: u128, change: &dyn Fn(&mut InvItem)| {
        let mut inv = inventory();
        let mut item = inv.items[&id(n)].clone();
        change(&mut item);
        inv.add_items(vec![item]);
        offer(&inv, id(n))
    };
    for n in [LANDMARK, SKY, WATER, DAY] {
        // the agent's own, full permissions
        assert!(matches!(with(n, &|_| {}), Some(Offer::Button(_))), "{n:#x}");
        for (name, missing) in [("no copy", COPY), ("no modify", MODIFY), ("no transfer", TRANSFER)] {
            assert_eq!(
                with(n, &|item| item.owner_mask = FULL & !missing),
                Some(Offer::Restricted),
                "{n:#x} {name}"
            );
        }
        // someone else's item: what everyone may do with it, not its owner
        let others = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.everyone_mask = COPY;
        };
        assert_eq!(with(n, &others), Some(Offer::Restricted), "{n:#x} someone else's");
        // a group's item, the agent's mask or not
        let group = |item: &mut InvItem| {
            item.group_owned = true;
            item.everyone_mask = COPY | TRANSFER;
        };
        assert_eq!(with(n, &group), Some(Offer::Restricted), "{n:#x} group-owned");
        // a Library item: the Library account's, copied by everyone
        let library = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.parent = id(LIBRARY);
            item.everyone_mask = COPY;
        };
        assert_eq!(with(n, &library), Some(Offer::Restricted), "{n:#x} Library");
        // everyone holds it whole
        let open = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.everyone_mask = FULL;
        };
        assert!(matches!(with(n, &open), Some(Offer::Button(_))), "{n:#x} open to everyone");
    }
    // a link to a restricted original is its original's answer
    let mut inv = inventory();
    let mut landmark = inv.items[&id(LANDMARK)].clone();
    landmark.owner_mask = FULL & !MODIFY;
    inv.add_items(vec![landmark]);
    assert_eq!(offer(&inv, id(LINK)), Some(Offer::Restricted));
    // the item dragged answers for itself: another item holding the same
    // asset whole makes its own button, and frees nothing for this one
    inv.add_items(vec![InvItem {
        asset_id: asset(LANDMARK),
        ..entry(0x40, ROOT, "Home, my copy", 3, 0)
    }]);
    assert_eq!(offer(&inv, id(LANDMARK)), Some(Offer::Restricted));
    assert_eq!(made(&inv, 0x40).command, landmark_command(LANDMARK));
}

#[test]
fn an_edit_records_the_items_name_and_a_button_removed_leaves_nothing() {
    let key = landmark_command(LANDMARK);
    let other = landmark_command(SKY);
    let mut settings = ToolbarSettings {
        composed: true,
        top: vec![placed_button(LANDMARK, "Home")],
        ..Default::default()
    };
    settings
        .drawers
        .entry("drawer:test".into())
        .or_default()
        .buttons
        .push(placed_button(SKY, "Dusk"));
    reconcile(&mut settings);
    assert_eq!(settings.item_names.get(&key).map(String::as_str), Some("Home"));
    assert_eq!(settings.item_names.get(&other).map(String::as_str), Some("Dusk"));
    // a name given by "Edit button…" is not taken for the item's
    settings.top[0].tooltip = "My place".into();
    reconcile(&mut settings);
    assert_eq!(settings.item_names[&key], "Home");
    // removed: its name, its look and its shortcut go with it; another
    // command's stay
    let look = Appearance {
        mode: None,
        icon: Some("star".into()),
    };
    let binding = crate::keybinds::Binding {
        input: crate::keybinds::Input::Key("KeyK".into()),
        ctrl: true,
        shift: false,
        alt: true,
    };
    settings.appearance.insert(key.clone(), look.clone());
    settings.appearance.insert("inventory".into(), look.clone());
    settings.shortcuts.insert(key.clone(), binding.clone());
    settings.shortcuts.insert(other.clone(), binding);
    settings.top.clear();
    reconcile(&mut settings);
    assert!(!settings.item_names.contains_key(&key));
    assert!(!settings.appearance.contains_key(&key));
    assert!(!settings.shortcuts.contains_key(&key));
    assert_eq!(settings.appearance.get("inventory"), Some(&look));
    assert!(settings.item_names.contains_key(&other) && settings.shortcuts.contains_key(&other));
}

/// A command that names no asset is no button: it goes when the settings
/// are read, with what was kept under it.
#[test]
fn a_button_that_names_no_asset_goes_when_the_settings_are_read() {
    let stray = format!("item:{}", id(LANDMARK));
    let odd = format!("item:gesture:{}", asset(LANDMARK));
    let button = |command: &str| ToolButton {
        command: command.into(),
        icon: "Inv_Landmark".into(),
        tooltip: "Home".into(),
    };
    let plain = |command: &str| ToolButton {
        command: command.into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let binding = crate::keybinds::Binding {
        input: crate::keybinds::Input::Key("F5".into()),
        ctrl: false,
        shift: false,
        alt: false,
    };
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![plain("inventory"), button(&stray), placed_button(SKY, "Dusk")]),
        top: vec![button(&odd), plain("people")],
        ..Default::default()
    };
    settings
        .drawers
        .entry("drawer:test".into())
        .or_default()
        .buttons
        .extend([button(&stray), plain("map")]);
    settings.item_names.insert(stray.clone(), "Home".into());
    settings.shortcuts.insert(stray.clone(), binding.clone());
    settings.shortcuts.insert("people".into(), binding);
    reconcile(&mut settings);
    let left = |buttons: &[ToolButton]| buttons.iter().map(|button| button.command.clone()).collect::<Vec<_>>();
    assert_eq!(
        left(settings.buttons.as_deref().unwrap_or_default()),
        ["inventory".to_owned(), landmark_command(SKY)]
    );
    assert_eq!(left(&settings.top), ["people"]);
    assert_eq!(left(&settings.drawers["drawer:test"].buttons), ["map"]);
    assert_eq!(settings.item_names.keys().collect::<Vec<_>>(), [&landmark_command(SKY)]);
    assert_eq!(settings.shortcuts.keys().collect::<Vec<_>>(), ["people"]);
}

#[test]
fn a_button_keeps_the_name_it_is_given_and_returns_to_its_items() {
    let inv = inventory();
    let key = landmark_command(LANDMARK);
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![made(&inv, LANDMARK)]),
        ..Default::default()
    };
    reconcile(&mut settings);
    // named by "Edit button…": the item keeps its name, the button its own
    let layout = Layout::default();
    let mut bars = ToolbarUi {
        pending: Some(Edit::ButtonName(key.clone(), "My place".into())),
        ..Default::default()
    };
    assert!(bars.commit(&layout, &mut settings));
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "My place");
    assert_eq!(inv.items[&id(LANDMARK)].name, "Home");
    assert_eq!(settings.item_names[&key], "Home");
    // the item dropped again moves its button as it is
    assert_eq!(
        placed(&settings, &made(&inv, LANDMARK).command).expect("placed").tooltip,
        "My place"
    );
    // its name emptied, the button shows its item's again
    bars.pending = Some(Edit::ButtonName(key.clone(), String::new()));
    assert!(bars.commit(&layout, &mut settings));
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "Home");
}

#[test]
fn rlva_locks_the_buttons_of_what_it_refuses() {
    let ctx = egui::Context::default();
    let landmark = landmark_command(LANDMARK);
    let sky = command(Kind::Environment(asset(SKY), SettingsKind::Sky));
    // nothing published yet: nothing locked
    assert!(!locked(&ctx, &landmark) && !locked(&ctx, &sky) && !locked(&ctx, "inventory"));
    publish(
        &ctx,
        Locks {
            landmarks: true,
            environments: false,
        },
    );
    assert!(locked(&ctx, &landmark) && !locked(&ctx, &sky));
    publish(
        &ctx,
        Locks {
            landmarks: false,
            environments: true,
        },
    );
    assert!(!locked(&ctx, &landmark) && locked(&ctx, &sky));
    assert!(!locked(&ctx, "inventory") && !locked(&ctx, "item:not-an-id"));
}

/// Where the test's bar button stands.
const BAR_BUTTON: egui::Rect = egui::Rect::from_min_max(egui::pos2(600.0, 500.0), egui::pos2(628.0, 528.0));

/// One frame with the pointer at `at`, over a window standing at the top
/// left of the screen and the "inventory" button of a bar at `BAR_BUTTON`.
fn frame(ctx: &egui::Context, at: Option<egui::Pos2>, release: bool) {
    let mut events = Vec::new();
    if let Some(pos) = at {
        events.push(egui::Event::PointerMoved(pos));
        if release {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
        }
    }
    let _ = crate::ui::login::test_output(ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events,
            ..Default::default()
        },
        |ui| {
            egui::Area::new(Id::unique("items_test_inventory"))
                .fixed_pos(egui::pos2(20.0, 20.0))
                .show(ui.ctx(), |ui| {
                    ui.allocate_response(egui::vec2(200.0, 200.0), egui::Sense::click_and_drag());
                });
            egui::Area::new(Id::unique("items_test_bar"))
                .fixed_pos(BAR_BUTTON.min)
                .show(ui.ctx(), |ui| {
                    ui.interact(BAR_BUTTON, crate::ui::bars::tool_button_id("inventory"), egui::Sense::click());
                });
        },
    ));
}

#[test]
fn the_bars_take_the_item_dragged_once_it_left_its_window() {
    let ctx = egui::Context::default();
    let inv = inventory();
    let button = made(&inv, LANDMARK);
    let inside = egui::pos2(100.0, 100.0);
    let outside = egui::pos2(500.0, 400.0);
    let mut bars = ToolbarUi::default();
    frame(&ctx, Some(inside), false);
    frame(&ctx, Some(inside), false);
    // nothing dragged
    bars.carry_item(&ctx, None, false);
    assert!(cargo(&ctx).is_none() && !ToolbarUi::dragging(&ctx));
    // taken in the inventory's window: a drag inside it is the inventory's
    crate::ui::inventory::drag::demo_carry(&ctx, vec![id(LANDMARK)]);
    bars.carry_item(&ctx, Some((id(LANDMARK), button.clone())), false);
    assert!(cargo(&ctx).is_none());
    // out of it, the bars take it as a button of their catalogue
    frame(&ctx, Some(outside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), button.clone())), false);
    let carried = cargo(&ctx).expect("the bars' cargo");
    assert_eq!(carried.button, button);
    assert!(carried.from.is_none() && carried.members.is_empty());
    assert!(ToolbarUi::dragging(&ctx));
    assert!(
        !egui::DragAndDrop::has_payload_of_type::<Drag>(&ctx),
        "the inventory's drag stays the inventory's"
    );
    // back over its window, the inventory's again
    frame(&ctx, Some(inside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), button.clone())), false);
    assert!(cargo(&ctx).is_none());
    // locked bars take nothing
    frame(&ctx, Some(outside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), button.clone())), true);
    assert!(cargo(&ctx).is_none());
    bars.carry_item(&ctx, Some((id(LANDMARK), button.clone())), false);
    assert!(cargo(&ctx).is_some());
    // another place took the drop earlier in the frame: nothing left for
    // the bars, whatever they were given
    egui::DragAndDrop::clear_payload(&ctx);
    assert!(cargo(&ctx).is_none());
    // the next drag starts from where it is taken
    bars.carry_item(&ctx, None, false);
    crate::ui::inventory::drag::demo_carry(&ctx, vec![id(SKY)]);
    let sky = made(&inv, SKY);
    bars.carry_item(&ctx, Some((id(SKY), sky.clone())), false);
    assert!(cargo(&ctx).is_none(), "taken outside the window: that place is its source");
    frame(&ctx, Some(inside), false);
    bars.carry_item(&ctx, Some((id(SKY), sky)), false);
    assert!(cargo(&ctx).is_some());
}

/// An item the bars refuse says so over their buttons only, out of the
/// window it came from, and once let go there.
#[test]
fn a_refused_item_says_so_over_the_bars_and_when_let_go_there() {
    let ctx = egui::Context::default();
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![ToolButton {
            command: "inventory".into(),
            icon: String::new(),
            tooltip: String::new(),
        }]),
        ..Default::default()
    };
    let inside = egui::pos2(100.0, 100.0);
    let away = egui::pos2(400.0, 300.0);
    let on_bar = BAR_BUTTON.center();
    let beside = BAR_BUTTON.right_center() + egui::vec2(NEAR - 2.0, 0.0);
    let mut bars = ToolbarUi::default();
    frame(&ctx, Some(inside), false);
    frame(&ctx, Some(inside), false);
    crate::ui::inventory::drag::demo_carry(&ctx, vec![id(LANDMARK)]);
    // in its window, then over the world: none of the bars' business
    bars.refuse_item(&ctx, id(LANDMARK), &settings);
    assert!(!claims(&ctx));
    frame(&ctx, Some(away), false);
    bars.refuse_item(&ctx, id(LANDMARK), &settings);
    assert!(!claims(&ctx));
    // let go over the world: the world's, nothing said
    frame(&ctx, Some(away), true);
    bars.refuse_item(&ctx, id(LANDMARK), &settings);
    assert!(!claims(&ctx) && !bars.take_item_refused());
    // on a button of the bars, and right beside it: the world leaves it
    for pos in [on_bar, beside] {
        frame(&ctx, Some(away), false);
        frame(&ctx, Some(away), false);
        assert!(!claims(&ctx), "{pos:?}");
        frame(&ctx, Some(pos), false);
        bars.refuse_item(&ctx, id(LANDMARK), &settings);
        assert!(claims(&ctx), "{pos:?}");
        assert!(!bars.take_item_refused(), "held, not let go");
    }
    // locked bars take no button at all: they have nothing to refuse
    settings.locked = true;
    frame(&ctx, Some(away), false);
    frame(&ctx, Some(away), false);
    frame(&ctx, Some(on_bar), true);
    bars.refuse_item(&ctx, id(LANDMARK), &settings);
    assert!(!claims(&ctx) && !bars.take_item_refused());
    // let go on the bar: said once
    settings.locked = false;
    frame(&ctx, Some(on_bar), true);
    bars.refuse_item(&ctx, id(LANDMARK), &settings);
    assert!(claims(&ctx));
    assert!(bars.take_item_refused());
    assert!(!bars.take_item_refused(), "once");
}

#[test]
fn a_claim_holds_for_the_frame_and_the_next_one_only() {
    let ctx = egui::Context::default();
    frame(&ctx, None, false);
    assert!(!claims(&ctx));
    claim(&ctx);
    assert!(claims(&ctx), "what is read after the bars, in the frame");
    frame(&ctx, None, false);
    assert!(claims(&ctx), "what is read before the bars, the frame after");
    frame(&ctx, None, false);
    assert!(!claims(&ctx), "not renewed: forgotten");
}
