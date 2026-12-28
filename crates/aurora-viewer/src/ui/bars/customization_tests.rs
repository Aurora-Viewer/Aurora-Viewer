use super::*;
use crate::ui::toolbar::{self, Bar, ButtonMode, ToolbarSettings, ToolbarUi, commands};

#[test]
fn menu_catalogue_collection_has_no_actions_and_contains_stable_distinct_commands() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut st = super::islands::tests::status(true, true);
    st.marketplace = true;
    st.region_console = true;
    st.release_notes = true;
    ctx.run_ui(Default::default(), |ui| collect_menu(ui, &p, &mut panels, &st))
        .textures_delta
        .clear();
    let entries = commands::catalogue(&ctx);
    let ids: std::collections::HashSet<_> = entries.entries.iter().map(|entry| &entry.button.command).collect();
    assert_eq!(ids.len(), entries.entries.len());
    // the main menu is drawn from the entries: a row without a key of its
    // own shared its menu's id and never showed (Aurora Weather… was one)
    assert!(entries.unnamed.is_empty(), "menu rows without a command key: {:?}", entries.unnamed);
    assert!(
        entries
            .entries
            .iter()
            .filter(|entry| entry.button.command.starts_with(commands::PREFIX))
            .count()
            > 100
    );
    assert!(entries.find("menu:common-build/import-types").is_some());
    assert!(entries.find("menu:common-build/import-types/import-menu-textures").is_some());
    assert!(entries.find("menu:common-world/common-environment/time-of-day-2").is_some());
    assert!(
        entries
            .find("menu:common-world/common-environment/ui-bars-aurora-weather")
            .is_some()
    );
    assert!(!panels.inventory && !panels.settings && !panels.appearance);
    assert_eq!(panels.time_of_day, 0);
    assert!(crate::ui::context::take_requests(&ctx).is_empty());
    assert!(commands::take_request(&ctx).is_none());
    st.flying = true;
    ctx.run_ui(Default::default(), |ui| collect_menu(ui, &p, &mut panels, &st))
        .textures_delta
        .clear();
    let next = commands::catalogue(&ctx);
    let next_ids: std::collections::HashSet<_> = next.entries.iter().map(|entry| &entry.button.command).collect();
    assert_eq!(ids, next_ids, "flight changes a label, never a saved command identity");
}

/// The main menu is drawn from the entries: they carry the keys of the rows
/// that show a shortcut, and the menu writes them (it showed none from the
/// customizable interface, #3737, until 2026-12-24).
#[test]
fn the_main_menu_shows_the_keys_of_its_rows() {
    const HUDS: &str = "menu:common-world/-HUDs-";
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut st = super::islands::tests::status(true, true);
    let mut painted = |keys: &str| {
        st.hud_keys = keys.to_owned();
        st.ui_feature_keys = "Ctrl+Alt+F1".to_owned();
        let mut toolbar = ToolbarUi::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            collect_menu(ui, &p, &mut panels, &st);
            commands::show(ui, &p, &mut toolbar, &ToolbarSettings::default(), HUDS);
        });
        output.textures_delta.clear();
        let texts: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        (commands::catalogue(&ctx), texts)
    };
    let (catalogue, texts) = painted("Alt+Shift+H");
    let huds = catalogue.find("menu:common-world/-HUDs-/ui-bars-show-huds").expect("Show HUDs");
    assert_eq!((huds.keys.as_str(), huds.checked), ("Alt+Shift+H", Some(true)));
    let ui_feature = "menu:common-advanced/render-features-menu/render-features-ui";
    assert_eq!(catalogue.find(ui_feature).expect("UI").keys, "Ctrl+Alt+F1");
    assert!(catalogue.find(HUDS).expect("HUDs").keys.is_empty(), "a sub-menu has none");
    assert!(texts.iter().any(|text| text == "Alt+Shift+H"), "{texts:?}");
    // rebound, then without a key
    assert!(painted("F7").1.iter().any(|text| text == "F7"));
    let (catalogue, texts) = painted("");
    assert!(
        catalogue
            .find("menu:common-world/-HUDs-/ui-bars-show-huds")
            .expect("Show HUDs")
            .keys
            .is_empty()
    );
    assert!(!texts.iter().any(|text| text.contains("Alt") || text == "F7"), "{texts:?}");
}

#[test]
fn moved_menu_commands_use_their_native_handlers_and_current_enabled_guards() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut st = super::islands::tests::status(true, true);
    let mut action = BarAction::None;
    let mut invoke = |command: &str, st: &StatusInfo| {
        ctx.run_ui(Default::default(), |ui| {
            collect_menu(ui, &p, &mut panels, st);
            commands::request(ui.ctx(), command);
            action = dispatch_menu(ui, &p, &mut panels, st);
        })
        .textures_delta
        .clear();
        std::mem::take(&mut action)
    };
    assert!(matches!(
        invoke("menu:common-build/import-types/import-menu-textures", &st),
        BarAction::ImportType(crate::imports::Choice::Texture)
    ));
    assert!(matches!(
        invoke("menu:common-build/import-types/import-menu-options", &st),
        BarAction::ImportSettings
    ));
    st.home_entry = false;
    assert!(matches!(invoke("menu:common-me/common-go-home", &st), BarAction::None));
    st.home_entry = true;
    assert!(matches!(invoke("menu:common-me/common-go-home", &st), BarAction::TeleportHome));
    st.hover_tips.enabled = false;
    let land_tips = "menu:common-world/ui-options-hover-tips/ui-options-hover-tips-land";
    assert!(matches!(invoke(land_tips, &st), BarAction::None));
    st.hover_tips.enabled = true;
    assert!(matches!(invoke(land_tips, &st), BarAction::HoverTips(_)));
    assert!(matches!(invoke("menu:removed-command", &st), BarAction::None));
    assert!(matches!(invoke("menu:common-advanced/debug-settings", &st), BarAction::None));
    assert!(panels.debug_settings, "the new menu command retains its native window handler");
}

/// #5359: the Admin menu (`admin_menu`) is drawn only in god mode, a state
/// the scan of the first test does not meet; its rows had no key and the
/// main menu, drawn from the catalogue, left them all out. In god mode each
/// row has its own entry and runs its own action; the Object rows stay
/// greyed without a selection, as before.
#[test]
fn the_admin_menu_shows_in_god_mode_with_each_row_its_own_command() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut st = super::islands::tests::status(true, true);
    const ADMIN: &str = "menu:common-advanced/admin-menu";
    const DELETE: &str = "menu:common-advanced/admin-menu/admin-object/admin-delete";
    const PARCEL_OWNER: &str = "menu:common-advanced/admin-menu/admin-parcel/admin-force-owner";
    const SAVE_STATE: &str = "menu:common-advanced/admin-menu/admin-region/admin-save-region-state";
    let mut collect = |st: &StatusInfo| {
        ctx.run_ui(Default::default(), |ui| collect_menu(ui, &p, &mut panels, st))
            .textures_delta
            .clear();
        commands::catalogue(&ctx)
    };
    // not a god: no Admin menu
    assert!(collect(&st).find(ADMIN).is_none());
    st.god_level = 200;
    st.admin_requests = true;
    let catalogue = collect(&st);
    assert!(
        catalogue.unnamed.is_empty(),
        "menu rows without a command key: {:?}",
        catalogue.unnamed
    );
    for id in [
        ADMIN,
        "menu:common-advanced/admin-menu/admin-object",
        "menu:common-advanced/admin-menu/admin-object/admin-take-copy",
        "menu:common-advanced/admin-menu/admin-object/admin-force-owner",
        "menu:common-advanced/admin-menu/admin-object/admin-force-permissive",
        DELETE,
        "menu:common-advanced/admin-menu/admin-object/admin-lock",
        "menu:common-advanced/admin-menu/admin-object/admin-asset-ids",
        PARCEL_OWNER,
        "menu:common-advanced/admin-menu/admin-parcel/admin-claim-public-land",
        SAVE_STATE,
    ] {
        assert!(catalogue.find(id).is_some(), "{id}");
    }
    assert!(catalogue.find(ADMIN).is_some_and(|entry| entry.group));
    // nothing selected: the Object rows are greyed, the others are not
    assert!(catalogue.find(DELETE).is_some_and(|entry| !entry.enabled));
    assert!(catalogue.find(PARCEL_OWNER).is_some_and(|entry| entry.enabled));
    // OpenSim answers neither request: those rows are left out there
    st.admin_requests = false;
    let catalogue = collect(&st);
    assert!(catalogue.find(SAVE_STATE).is_none());
    assert!(catalogue.find(DELETE).is_some());
    st.admin_requests = true;
    let mut invoke = |command: &str, st: &StatusInfo| {
        let mut action = BarAction::None;
        ctx.run_ui(Default::default(), |ui| {
            collect_menu(ui, &p, &mut panels, st);
            commands::request(ui.ctx(), command);
            action = dispatch_menu(ui, &p, &mut panels, st);
        })
        .textures_delta
        .clear();
        action
    };
    assert!(matches!(invoke(DELETE, &st), BarAction::None));
    st.admin_objects = true;
    assert!(matches!(invoke(DELETE, &st), BarAction::Admin(AdminAction::Delete)));
    assert!(matches!(
        invoke(PARCEL_OWNER, &st),
        BarAction::Admin(AdminAction::ParcelForceOwnerToMe)
    ));
    assert!(matches!(invoke(SAVE_STATE, &st), BarAction::Admin(AdminAction::SaveRegionState)));
}

#[test]
fn menu_layout_reparents_groups_preserves_new_entries_and_rejects_cycles() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let st = super::islands::tests::status(true, true);
    ctx.run_ui(Default::default(), |ui| collect_menu(ui, &p, &mut panels, &st))
        .textures_delta
        .clear();
    let catalogue = commands::catalogue(&ctx);
    let mut layout = std::collections::BTreeMap::new();
    let world = "menu:common-world";
    let environment = "menu:common-world/common-environment";
    assert!(!catalogue.can_place(world, environment, &layout));
    assert!(!catalogue.can_place(world, world, &layout));
    assert!(catalogue.can_place(environment, "", &layout));
    layout.insert(String::new(), vec![environment.into()]);
    assert_eq!(catalogue.children("", &layout)[0].button.command, environment);
    assert!(
        !catalogue
            .children(world, &layout)
            .iter()
            .any(|entry| entry.button.command == environment)
    );
    assert!(catalogue.children("", &layout).iter().any(|entry| entry.button.command == world));
    assert!(!catalogue.children(environment, &layout).is_empty());
    layout.insert(environment.into(), vec![world.into()]);
    assert!(!catalogue.can_place(environment, world, &layout));
}

#[test]
fn aurora_menu_hover_shows_one_tooltip() {
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let p = crate::theme::Theme::default().palette();
    let settings = ToolbarSettings::default();
    let st = islands::tests::status(true, true);
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut state = ToolbarUi::default();
    let mut count = 0;
    fn occurrences(shape: &egui::Shape, label: &str) -> usize {
        match shape {
            egui::Shape::Text(text) => usize::from(text.galley.text() == label),
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| occurrences(shape, label)).sum(),
            _ => 0,
        }
    }
    for frame in 0..10 {
        let pointer = ctx
            .read_response(egui::Id::unique("bars_island_menu"))
            .map_or(egui::pos2(26.0, 26.0), |response| response.rect.center());
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 700.0))),
                time: Some(frame as f64 * 0.3),
                events: if frame < 3 {
                    vec![egui::Event::PointerMoved(pointer)]
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
            |ui| {
                state.prepare(&ctx, &settings);
                islands::top(
                    ui,
                    &p,
                    &Icons::default(),
                    &mut panels,
                    &st,
                    &mut Default::default(),
                    &mut Default::default(),
                    Default::default(),
                    &mut Default::default(),
                    Default::default(),
                    &mut state,
                    &settings,
                );
            },
        );
        output.textures_delta.clear();
        count = output
            .shapes
            .iter()
            .map(|shape| occurrences(&shape.shape, aurora_i18n::tr!("ui-bars-aurora-menu")))
            .sum();
    }
    assert!(
        ctx.read_response(egui::Id::unique("bars_island_menu"))
            .expect("Aurora button")
            .hovered()
    );
    assert_eq!(count, 1, "a single label in the tooltip");
}

#[test]
fn categorized_catalogue_merges_about_land_and_preserves_a_saved_menu_copy() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let layout = Layout::default();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let st = islands::tests::status(true, true);
    ctx.run_ui(Default::default(), |ui| collect_menu(ui, &p, &mut panels, &st))
        .textures_delta
        .clear();
    let catalogue = commands::catalogue(&ctx);
    let mut settings = ToolbarSettings::default();
    let about = "menu:common-world/common-about-land";
    let menu_button = catalogue.find(about).expect("About Land menu entry").button.clone();
    settings.top.push(menu_button.clone());
    let entries = toolbar::catalogue_view::entries(&layout, &settings, &catalogue);
    let about_entries: Vec<_> = entries
        .iter()
        .filter(|entry| matches!(entry.button.command.as_str(), "aboutland" | "menu:common-world/common-about-land"))
        .collect();
    assert_eq!(about_entries.len(), 1, "one feature, one catalogue tile");
    assert_eq!(about_entries[0].button, menu_button, "keep the placed menu command's ID and icon");
    assert_eq!(about_entries[0].category, toolbar::catalogue_view::Category::World);
    assert!(catalogue.find(about).is_some(), "the original menu is unchanged");
    let gesture_count = entries.iter().filter(|entry| entry.button.command == "gestures").count();
    assert_eq!(gesture_count, 1, "both menu locations share the gesture tile");
    let group = entries
        .iter()
        .find(|entry| entry.button.command == "menu:common-build")
        .expect("build submenu");
    assert!(group.group);
    assert_ne!(
        group.label(),
        aurora_i18n::text("common-build"),
        "submenus are distinguished from actions"
    );
}

#[test]
fn mixed_button_modes_inherit_only_when_requested_and_round_trip_with_icons() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let layout = Layout::default();
    let inventory = layout
        .toolbar
        .iter()
        .find(|button| button.command == "inventory")
        .expect("inventory");
    let mut settings = ToolbarSettings::default();
    settings.appearance.insert(
        "inventory".into(),
        toolbar::appearance::Appearance {
            mode: Some(ButtonMode::IconsWithText),
            icon: Some("star-filled".into()),
        },
    );
    let mut widths = (0.0, 0.0);
    ctx.run_ui(Default::default(), |ui| {
        let state = ToolbarUi::default();
        state.prepare(ui.ctx(), &settings);
        widths.0 = natural_width(ui.ctx(), inventory, ButtonMode::IconsOnly, 28.0, 16.0, 38.0);
        settings.appearance.get_mut("inventory").expect("appearance").mode = None;
        state.prepare(ui.ctx(), &settings);
        widths.1 = natural_width(ui.ctx(), inventory, ButtonMode::IconsOnly, 28.0, 16.0, 38.0);
        let _ = p;
    })
    .textures_delta
    .clear();
    assert!(widths.0 > widths.1);
    assert_eq!(widths.1, 28.0);
    let saved: ToolbarSettings = serde_json::from_str(&serde_json::to_string(&settings).expect("settings")).expect("round trip");
    assert_eq!(saved.appearance["inventory"].icon.as_deref(), Some("star-filled"));
    assert_eq!(saved.appearance["inventory"].mode, None);
    assert_eq!(saved.top, settings.top);
    assert!(!Bar::Top.vertical());
}

#[test]
fn top_toolbar_keeps_a_labelled_override_wide_beside_icon_only_buttons() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = ToolbarSettings {
        address_visible: Some(false),
        ..Default::default()
    };
    settings.top = ["location_bar", "preferences", "home"]
        .into_iter()
        .map(|id| {
            let command = toolbar::COMMANDS.iter().find(|command| command.id == id).expect("command");
            crate::ui::skin::ToolButton {
                command: id.into(),
                icon: command.icon.into(),
                tooltip: String::new(),
            }
        })
        .collect();
    settings.appearance.insert(
        "preferences".into(),
        toolbar::appearance::Appearance {
            mode: Some(ButtonMode::IconsWithText),
            icon: None,
        },
    );
    let mut state = ToolbarUi::default();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut expected = 0.0;
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 700.0))),
            ..Default::default()
        },
        |ui| {
            state.prepare(ui.ctx(), &settings);
            expected = natural_width(
                ui.ctx(),
                &settings.top[1],
                ButtonMode::IconsOnly,
                islands::SLOT,
                islands::ICON,
                38.0,
            );
            top::reserve(
                ui,
                &settings,
                egui::Rect::from_min_size(egui::pos2(80.0, 8.0), Vec2::new(1000.0, 36.0)),
                80.0,
            );
            let favorites = favorites::View::default();
            let row = Row {
                unread: 0,
                latest_unread: None,
                flash: 0.0,
                flying: false,
                seated: false,
                mouselook: false,
                ao_active: false,
                locked: false,
                favorites: &favorites,
                bar: Bar::Top,
                style: Default::default(),
                editing: false,
                floating: false,
            };
            top::show(
                ui,
                &p,
                &Icons::default(),
                &Layout::default(),
                &mut state,
                &settings,
                &mut panels,
                &mut MicButton::default(),
                &row,
                false,
            );
        },
    )
    .textures_delta
    .clear();
    let response = ctx.read_response(tool_button_id("preferences")).expect("top preferences");
    assert!(expected > islands::SLOT);
    assert!(response.rect.width() >= expected - 0.5, "{} < {expected}", response.rect.width());
    assert_eq!(
        ctx.read_response(tool_button_id("location_bar"))
            .expect("location button")
            .rect
            .width(),
        islands::SLOT
    );
}

#[test]
fn a_crowded_top_toolbar_preserves_the_address_and_status_islands() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = ToolbarSettings {
        address_visible: Some(true),
        ..Default::default()
    };
    settings.top_style.mode = Some(ButtonMode::IconsWithText);
    settings.top = toolbar::COMMANDS
        .iter()
        .take(12)
        .map(|command| crate::ui::skin::ToolButton {
            command: command.id.into(),
            icon: command.icon.into(),
            tooltip: String::new(),
        })
        .collect();
    let st = islands::tests::status(true, true);
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let mut toolbar = ToolbarUi::default();
    let mut minimum = 0.0;
    for _ in 0..4 {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                ..Default::default()
            },
            |ui| {
                toolbar.prepare(ui.ctx(), &settings);
                minimum = super::place::minimum_width(ui, &st);
                islands::top(
                    ui,
                    &p,
                    &Icons::default(),
                    &mut panels,
                    &st,
                    &mut Default::default(),
                    &mut Default::default(),
                    Default::default(),
                    &mut Default::default(),
                    Default::default(),
                    &mut toolbar,
                    &settings,
                );
            },
        )
        .textures_delta
        .clear();
    }
    let rect = |name| {
        ctx.memory(|memory| memory.area_rect(egui::Id::unique(("bars_island", name))))
            .expect("island")
    };
    let top = ctx
        .data(|data| data.get_temp::<egui::Rect>(egui::Id::unique("custom_top_toolbar_rect")))
        .expect("toolbar");
    assert!(rect("bug").right() + islands::MARGIN <= top.left() + 0.5);
    assert!(top.right() + islands::MARGIN <= rect("place").left() + 0.5);
    assert!(rect("place").right() + islands::MARGIN <= rect("account").left() + 0.5);
    assert!(rect("place").width() + 0.5 >= minimum);
}

/// The toolbar commands the wolf menu did not hold: each has its row, which
/// runs the button's own handler.
#[test]
fn toolbar_only_commands_have_a_menu_row() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let st = super::islands::tests::status(true, true);
    let rows = [
        ("common-me", "picks"),
        ("common-me", "movement"),
        ("common-me", "water_walk"),
        ("common-me", "ao"),
        ("common-me", "ao_mini"),
        ("ui-bars-communicate", "defaultchatbar"),
        ("ui-bars-communicate", "contact_sets"),
        ("ui-bars-communicate", "group_titles"),
        ("ui-bars-communicate", "voice"),
        ("common-world", "location_bar"),
        ("common-world", "snapshot_to_disk"),
        ("common-world", "360capture"),
        ("common-world", "photo_roll"),
        ("common-advanced", "quickprefs"),
        ("common-advanced", "gaming_mode"),
        ("common-contents", "inventory_dual"),
        ("common-contents", "texture_library"),
        ("common-contents", "webbrowser"),
        ("common-build", "build_focus"),
        ("common-build", "build_grab"),
    ];
    let mut action = BarAction::None;
    ctx.run_ui(Default::default(), |ui| {
        collect_menu(ui, &p, &mut panels, &st);
        commands::request(ui.ctx(), "menu:common-me/water_walk");
        action = dispatch_menu(ui, &p, &mut panels, &st);
    })
    .textures_delta
    .clear();
    assert!(matches!(action, BarAction::ToggleWaterWalk));
    let entries = commands::catalogue(&ctx);
    for (menu, command) in rows {
        assert!(entries.find(&format!("menu:{menu}/{command}")).is_some(), "{menu}: {command}");
    }
    // the VR view is a sub-menu of its three modes, on the systems that have it
    assert_eq!(
        entries.find("menu:common-world/vr_view").is_some(),
        crate::ui::toolbar::ready("vr_view")
    );
}

const IMPORT: &str = "menu:common-build/import-types";
const ENVIRONMENT: &str = "menu:common-world/common-environment";

/// Import and Environment open their window when their own row is clicked
/// (human request, 2026-12-25); the other groups only open their sub-menu,
/// and Environment too while RLVa holds the environment.
#[test]
fn two_group_headings_open_their_window_and_rlva_holds_environment() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let st = super::islands::tests::status(true, true);
    let mut invoke = |command: &str| {
        let mut action = BarAction::None;
        ctx.run_ui(Default::default(), |ui| {
            collect_menu(ui, &p, &mut panels, &st);
            commands::request(ui.ctx(), command);
            action = dispatch_menu(ui, &p, &mut panels, &st);
        })
        .textures_delta
        .clear();
        let catalogue = commands::catalogue(&ctx);
        let opening: Vec<String> = catalogue
            .entries
            .iter()
            .filter(|entry| entry.opens.is_some())
            .map(|entry| entry.button.command.clone())
            .collect();
        (action, std::mem::take(&mut panels.environment), opening)
    };
    let (action, environment, opening) = invoke(IMPORT);
    assert!(matches!(action, BarAction::ImportWindow) && !environment);
    assert_eq!(opening, [ENVIRONMENT, IMPORT]);
    let (action, environment, _) = invoke(ENVIRONMENT);
    assert!(matches!(action, BarAction::None) && environment);
    let (action, environment, _) = invoke("menu:common-build");
    assert!(matches!(action, BarAction::None) && !environment);
    ctx.data_mut(|d| d.insert_temp(rlva_env_locked_id(), true));
    let (action, environment, opening) = invoke(ENVIRONMENT);
    assert!(matches!(action, BarAction::None) && !environment);
    assert_eq!(opening, [IMPORT]);
}

/// The drawn menu: Build only opens its sub-menu; Import shows its imports
/// and its tooltip under the pointer, and a click asks for its window and
/// closes the menu.
#[test]
fn a_click_on_the_drawn_import_row_asks_for_its_window() {
    let mut frames = crate::ui::widgets::elide_tests::Frames::new();
    let theme = crate::theme::Theme::default();
    theme.apply(&frames.ctx, 1.0);
    let p = theme.palette();
    let mut panels = Panels::from_settings(&crate::settings::Settings::default());
    let st = super::islands::tests::status(true, true);
    let mut toolbar = ToolbarUi::default();
    let mut frame = |events: Vec<egui::Event>| {
        let texts = frames.run(events, |ui| {
            collect_menu(ui, &p, &mut panels, &st);
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("Wolf", |ui| {
                    commands::show(ui, &p, &mut toolbar, &ToolbarSettings::default(), "");
                });
            });
        });
        (texts, commands::take_request(&frames.ctx))
    };
    let touch = std::cell::Cell::new(false);
    let mut point = |label: &str, click: bool| {
        let mut asked = None;
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = frame(Vec::new()).0;
        }
        let at = texts
            .iter()
            .find(|text| text.source == label)
            .unwrap_or_else(|| panic!("{label} missing"))
            .rect
            .center();
        frame(vec![egui::Event::PointerMoved(at)]);
        if click {
            for pressed in [true, false] {
                let button = egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                // (egui-winit sends the touch, then the button it stands for)
                let finger = touch.get().then_some(egui::Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(1),
                    phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                    pos: at,
                    force: None,
                });
                asked = asked.or(frame(finger.into_iter().chain([button]).collect()).1);
            }
        }
        // (a second: the tooltip waits for the pointer to rest, and egui counts
        // it as moving for a few frames after its last event)
        for _ in 0..60 {
            texts = frame(Vec::new()).0;
        }
        (texts.into_iter().map(|text| text.source).collect::<Vec<_>>(), asked)
    };
    let (build, import) = (aurora_i18n::tr!("common-build"), aurora_i18n::tr!("import-menu"));
    let shows = |texts: &[String], label: &str| texts.iter().any(|text| text == label);
    point("Wolf", true);
    let (texts, asked) = point(build, true);
    assert_eq!(asked, None);
    assert!(shows(&texts, import));
    let (texts, asked) = point(import, false);
    assert_eq!(asked, None);
    assert!(shows(&texts, aurora_i18n::tr!("import-menu-textures")));
    assert!(shows(&texts, aurora_i18n::tr!("import-menu-heading-tip")), "{texts:?}");
    touch.set(true);
    let (texts, asked) = point(import, true);
    assert_eq!(asked, None, "a tap only opens the sub-menu");
    assert!(shows(&texts, aurora_i18n::tr!("import-menu-textures")), "{texts:?}");
    touch.set(false);
    let (texts, asked) = point(import, true);
    assert_eq!(asked.as_deref(), Some(IMPORT));
    assert!(!shows(&texts, import), "the menu closed");
}
