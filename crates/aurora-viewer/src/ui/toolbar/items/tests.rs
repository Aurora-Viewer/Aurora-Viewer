use super::*;
use crate::ui::skin::Layout;
use crate::ui::toolbar::Edit;
use crate::ui::toolbar::appearance::Appearance;
use aurora_net::inventory::InvFolder;

const ROOT: u128 = 0x1;
const TRASH_FOLDER: u128 = 0x2;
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

fn entry(n: u128, parent: u128, name: &str, asset_type: i32, flags: u32) -> InvItem {
    InvItem {
        id: id(n),
        parent: id(parent),
        name: name.into(),
        asset_type,
        asset_id: id(n + 0x100),
        flags,
        ..Default::default()
    }
}

/// A landmark, the three kinds of environment, a notecard, a landmark in
/// the Trash, a link to the landmark and a landmark without an asset.
fn inventory() -> Inventory {
    let mut inv = Inventory::default();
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

fn placed_button(n: u128, name: &str) -> ToolButton {
    ToolButton {
        command: command(id(n)),
        icon: "Inv_Landmark".into(),
        tooltip: name.into(),
    }
}

#[test]
fn a_command_names_its_item_and_nothing_else_is_one() {
    let key = command(id(LANDMARK));
    assert!(is_item(&key));
    assert_eq!(item(&key), Some(id(LANDMARK)));
    assert_eq!(item("inventory"), None);
    assert_eq!(item("item:not-an-id"), None);
    assert!(!is_item("menu:common-world"));
}

#[test]
fn only_landmarks_and_environments_with_an_asset_have_a_button() {
    let inv = inventory();
    let of = |n: u128| kind(&inv.items[&id(n)]);
    assert_eq!(of(LANDMARK), Some(Kind::Landmark(id(LANDMARK + 0x100))));
    assert_eq!(of(SKY), Some(Kind::Environment(id(SKY + 0x100), SettingsKind::Sky)));
    assert_eq!(of(WATER), Some(Kind::Environment(id(WATER + 0x100), SettingsKind::Water)));
    assert_eq!(of(DAY), Some(Kind::Environment(id(DAY + 0x100), SettingsKind::Day)));
    assert_eq!(of(NOTECARD), None);
    assert_eq!(of(NO_ASSET), None);
    // an environment of a kind the viewer does not know
    assert_eq!(kind(&entry(0x30, ROOT, "Odd", 56, 3)), None);
}

#[test]
fn the_button_made_is_the_originals_with_the_inventorys_icon_and_the_items_name() {
    let inv = inventory();
    let landmark = button(&inv, id(LANDMARK)).expect("a landmark's button");
    assert_eq!(landmark.command, command(id(LANDMARK)));
    assert_eq!(landmark.tooltip, "Home");
    let it = &inv.items[&id(LANDMARK)];
    assert_eq!(landmark.icon, crate::ui::inventory::item_icon(it.asset_type, it.inv_type, it.flags));
    // a link stands for its original: one button for both
    assert_eq!(button(&inv, id(LINK)), Some(landmark));
    assert_eq!(button(&inv, id(SKY)).expect("a sky's button").tooltip, "Dusk");
    // no button for a folder, another kind, an item of the Trash or one
    // that is not there
    for none in [ROOT, NOTECARD, BINNED, NO_ASSET, 0x999] {
        assert_eq!(button(&inv, id(none)), None, "{none:#x}");
    }
}

#[test]
fn a_click_does_nothing_for_an_item_gone_or_in_the_trash() {
    let mut inv = inventory();
    assert_eq!(action(&inv, id(LANDMARK)), Some(Kind::Landmark(id(LANDMARK + 0x100))));
    assert_eq!(action(&inv, id(BINNED)), None);
    assert_eq!(action(&inv, id(0x999)), None);
    // moved to the Trash after its button was made
    let mut moved = inv.items[&id(LANDMARK)].clone();
    moved.parent = id(TRASH_FOLDER);
    inv.add_items(vec![moved]);
    assert_eq!(action(&inv, id(LANDMARK)), None);
}

#[test]
fn an_edit_records_the_items_name_and_a_button_removed_leaves_nothing() {
    let key = command(id(LANDMARK));
    let other = command(id(SKY));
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

#[test]
fn a_button_follows_its_items_name_until_it_is_given_one() {
    let mut inv = inventory();
    let key = command(id(LANDMARK));
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![placed_button(LANDMARK, "Home")]),
        ..Default::default()
    };
    reconcile(&mut settings);
    assert!(!sync_names(&mut settings, &inv), "nothing renamed");
    let rename = |inv: &mut Inventory, name: &str| {
        let mut item = inv.items[&id(LANDMARK)].clone();
        item.name = name.into();
        inv.add_items(vec![item]);
    };
    rename(&mut inv, "Home sweet home");
    assert!(sync_names(&mut settings, &inv));
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "Home sweet home");
    assert_eq!(settings.item_names[&key], "Home sweet home");
    assert!(!sync_names(&mut settings, &inv), "once");
    // named by "Edit button…": the item keeps its name, the button its own
    let layout = Layout::default();
    let mut bars = ToolbarUi {
        pending: Some(Edit::ButtonName(key.clone(), "My place".into())),
        ..Default::default()
    };
    assert!(bars.commit(&layout, &mut settings));
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "My place");
    assert_eq!(inv.items[&id(LANDMARK)].name, "Home sweet home");
    rename(&mut inv, "Shore");
    assert!(sync_names(&mut settings, &inv), "the item's name is still followed");
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "My place");
    assert_eq!(settings.item_names[&key], "Shore");
    // its name emptied, the button shows its item's again
    bars.pending = Some(Edit::ButtonName(key.clone(), String::new()));
    assert!(bars.commit(&layout, &mut settings));
    assert_eq!(placed(&settings, &key).expect("placed").tooltip, "Shore");
    // an item of another account's bars: nothing to follow
    settings.item_names.insert(command(id(0x999)), "Elsewhere".into());
    assert!(!sync_names(&mut settings, &inv));
}

#[test]
fn each_button_says_whether_it_runs_is_locked_or_waits_for_the_inventory() {
    let mut inv = inventory();
    let mut settings = ToolbarSettings {
        composed: true,
        buttons: Some(vec![
            placed_button(LANDMARK, "Home"),
            placed_button(SKY, "Dusk"),
            placed_button(BINNED, "Old place"),
            placed_button(0x999, "Elsewhere"),
        ]),
        ..Default::default()
    };
    reconcile(&mut settings);
    let of = |live: &BTreeMap<String, Live>, n: u128| live[&command(id(n))];
    // the inventory still read after the login
    let live = live(&settings, &inv, true);
    assert_eq!(
        of(&live, LANDMARK),
        Live {
            usable: true,
            locked: false,
            loading: false
        }
    );
    assert!(of(&live, SKY).usable);
    assert!(!of(&live, BINNED).usable && !of(&live, BINNED).loading, "known, in the Trash");
    assert!(!of(&live, 0x999).usable && of(&live, 0x999).loading, "not read yet");
    // read whole: the item is not this account's
    inv.set_background_idle(true);
    assert!(!super::live(&settings, &inv, true)[&command(id(0x999))].loading);
    // RLVa refuses the teleports to a landmark: the landmark's alone
    let live = super::live(&settings, &inv, false);
    assert!(of(&live, LANDMARK).locked && of(&live, LANDMARK).usable);
    assert!(!of(&live, SKY).locked);
    assert!(!of(&live, BINNED).locked);

    let ctx = egui::Context::default();
    // nothing published yet: an item's button waits, any other runs
    assert!(!usable(&ctx, &command(id(LANDMARK))));
    assert!(usable(&ctx, "inventory") && !locked(&ctx, "inventory"));
    publish(&ctx, live);
    assert!(usable(&ctx, &command(id(LANDMARK))) && locked(&ctx, &command(id(LANDMARK))));
    assert!(usable(&ctx, &command(id(SKY))) && !locked(&ctx, &command(id(SKY))));
    assert!(!usable(&ctx, &command(id(BINNED))));
    assert_eq!(
        unusable_tip(&ctx, &command(id(BINNED))),
        aurora_i18n::tr!("toolbar-item-unavailable")
    );
    publish(&ctx, super::live(&settings, &inventory(), true));
    assert_eq!(unusable_tip(&ctx, &command(id(0x999))), aurora_i18n::tr!("toolbar-item-loading"));
}

/// One frame with the pointer at `at`, over a window standing at the top
/// left of the screen.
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
        },
    ));
}

#[test]
fn the_bars_take_the_item_dragged_once_it_left_its_window() {
    let ctx = egui::Context::default();
    let inv = inventory();
    let made = button(&inv, id(LANDMARK)).expect("button");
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
    bars.carry_item(&ctx, Some((id(LANDMARK), made.clone())), false);
    assert!(cargo(&ctx).is_none());
    // out of it, the bars take it as a button of their catalogue
    frame(&ctx, Some(outside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), made.clone())), false);
    let carried = cargo(&ctx).expect("the bars' cargo");
    assert_eq!(carried.button, made);
    assert!(carried.from.is_none() && carried.members.is_empty());
    assert!(ToolbarUi::dragging(&ctx));
    assert!(
        !egui::DragAndDrop::has_payload_of_type::<Drag>(&ctx),
        "the inventory's drag stays the inventory's"
    );
    // back over its window, the inventory's again
    frame(&ctx, Some(inside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), made.clone())), false);
    assert!(cargo(&ctx).is_none());
    // locked bars take nothing
    frame(&ctx, Some(outside), false);
    bars.carry_item(&ctx, Some((id(LANDMARK), made.clone())), true);
    assert!(cargo(&ctx).is_none());
    bars.carry_item(&ctx, Some((id(LANDMARK), made.clone())), false);
    assert!(cargo(&ctx).is_some());
    // another place took the drop earlier in the frame: nothing left for
    // the bars, whatever they were given
    egui::DragAndDrop::clear_payload(&ctx);
    assert!(cargo(&ctx).is_none());
    // the next drag starts from where it is taken
    bars.carry_item(&ctx, None, false);
    crate::ui::inventory::drag::demo_carry(&ctx, vec![id(SKY)]);
    let sky = button(&inv, id(SKY)).expect("button");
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
