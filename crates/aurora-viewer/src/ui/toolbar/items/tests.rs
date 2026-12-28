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
        root: id(ROOT),
        lib_root: id(LIBRARY),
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
    offer(inv, id(n)).unwrap_or_else(|| panic!("{n:#x} makes no button")).button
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

/// The saved interfaces are shared by the accounts and exported: only an
/// asset the agent holds with copy, modify and transfer is named by its id
/// (`actions::asset_uuid_shown`'s rule). Any other item makes a button that
/// names its place, and no id at all.
#[test]
fn only_an_asset_held_with_full_permissions_is_named_by_its_id() {
    let with = |n: u128, change: &dyn Fn(&mut InvItem)| {
        let mut inv = inventory();
        let mut item = inv.items[&id(n)].clone();
        change(&mut item);
        inv.add_items(vec![item]);
        offer(&inv, id(n)).unwrap_or_else(|| panic!("{n:#x} makes no button"))
    };
    let by_place = |n: u128, why: &str, offered: Offer| {
        let place = offered.place.unwrap_or_else(|| panic!("{n:#x} {why}: no place"));
        let command = &offered.button.command;
        assert_eq!(target(command), None, "{n:#x} {why}");
        assert!(place::valid(command, &place), "{n:#x} {why}");
        // neither the asset's id nor the item's, in the command or the place
        let written = format!("{command} {}", serde_json::to_string(&place).expect("written"));
        for hidden in [asset(n), id(n)] {
            assert!(!written.contains(&hidden.to_string()), "{n:#x} {why}: {written}");
            assert!(!written.contains(&hidden.simple().to_string()), "{n:#x} {why}: {written}");
        }
    };
    for n in [LANDMARK, SKY, WATER, DAY] {
        // the agent's own, full permissions
        let own = with(n, &|_| {});
        assert!(
            own.place.is_none() && target(&own.button.command).map(Kind::asset) == Some(asset(n)),
            "{n:#x}"
        );
        for (name, missing) in [("no copy", COPY), ("no modify", MODIFY), ("no transfer", TRANSFER)] {
            by_place(n, name, with(n, &|item| item.owner_mask = FULL & !missing));
        }
        // someone else's item: what everyone may do with it, not its owner
        let others = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.everyone_mask = COPY;
        };
        by_place(n, "someone else's", with(n, &others));
        // a group's item, the agent's mask or not
        let group = |item: &mut InvItem| {
            item.group_owned = true;
            item.everyone_mask = COPY | TRANSFER;
        };
        by_place(n, "group-owned", with(n, &group));
        // a Library item: the Library account's, copied by everyone
        let library = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.parent = id(LIBRARY);
            item.everyone_mask = COPY;
        };
        let offered = with(n, &library);
        assert!(offered.place.as_ref().is_some_and(|place| place.library), "{n:#x} Library");
        by_place(n, "Library", offered);
        // everyone holds it whole
        let open = |item: &mut InvItem| {
            item.owner = id(SOMEONE);
            item.everyone_mask = FULL;
        };
        assert_eq!(
            target(&with(n, &open).button.command).map(Kind::asset),
            Some(asset(n)),
            "{n:#x} open to everyone"
        );
    }
    // a link to a restricted original names the link's own place
    let mut inv = inventory();
    let mut landmark = inv.items[&id(LANDMARK)].clone();
    landmark.owner_mask = FULL & !MODIFY;
    inv.add_items(vec![landmark]);
    let linked = offer(&inv, id(LINK)).expect("the link's button");
    assert_eq!(linked.place, place::of(&inv, id(LINK)));
    by_place(LANDMARK, "linked", linked);
    // the item dragged answers for itself: another item holding the same
    // asset whole makes its own button, and frees nothing for this one
    inv.add_items(vec![InvItem {
        asset_id: asset(LANDMARK),
        ..entry(0x40, ROOT, "Home, my copy", 3, 0)
    }]);
    by_place(LANDMARK, "beside a free copy", offer(&inv, id(LANDMARK)).expect("its button"));
    assert_eq!(made(&inv, 0x40).command, landmark_command(LANDMARK));
    // a restricted item of the Trash makes none, as a free one
    let mut binned = inv.items[&id(BINNED)].clone();
    binned.owner_mask = FULL & !TRANSFER;
    inv.add_items(vec![binned]);
    assert_eq!(offer(&inv, id(BINNED)), None);
}

/// A button that names a place lands with it, and leaves with it.
#[test]
fn a_place_goes_with_its_button_and_a_button_without_one_is_no_button() {
    let mut inv = inventory();
    let mut landmark = inv.items[&id(LANDMARK)].clone();
    landmark.owner_mask = FULL & !MODIFY;
    inv.add_items(vec![landmark]);
    let Offer { button, place } = offer(&inv, id(LANDMARK)).expect("its button");
    let place = place.expect("its place");
    let key = button.command.clone();
    let plain = ToolButton {
        command: "inventory".into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let bars = || ToolbarSettings {
        composed: true,
        buttons: Some(vec![plain.clone(), button.clone()]),
        ..Default::default()
    };
    // nothing offered it: a command that finds no item is no button
    let mut settings = bars();
    reconcile(&mut settings);
    assert_eq!(settings.buttons.as_deref(), Some(&[plain.clone()][..]));
    assert!(settings.item_places.is_empty() && settings.item_names.is_empty());
    // dropped by the drag that offered its place
    place::offer(&key, place.clone());
    let mut settings = bars();
    reconcile(&mut settings);
    assert_eq!(placed(&settings, &key), Some(&button));
    assert_eq!(settings.item_places.get(&key), Some(&place));
    assert_eq!(settings.item_names.get(&key).map(String::as_str), Some("Home"));
    // kept once another drag has offered something else
    place::offer("item:landmark:at-0000000000000000", place.clone());
    reconcile(&mut settings);
    assert_eq!(settings.item_places.get(&key), Some(&place));
    // a place written under another command (a file written by hand) goes,
    // and its button with it
    let mut forged = settings.clone();
    forged.item_places.insert(
        key.clone(),
        place::Place {
            name: "Elsewhere".into(),
            ..place.clone()
        },
    );
    reconcile(&mut forged);
    assert!(forged.item_places.is_empty() && placed(&forged, &key).is_none());
    // removed from the bars: its place goes with its name
    settings.buttons = Some(vec![plain]);
    reconcile(&mut settings);
    assert!(settings.item_places.is_empty() && settings.item_names.is_empty());
}

/// The tray menu's reset removes the Window tray placement item from every
/// bar and drawer, once; the tray falls back above the dock.
#[test]
fn reset_removes_the_window_tray_item_everywhere() {
    let tray = || ToolButton {
        command: super::structure::WINDOW_TRAY.into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let other = || ToolButton {
        command: "inventory".into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let drawer = crate::ui::toolbar::drawers::Drawer {
        buttons: vec![tray()],
        ..Default::default()
    };
    let mut settings = ToolbarSettings {
        buttons: Some(vec![other(), tray()]),
        top: vec![tray()],
        drawers: [(crate::ui::toolbar::drawers::INTERFACES.into(), drawer)].into_iter().collect(),
        ..Default::default()
    };
    assert!(settings.remove_window_tray());
    assert_eq!(settings.buttons.as_deref(), Some(&[other()][..]));
    assert!(settings.top.is_empty());
    assert!(settings.drawers.values().all(|drawer| drawer.buttons.is_empty()));
    assert!(!settings.remove_window_tray());
}

/// Only one Window tray placement item survives, on a top-level bar; copies
/// in drawers or floating blocks go, so the above-dock fallback stands.
#[test]
fn window_tray_item_is_kept_once_on_a_bar_only() {
    let tray = || ToolButton {
        command: super::structure::WINDOW_TRAY.into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let other = || ToolButton {
        command: "inventory".into(),
        icon: String::new(),
        tooltip: String::new(),
    };
    let drawer = crate::ui::toolbar::drawers::Drawer {
        buttons: vec![tray(), other()],
        ..Default::default()
    };
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![other(), tray(), tray()]),
        drawers: [(crate::ui::toolbar::drawers::INTERFACES.into(), drawer)].into_iter().collect(),
        ..Default::default()
    };
    reconcile(&mut settings);
    assert_eq!(
        settings.buttons.as_deref(),
        Some(&[other(), tray()][..]),
        "one tray item stays on the bar"
    );
    assert!(
        settings
            .drawers
            .values()
            .all(|drawer| !drawer.buttons.iter().any(|b| structure::is_tray(&b.command)))
    );
}

/// The bars dim the button whose item this account does not have at its
/// place, and say where it was looked for.
#[test]
fn a_button_whose_item_is_not_there_is_dimmed_and_says_why() {
    let ctx = egui::Context::default();
    let mut inv = inventory();
    for folder in inv.folders.values_mut() {
        folder.state = crate::world::inventory::FetchState::Fetched;
    }
    let mut landmark = inv.items[&id(LANDMARK)].clone();
    landmark.owner_mask = FULL & !MODIFY;
    inv.add_items(vec![landmark]);
    let Offer { button, place } = offer(&inv, id(LANDMARK)).expect("its button");
    let key = button.command.clone();
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![button, placed_button(SKY, "Dusk")]),
        ..Default::default()
    };
    settings.item_places.insert(key.clone(), place.expect("its place"));
    let mut bars = ToolbarUi::default();
    // nothing sought yet, and an asset's button never is
    assert_eq!(unavailable(&ctx, &key), None);
    bars.seek_items(&ctx, &settings, &inv);
    assert_eq!(unavailable(&ctx, &key), None, "the item is there");
    assert_eq!(unavailable(&ctx, &landmark_command(SKY)), None);
    assert_eq!(unavailable(&ctx, "inventory"), None);
    assert_eq!(
        resolve(&settings, &inv, &key),
        Some(place::Found::Item(Kind::Landmark(asset(LANDMARK))))
    );
    assert_eq!(
        resolve(&settings, &inv, &landmark_command(SKY)),
        Some(place::Found::Item(Kind::Landmark(asset(SKY)))),
        "an asset's button stands on its own"
    );
    assert_eq!(resolve(&settings, &inv, "inventory"), None);
    // renamed in the inventory: no entry of the name any more
    let mut renamed = inv.items[&id(LANDMARK)].clone();
    renamed.name = "Home (old)".into();
    inv.add_items(vec![renamed]);
    bars.seek_items(&ctx, &settings, &inv);
    assert_eq!(unavailable(&ctx, &key), Some(place::Found::Missing));
    assert_eq!(resolve(&settings, &inv, &key), Some(place::Found::Missing));
    let why = reason(&settings, &key, place::Found::Missing);
    assert!(
        why.contains("Home") && why.contains(aurora_i18n::tr!("common-my-inventory")),
        "{why}"
    );
    assert_eq!(
        reason(&settings, &key, place::Found::Loading),
        aurora_i18n::tr!("toolbar-item-loading")
    );
    // the same inventory is not searched again; a change of it is
    let found = bars.item_sought.found.clone();
    bars.seek_items(&ctx, &settings, &inv);
    assert!(Arc::ptr_eq(&found, &bars.item_sought.found));
    let mut back = inv.items[&id(LANDMARK)].clone();
    back.name = "Home".into();
    inv.add_items(vec![back]);
    bars.seek_items(&ctx, &settings, &inv);
    assert_eq!(unavailable(&ctx, &key), None);
    // the button gone from the bars: nothing kept of it
    settings.item_places.clear();
    bars.seek_items(&ctx, &settings, &inv);
    assert_eq!(unavailable(&ctx, &key), None);
    assert!(bars.item_sought.commands.is_empty());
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
    // a button that names a place is locked by what it does, as an asset's
    let at = place::Place {
        name: "Dusk".into(),
        ..Default::default()
    };
    let sky_at = place::command(What::Environment(SettingsKind::Sky), &at);
    let landmark_at = place::command(What::Landmark, &at);
    assert!(locked(&ctx, &sky_at) && !locked(&ctx, &landmark_at));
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
