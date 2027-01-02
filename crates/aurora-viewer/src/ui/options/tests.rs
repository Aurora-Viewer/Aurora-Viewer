use super::*;
use crate::keybinds::{Action, Input};
use crate::ui::widgets::elide_tests::Frames;
use winit::keyboard::KeyCode;

/// A search that reaches the System fonts row must not wait for the list:
/// the frame draws the row as waiting, and the list comes later on its own.
#[test]
fn a_search_reaching_the_system_fonts_row_does_not_wait_for_the_list() {
    let mut frames = Frames::new();
    let theme = crate::theme::Theme::default();
    theme.apply(&frames.ctx, 1.0);
    let p = theme.palette();
    let icons = Icons::load(&frames.ctx, None);
    let mut settings = Settings::default();
    let mut st = OptionsUi {
        query: aurora_i18n::tr!("ui-options-system-fonts").to_owned(),
        ..Default::default()
    };
    let waiting = aurora_i18n::tr!("ui-options-system-fonts-searching");
    let mut frame = |st: &mut OptionsUi| {
        let mut open = true;
        let texts = frames.run(Vec::new(), |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, st, &mut open);
        });
        texts.iter().any(|t| t.source == waiting)
    };

    crate::ui::fonts::FONT_LIST_HELD.set(true);
    // (the window's first frame measures it, not shown)
    frame(&mut st);
    let shown = frame(&mut st);
    crate::ui::fonts::FONT_LIST_HELD.set(false);
    assert!(st.system_fonts.is_none(), "the frame took the list itself");
    assert!(shown, "the row does not say it is waiting");

    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while st.system_fonts.is_none() {
        assert!(std::time::Instant::now() < until, "the list never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
        frame(&mut st);
    }
    assert!(!frame(&mut st), "the row still waits once the list is there");
}

/// The Online status menu's "Auto-reply messages…" opens the tab that holds
/// the auto-reply texts, and asks for their first row.
#[test]
fn auto_reply_messages_open_the_away_and_replies_tab() {
    assert_eq!(
        super::pages::tabs(Page::Chat)[super::AWAY_AND_REPLIES_TAB],
        aurora_i18n::tr!("ui-options-tab-away-and-replies")
    );
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi::default();
    let mut result = OptionsResult::default();
    st.open_setting("autoresponse.dnd_text".to_owned());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(matches!(st.go_to, Some((Page::Chat, super::AWAY_AND_REPLIES_TAB, Some(_)))));
    st.open_auto_replies();
    assert_eq!((st.page, st.tab), (Page::Chat, super::AWAY_AND_REPLIES_TAB));
    assert_eq!(
        st.reveal,
        Some((
            Page::Chat,
            super::AWAY_AND_REPLIES_TAB,
            aurora_i18n::tr!("ui-options-in-do-not-disturb-mode")
        ))
    );
}

/// The cog of the studio lights' page opens the tab of the nearby lights on
/// their own row, wherever that row is.
#[test]
fn the_light_settings_open_on_the_nearby_lights() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi::default();
    let mut result = OptionsResult::default();
    st.open_setting("local_light_count".to_owned());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    let Some((page, tab, _)) = st.go_to else {
        panic!("no such row");
    };
    st.open_lights();
    assert_eq!((st.page, st.tab), (page, tab));
    assert_eq!(st.reveal, Some((page, tab, aurora_i18n::tr!("ui-options-max-nearby-lights"))));
}

/// The button of the notice that ray tracing is paused finds its row, also
/// when the upscaler changed between DLSS and FSR since the notice came: a
/// name no row has kept Preferences on that page.
#[test]
fn the_room_setting_is_found_after_the_upscaler_changed() {
    use crate::room_setting::RoomSetting as Room;
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    for (setting, antialiasing, dlss) in [
        (Room::DlssMode, 7, true),
        (Room::DlssMode, 7, false),
        (Room::FsrMode, 7, true),
        (Room::FsrMode, 7, false),
        // another anti-aliasing: its row is greyed, under FSR's name
        (Room::DlssMode, 1, true),
        (Room::RenderScale, 7, true),
        (Room::TextureMemory, 1, false),
    ] {
        let ctx = egui::Context::default();
        theme.apply(&ctx, 1.0);
        let icons = Icons::load(&ctx, None);
        let mut settings = Settings {
            antialiasing,
            dlss,
            ..Settings::default()
        };
        let mut st = OptionsUi {
            dlss: aurora_render::DlssSupport::Ready,
            ..Default::default()
        };
        st.open_room_setting(setting, &settings);
        let (page, tab, _) = st.reveal.expect("asked");
        assert_eq!((st.page, st.tab), (page, tab));
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(raw, |ui| {
                show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut true);
            }));
        }
        assert_eq!(
            st.reveal, None,
            "{setting:?}, anti-aliasing {antialiasing}, DLSS {dlss}: no such row"
        );
        assert!(st.flash.is_some(), "{setting:?}: lit");
    }
}

#[test]
fn a_shared_preference_link_finds_the_row_without_changing_its_value() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let original = settings.chat_timestamps_nearby;
    let defaults = Settings::default();
    let mut st = OptionsUi::default();
    let mut result = OptionsResult::default();

    st.open_setting("chat_timestamps_nearby".to_owned());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(matches!(st.go_to, Some((Page::Chat, 0, Some(_)))));
    assert!(st.pending_setting.is_none());
    assert_eq!(settings.chat_timestamps_nearby, original);
    assert!(!result.changed);

    // A setting inside a collapsed cog also opens its parent.
    st.open_setting("name_tag_show_seconds".to_owned());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(matches!(st.go_to, Some((Page::Avatars, 0, Some(_)))));
    assert!(!st.open_parent.is_empty());
}

#[test]
fn a_dotted_preference_link_finds_its_graphics_tab_and_translated_label() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi::default();
    let mut result = OptionsResult::default();
    st.open_setting("parcel_visibility.mode".into());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(matches!(st.go_to, Some((Page::Graphics, 6, Some(RowFlash::Link(_))))));
    assert_eq!(
        setting_link_label("parcel_visibility.mode"),
        format!(
            "{} › {}",
            aurora_i18n::tr!("common-preferences"),
            aurora_i18n::tr!("parcel-visibility-mode")
        )
    );
    assert!(!result.setting_unavailable);
}

#[test]
fn unavailable_preference_links_preserve_the_current_search_and_show_a_notice_once() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi {
        page: Page::Sound,
        query: "volume".into(),
        ..Default::default()
    };
    settings.chat_style = crate::settings::ChatStyle::Legacy;
    for path in ["removed.setting", "keybinds", "audio.ui", "show_recent_emojis"] {
        st.open_setting(path.into());
        for expected_notice in [true, false] {
            let mut result = OptionsResult::default();
            run_ui(&ctx, egui::RawInput::default(), |ui| {
                count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
            });
            assert_eq!(result.setting_unavailable, expected_notice, "{path}");
            assert!(st.go_to.is_none());
            assert_eq!(st.page, Page::Sound);
            assert_eq!(st.query, "volume");
        }
    }
}

/// The real window's frames.
fn search_link_frames() -> (Frames, Palette, Icons) {
    let frames = Frames::new();
    let theme = crate::theme::Theme::default();
    theme.apply(&frames.ctx, 1.0);
    let icons = Icons::load(&frames.ctx, None);
    (frames, theme.palette(), icons)
}

/// The texts copied to the clipboard by these frames.
fn copied(outputs: &[egui::PlatformOutput]) -> Vec<String> {
    outputs
        .iter()
        .flat_map(|o| &o.commands)
        .filter_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_search_link_fills_the_search_as_typed_and_changes_no_setting() {
    let (mut frames, p, icons) = search_link_frames();
    let mut settings = Settings::default();
    settings.chat_timestamps_nearby = !settings.chat_timestamps_nearby;
    let before = serde_json::to_value(&settings).expect("settings as JSON");
    let mut st = OptionsUi {
        page: Page::Sound,
        modified_view: true,
        ..Default::default()
    };
    // a setting link still waiting gives way, without its "unavailable"
    st.open_setting("chat_timestamps_nearby".into());
    st.open_search("draw distance".into());
    let mut results = Vec::new();
    for _ in 0..4 {
        let mut open = true;
        frames.run(Vec::new(), |ui| {
            results.push(show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open));
        });
    }
    assert_eq!(st.query, "draw distance");
    assert!(!st.modified_view, "the search shows its results, not the modified settings");
    assert!(st.go_to.is_none() && st.pending_setting.is_none());
    // counted as a typed search is: the sidebar's chips have its hits
    assert!(st.counts.hits(Page::Graphics) > 0);
    assert!(results.iter().all(|r| !r.changed && !r.setting_unavailable));
    assert_eq!(serde_json::to_value(&settings).expect("settings as JSON"), before);
    // the field has the keyboard with the search selected, as every search
    // field that takes it (`widgets::select_on_focus`): typing replaces it
    let mut open = true;
    frames.run(vec![egui::Event::Text("s".into())], |ui| {
        show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
    });
    assert_eq!(st.query, "s");
}

/// A second search link that arrives while the field already has the
/// keyboard selects its text as the first one did: typing replaces it.
#[test]
fn a_search_link_selects_its_search_in_a_field_that_already_has_the_keyboard() {
    let (mut frames, p, icons) = search_link_frames();
    let mut settings = Settings::default();
    let mut st = OptionsUi {
        page: Page::Sound,
        ..Default::default()
    };
    assert!(st.open_search("draw distance".into()));
    let mut open = true;
    for _ in 0..4 {
        frames.run(Vec::new(), |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
        });
    }
    // the first one ends with the caret after its text
    frames.run(
        vec![egui::Event::Key {
            key: egui::Key::End,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
        },
    );
    assert!(st.open_search("volume".into()));
    for _ in 0..3 {
        frames.run(Vec::new(), |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
        });
    }
    assert_eq!(st.query, "volume");
    frames.run(vec![egui::Event::Text("s".into())], |ui| {
        show(ui.ctx(), &p, &icons, &mut settings, &mut st, &mut open);
    });
    assert_eq!(st.query, "s");
}

/// A search hides the rows a waiting binding or a calibration lives in
/// while the app keeps both going: a search link (it may come from outside
/// the viewer) is refused, and nothing changes.
#[test]
fn no_search_link_opens_while_game_controls_capture_or_calibrate() {
    use crate::game_control::Mode as Gc;
    let capture = pages::game_controls::Capture {
        mode: Gc::Avatar,
        axis: false,
        action: crate::game_control::mappings::button_choices(Gc::Avatar)[0],
    };
    let calibration = || pages::game_controls::Calibration {
        device: "pad".to_owned(),
        samples: Vec::new(),
    };
    for (capture, calibration) in [(Some(capture), None), (None, Some(calibration()))] {
        let mut st = OptionsUi {
            page: Page::GameControls,
            tab: if capture.is_some() { 0 } else { 2 },
            query: "old".into(),
            game_control_mode: Some(Gc::Avatar),
            game_control_capture: capture,
            game_control_calibration: calibration.clone(),
            ..Default::default()
        };
        assert!(!st.open_search("draw distance".into()));
        assert_eq!(st.query, "old");
        assert_eq!(st.game_control_capture, capture);
        assert_eq!(st.game_control_calibration.is_some(), calibration.is_some());
        assert!(!st.focus_search);
        // once the resident ends it, the same link opens
        st.game_control_capture = None;
        st.game_control_calibration = None;
        assert!(st.open_search("draw distance".into()));
        assert_eq!(st.query, "draw distance");
    }
}

/// A key binding waiting for its input is ended by a search too: a link is
/// refused until the resident has given or cancelled it.
#[test]
fn no_search_link_opens_while_a_key_binding_waits() {
    let mut st = OptionsUi {
        query: "old".into(),
        capture: Some(Capture::Binding(crate::keybinds::Action::Inventory, 0)),
        ..Default::default()
    };
    assert!(!st.open_search("draw distance".into()));
    assert_eq!(st.query, "old");
    assert!(st.capture.is_some());
    st.cancel_capture();
    assert!(st.open_search("draw distance".into()));
}

/// A right click at `at`: pressed, released, then two frames for the menu
/// (an egui area, drawn from its second frame).
fn right_click(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
        Vec::new(),
        Vec::new(),
    ]
}

/// The search field's right-click menu (the shared text menu, run after
/// the pass as the app runs it) has "Copy search as link" under Select
/// All: greyed without a search, the Legacy Viewer's link with one.
#[test]
fn the_search_fields_menu_copies_the_search_as_a_legacy_link_once_there_is_one() {
    let (mut frames, p, icons) = search_link_frames();
    let ctx = frames.ctx.clone();
    let mut settings = Settings::default();
    let mut st = OptionsUi::default();
    let mut menu = crate::ui::text_menu::TextMenu::default();
    let entry = aurora_i18n::tr!("ui-options-copy-search-link");
    let mut frame = |st: &mut OptionsUi, events: Vec<egui::Event>| {
        let mut open = true;
        frames.run_with_output(events, |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, st, &mut open);
            menu.after(ui.ctx(), &p);
        })
    };
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(&mut st, Vec::new()).0;
    }
    // the field has the whole width of the sidebar again: its hint whole
    let hint = aurora_i18n::tr!("ui-options-search-settings");
    assert!(!crate::ui::widgets::elide_tests::painted(&texts, hint).cut, "{hint}");
    // the window gives the field the keyboard as it opens
    let field = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .expect("the search field focused")
        .rect;
    // no search: the entry is there, greyed, and its click copies nothing
    for events in right_click(field.center()) {
        texts = frame(&mut st, events).0;
    }
    let at = crate::ui::widgets::elide_tests::painted(&texts, entry).rect.center();
    let outputs: Vec<_> = click(at).into_iter().map(|events| frame(&mut st, events).1).collect();
    assert!(copied(&outputs).is_empty());
    // a search: the Legacy Viewer's link, which opens the same search
    st.query = "# of lines".into();
    frame(&mut st, Vec::new());
    for events in right_click(field.center()) {
        texts = frame(&mut st, events).0;
    }
    let at = crate::ui::widgets::elide_tests::painted(&texts, entry).rect.center();
    let outputs: Vec<_> = click(at).into_iter().map(|events| frame(&mut st, events).1).collect();
    let url = "secondlife:///app/openfloater/preferences?search=%23%20of%20lines";
    assert_eq!(copied(&outputs), vec![url.to_owned()]);
    assert_eq!(st.query, "# of lines", "copying leaves the search as it is");
    assert_eq!(
        crate::slapp::parse(url),
        Some(crate::slapp::AppLink::PreferencesSearch("# of lines".into()))
    );
}

/// Where the button named `label` is, from the accessibility tree.
fn button_at(output: &egui::PlatformOutput, label: &str) -> Option<egui::Pos2> {
    output.accesskit_update.as_ref()?.nodes.iter().find_map(|(_, node)| {
        let named = node.role() == egui::accesskit::Role::Button && node.label().is_some_and(|l| l == label);
        let b = node.bounds().filter(|_| named)?;
        Some(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    })
}

/// The link icon in the search field, just before its clear "x" and shown
/// like it: absent without a search (the hint stays whole), the Legacy
/// Viewer's link with one.
#[test]
fn the_search_fields_link_icon_copies_the_search_once_there_is_one() {
    let (mut frames, p, icons) = search_link_frames();
    frames.ctx.enable_accesskit();
    let mut settings = Settings::default();
    let mut st = OptionsUi::default();
    let copy = aurora_i18n::tr!("ui-options-copy-search-link");
    let clear = aurora_i18n::tr!("common-clear");
    let mut frame = |st: &mut OptionsUi, events: Vec<egui::Event>| {
        let mut open = true;
        frames.run_with_output(events, |ui| {
            show(ui.ctx(), &p, &icons, &mut settings, st, &mut open);
        })
    };
    let mut last = frame(&mut st, Vec::new());
    for _ in 0..2 {
        last = frame(&mut st, Vec::new());
    }
    // no search: neither the icon nor the "x", the hint whole
    assert_eq!(button_at(&last.1, copy), None);
    assert_eq!(button_at(&last.1, clear), None);
    let hint = aurora_i18n::tr!("ui-options-search-settings");
    assert!(!crate::ui::widgets::elide_tests::painted(&last.0, hint).cut, "{hint}");
    // spaces only: the "x" clears them, but there is no link to copy
    st.query = "  ".into();
    let last = frame(&mut st, Vec::new());
    assert_eq!(button_at(&last.1, copy), None);
    assert!(button_at(&last.1, clear).is_some());
    // a search: the icon just before the "x", on its line
    st.query = "# of lines".into();
    let last = frame(&mut st, Vec::new());
    let at = button_at(&last.1, copy).expect("the link icon");
    let x = button_at(&last.1, clear).expect("the clear button");
    assert!(at.x < x.x && x.x - at.x < 30.0, "{at:?} {x:?}");
    assert!((at.y - x.y).abs() < 1.0, "{at:?} {x:?}");
    let outputs: Vec<_> = click(at).into_iter().map(|events| frame(&mut st, events).1).collect();
    let url = "secondlife:///app/openfloater/preferences?search=%23%20of%20lines";
    assert_eq!(copied(&outputs), vec![url.to_owned()]);
    assert_eq!(st.query, "# of lines", "copying leaves the search as it is");
}

#[test]
fn opening_preferences_focuses_search_without_taking_it_back() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let icons = Icons::load(&ctx, None);
    let mut settings = Settings::default();
    let mut st = OptionsUi::default();
    let other_id = egui::Id::unique("other_preferences_field");
    let mut other = String::new();
    let mut frame = |st: &mut OptionsUi, mut open, events| {
        frames.run(events, |ui| {
            ui.add(egui::TextEdit::singleline(&mut other).id(other_id));
            show(ui.ctx(), &p, &icons, &mut settings, st, &mut open);
        });
    };
    for _ in 0..3 {
        frame(&mut st, true, Vec::new());
    }
    frame(&mut st, true, vec![egui::Event::Text("volume".into())]);
    assert_eq!(st.query, "volume");
    let search = ctx.memory(|m| m.focused()).expect("search focused");
    assert_ne!(search, other_id);
    ctx.memory_mut(|m| m.request_focus(other_id));
    frame(&mut st, true, Vec::new());
    frame(&mut st, true, vec![egui::Event::Text("elsewhere".into())]);
    assert!(ctx.memory(|m| m.has_focus(other_id)));
    assert_eq!(st.query, "volume");
    frame(&mut st, false, Vec::new());
    frame(&mut st, true, Vec::new());
    assert!(ctx.memory(|m| m.has_focus(search)), "reopening restores search focus");
    frame(&mut st, true, vec![egui::Event::Text("!".into())]);
    assert_eq!(st.query, "volume!");
    crate::ui::widgets::minimize_floater(&ctx, WINDOW);
    frame(&mut st, true, Vec::new());
    ctx.memory_mut(|m| m.request_focus(other_id));
    frame(&mut st, true, Vec::new());
    crate::ui::widgets::expand_floater(&ctx, WINDOW);
    for _ in 0..3 {
        frame(&mut st, true, Vec::new());
    }
    assert!(ctx.memory(|m| m.has_focus(search)), "expanding restores search focus");
    assert_eq!(other, "elsewhere");
}

/// The settings each page of the window showed before the reorganisation
/// (the lists of its former "Reset this section", page by page): every one
/// must still have a row, or be reset with a page.
const BEFORE: &[&str] = &[
    // Graphics
    "draw_distance",
    "parcel_visibility.mode",
    "parcel_visibility.same_owner",
    "parcel_visibility.same_group",
    "parcel_visibility.parcels",
    "parcel_visibility.always_visible",
    "lod_factor",
    "max_avatars",
    "max_complexity",
    "max_attachment_area",
    "loading_avatars",
    "complexity_mode",
    "avatar_physics",
    "avatar_physics_detail",
    "occlusion_culling",
    "max_particles",
    "texture_budget_auto",
    "texture_budget_mb",
    "anisotropy",
    "shadow_quality",
    "shadows",
    "projector_shadows",
    "projector_shadow_limit",
    "contact_shadows",
    "ssao",
    "ao_method",
    "gtao_quality",
    "screen_indirect_light",
    "screen_indirect_intensity",
    "time_of_day",
    "env_manual_transition",
    "env_persist",
    "exposure",
    "sharpen",
    "glow",
    "bloom",
    "bloom_strength",
    "water_reflections",
    "mirrors",
    "ssr",
    "reflection_probes",
    "probe_count",
    "probe_range",
    "probe_refresh",
    "colored_sky_ambient",
    "antialiasing",
    "specular_aa",
    "tonemapper",
    "tonemap_mix",
    "dof",
    "vsync",
    "fps_cap",
    "fps_limit",
    "background_fps_cap",
    "background_fps_limit",
    "background_gpu_pause",
    "gpu_recovery",
    // Interface
    "language",
    "language_is_public",
    "update_mode",
    "ui_scale",
    "bar_scale",
    "pointer.size",
    "pointer.look",
    "pointer.touch_size",
    "pointer.touch_look",
    "use_pie_menu",
    "snap_windows",
    "window_display_recovery",
    "windows_stop_left",
    "windows_stop_right",
    "windows_stop_bottom",
    "windows_tear_off",
    "show_perf",
    "show_minimap",
    "show_bug_report",
    "show_stand_fly_panel",
    "place_bar_stretch",
    "place_bar_rights_text",
    "favorites_access",
    "show_net_stats",
    "show_balance",
    "standalone_place_details",
    "loading_backdrop",
    "reduce_motion",
    "confirm_teleports",
    "confirm_no_transfer_settings",
    "confirm_object_bonus",
    "confirm_return_to_owner",
    "confirm_attachment_drop",
    "confirm_close_all_ims",
    "confirm_script_modify",
    "region_check_texture_heights",
    "sim_version_alert",
    "script_count_alert",
    "script_count_threshold",
    "region_restart",
    "collisions",
    "confirm_payments",
    "payment_confirm_threshold",
    "name_tag_distance",
    "contact_markers",
    "contact_marker_anchor",
    "show_own_name_tag",
    "show_friend_name_tags",
    "show_other_name_tags",
    "temporary_name_tags",
    "name_tag_show_seconds",
    "use_display_names",
    "show_usernames",
    "legacy_username_format",
    "trim_resident",
    "group_titles",
    "display_name_notices",
    "tag_complexity",
    "tag_complexity_too_complex_only",
    "tag_complexity_own",
    "hover_tips.enabled",
    "hover_tips.form",
    "hover_tips.avatars",
    "hover_tips.all_objects",
    "hover_tips.land",
    "hover_tips.group_titles",
    "hover_tips.delay",
    "inventory.sort",
    "inventory.received_sort",
    "inventory.recent_sort",
    "inventory.show_library",
    "inventory.show_recent",
    "inventory.recent_hours",
    "inventory.show_worn",
    "inventory.show_favorites",
    "inventory.favorites_show_parent_folders",
    "inventory.search_trash",
    "inventory.search_library",
    "inventory.search_outfits",
    "inventory.separate_searches",
    "inventory.double_click_add_objects",
    "inventory.double_click_add_clothes",
    "inventory.warn_task_move",
    "inventory.warn_scripted_task_move",
    "inventory.confirm_delete",
    // Fonts
    "font",
    "font_scale",
    // Chat
    "chat_timestamps_nearby",
    "chat_timestamps_im",
    "show_chat_channel",
    "show_recent_emojis",
    "compact_automated_chat",
    "compact_im_system_lines",
    "compact_keyword_alerts",
    "chat_keep_focus",
    "chat_enter_toggles",
    "chat_enter_last_field",
    "chat_gesture_autocomplete",
    "chat_name_prediction",
    "colon_emote",
    "chat_mention_autocomplete",
    "chat_bar",
    "chat_toast_seconds",
    "chat_console_max_lines",
    "chat_lines_direction",
    "chat_bubbles",
    "chat_bubbles_hide_console",
    "typing_bubbles",
    "object_chat_bubbles",
    "chat_bubble_opacity",
    "window_opacity_active",
    "window_opacity_inactive",
    "conversations_opacity",
    "conversations_active_opacity_override",
    "bar_opacity",
    "menu_opacity",
    "console_opacity",
    "minimap_opacity",
    "pie_opacity_override",
    "pie_opacity",
    "toast_friends_online",
    "friends_online_in_chat",
    "presence_position",
    "toast_im",
    "toast_group_im",
    "ims_in_notification_center",
    "im_toast_seconds",
    "flash_on_message",
    "flash_on_object_im",
    "flash_on_script_dialog",
    "system_notifications",
    "system_notifications_when_active",
    "warn_external_links",
    "show_chat",
    "show_contacts_tab",
    "send_typing_state",
    "play_typing_anim",
    "type_during_emote",
    "typing_in_name_tags",
    "typing_chevron",
    "flash_unread_conversations",
    "flash_conversations_button",
    "log_im",
    "log_nearby",
    "log_show_history",
    "chat_service_history",
    "reopen_ims",
    "log_dated_names",
    "log_import_at_login",
    "autoresponse",
    "mute_all_groups",
    "mute_groups_without_notices",
    "report_blocks",
    "show_joined_group_invitations",
    "link_previews",
    "keywords",
    "friend_request_prompt",
    "region_message_prompt",
    "gift_moment",
    "gift_moment_colours",
    "teleport_moment",
    "request_moment",
    "moments_from",
    "moment_light",
    "moment_sent",
    // Controls
    "mouse_sensitivity",
    "invert_mouse",
    "world_mouse_walk",
    "mmo_mouse_buttons",
    "arrows_strafe",
    "arrow_keys_always_move",
    "letter_keys_move",
    "walk_backwards_without_turning",
    "double_click",
    "double_click_scripted",
    "lookat.head_yaw",
    "lookat.head_pitch",
    "crouch_toggle",
    "fly_after_teleport",
    "block_click_sit",
    "lookat.static_eyes",
    // Colors, network and cache, sound and voice, shortcuts, camera, commands
    "colors",
    "bandwidth_kbps",
    "download_connections",
    "downloads_at_once",
    "no_neighbour_regions",
    "cache_size_mb",
    "cache_location",
    "browser_behavior",
    "browser_home_page",
    "audio",
    "media",
    "keybinds",
    "camera",
    "chat_commands",
    // Privacy
    "lookat.show_targets",
    "lookat.show_names",
    "lookat.hide_own",
    "lookat.lines",
    "lookat.private",
    "lookat.private_local",
    "lookat.private_point_at",
    "lookat.limit_distance",
    "lookat.max_distance",
    "object_im_filter",
    // Aurora
    "water_effects",
    "sort_received_items",
    "received_items_since",
    "chat_style",
    "classic_chat_lines",
    "classic_name_tags",
    "lookat.style",
    "notifications_style",
    "classic_bars",
    "world_map_style",
    "classic_people",
    "classic_profiles",
    "photo_window",
    "snapshot.viewfinder.controls",
    "classic_about_land",
    "classic_search",
    "classic_region_estate",
    "classic_places",
    "destinations_style",
    "classic_inventory",
    "classic_pay_window",
    "legacy_money_tracker",
    "classic_controls",
    "compact_controls",
    "compact_movement_controls",
    "classic_restart_alert",
    "classic_rez_effect",
    "classic_hover_tips",
    "lookat.aim",
    "predict_own_motion",
    "synchronize_animations",
    "ground_avatar_feet",
    "ground_feet_while_moving",
    "ground_feet_max_height",
    "ground_feet_max_avatars",
    "plates_hover_expand",
    "plates_friends_only_full",
    "plates_friend_tint",
    "plate_click",
    "plate_shift_click",
    "plate_ctrl_click",
    // Accessibility
    "color_blindness",
    "color_blindness_strength",
];

/// Every setting the pages edit, with its page (the rows and what the
/// pages reset besides them).
fn collected() -> Vec<(Page, String)> {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut s = Settings::default();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    let mut out = Vec::new();
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Collect, "");
        for page in Page::ALL {
            run_page(&mut cx, page, None);
        }
        out = cx.collected.iter().map(|(page, path)| (*page, path.replace(' ', ""))).collect();
    });
    out
}

fn covered(paths: &[(Page, String)], before: &str) -> bool {
    paths
        .iter()
        .any(|(_, p)| p == before || p.starts_with(&format!("{before}.")) || before.starts_with(&format!("{p}.")))
}

#[test]
fn no_setting_of_the_former_pages_is_lost() {
    let paths = collected();
    for before in BEFORE {
        assert!(covered(&paths, before), "`{before}` has no row any more");
    }
}

#[test]
fn rlva_settings_live_on_their_own_page() {
    let paths = collected();
    let rlva = |path: &str| path == "rlva_enabled" || path == "rlva" || path.starts_with("rlva.");
    let on_rlva: Vec<_> = paths
        .iter()
        .filter(|(page, _)| *page == Page::Rlva)
        .map(|(_, p)| p.as_str())
        .collect();
    assert!(on_rlva.contains(&"rlva_enabled"), "the global switch: {on_rlva:?}");
    assert!(on_rlva.iter().filter(|p| p.starts_with("rlva.")).count() >= 20, "{on_rlva:?}");
    assert!(on_rlva.iter().all(|p| rlva(p)), "only RLVa on its page: {on_rlva:?}");
    let elsewhere: Vec<_> = paths.iter().filter(|(page, p)| *page != Page::Rlva && rlva(p)).collect();
    assert!(elsewhere.is_empty(), "RLVa rows left on another page: {elsewhere:?}");
    assert!(Page::Rlva.experimental() && !Page::Protections.experimental());
    let mut s = Settings::default();
    assert_eq!(counts(&mut s, "RLVa").hits(Page::Protections), 0);
    s.rlva_enabled = !s.rlva_enabled;
    s.anti_spam.enabled = !s.anti_spam.enabled;
    reset_page_settings(Page::Protections, &mut s);
    assert_ne!(s.rlva_enabled, Settings::default().rlva_enabled, "Protections reset preserves RLVa");
    reset_page_settings(Page::Rlva, &mut s);
    assert_eq!(s.rlva_enabled, Settings::default().rlva_enabled);
}

#[test]
fn a_setting_has_one_page() {
    let paths = collected();
    for (page, path) in &paths {
        // the push-to-talk keys: Sound and voice and Shortcuts, as before;
        // the colored sky ambient and order-independent transparency:
        // Graphics, and Aurora with the other differences from the Legacy
        // Viewer;
        // inventory delete confirm: Confirmations and Inventory (#2344)
        if path == "keybinds" || path == "colored_sky_ambient" || path == "inventory.confirm_delete" {
            continue;
        }
        let elsewhere: Vec<_> = paths
            .iter()
            .filter(|(other, p)| other != page && (p == path || p.starts_with(&format!("{path}.")) || path.starts_with(&format!("{p}."))))
            .collect();
        assert!(elsewhere.is_empty(), "`{path}` of {page:?} is also on {elsewhere:?}");
    }
}

#[test]
fn camera_and_vr_page_resets_are_independent() {
    let mut s = Settings::default();
    s.camera.vr.mouse_look = true;
    s.camera.vr.resolution = Some([2560, 2560]);
    s.camera.vr.gamma = 1.5;
    s.camera.vr.vibrancy = 0.7;
    s.camera.smoothing = 8.0;
    reset_page_settings(Page::Camera, &mut s);
    assert!(s.camera.vr.mouse_look);
    assert_eq!(s.camera.vr.resolution, Some([2560, 2560]));
    assert_eq!(s.camera.vr.gamma, 1.5);
    assert_eq!(s.camera.vr.vibrancy, 0.7);
    assert_eq!(s.camera.smoothing, Settings::default().camera.smoothing);
    s.camera.smoothing = 8.0;
    reset_page_settings(Page::Vr, &mut s);
    assert!(!s.camera.vr.mouse_look);
    assert_eq!(s.camera.vr.resolution, None);
    assert_eq!(s.camera.vr.gamma, 1.0);
    assert_eq!(s.camera.vr.vibrancy, 1.0);
    assert_eq!(s.camera.smoothing, 8.0);
}

#[test]
fn a_page_reset_leaves_the_other_pages_alone() {
    let mut s = Settings {
        draw_distance: 300.0,
        pbr_enabled: false,
        shadow_quality: 0,
        shadows: false,
        ui_scale: 1.4,
        plate_click: crate::settings::PlateClick::Profile,
        plate_shift_click: crate::settings::PlateClick::InstantMessage,
        plate_ctrl_click: crate::settings::PlateClick::Menu,
        ..Settings::default()
    };
    s.lookat.style = crate::world::lookat::Style::Legacy;
    s.lookat.private = true;
    s.anti_spam.enabled = true;
    s.anti_spam.newlines = 5;
    s.lookat.head_yaw = 10.0;
    s.username = "kept".into();
    s.inventory.sort.by_date = false;
    s.auto_accept_inventory = true;
    s.auto_accept_inventory_chat = false;
    s.auto_accept_inventory_notify = false;
    s.inventory.received_sort.folders_by_name = true;
    s.inventory.recent_sort.by_date = false;
    s.inventory.filter_defaults.types = 0;
    s.inventory.tab_filter_defaults[1].hours = 72;
    s.inventory.tab_filters_saved = [true; 4];
    reset_page_settings(Page::Graphics, &mut s);
    let d = Settings::default();
    assert_eq!(s.draw_distance, d.draw_distance);
    assert!(s.pbr_enabled);
    assert_eq!((s.shadow_quality, s.shadows), (d.shadow_quality, d.shadows));
    assert_eq!(s.ui_scale, 1.4);
    assert_eq!(s.lookat.style, crate::world::lookat::Style::Legacy);
    reset_page_settings(Page::Privacy, &mut s);
    assert_eq!(s.lookat.private, d.lookat.private);
    assert_eq!(s.lookat.style, crate::world::lookat::Style::Legacy);
    assert_eq!(s.lookat.head_yaw, 10.0);
    assert!(s.anti_spam.enabled, "Privacy reset preserves Protections");
    s.lookat.private = true;
    reset_page_settings(Page::Protections, &mut s);
    assert_eq!(s.anti_spam, d.anti_spam);
    assert!(s.lookat.private, "Protections reset preserves Privacy");
    reset_page_settings(Page::Aurora, &mut s);
    assert_eq!(s.lookat.style, d.lookat.style);
    assert_eq!(s.lookat.head_yaw, 10.0);
    assert_eq!(s.username, "kept");
    assert!(!s.inventory.sort.by_date, "other pages keep both inventory orders");
    assert!(s.inventory.received_sort.folders_by_name);
    assert!(!s.inventory.recent_sort.by_date);
    assert_eq!(s.inventory.tab_filters_saved, [true; 4], "and the saved filters' marks");
    assert_eq!(s.plate_click, crate::settings::PlateClick::Profile);
    assert_eq!(s.plate_shift_click, crate::settings::PlateClick::InstantMessage);
    assert_eq!(s.plate_ctrl_click, crate::settings::PlateClick::Menu);
    reset_page_settings(Page::Avatars, &mut s);
    assert_eq!(s.plate_click, d.plate_click);
    assert_eq!(s.plate_shift_click, d.plate_shift_click);
    assert_eq!(s.plate_ctrl_click, d.plate_ctrl_click);
    assert_eq!(s.lookat.head_yaw, d.lookat.head_yaw);
    reset_page_settings(Page::Inventory, &mut s);
    assert!(!s.auto_accept_inventory);
    assert!(s.auto_accept_inventory_chat && s.auto_accept_inventory_notify);
    assert_eq!(s.inventory.sort, d.inventory.sort);
    assert_eq!(s.inventory.received_sort, d.inventory.received_sort);
    assert_eq!(s.inventory.recent_sort, d.inventory.recent_sort);
    assert_eq!(s.inventory.filter_defaults, d.inventory.filter_defaults);
    assert_eq!(s.inventory.tab_filter_defaults, d.inventory.tab_filter_defaults);
    assert_eq!(
        s.inventory.tab_filters_saved, d.inventory.tab_filters_saved,
        "the reset slots are unmarked with them"
    );
    reset_page_settings(Page::Layout, &mut s);
    assert_eq!(s.ui_scale, d.ui_scale);
}

#[test]
fn gamepad_and_joystick_preferences_reset_independently() {
    let mut settings = Settings::default();
    settings.joystick.enabled = true;
    settings.joystick.device = "raw-device".into();
    settings.joystick.avatar.gain[5] = 0.35;
    settings.gamepad.enabled = true;
    settings.gamepad.device = "pad-device".into();
    settings.gamepad.avatar.gain[5] = 7.0;
    let raw = settings.joystick.clone();
    let pad = settings.gamepad.clone();
    reset_page_settings(Page::Controls, &mut settings);
    assert_eq!(settings.gamepad, pad);
    settings.joystick = raw.clone();
    reset_page_settings(Page::Gamepad, &mut settings);
    assert_eq!(settings.joystick, raw);
    assert_eq!(settings.gamepad, Settings::default().gamepad);
}

#[test]
fn joystick_preferences_reset_device_mapping_buttons_and_both_tunings() {
    let mut s = Settings::default();
    s.joystick.enabled = true;
    s.joystick.device = "test-device".into();
    s.joystick.raw_gamepad_preset();
    s.joystick.flycam.gain[3] = 0.7;
    s.joystick.avatar.dead_zone[0] = 0.4;
    s.joystick.auto_level = false;
    s.joystick.jump_button = 7;
    s.joystick.rise_button = 12;
    s.joystick.fall_button = 13;
    s.joystick.direct_zoom = true;
    s.joystick.zoom_mode = crate::joystick::ZoomMode::HoldAxis;
    s.joystick.zoom_in_button = 8;
    s.joystick.zoom_out_button = 9;
    s.joystick.zoom_hold_button = 31;
    s.joystick.zoom_speed = 2.5;
    s.joystick.set_axis_inverted(0, true);
    s.joystick.set_axis_inverted(6, true);
    assert!(s.joystick.axis_inverted(6), "shared inversion also persists at zero gain");
    let paths = collected();
    for path in [
        "joystick.zoom_mode",
        "joystick.zoom_in_button",
        "joystick.zoom_out_button",
        "joystick.zoom_hold_button",
        "joystick.zoom_speed",
    ] {
        assert!(
            paths.iter().any(|(page, key)| *page == Page::Controls && key == path),
            "{path} stays searchable and resettable in every mode"
        );
    }
    reset_page_settings(Page::Controls, &mut s);
    assert_eq!(s.joystick, crate::joystick::Settings::default());
    assert!(!s.joystick.axis_inverted(0) && !s.joystick.axis_inverted(6));
}

#[test]
fn automatic_flight_preferences_have_separate_controls_and_reset_with_their_page() {
    let paths = collected();
    for key in ["automatic_fly", "automatic_land"] {
        let pages: Vec<_> = paths.iter().filter(|(_, path)| path == key).map(|(page, _)| *page).collect();
        assert_eq!(pages, [Page::Controls]);
    }
    let mut s = Settings {
        automatic_fly: false,
        automatic_land: false,
        fly_after_teleport: true,
        ..Settings::default()
    };
    reset_page_settings(Page::Graphics, &mut s);
    assert!(!s.automatic_fly && !s.automatic_land);
    reset_page_settings(Page::Controls, &mut s);
    assert!(s.automatic_fly && s.automatic_land);
    assert!(!s.fly_after_teleport);
}

#[test]
fn the_sound_page_puts_push_to_talk_back_only() {
    use crate::keybinds::Binding;
    let mut s = Settings::default();
    let other = Binding::captured(Input::key(KeyCode::F9), Default::default());
    s.keybinds.set(Action::PushToTalk, 0, Some(other.clone()));
    s.keybinds.set(Action::Fly, 0, Some(other));
    reset_page_settings(Page::Sound, &mut s);
    let d = Settings::default();
    assert_eq!(s.keybinds.get(Action::PushToTalk), d.keybinds.get(Action::PushToTalk));
    assert_ne!(s.keybinds.get(Action::Fly), d.keybinds.get(Action::Fly));
    reset_page_settings(Page::Shortcuts, &mut s);
    assert_eq!(s.keybinds.get(Action::Fly), d.keybinds.get(Action::Fly));
}

#[test]
fn voice_output_device_has_its_own_sound_preference() {
    let paths = collected();
    assert!(paths.contains(&(Page::Sound, "audio.voice_output_device".into())), "{paths:?}");
    let mut settings = Settings::default();
    let label = cx::fold(aurora_i18n::tr!("ui-options-voice-output"));
    assert!(
        counts(&mut settings, &label).hits(Page::Sound) >= 1,
        "Voice output row is searchable"
    );
}

#[test]
fn the_moved_settings_reset_with_their_new_page() {
    let mut s = Settings::default();
    s.water_effects.enabled = true;
    s.water_effects.bubbles = false;
    s.synchronize_animations = true;
    s.ground_avatar_feet = true;
    s.ground_feet_max_height = 1.0;
    s.ground_feet_max_avatars = 50;
    s.sort_received_items = true;
    s.received_items_since = 123;
    s.reduce_motion = true;
    s.disable_glass = true;
    s.audio.lip_sync = false;
    s.audio.media_autoplay = true;
    s.language_is_public = false;
    reset_page_settings(Page::Graphics, &mut s);
    assert!(!s.water_effects.enabled, "Aurora's water is a graphics setting now");
    assert!(s.water_effects.bubbles);
    reset_page_settings(Page::Aurora, &mut s);
    assert!(!s.synchronize_animations);
    reset_page_settings(Page::Avatars, &mut s);
    assert!(!s.ground_avatar_feet);
    assert_eq!(s.ground_feet_max_height, 0.4);
    assert_eq!(s.ground_feet_max_avatars, 5);
    assert!(s.audio.lip_sync);
    reset_page_settings(Page::Inventory, &mut s);
    assert!(!s.sort_received_items);
    assert_eq!(s.received_items_since, 0);
    reset_page_settings(Page::Accessibility, &mut s);
    assert!(!s.reduce_motion);
    assert!(!s.disable_glass);
    reset_page_settings(Page::Media, &mut s);
    assert!(!s.audio.media_autoplay);
    reset_page_settings(Page::Privacy, &mut s);
    assert!(s.language_is_public);
}

/// The counts of every page for a search (or none).
fn counts(s: &mut Settings, query: &str) -> Counts {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let mut st = OptionsUi {
        query: query.to_owned(),
        ..Default::default()
    };
    let mut r = OptionsResult::default();
    run_ui(&ctx, egui::RawInput::default(), |ui| count(ui, &p, s, &d, &mut st, &mut r));
    st.counts
}

#[test]
fn the_search_finds_settings_on_their_pages() {
    let mut s = Settings::default();
    let found = counts(&mut s, &cx::fold(aurora_i18n::tr!("ui-options-shadows")));
    assert!(found.hits(Page::Graphics) >= 3, "the shadows' rows: {:?}", found.hits);
    // a command by its name, a shortcut by its key
    assert!(counts(&mut s, "gtp").hits(Page::Commands) >= 1);
    let inventory = s.keybinds.get(crate::keybinds::Action::Inventory)[0]
        .as_ref()
        .expect("inventory shortcut")
        .label();
    assert!(counts(&mut s, &inventory).hits(Page::Shortcuts) >= 1);
    let anti_spam = cx::fold(aurora_i18n::tr!("anti-spam-title"));
    assert!(counts(&mut s, &anti_spam).hits(Page::Protections) >= 8);
    assert!(counts(&mut s, "RLVa").hits(Page::Rlva) >= 1);
    assert!(counts(&mut s, "").hits.is_empty());
    assert!(counts(&mut s, "zzzzzz").hits.is_empty());
}

/// The rows a search for `query` draws on the Graphics page, by their
/// labels.
fn searched_on_graphics(query: &str) -> Vec<String> {
    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    let (mut s, d) = (Settings::default(), Settings::default());
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let texts = frames.run(Vec::new(), |ui| {
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Search, query);
        run_page(&mut cx, Page::Graphics, None);
    });
    texts.into_iter().map(|t| t.source).collect()
}

#[test]
fn pbr_finds_the_material_switch_on_the_graphics_page() {
    let label = aurora_i18n::tr!("ui-options-pbr-rendering");
    assert!(searched_on_graphics("pbr").iter().any(|text| text.ends_with(label)));
}

/// Quick Find was called Command Search in the betas of 0.9.16: its settings
/// and its shortcut are found by both names, and only the new one is written.
#[test]
fn quick_find_is_still_found_by_its_former_name() {
    use aurora_i18n::tr;
    // the texts a search draws on a page
    let searched_on = |page: Page, query: &str| -> Vec<String> {
        let p = crate::theme::Theme::default().palette();
        let (mut s, d) = (Settings::default(), Settings::default());
        let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
        let texts = Frames::new().run(Vec::new(), |ui| {
            let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Search, query);
            run_page(&mut cx, page, None);
        });
        texts.into_iter().map(|t| t.source).collect()
    };
    let (name, former) = (tr!("command-search-title"), tr!("command-search-former-name"));
    let opacity = tr!("ui-options-opacity-command-search-override");
    let slider = format!("{opacity} › {name}");
    for query in [cx::fold(former), cx::fold(name)] {
        for (page, rows) in [
            (Page::Shortcuts, [tr!("command-search-enable"), name]),
            (Page::Appearance, [opacity, slider.as_str()]),
        ] {
            let texts = searched_on(page, &query);
            for row in rows {
                assert!(texts.iter().any(|t| t == row), "{query} finds {row}: {texts:?}");
            }
            assert!(!texts.iter().any(|t| t.contains(former)), "{query}: {texts:?}");
            assert!(counts(&mut Settings::default(), &query).hits(page) >= rows.len());
        }
    }
}

/// Power saving where no power state is reported (Windows and Linux without
/// a launch variable): its rows are not on their page, so a search does not
/// find them either, nor count them.
///
/// The switch and its rate are each searched by their own label. English
/// gives them the same one, French does not ("Limiter…", "Limite…"): the
/// hits expected are the rows that label finds, by the search's own rule
/// (`Cx::matches`, on the name and the help), so that the test holds in the
/// language of the PC that runs it. The rate, behind its switch, is drawn
/// after the switch's name in a search ("switch › rate", `Cx::draw_row`).
#[test]
fn power_saving_is_out_of_the_search_where_no_power_state_is_reported() {
    use aurora_i18n::tr;
    // (name, help) of the switch and of its rate
    let rows = [
        (tr!("ui-options-low-power-limit"), tr!("ui-options-low-power-limit-tip")),
        (tr!("ui-options-low-power-limit-value"), ""),
    ];
    for (label, _) in rows {
        let query = cx::fold(label);
        let words = cx::words(&query);
        let found = rows
            .iter()
            .filter(|(name, help)| cx::found(&format!("{name} {help}"), &words))
            .count();
        let crumbed = format!(" › {label}");
        let search = |reported: bool| {
            crate::power_state::REPORTED.set(Some(reported));
            let hits = counts(&mut Settings::default(), &query).hits(Page::Graphics);
            let shown = searched_on_graphics(&query).iter().any(|t| t == label || t.ends_with(&crumbed));
            crate::power_state::REPORTED.set(None);
            (hits, shown)
        };
        assert_eq!(search(true), (found, true), "{label}: where the system reports a power state");
        assert_eq!(search(false), (0, false), "{label}: where it reports none");
    }
}

/// ... while a reset still puts them back and they stay declared: the
/// settings exist there all the same.
#[test]
fn power_saving_is_still_reset_and_declared_where_no_power_state_is_reported() {
    crate::power_state::REPORTED.set(Some(false));
    let mut s = Settings {
        low_power_fps_cap: false,
        low_power_fps_limit: 45,
        heat_fps_cap: true,
        heat_fps_limit: 20,
        ..Settings::default()
    };
    let modified = counts(&mut s, "").modified(Page::Graphics);
    reset_page_settings(Page::Graphics, &mut s);
    let declared = collected();
    crate::power_state::REPORTED.set(None);
    assert_eq!(modified, 4, "the modified view counts them");
    let d = Settings::default();
    assert_eq!(
        (s.low_power_fps_cap, s.low_power_fps_limit, s.heat_fps_cap, s.heat_fps_limit),
        (d.low_power_fps_cap, d.low_power_fps_limit, d.heat_fps_cap, d.heat_fps_limit)
    );
    for path in ["low_power_fps_cap", "low_power_fps_limit", "heat_fps_cap", "heat_fps_limit"] {
        assert!(declared.contains(&(Page::Graphics, path.to_owned())), "{path} is declared");
    }
}

#[test]
fn the_modified_settings_are_counted_on_their_pages() {
    let mut s = Settings::default();
    assert_eq!(counts(&mut s, "").total_modified(), 0, "nothing differs from the defaults");
    s.draw_distance = 300.0;
    s.chat_timestamps_nearby = !s.chat_timestamps_nearby;
    s.water_effects.caustics = false;
    s.anti_spam.enabled = true;
    let c = counts(&mut s, "");
    assert_eq!(c.modified(Page::Graphics), 2, "a row behind a cog counts too");
    assert_eq!(c.modified(Page::Chat), 1);
    assert_eq!(c.modified(Page::Protections), 1);
    assert_eq!(c.total_modified(), 4);
}

#[test]
fn the_simulator_version_notice_has_a_switch_off_by_default() {
    let mut s = Settings::default();
    assert!(!s.sim_version_alert);
    let query = cx::fold(aurora_i18n::tr!("ui-options-sim-version-alert"));
    assert!(counts(&mut s, &query).hits(Page::Confirmations) >= 1, "found by the search");
    assert_eq!(counts(&mut s, "").modified(Page::Confirmations), 0);
    // turned on: its row is the one that differs from the defaults
    s.sim_version_alert = true;
    assert_eq!(counts(&mut s, "").modified(Page::Confirmations), 1);
}

#[test]
fn the_pages_are_counted_again_only_when_something_may_have_changed() {
    use super::Counting::{All, Next, Wait};
    let mut st = OptionsUi::default();
    assert_eq!(counting(&st, 10.0, false, true), Wait, "the opening frame keeps the last counts");
    assert_eq!(counting(&st, 10.0, true, true), Wait, "even for the click that opened it");
    assert_eq!(counting(&st, 10.0, false, false), Next, "never counted: the round");
    st.counted = Some((10.0, String::new()));
    assert_eq!(counting(&st, 10.01, false, false), Wait, "nothing happened");
    assert_eq!(counting(&st, 10.01, true, false), All, "a click or a key this frame");
    st.count_stale = true;
    assert_eq!(counting(&st, 10.01, false, false), All, "a click or a change in the last frame");
    st.count_stale = false;
    st.query = "ombre".into();
    assert_eq!(counting(&st, 10.01, false, true), All, "another search, even when opening");
    st.query.clear();
    // the app's state behind the rows: a page at a time
    let page = COUNT_REFRESH / Page::ALL.len() as f64;
    assert_eq!(counting(&st, 10.0 + page * 1.5, false, false), Next, "the round's first page");
    st.count_next = 1;
    assert_eq!(counting(&st, 10.0 + page * 1.5, false, false), Wait, "the next one waits its turn");
    assert_eq!(counting(&st, 10.0 + COUNT_REFRESH, false, false), Next);
    assert_eq!(counting(&st, 9.0, false, false), Next, "a clock started again");
    st.reveal = Some((Page::Graphics, 0, "x"));
    assert_eq!(counting(&st, 10.01, false, true), All, "a row asked by its label");
}

#[test]
fn the_first_opening_runs_the_interface_once_per_frame() {
    let ctx = egui::Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let icons = Icons::load(&ctx, None);
    let mut s = Settings::default();
    let mut st = OptionsUi::default();
    let frame = |s: &mut Settings, st: &mut OptionsUi| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            let mut open = true;
            show(ui.ctx(), &p, &icons, s, st, &mut open);
        });
        output.textures_delta.clear();
        output.platform_output.num_completed_passes
    };
    let passes: Vec<usize> = (0..4).map(|_| frame(&mut s, &mut st)).collect();
    // the first frame measures the rows unseen (egui's sizing pass), the
    // next ones show them measured: no second pass of the whole interface
    assert_eq!(passes, [1, 1, 1, 1]);
    // and the round counts every page in the frames after the opening
    for _ in 0..Page::ALL.len() {
        if st.counted.is_some() {
            break;
        }
        assert_eq!(frame(&mut s, &mut st), 1, "one pass while the round counts");
    }
    assert!(st.counted.is_some(), "a page a frame at least");
}

#[test]
fn a_round_of_pages_counts_as_much_as_all_of_them() {
    let mut s = Settings::default();
    s.draw_distance = 300.0;
    s.chat_timestamps_nearby = !s.chat_timestamps_nearby;
    s.water_effects.caustics = false;
    s.anti_spam.enabled = true;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    // the counts of an earlier opening, taken again page by page
    st.counts.modified = vec![(Page::Chat, 7), (Page::Sound, 2)];
    let mut frames = 0;
    while st.counted.is_none() {
        frames += 1;
        assert!(frames <= Page::ALL.len(), "a page a frame at least");
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            count_round(ui, &p, &mut s, &d, &mut st, &mut r, 10.0)
        });
    }
    assert_eq!(st.count_next, 0, "the next round starts again from the first page");
    let all = counts(&mut s, "");
    for page in Page::ALL {
        assert_eq!(st.counts.modified(page), all.modified(page), "{page:?}");
    }
    assert_eq!(st.counts.total_modified(), 4);
}

#[test]
fn every_page_names_its_tabs() {
    for page in Page::ALL {
        assert!(!page.tabs().is_empty(), "{page:?}");
        assert!(!page.name().is_empty() && !page.about().is_empty(), "{page:?}");
        assert_eq!(Page::parse(page.key()), Some((page, 0)));
    }
    // the numbers of the former pages still open a page (the docs' demos)
    assert_eq!(Page::parse("0"), Some((Page::Graphics, 0)));
    assert_eq!(Page::parse("13"), Some((Page::Aurora, 0)));
    assert_eq!(Page::parse("9"), None, "the former Debug page is the Dev Toolbox");
    assert_eq!(
        Page::Graphics.tabs()[5..],
        [
            aurora_i18n::tr!("ui-options-smoothness"),
            aurora_i18n::tr!("region-parcels"),
            aurora_i18n::tr!("ui-options-tab-ray-tracing")
        ]
    );
}

/// One frame of the rows of a page's tab, `width` wide, laid out as in the
/// window; the window's state and result are kept between frames.
fn page_frame(
    frames: &mut Frames,
    s: &mut Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    page: Page,
    tab: usize,
    events: Vec<egui::Event>,
) -> Vec<crate::ui::widgets::elide_tests::Text> {
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    frames.run(events, |ui| {
        ui.set_width(700.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        count(ui, &p, s, &d, st, r);
        let mut cx = Cx::new(ui, p, s, &d, st, r, Mode::Show, "");
        run_page(&mut cx, page, Some(tab));
        let changed = cx.changed;
        drop(cx);
        r.changed |= changed;
    })
}

fn click(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
        Vec::new(),
    ]
}

#[test]
fn group_titles_are_chosen_in_one_dropdown_and_reset_together() {
    use crate::world::names::GroupTitles;

    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Avatars, 1, Vec::new());
    }
    let paths = collected();
    assert_eq!(paths.iter().filter(|(_, path)| path == "group_titles").count(), 1);
    assert!(!paths.iter().any(|(_, path)| path == "hide_own_group_title"));
    for mode in [GroupTitles::AllExceptMine, GroupTitles::Mine, GroupTitles::None, GroupTitles::All] {
        let at = texts
            .iter()
            .find(|t| t.source == s.group_titles.label())
            .expect("selected title mode")
            .rect
            .center();
        for events in click(at) {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Avatars, 1, events);
        }
        for choice in GroupTitles::ALL {
            assert!(texts.iter().any(|t| t.source == choice.label()), "dropdown offers {choice:?}");
        }
        let at = texts.iter().find(|t| t.source == mode.label()).expect("title choice").rect.center();
        for events in click(at) {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Avatars, 1, events);
        }
        assert_eq!(s.group_titles, mode);
        assert!(r.changed);
    }
    s.group_titles = GroupTitles::AllExceptMine;
    reset_page_settings(Page::Avatars, &mut s);
    assert_eq!(s.group_titles, GroupTitles::All);
}

#[test]
fn browser_behavior_radio_writes_the_selected_setting() {
    use crate::settings::BrowserBehavior;

    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    assert_eq!(s.browser_behavior, BrowserBehavior::BuiltInForSecondLife);
    let choices = [
        (BrowserBehavior::SystemForAll, aurora_i18n::tr!("ui-options-browser-system-all")),
        (
            BrowserBehavior::BuiltInForSecondLife,
            aurora_i18n::tr!("ui-options-browser-second-life"),
        ),
        (BrowserBehavior::BuiltInForAll, aurora_i18n::tr!("ui-options-browser-internal-all")),
    ];
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Network, 0, Vec::new());
    }
    for (behavior, label) in choices {
        let at = texts.iter().find(|t| t.source == label).expect("browser choice").rect.center();
        for events in click(at) {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Network, 0, events);
        }
        assert_eq!(s.browser_behavior, behavior);
        assert!(r.changed);
    }
}

#[test]
fn keyboard_scale_survives_an_unrelated_preference_change_and_reload() {
    for key in [egui::Key::Plus, egui::Key::Minus] {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        s.snap_windows = !s.snap_windows;
        let expected = if key == egui::Key::Plus { 1.1 } else { 0.9 };
        let events = [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            })
            .collect();
        frames.run(events, |ui| {
            assert!(scale_keyboard(ui.ctx(), &mut s.ui_scale, &mut s.bar_scale));
        });
        frames.ctx.set_zoom_factor(s.ui_scale);
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Layout, 0, Vec::new());
        }
        let label = texts
            .iter()
            .find(|t| t.source == aurora_i18n::tr!("ui-options-snap-windows"))
            .expect("the snap windows preference")
            .rect;
        // Reset a real unrelated preference through its modified-setting dot.
        for events in click(egui::pos2(label.left() - 8.0, label.center().y)) {
            page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Layout, 0, events);
        }
        assert!(r.changed);
        assert_eq!(s.snap_windows, Settings::default().snap_windows);
        // App::frame reapplies the saved scale when any preference changes.
        crate::theme::Theme::default().apply(&frames.ctx, s.font_scale);
        frames.ctx.set_zoom_factor(s.ui_scale);
        page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Layout, 0, Vec::new());
        assert_eq!(s.ui_scale, expected);
        assert_eq!(frames.ctx.zoom_factor(), expected);
        let saved = serde_json::to_string(&s).expect("serialize settings");
        let restored: Settings = serde_json::from_str(&saved).expect("reload settings");
        assert_eq!(restored.ui_scale, expected);
        // the keys move the bars' scale by the same step
        assert_eq!((s.bar_scale, restored.bar_scale), (expected, expected));
    }
}

fn preference_shapes(
    frames: &mut Frames,
    s: &mut Settings,
    st: &mut OptionsUi,
    r: &mut OptionsResult,
    view: (Page, usize, f32),
    events: Vec<egui::Event>,
) -> Vec<egui::Shape> {
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    // the Spelling tab's status line must not follow the checker that
    // other tests load at the same time
    crate::spelling::tests::pin_status(crate::spelling::Status::Ready);
    frames.shapes(events, |ui| {
        ui.set_width(view.2);
        ui.spacing_mut().item_spacing.y = 0.0;
        count(ui, &p, s, &d, st, r);
        let mut cx = Cx::new(ui, p, s, &d, st, r, Mode::Show, "");
        run_page(&mut cx, view.0, Some(view.1));
    })
}

#[test]
fn preference_rows_settle_with_a_scrollbar_at_compact_widths() {
    for (width, height) in [700.0, 740.0, 760.0, 780.0, 800.0, 820.0, 900.0]
        .into_iter()
        .flat_map(|width| [460.0, 500.0, 540.0, 580.0, 620.0].map(move |height| (width, height)))
    {
        let mut frames = Frames::new();
        crate::ui::fonts::apply(&frames.ctx, crate::ui::fonts::INTER);
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let (mut s, d, mut st, mut r) = (
            Settings::default(),
            Settings::default(),
            OptionsUi::default(),
            OptionsResult::default(),
        );
        let mut previous = None;
        let mut previous_text = None;
        for frame in 0..90 {
            let texts = frames.run(Vec::new(), |ui| {
                count(ui, &p, &mut s, &d, &mut st, &mut r);
                page_area(
                    ui,
                    &p,
                    &mut s,
                    &d,
                    &mut st,
                    &mut r,
                    Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height)),
                    false,
                );
            });
            if frame >= 60 {
                if let Some(previous) = &previous {
                    assert!(
                        &st.control_sizes == previous,
                        "rows still reflowing at {width}x{height}, frame {frame}"
                    );
                }
                previous = Some(st.control_sizes.clone());
                let painted: Vec<_> = texts.into_iter().map(|text| (text.source, text.rect)).collect();
                if let Some(previous_text) = &previous_text {
                    assert_eq!(&painted, previous_text, "text still moving at {width}x{height}, frame {frame}");
                }
                previous_text = Some(painted);
            }
        }
    }
}

#[test]
fn rows_after_a_width_change_match_a_fresh_layout() {
    fn texts(shapes: &[egui::Shape], out: &mut Vec<(String, i32, i32)>) {
        for shape in shapes {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos.x.round() as i32, t.pos.y.round() as i32)),
                egui::Shape::Vec(v) => texts(v, out),
                _ => {}
            }
        }
    }
    let layout = |widths: &[f32], page: Page, tab: usize| {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        let mut shapes = Vec::new();
        for &w in widths {
            for _ in 0..6 {
                shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, (page, tab, w), Vec::new());
            }
        }
        let mut out = Vec::new();
        texts(&shapes, &mut out);
        out.sort();
        out
    };
    let mut bad = Vec::new();
    for page in Page::ALL {
        for tab in 0..page.tabs().len() {
            for (from, to) in [(900.0, 420.0), (420.0, 900.0)] {
                if layout(&[from, to], page, tab) != layout(&[to], page, tab) {
                    bad.push(format!("{page:?}/{tab} {from}->{to}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "laid out differently after a width change:\n{}", bad.join("\n"));
}

#[test]
fn graphics_profile_save_has_a_button_face_to_the_right_of_the_list() {
    for width in [420.0, 700.0, 900.0] {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        s.graphics_saved
            .insert("Layout profile".into(), crate::graphics_presets::saved::Saved::capture(&s));
        crate::graphics_presets::saved::select(&mut s, "Layout profile");
        let mut shapes = Vec::new();
        for _ in 0..4 {
            shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, (Page::Graphics, 0, width), Vec::new());
        }
        let text_rect = |label: &str| {
            shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text: {label}"))
        };
        let list = text_rect("Layout profile");
        let save = text_rect(aurora_i18n::tr!("common-save"));
        let save_as = text_rect(aurora_i18n::tr!("graphics-saved-save-as"));
        assert!(save.left() > list.right(), "{width}: Save is right of the list");
        assert!(
            (save.center().y - list.center().y).abs() < 1.0,
            "{width}: Save stays on the list's line"
        );
        assert!(
            save_as.left() > save.right() && save_as.right() <= width,
            "{width}: Save as fits beside Save"
        );
        assert!(
            shapes.iter().any(|shape| matches!(shape, egui::Shape::Rect(face)
                if face.rect.contains_rect(save.expand(1.0)) && face.rect.height() < 30.0 && face.rect.width() < 160.0
            )),
            "{width}: Save has an ordinary padded button face"
        );
    }
}

#[test]
fn parcel_visibility_lists_show_full_names_and_regions_with_separate_remove_controls() {
    use crate::world::parcel_visibility::Entry;
    fn frame(
        frames: &mut Frames,
        s: &mut Settings,
        st: &mut OptionsUi,
        view: (f32, Mode),
        query: &str,
        events: Vec<egui::Event>,
    ) -> (Vec<egui::Shape>, bool) {
        let p = crate::theme::Theme::default().palette();
        let d = Settings::default();
        let mut r = OptionsResult::default();
        let mut changed = false;
        let shapes = frames.shapes(events, |ui| {
            ui.set_width(view.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut cx = Cx::new(ui, p, s, &d, st, &mut r, view.1, query);
            run_page(&mut cx, Page::Graphics, Some(6));
            changed |= cx.changed;
        });
        (shapes, changed)
    }
    fn text<'a>(shapes: &'a [egui::Shape], source: &str) -> &'a egui::epaint::TextShape {
        shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == source => Some(t),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing parcel text: {source}"))
    }
    // a search that finds both parcel lists, whatever the language: the
    // longest text their two headings share ("parcels", 区画…)
    let query = {
        let (a, b) = (
            cx::fold(aurora_i18n::tr!("parcel-visibility-parcels")),
            cx::fold(aurora_i18n::tr!("parcel-visibility-always-visible")),
        );
        let a: Vec<char> = a.chars().collect();
        let mut best = String::new();
        for i in 0..a.len() {
            for j in (i + 1..=a.len()).rev() {
                if j - i <= best.chars().count() {
                    break;
                }
                let part: String = a[i..j].iter().collect();
                if b.contains(&part) {
                    best = part;
                    break;
                }
            }
        }
        best.trim().to_owned()
    };
    assert!(query.chars().count() >= 2, "{query:?}");
    for width in [420.0, 700.0, 900.0] {
        for mode in [Mode::Show, Mode::Search] {
            let mut frames = Frames::new();
            let (mut s, mut st) = (Settings::default(), OptionsUi::default());
            let entries: Vec<_> = (1..=4)
                .map(|i| Entry {
                    region: uuid::Uuid::from_u128(i as u128),
                    local_id: i,
                    name: format!("Northern Aurora Gardens — Observatory, visitor centre and exhibition pavilion {i}"),
                    region_name: format!("Aurora Demonstration Region {i}"),
                })
                .collect();
            s.parcel_visibility.parcels = entries[..2].to_vec();
            s.parcel_visibility.always_visible = entries[2..].to_vec();
            let view = (width, mode);
            let mut shapes = Vec::new();
            for _ in 0..4 {
                shapes = frame(&mut frames, &mut s, &mut st, view, &query, Vec::new()).0;
            }
            let heading_label = aurora_i18n::tr!("parcel-visibility-always-visible");
            let heading = if mode == Mode::Show {
                let filtering = text(&shapes, &aurora_i18n::upper(aurora_i18n::tr!("parcel-visibility-filter"))).pos;
                let scope = text(&shapes, &aurora_i18n::upper(aurora_i18n::tr!("parcel-visibility-parcels"))).pos;
                let exceptions = text(&shapes, &aurora_i18n::upper(heading_label)).pos;
                assert!(filtering.y < scope.y && scope.y < exceptions.y, "three separate sections in order");
                exceptions + egui::vec2(14.0, 0.0)
            } else {
                text(&shapes, heading_label).pos
            };
            let mut remove = None;
            let mut right: Option<f32> = None;
            for entry in &entries {
                let name = text(&shapes, &entry.name);
                let region = text(&shapes, &entry.region_name);
                assert!(
                    !name.galley.elided && !region.galley.elided,
                    "{width}, {mode:?}: names and regions must be readable"
                );
                assert!((name.pos.x - heading.x).abs() < 1.0, "a list uses the width below its heading");
                assert!(region.pos.y >= name.pos.y + name.galley.size().y, "the region has its own line");
                let trash = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        egui::Shape::Rect(r)
                            if (r.rect.width() - 20.0).abs() < 0.1
                                && (r.rect.height() - 20.0).abs() < 0.1
                                && (r.rect.top() - name.pos.y).abs() < 1.0
                                && r.rect.left() > name.pos.x + name.galley.size().x =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .max_by(|a, b| a.right().total_cmp(&b.right()))
                    .expect("a separate remove control to the right of the name");
                assert!(
                    trash.right() - heading.x > width * 0.8,
                    "{width}, {mode:?}: the list spans the page"
                );
                if let Some(right) = right {
                    assert!((trash.right() - right).abs() < 1.0, "remove controls share a right edge");
                }
                right = Some(trash.right());
                if entry == &entries[2] {
                    remove = Some(trash.center());
                }
            }
            let mut changed = false;
            for events in click(remove.expect("remove the first always-visible entry")) {
                changed |= frame(&mut frames, &mut s, &mut st, view, &query, events).1;
            }
            assert!(changed, "removing a parcel must save the preference");
            assert_eq!(s.parcel_visibility.always_visible, entries[3..]);
            assert_eq!(s.parcel_visibility.parcels, entries[..2], "removal belongs to its own list");
        }
    }
}

/// The full painted rails, excluding the shorter accent fills and handles.
fn slider_rails(frames: &Frames, shapes: &[egui::Shape]) -> Vec<egui::Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(r)
                if [
                    (r.rect.width() - SLIDER_W).abs(),
                    (r.rect.width() - (SLIDER_W - 30.0)).abs(),
                    (r.rect.width() - (SLIDER_W + 40.0)).abs(),
                ]
                .into_iter()
                .any(|delta| delta < 1.0)
                    && r.rect.height() < 12.0
                    && r.fill == frames.ctx.style_of(frames.ctx.theme()).visuals.widgets.inactive.bg_fill =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn preference_slider_rails_stay_in_place_when_values_change() {
    for width in [420.0, 700.0, 900.0] {
        for (page, tab) in [
            (Page::Chat, 4),
            (Page::Graphics, 0),
            (Page::Graphics, 5),
            (Page::Network, 0),
            (Page::Sound, 0),
        ] {
            let mut frames = Frames::new();
            let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
            s.fps_cap = true;
            s.background_fps_cap = true;
            let view = (page, tab, width);
            let mut shapes = Vec::new();
            for _ in 0..3 {
                shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, Vec::new());
            }
            let rails = slider_rails(&frames, &shapes);
            assert!(!rails.is_empty(), "{page:?}/{tab} paints sliders");
            for minutes in [1, 20, 59, 0] {
                s.autoresponse.away_after_minutes = minutes;
                s.autoresponse.quit_after_away_minutes = minutes;
                s.draw_distance = if minutes == 1 { 16.0 } else { 512.0 };
                s.lod_factor = if minutes == 1 { 0.5 } else { 4.0 };
                s.max_particles = if minutes == 1 { 1 } else { 8000 };
                s.loading_avatars = if minutes == 1 { 0 } else { 2 };
                s.fps_limit = if minutes == 1 { 9 } else { 144 };
                s.background_fps_limit = if minutes == 1 { 9 } else { 100 };
                s.bandwidth_kbps = if minutes == 1 { 50 } else { 20000 };
                s.cache_size_mb = if minutes == 1 { 512 } else { 32768 };
                s.audio.volume.fill(minutes as f32 / 60.0);
                for _ in 0..3 {
                    shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, Vec::new());
                    assert_eq!(
                        slider_rails(&frames, &shapes),
                        rails,
                        "{page:?}/{tab}, {width} points, value {minutes}"
                    );
                    for rail in &rails {
                        for shape in &shapes {
                            if let egui::Shape::Text(t) = shape {
                                let text = egui::Rect::from_min_size(t.pos, t.galley.size());
                                assert!(!text.intersects(*rail), "{page:?}/{tab}: text overlaps a rail at {width} points");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_volume_sliders_line_up() {
    // the master has no enable box: its slider used to start one box
    // further right than the channels' (#463)
    for font in [crate::ui::fonts::INTER, crate::ui::fonts::OPEN_DYSLEXIC] {
        for scale in [1.0, 1.25] {
            for perceptual in [false, true] {
                let mut frames = Frames::new();
                crate::ui::fonts::apply(&frames.ctx, font);
                frames.ctx.set_zoom_factor(scale);
                let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
                s.audio.perceptual_volume = perceptual;
                let view = (Page::Sound, 0, 700.0);
                let mut shapes = Vec::new();
                for _ in 0..3 {
                    shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, Vec::new());
                }
                let rails: Vec<egui::Rect> = slider_rails(&frames, &shapes)
                    .into_iter()
                    .filter(|rail| (rail.width() - (SLIDER_W + 40.0)).abs() < 1.0)
                    .collect();
                let case = format!("{font}, scale {scale}, perceptual {perceptual}");
                assert_eq!(rails.len(), crate::settings::audio_channels().len(), "{case}: one rail per channel");
                for rail in &rails[1..] {
                    assert!((rail.left() - rails[0].left()).abs() <= 0.5, "{case}: {rails:?}");
                    assert!((rail.right() - rails[0].right()).abs() <= 0.5, "{case}: {rail:?} vs {:?}", rails[0]);
                }
            }
        }
    }
}

#[test]
fn away_slider_rails_stay_in_place_during_typing_and_pointer_changes() {
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let view = (Page::Chat, 4, 900.0);
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, Vec::new());
    }
    let rails = slider_rails(&frames, &shapes);
    assert_eq!(rails.len(), 2);
    for (index, rail) in rails.iter().enumerate() {
        let field = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t)
                    if t.galley.text() == aurora_i18n::tr!("ui-options-away-disabled")
                        && (t.pos.y + t.galley.size().y / 2.0 - rail.center().y).abs() < 8.0 =>
                {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("the disabled value beside this rail");
        for events in click(field).into_iter().chain([vec![egui::Event::Text("20".to_owned())]]) {
            shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, events);
            assert_eq!(slider_rails(&frames, &shapes), rails, "typing must not move either rail");
        }
        let value = |s: &Settings| match index {
            0 => s.autoresponse.away_after_minutes,
            _ => s.autoresponse.quit_after_away_minutes,
        };
        assert_eq!(value(&s), 20, "the number is editable");
        for at in [rail.center(), egui::pos2(rail.left() + 1.0, rail.center().y)] {
            for events in click(at) {
                shapes = preference_shapes(&mut frames, &mut s, &mut st, &mut r, view, events);
                assert_eq!(slider_rails(&frames, &shapes), rails, "pointer changes must not move either rail");
            }
        }
        assert_eq!(value(&s), 0, "the pointer can restore Disabled");
    }
}

#[test]
fn the_conversations_choice_switches_the_style() {
    use crate::settings::ChatStyle;
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Aurora, 0, Vec::new());
    }
    for (label, style) in [
        (aurora_i18n::tr!("ui-options-aurora-compact"), ChatStyle::Compact),
        (aurora_i18n::tr!("ui-options-aurora-bubbles"), ChatStyle::Bubbles),
        (aurora_i18n::tr!("ui-options-aurora-lines"), ChatStyle::Legacy),
        (aurora_i18n::tr!("ui-options-aurora-workspace"), ChatStyle::Aurora),
    ] {
        let at = texts
            .iter()
            .find(|t| t.source == label)
            .unwrap_or_else(|| panic!("{label} is painted"))
            .rect
            .center();
        for events in click(at) {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Aurora, 0, events);
        }
        assert_eq!(s.chat_style, style, "{label}");
        assert!(r.changed, "{label} is saved");
    }
}

/// The button under frame generation's line: the limit goes to the number
/// it names, and stays on.
#[test]
fn the_frame_generation_button_sets_the_limit_it_names() {
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let (p, d) = (crate::theme::Theme::default().palette(), Settings::default());
    assert_eq!((s.fps_cap, s.fps_limit), (true, 60));
    let label = aurora_i18n::tr!("ui-options-dlss-fg-limit-button", fps = 240);
    assert!(label.contains("240"), "{label}");
    let mut frame = |events, s: &mut Settings| {
        let texts = frames.run(events, |ui| {
            ui.set_width(700.0);
            let mut cx = Cx::new(ui, p, s, &d, &mut st, &mut r, Mode::Show, "");
            cx.group("NVIDIA DLSS", |cx| pages::graphics::fg_limit_row(cx, 240));
            let changed = cx.changed;
            drop(cx);
            r.changed |= changed;
        });
        (texts, r.changed)
    };
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(Vec::new(), &mut s).0;
    }
    let at = texts.iter().find(|t| t.source == label).expect("the button").rect.center();
    let mut changed = false;
    for events in click(at) {
        changed = frame(events, &mut s).1;
    }
    assert_eq!((s.fps_cap, s.fps_limit), (true, 240));
    assert!(changed, "saved");
}

#[test]
fn the_dot_of_a_modified_row_puts_it_back() {
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    s.chat_timestamps_nearby = !s.chat_timestamps_nearby;
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Chat, 0, Vec::new());
    }
    let label = texts
        .iter()
        .find(|t| t.source == aurora_i18n::tr!("ui-options-show-time"))
        .expect("the row of the time")
        .rect;
    // the dot sits in the gutter left of the label
    let dot = egui::pos2(label.left() - 8.0, label.center().y);
    for events in click(dot) {
        page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Chat, 0, events);
    }
    assert_eq!(s.chat_timestamps_nearby, Settings::default().chat_timestamps_nearby);
    assert!(r.changed);
}

#[test]
fn the_cog_shows_the_rows_behind_it() {
    let mut frames = Frames::new();
    // The test paints the entire Quality tab without the preferences
    // window's scroll area. Keep the physics detail row in the viewport.
    frames.screen_size.y = 1400.0;
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let detail = aurora_i18n::tr!("ui-options-avatar-physics-detail");
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, 0, Vec::new());
    }
    assert!(!texts.iter().any(|t| t.source == detail), "behind its cog at first");
    // the cog shows the number of its rows, right of the label
    let row = texts
        .iter()
        .find(|t| t.source == aurora_i18n::tr!("ui-options-avatar-physics"))
        .expect("the physics row")
        .rect;
    let cog = texts
        .iter()
        .find(|t| t.source == "1" && (t.rect.center().y - row.center().y).abs() < 6.0 && t.rect.left() > row.right())
        .expect("its cog")
        .rect;
    for events in click(cog.center() - egui::vec2(6.0, 0.0)) {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, 0, events);
    }
    for _ in 0..2 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, 0, Vec::new());
    }
    assert!(texts.iter().any(|t| t.source == detail), "shown once the cog is open");
}

#[test]
fn the_frame_rate_limits_show_under_their_switches() {
    // no cog to open: the limits are what their switches are turned on for
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, 5, Vec::new());
    }
    for (switch, limit) in [
        (
            aurora_i18n::tr!("extra-limit-frame-rate"),
            aurora_i18n::tr!("ui-options-frame-limit"),
        ),
        (
            aurora_i18n::tr!("ui-options-limit-when-unfocused"),
            aurora_i18n::tr!("ui-options-frame-limit-unfocused"),
        ),
    ] {
        let switch = texts.iter().find(|t| t.source == switch).expect("the switch").rect;
        // in English the unfocused limit has its switch's name: look below it
        assert!(
            texts.iter().any(|t| t.source == limit && t.rect.top() > switch.bottom()),
            "its limit, shown at once under its switch"
        );
        assert!(
            !texts
                .iter()
                .any(|t| t.source == "1" && (t.rect.center().y - switch.center().y).abs() < 6.0),
            "no cog on the switch"
        );
    }
}

#[test]
fn the_name_colors_wait_for_their_switch() {
    // the cog of the colours by relation is dimmed and its rows greyed
    // while the switch is off
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    assert!(s.colors.relation_names && !s.classic_name_tags);
    s.colors.relation_names = false;
    let id = egui::Id::unique((
        "preferences-row",
        Page::Avatars,
        aurora_i18n::tr!("ui-options-name-tag-color"),
        "",
        aurora_i18n::tr!("ui-options-names-by-relation"),
    ));
    run_ui(&ctx, egui::RawInput::default(), |ui| count(ui, &p, &mut s, &d, &mut st, &mut r));
    assert_eq!(st.subs.get(&id), Some(&(4, true)), "four colours, greyed");
    s.colors.relation_names = true;
    run_ui(&ctx, egui::RawInput::default(), |ui| count(ui, &p, &mut s, &d, &mut st, &mut r));
    assert_eq!(st.subs.get(&id), Some(&(4, false)));
}

#[test]
fn preferences_keep_their_height_when_text_size_changes() {
    let theme = crate::theme::Theme::default();
    let p = theme.palette();
    for small in [false, true] {
        let ctx = egui::Context::default();
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::INTER);
        theme.apply(&ctx, 1.0);
        let mut settings = Settings::default();
        let mut state = OptionsUi {
            page: Page::Appearance,
            system_fonts: Some(Vec::new()),
            ..Default::default()
        };
        let mut open = true;
        let mut frame = 0;
        let mut draw = |ctx: &egui::Context, state: &mut OptionsUi, settings: &mut Settings| {
            frame += 1;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |_| {
                    show(ctx, &p, &Icons::default(), settings, state, &mut open);
                },
            );
            output.textures_delta.clear();
            ctx.memory(|memory| memory.area_rect(egui::Id::unique(WINDOW)))
                .expect("preferences")
        };
        for _ in 0..12 {
            draw(&ctx, &mut state, &mut settings);
        }
        if small {
            crate::ui::widgets::size_floater(&ctx, WINDOW, Vec2::new(780.0, 440.0));
            for _ in 0..12 {
                draw(&ctx, &mut state, &mut settings);
            }
        }
        let initial = draw(&ctx, &mut state, &mut settings);
        for (page, query) in [
            (Page::Appearance, ""),
            (Page::Shortcuts, ""),
            (Page::Aurora, ""),
            (Page::Graphics, "ombre"),
        ] {
            state.page = page;
            state.query = query.to_owned();
            for scale in [1.0, 1.2, 1.4, 2.0, 0.8, 1.0] {
                settings.font_scale = scale;
                theme.apply(&ctx, scale);
                for _ in 0..30 {
                    let rect = draw(&ctx, &mut state, &mut settings);
                    assert!(
                        (rect.height() - initial.height()).abs() < 0.5 && (rect.width() - initial.width()).abs() < 0.5,
                        "small={small} page={page:?} scale={scale}: {initial:?} -> {rect:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn system_font_popup_width_stays_fixed_across_ui_scales() {
    let theme = crate::theme::Theme::default();
    let mut widths = Vec::new();
    for font_scale in [1.0, 1.25, 1.5] {
        for pixels_per_point in [1.0, 1.25, 1.5] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let p = theme.palette();
            theme.apply(&ctx, font_scale);
            ctx.set_pixels_per_point(pixels_per_point);
            let mut settings = Settings::default();
            let mut state = OptionsUi {
                page: Page::Appearance,
                demo_font_list: Some(false),
                system_fonts: Some(
                    (0..40)
                        .map(|n| crate::ui::fonts::SystemFont {
                            name: format!("System font {n:02} with a very long sample name"),
                            path: std::path::PathBuf::from(format!("/font/{n}")),
                        })
                        .collect(),
                ),
                ..Default::default()
            };
            let mut open = true;
            for _ in 0..120 {
                frames.run(Vec::new(), |ui| {
                    show(ui.ctx(), &p, &Icons::default(), &mut settings, &mut state, &mut open);
                });
                let id = ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique("font-list-popup-test-id")));
                let popup = ctx.memory(|m| id.and_then(|id| m.area_rect(id))).expect("font popup area");
                widths.push((font_scale, pixels_per_point, popup.width()));
            }
        }
    }
    for group in widths.as_chunks::<120>().0 {
        let first = group[2].2;
        assert!(
            group[3..].iter().all(|(_, _, width)| (width - first).abs() < 0.5),
            "popup grew at font scale {:?}, pixels per point {:?}: {:?} -> {:?}",
            group[0].0,
            group[0].1,
            group[2].2,
            group[119].2
        );
    }
}

#[test]
fn the_content_ratings_follow_the_account() {
    use aurora_net::search::{AgentAccess, SIM_ACCESS_ADULT, SIM_ACCESS_MATURE, SIM_ACCESS_PG};
    let ratings = |max| {
        maturity_choices(AgentAccess { max, preferred: max })
            .into_iter()
            .map(|(m, _)| m)
            .collect::<Vec<_>>()
    };
    assert_eq!(ratings(SIM_ACCESS_ADULT), [SIM_ACCESS_ADULT, SIM_ACCESS_MATURE, SIM_ACCESS_PG]);
    // not adult: no "Adult"; below Moderate: no choice at all
    assert_eq!(ratings(SIM_ACCESS_MATURE), [SIM_ACCESS_MATURE, SIM_ACCESS_PG]);
    assert!(ratings(SIM_ACCESS_PG).is_empty());
}

#[test]
fn hud_modifier_alone_waits_for_release_but_a_combination_captures_its_key() {
    let mut ui = OptionsUi {
        capture: Some(Capture::Binding(Action::HudDrag, 1)),
        ..Default::default()
    };
    assert_eq!(ui.capture_key(KeyCode::ControlRight, true, false), None);
    assert_eq!(
        ui.capture_key(KeyCode::ControlRight, false, false),
        Some(Some(Input::key(KeyCode::ControlRight)))
    );
    ui.take_capture();
    ui.capture = Some(Capture::Binding(Action::HudDrag, 0));
    assert_eq!(ui.capture_key(KeyCode::ControlLeft, true, false), None);
    assert_eq!(ui.capture_key(KeyCode::KeyB, true, false), Some(Some(Input::key(KeyCode::KeyB))));
    ui.take_capture();
    assert_eq!(ui.capture_key(KeyCode::ControlLeft, false, false), None);
}

#[test]
fn ordinary_capture_still_ignores_modifier_keys_and_escape_cancels() {
    let mut ui = OptionsUi {
        capture: Some(Capture::Binding(Action::Inventory, 0)),
        ..Default::default()
    };
    assert_eq!(ui.capture_key(KeyCode::ControlLeft, true, false), None);
    assert_eq!(ui.capture_key(KeyCode::ControlLeft, false, false), None);
    assert_eq!(ui.capture_key(KeyCode::KeyI, true, true), None);
    assert_eq!(ui.capture_key(KeyCode::KeyI, true, false), Some(Some(Input::key(KeyCode::KeyI))));
    assert_eq!(ui.capture_key(KeyCode::Escape, true, false), Some(None));
}

#[test]
fn the_demo_opens_the_page_asked() {
    let mut st = OptionsUi::default();
    demo(&mut st, "chat/2");
    assert_eq!((st.page, st.tab), (Page::Chat, 2));
    demo(&mut st, "0:tonemap");
    assert_eq!(st.page, Page::Graphics);
    assert!(st.reveal.is_some_and(|(page, tab, _)| page == Page::Graphics && tab == 4));
    demo(&mut st, "graphics/4:reflex");
    assert!(st.reveal.is_some_and(|(page, tab, _)| page == Page::Graphics && tab == 4));
    demo(&mut st, "graphics:search=ombre");
    assert_eq!(st.query, "ombre");
    demo(&mut st, "7:voice");
    assert_eq!((st.page, st.tab), (Page::Sound, 2));
}

/// The confirmation of a restore, with `untick` clicked first, then its
/// "Restore" button: the settings in the end, and what the app is asked.
fn confirm_restore(s: &mut Settings, untick: Option<&str>) -> Option<backup::Restored> {
    use crate::settings::backup::Backup;
    let other = Settings {
        draw_distance: 300.0,
        window_width: 640,
        ..Settings::default()
    };
    let backup = Backup::parse(&Backup::new(&other, Some("layout".into())).to_bytes().unwrap()).unwrap();
    let mut st = OptionsUi {
        restore: Some(backup::Pending::new(backup, None)),
        ..Default::default()
    };
    let mut r = OptionsResult::default();
    let p = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    let mut frame = |s: &mut Settings, st: &mut OptionsUi, r: &mut OptionsResult, events| {
        frames.run(events, |ui| backup::restore_modal(ui.ctx(), &p, s, st, r, true))
    };
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(s, &mut st, &mut r, Vec::new());
    }
    for label in untick.into_iter().chain([aurora_i18n::tr!("ui-options-backup-restore-confirm")]) {
        let at = texts
            .iter()
            .find(|t| t.source == label)
            .unwrap_or_else(|| panic!("{label} is painted"))
            .rect
            .center();
        for events in click(at) {
            texts = frame(s, &mut st, &mut r, events);
        }
    }
    assert!(st.restore.is_none(), "the confirmation closes");
    r.restored
}

#[test]
fn a_restore_confirmed_takes_the_backup_and_keeps_this_pc() {
    let mut s = Settings {
        window_width: 1234,
        ..Default::default()
    };
    let restored = confirm_restore(&mut s, None).expect("the app is asked for the rest");
    assert_eq!(s.draw_distance, 300.0);
    assert_eq!(s.window_width, 1234, "this PC's window");
    assert!(restored.parts.settings && restored.parts.layout);
}

#[test]
fn a_part_unticked_is_not_restored() {
    let mut s = Settings::default();
    let restored = confirm_restore(&mut s, Some(aurora_i18n::tr!("ui-options-backup-part-settings"))).expect("the layout is");
    assert_eq!(s.draw_distance, Settings::default().draw_distance);
    assert!(!restored.parts.settings && restored.parts.layout);
}

/// Graphics › Fluidity › Graphics card (#894): the startup notice shows
/// under the group's title, in the user's words, only when there is one.
#[test]
fn the_graphics_card_group_shows_the_startup_notice() {
    use aurora_render::adapter_choice::Notice;
    let fluidity = 5;
    let no_discrete = aurora_i18n::tr!("ui-options-graphics-card-no-discrete").to_string();
    let cannot_present = aurora_i18n::tr!("ui-options-graphics-card-cannot-present").to_string();
    let group = aurora_i18n::tr!("ui-options-graphics-card-choice").to_string();
    for (notice, shown) in [
        (Some(Notice::NoDiscrete), Some(&no_discrete)),
        (Some(Notice::DiscreteCannotPresent), Some(&cannot_present)),
        (None, None),
    ] {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        st.gpus = vec!["Intel(R) UHD Graphics".into(), "NVIDIA GeForce RTX 3060".into()];
        st.gpu_in_use = "Intel(R) UHD Graphics".into();
        st.gpu_notice = notice;
        let mut texts = Vec::new();
        for _ in 0..2 {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, fluidity, Vec::new());
        }
        let shows = |text: &str| texts.iter().any(|t| t.source == text);
        assert!(shows(&group), "the card choice is on the Fluidity tab");
        for text in [&no_discrete, &cannot_present] {
            assert_eq!(shows(text), shown == Some(text), "{text} with {notice:?}");
        }
    }
}

/// Graphics › Fluidity › Graphics card (#3740): a software renderer drawing
/// is said in place of the hybrid PC notice, with the card that could not
/// be opened and why.
#[test]
fn the_graphics_card_group_says_a_software_renderer_draws() {
    use aurora_render::adapter_choice::{Notice, Software};
    let fluidity = 5;
    let failed = Software::Failed {
        gpu: "Intel(R) HD Graphics 5500 (BDW GT2)".into(),
        why: "the GPU driver lacks descriptor indexing".into(),
    };
    let says = crate::ui::login::software_notice::text(&failed);
    let why = crate::ui::login::software_notice::reason(&failed).expect("a reason");
    let no_discrete = aurora_i18n::tr!("ui-options-graphics-card-no-discrete").to_string();
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    st.gpus = vec!["llvmpipe (LLVM 19.1.7, 256 bits)".into()];
    st.gpu_in_use = "llvmpipe (LLVM 19.1.7, 256 bits)".into();
    st.gpu_notice = Some(Notice::NoDiscrete);
    st.gpu_software = Some(failed);
    let mut texts = Vec::new();
    for _ in 0..2 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, fluidity, Vec::new());
    }
    let shows = |text: &str| texts.iter().any(|t| t.source == text);
    assert!(shows(&says), "the software renderer note");
    assert!(shows(&why), "the reason the card could not be opened");
    assert!(!shows(&no_discrete), "not the hybrid PC notice as well");
}

/// Graphics › Light › Ray tracing: the rows are there whatever the graphics
/// card, and the reason it cannot trace shows under the group's title, only
/// when there is one.
#[test]
fn the_ray_tracing_group_says_why_the_card_cannot_trace() {
    use aurora_render::RayTracingSupport as Support;
    let tab = 7;
    let unsupported = aurora_i18n::tr!("ui-options-ray-tracing-unsupported").to_string();
    let vr = aurora_i18n::tr!("ui-options-ray-tracing-vr").to_string();
    let row = aurora_i18n::tr!("ui-options-ray-traced-shadows").to_string();
    for (support, shown) in [
        (Support::Unsupported, Some(&unsupported)),
        (Support::Vr, Some(&vr)),
        (Support::NotOpened, None),
        (Support::Ready, None),
    ] {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        st.ray_tracing = support;
        let mut texts = Vec::new();
        for _ in 0..2 {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Graphics, tab, Vec::new());
        }
        let shows = |text: &str| texts.iter().any(|t| t.source == text);
        assert!(shows(&row), "the ray tracing row is on the Ray tracing tab with {support:?}");
        for text in [&unsupported, &vr] {
            assert_eq!(shows(text), shown == Some(text), "{text} with {support:?}");
        }
        // nothing traced by default, and nothing here changes it
        assert_eq!(s.ray_tracing, crate::settings::RayTracingSettings::OFF);
    }
    // found by the words people type, its options behind the cog too
    let mut s = Settings::default();
    assert!(counts(&mut s, "raytracing").hits(Page::Graphics) >= 1);
    s.ray_tracing.reflections = true;
    assert_eq!(counts(&mut s, "").modified(Page::Graphics), 1);
}

/// Deluxe (RT) is out of reach, with the Ray tracing tab's reason, where the
/// card cannot trace; elsewhere it can be chosen.
#[test]
fn deluxe_rt_says_why_the_card_cannot_take_it() {
    use aurora_render::RayTracingSupport as Support;
    assert_eq!(
        super::deluxe_rt_blocked(Support::Unsupported),
        Some(aurora_i18n::tr!("ui-options-ray-tracing-unsupported"))
    );
    assert_eq!(
        super::deluxe_rt_blocked(Support::Vr),
        Some(aurora_i18n::tr!("ui-options-ray-tracing-vr"))
    );
    assert_eq!(super::deluxe_rt_blocked(Support::Ready), None);
    assert_eq!(super::deluxe_rt_blocked(Support::NotOpened), None);
}

/// Accessibility gathers rows of other pages: each one is drawn there, and
/// only there besides its own page (the search and the counts keep it on
/// its page).
#[test]
fn the_accessibility_page_shows_the_settings_of_other_pages() {
    use aurora_i18n::tr;
    let mut frames = Frames::new();
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Accessibility, 0, Vec::new());
    }
    let shows = |key: &str| texts.iter().any(|t| t.source == key);
    for key in [
        tr!("ui-options-window-scale"),
        tr!("ui-options-bar-scale"),
        tr!("ui-options-text-size"),
        tr!("ui-options-bundled-fonts"),
        tr!("ui-options-high-contrast"),
        tr!("ui-options-disable-glass"),
        tr!("ui-options-name-distance"),
        tr!("ui-options-accent-color"),
        tr!("ui-options-surface-color"),
        tr!("ui-options-text-color"),
        tr!("ui-options-teal-color"),
        tr!("ui-options-color-vision"),
        tr!("ui-options-chat-bubble-duration"),
        tr!("ui-options-toast-duration"),
        tr!("ui-options-reduce-motion"),
        tr!("ui-options-flash-unread"),
        tr!("ui-options-dof-enable"),
        tr!("ui-options-perceptual-volume"),
        tr!("ui-options-interface-sounds"),
        tr!("voice-show-visualizers"),
        tr!("ui-options-video-subtitles"),
        tr!("ui-options-hover-tips-show"),
        tr!("ui-options-hover-tips-delay"),
        tr!("inventory-hover-tooltips"),
        tr!("inventory-hover-pictures"),
    ] {
        assert!(shows(key), "{key} on Accessibility");
    }
    // the other rows of those pages stay on them
    for key in [
        tr!("ui-options-system-fonts"),
        tr!("ui-options-show-time"),
        tr!("ui-options-dof-edit"),
        tr!("voice-show-self"),
        tr!("ui-options-all-interface-colors"),
        tr!("ui-options-hover-tips-land"),
        tr!("inventory-folder-colors"),
    ] {
        assert!(!shows(key), "{key} stays on its page");
    }

    // a setting keeps one page for the search and the modified counts
    s.font_scale = 1.2;
    s.audio.perceptual_volume = !s.audio.perceptual_volume;
    let c = counts(&mut s, "");
    assert_eq!(c.modified(Page::Accessibility), 0);
    assert_eq!(c.modified(Page::Appearance), 1);
    assert_eq!(c.modified(Page::Sound), 1);
    let found = counts(&mut s, &cx::fold(tr!("ui-options-text-size")));
    assert_eq!(found.hits(Page::Accessibility), 0);
    assert!(found.hits(Page::Appearance) >= 1);
}

/// A highlight too dark for the windows is drawn lighter: the page says so,
/// and says nothing of one that reads as chosen.
#[test]
fn the_page_says_when_the_highlight_colour_was_moved() {
    let note = aurora_i18n::tr!("ui-options-interface-colors-teal-adjusted");
    for (teal, moved) in [(None, false), (Some([244, 114, 182, 255]), false), (Some([30, 58, 138, 255]), true)] {
        let mut frames = Frames::new();
        let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
        s.interface_colors.teal = teal;
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Appearance, 2, Vec::new());
        }
        assert_eq!(texts.iter().any(|t| t.source == note), moved, "{teal:?}");
    }
}

/// A row shown on Accessibility edits its page's setting: its modified dot
/// puts that setting back, and the page's reset leaves it to its page.
#[test]
fn a_borrowed_row_edits_the_setting_of_its_page() {
    let mut frames = Frames::new();
    // the whole page, its two scales included, without the window's scroll area
    frames.screen_size.y = 1400.0;
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    s.flash_unread_conversations = !s.flash_unread_conversations;
    s.audio.perceptual_volume = !s.audio.perceptual_volume;
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Accessibility, 0, Vec::new());
    }
    for key in [
        aurora_i18n::tr!("ui-options-flash-unread"),
        aurora_i18n::tr!("ui-options-perceptual-volume"),
    ] {
        let label = texts
            .iter()
            .find(|t| t.source == key)
            .unwrap_or_else(|| panic!("the row {key}"))
            .rect;
        for events in click(egui::pos2(label.left() - 8.0, label.center().y)) {
            texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Accessibility, 0, events);
        }
    }
    let d = Settings::default();
    assert_eq!(s.flash_unread_conversations, d.flash_unread_conversations);
    assert_eq!(s.audio.perceptual_volume, d.audio.perceptual_volume);
    assert!(r.changed);

    // the Accessibility reset puts back its own rows only
    s.font_scale = 1.2;
    s.reduce_motion = true;
    s.disable_glass = true;
    reset_page_settings(Page::Accessibility, &mut s);
    assert!(!s.reduce_motion);
    assert!(!s.disable_glass);
    assert_eq!(s.font_scale, 1.2, "the text size is reset with Appearance");
}

/// Preferences › Build gathers the Build window's construction settings and
/// the script editor's in its tabs. The working toggles stay in the Build
/// window, and the script rows of Chat and Confirmations keep their page.
#[test]
fn the_build_page_gathers_the_construction_and_script_settings() {
    let paths = collected();
    let on = |page: Page, path: &str| paths.iter().any(|(p, s)| *p == page && s == path);
    assert_eq!(Page::Build.tabs().len(), 3);
    for path in [
        "build.limit_select_distance",
        "build.max_select_distance",
        "build.limit_drag_distance",
        "build.max_drag_distance",
        "build.select_owned_only",
        "build.gizmo_scale",
        "build.grid_resolution",
        "build.shift_click",
        "build.keep_tool",
        "script_editor.font_size",
        "script_editor.preprocessor",
        "script_editor.include_directory",
        "script_editor.external_editor",
        "script_editor.websocket_port",
    ] {
        assert!(on(Page::Build, path), "`{path}` on Build");
    }
    // working toggles, and the probes the Second Life viewer and Firestorm
    // turn off at each start
    for path in ["build.select_probes", "build.edit_linked", "build.snap"] {
        assert!(!paths.iter().any(|(_, s)| s == path), "`{path}` stays in the Build window");
    }
    for path in ["script_errors_in_chat", "script_dialog_limit"] {
        assert!(on(Page::Chat, path), "`{path}` keeps its page");
    }
    assert!(on(Page::Confirmations, "script_count_alert"));

    // the page's reset puts its three tabs back, not the borrowed rows
    let d = Settings::default();
    let mut s = Settings::default();
    s.build.limit_select_distance = !d.build.limit_select_distance;
    s.build.max_drag_distance = 5.0;
    s.script_editor.websocket_sync = !d.script_editor.websocket_sync;
    s.script_errors_in_chat = !d.script_errors_in_chat;
    reset_page_settings(Page::Build, &mut s);
    assert_eq!(s.build.limit_select_distance, d.build.limit_select_distance);
    assert_eq!(s.build.max_drag_distance, d.build.max_drag_distance);
    assert_eq!(s.script_editor.websocket_sync, d.script_editor.websocket_sync);
    assert_ne!(s.script_errors_in_chat, d.script_errors_in_chat, "reset with Chat");
}

/// The Scripts tab of Preferences › Build shows the editor's settings and
/// the script rows of Chat and Confirmations, not their other rows.
#[test]
fn the_build_scripts_tab_shows_the_script_rows_of_other_pages() {
    use aurora_i18n::tr;
    let mut frames = Frames::new();
    frames.screen_size.y = 1400.0;
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(
            &mut frames,
            &mut s,
            &mut st,
            &mut r,
            Page::Build,
            pages::build::SCRIPTS_TAB,
            Vec::new(),
        );
    }
    let shows = |key: &str| texts.iter().any(|t| t.source == key);
    for key in [
        tr!("script-preferences-font-size"),
        tr!("script-preferences-preprocessor"),
        tr!("script-preferences-websocket"),
        tr!("ui-options-script-errors-in-chat"),
        tr!("ui-options-script-dialog-limit"),
        tr!("ui-options-script-count-alert"),
    ] {
        assert!(shows(key), "{key} on Build › Scripts");
    }
    assert!(!shows(tr!("ui-options-gifs-show")), "the other Chat rows stay on Chat");
}

/// Confirmations lists every "don't ask / don't show again" answer, as the
/// Legacy Viewer's Alerts tab: the questions of other pages (their own
/// rows, counted on their page) and the warnings with no page of their
/// own, which come back from there.
#[test]
fn the_confirmations_page_lists_every_question_and_warning() {
    use aurora_i18n::tr;
    let mut frames = Frames::new();
    // This fixture draws the entire page without the preferences window's scroll area.
    frames.screen_size.y = 1400.0;
    let (mut s, mut st, mut r) = (Settings::default(), OptionsUi::default(), OptionsResult::default());
    s.gpu_driver_dismissed = "32.0.15.6094".into();
    s.debug_settings_warning_ignored = true;
    s.fly_override_warned = true;
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Confirmations, 0, Vec::new());
    }
    let shows = |key: &str| texts.iter().any(|t| t.source == key);
    for key in [
        tr!("ui-chat-confirm-close-all-ims"),
        tr!("task-transfer-warn-move"),
        tr!("task-transfer-warn-scripted"),
        tr!("ui-options-confirm-no-transfer-settings"),
        tr!("ui-options-warn-before-external-links"),
        tr!("ui-options-group-snooze-ask"),
        tr!("ui-options-confirm-hide-interface"),
        tr!("poser-confirm-close"),
        tr!("ui-options-debug-settings-warning"),
        tr!("ui-options-fly-override-caution"),
        tr!("ui-options-driver-warning"),
        tr!("ui-options-skipped-update"),
        tr!("ui-options-warn-live-preview"),
        "32.0.15.6094",
    ] {
        assert!(shows(key), "{key} on Confirmations");
    }

    // the dismissals count as changes of this page, the borrowed rows on theirs
    s.warn_external_links = false;
    let c = counts(&mut s, "");
    assert_eq!(c.modified(Page::Confirmations), 3);
    assert_eq!(c.modified(Page::Protections), 1);
    let found = counts(&mut s, &cx::fold(tr!("ui-options-warn-before-external-links")));
    assert_eq!(found.hits(Page::Confirmations), 0);

    // "Show again" (the nearest to its row's label) brings the driver
    // warning back
    let label = |texts: &[crate::ui::widgets::elide_tests::Text], key: &str| {
        texts
            .iter()
            .find(|t| t.source == key)
            .unwrap_or_else(|| panic!("the row {key}"))
            .rect
    };
    let driver = label(&texts, tr!("ui-options-driver-warning"));
    let again = texts
        .iter()
        .filter(|t| t.source == tr!("ui-options-show-again"))
        .min_by(|a, b| {
            a.rect
                .center()
                .distance(driver.center())
                .total_cmp(&b.rect.center().distance(driver.center()))
        })
        .expect("a Show again button")
        .rect;
    assert!(again.bottom() < frames.screen_size.y, "the button is on the test screen");
    for events in click(again.center()) {
        page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Confirmations, 0, events);
    }
    assert!(s.gpu_driver_dismissed.is_empty());
    assert!(r.changed);
    texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Confirmations, 0, Vec::new());
    assert!(!texts.iter().any(|t| t.source == "32.0.15.6094"));

    // the page's reset brings back its own warnings, not the borrowed rows
    reset_page_settings(Page::Confirmations, &mut s);
    assert!(!s.debug_settings_warning_ignored && !s.fly_override_warned);
    assert!(!s.warn_external_links, "the link warning is reset with Protections");
}

#[test]
fn the_weather_lives_in_its_own_window_only() {
    // every weather setting is in the Aurora Weather window: Preferences
    // has none of them, so that each is set in one place
    let paths = collected();
    let rows: Vec<_> = paths.iter().filter(|(_, p)| p.starts_with("weather.")).collect();
    assert!(rows.is_empty(), "weather rows in Preferences: {rows:?}");
}

#[test]
fn a_search_for_the_disk_cache_lists_its_size_and_usage() {
    // the group's title is not searched: the size and usage rows carry it
    // as a keyword, so a search for the cache lists them (#6533); in the
    // interface's language (the tests may run in French)
    let p = crate::theme::Theme::default().palette();
    let (mut s, d) = (Settings::default(), Settings::default());
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let query = cx::fold(aurora_i18n::tr!("ui-options-disk-cache"));
    let shapes = Frames::new().shapes(Vec::new(), |ui| {
        ui.set_width(700.0);
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Search, &query);
        run_page(&mut cx, Page::Network, Some(0));
    });
    let texts: Vec<String> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for label in [aurora_i18n::tr!("ui-options-maximum-size"), aurora_i18n::tr!("ui-options-usage")] {
        // (a row found by one of its other names shows that name after
        // its label)
        assert!(
            texts.iter().any(|t| t.starts_with(label)),
            "{label} listed by the search: {texts:?}"
        );
    }
}

#[test]
fn show_friends_only_switches_from_controls_once_logged_in() {
    // the rows of a search for the row's own label on Controls, in the
    // interface's language (the tests may run in French): the shapes painted
    fn frame(frames: &mut Frames, st: &mut OptionsUi, r: &mut OptionsResult, events: Vec<egui::Event>) -> Vec<egui::Shape> {
        let p = crate::theme::Theme::default().palette();
        let (mut s, d) = (Settings::default(), Settings::default());
        let query = aurora_i18n::tr!("toolbar-command-friends-only");
        frames.shapes(events, |ui| {
            ui.set_width(700.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut cx = Cx::new(ui, p, &mut s, &d, st, r, Mode::Search, query);
            run_page(&mut cx, Page::Controls, Some(0));
        })
    }
    // the switch at the right of the row's label
    fn switch(shapes: &[egui::Shape]) -> egui::Pos2 {
        let label = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("toolbar-command-friends-only") => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .expect("the row of Show Friends Only");
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r)
                    if r.rect.size() == crate::ui::widgets::SWITCH_SIZE
                        && r.rect.left() > label.right()
                        && (r.rect.center().y - label.center().y).abs() < 2.0 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("its switch")
            .center()
    }
    // logged in it flips the world's state; logged out it is greyed
    for (state, asked) in [(Some(false), Some(true)), (Some(true), Some(false)), (None, None)] {
        let mut frames = Frames::new();
        let mut st = OptionsUi {
            friends_only: state,
            friends_only_keep: state.map(|_| false),
            ..Default::default()
        };
        let mut r = OptionsResult::default();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&mut frames, &mut st, &mut r, Vec::new());
        }
        for events in click(switch(&shapes)) {
            frame(&mut frames, &mut st, &mut r, events);
        }
        assert_eq!(r.friends_only, asked, "logged in: {}", state.is_some());
        assert_eq!(r.friends_only_keep, None, "the keep row is left alone");
    }
}

/// Preferences on Appearance, with these system fonts.
fn font_list_state(names: &[&str]) -> OptionsUi {
    OptionsUi {
        page: Page::Appearance,
        system_fonts: Some(
            names
                .iter()
                .map(|n| crate::ui::fonts::SystemFont {
                    name: (*n).into(),
                    path: format!("/nonexistent/{n}.ttf").into(),
                })
                .collect(),
        ),
        ..Default::default()
    }
}

/// One frame of the Preferences window, 1600 points wide: the texts drawn
/// and their places.
fn draw_preferences(
    ctx: &egui::Context,
    frame: &mut u32,
    screen_h: f32,
    events: Vec<egui::Event>,
    state: &mut OptionsUi,
    settings: &mut Settings,
) -> Vec<(String, egui::Rect)> {
    if *frame == 0 {
        let theme = crate::theme::Theme::default();
        crate::ui::fonts::apply(ctx, crate::ui::fonts::INTER);
        theme.apply(ctx, 1.0);
    }
    *frame += 1;
    let p = crate::theme::Theme::default().palette();
    let mut open = true;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, screen_h))),
            time: Some(f64::from(*frame) / 60.0),
            events,
            focused: true,
            ..Default::default()
        },
        |_| {
            show(ctx, &p, &Icons::default(), settings, state, &mut open);
        },
    );
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}

/// The frames of a click at `at`.
fn click_frames(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
        vec![],
        vec![],
    ]
}

/// A key press, without modifiers.
fn key_event(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// #2136: the System fonts search filters the list, the list grows back when
/// the search is cleared or the list reopened, and a click in the room a
/// filtered list left closes it. `screen_h` short enough opens it above its
/// button.
fn font_search(screen_h: f32) {
    let ctx = egui::Context::default();
    let names = ["Alpha", "Beta", "Gamma", "Delta"];
    let mut settings = Settings::default();
    let mut state = font_list_state(&names);
    let mut frame = 0;
    let mut draw = |events: Vec<egui::Event>, state: &mut OptionsUi, settings: &mut Settings| {
        draw_preferences(&ctx, &mut frame, screen_h, events, state, settings)
    };
    let shown = |texts: &[(String, egui::Rect)]| -> Vec<String> {
        names
            .iter()
            .filter(|n| texts.iter().any(|(t, _)| t == *n))
            .map(|n| (*n).to_owned())
            .collect()
    };
    // the list's popup, the top area once open
    let popup = || {
        ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground).and_then(|l| m.area_rect(l.id)))
            .expect("the list's popup")
    };
    let height = || popup().height();
    let all: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    let mut texts = vec![];
    for _ in 0..12 {
        texts = draw(vec![], &mut state, &mut settings);
    }
    let click = click_frames;
    let key = key_event;
    let erase = || {
        vec![
            vec![key(egui::Key::Backspace)],
            vec![key(egui::Key::Backspace)],
            vec![],
            vec![],
            vec![],
        ]
    };
    let typed = || vec![vec![egui::Event::Text("Be".into())], vec![], vec![]];
    let none = aurora_i18n::tr!("ui-options-no-system-font");
    let button = texts.iter().find(|(t, _)| t == none).expect("the System fonts list").1;
    let combo = button.center();
    // every row drawn inside the popup, against its button: below, or
    // above near the screen's bottom (egui picks the side by the list's size)
    let in_place = |texts: &[(String, egui::Rect)]| {
        let rect = popup();
        let beside = (rect.top() - button.bottom()).max(button.top() - rect.bottom());
        (0.0..24.0).contains(&beside)
            && texts
                .iter()
                .filter(|(t, _)| names.contains(&t.as_str()))
                .all(|(_, r)| rect.expand(0.5).contains_rect(*r))
    };
    for events in click(combo) {
        texts = draw(events, &mut state, &mut settings);
    }
    assert_eq!(shown(&texts), all, "opened");
    let whole = height();
    let above = popup().bottom() <= button.top();
    assert_eq!(above, screen_h < 500.0, "the list opens on the expected side");
    assert!(in_place(&texts));
    for events in typed() {
        texts = draw(events, &mut state, &mut settings);
    }
    assert_eq!(shown(&texts), ["Beta"], "typed in the focused search field");
    assert!(height() < whole - 1.0, "the list shrinks to its matches");
    assert!(in_place(&texts));
    for events in erase() {
        texts = draw(events, &mut state, &mut settings);
    }
    assert_eq!(shown(&texts), all, "a cleared search shows the whole list again");
    assert!((height() - whole).abs() < 0.5, "and its whole height");
    assert!(in_place(&texts), "its rows where they can be clicked");
    for events in typed() {
        texts = draw(events, &mut state, &mut settings);
    }
    // the room the whole list took, which the filtered list left
    let rect = popup();
    let room = if rect.bottom() <= button.top() {
        egui::pos2(rect.left() + 20.0, rect.bottom() - whole + 10.0)
    } else {
        egui::pos2(rect.left() + 20.0, (rect.top() + whole - 10.0).min(screen_h - 5.0))
    };
    assert!(!rect.contains(room));
    for events in click(room) {
        texts = draw(events, &mut state, &mut settings);
    }
    assert!(shown(&texts).is_empty(), "a click outside the filtered list closes it");
    for events in click(combo) {
        texts = draw(events, &mut state, &mut settings);
    }
    for events in typed() {
        texts = draw(events, &mut state, &mut settings);
    }
    for events in [vec![key(egui::Key::Escape)], vec![], vec![]] {
        texts = draw(events, &mut state, &mut settings);
    }
    assert!(shown(&texts).is_empty(), "Escape closes the list");
    for events in click(combo) {
        texts = draw(events, &mut state, &mut settings);
    }
    assert_eq!(shown(&texts), all, "the list reopens on the whole list");
    assert!((height() - whole).abs() < 0.5);
    assert!(state.font_filter.is_empty());
    // the keys, from the search field: no system font chosen yet, so Down
    // starts on the first; Up wraps around; Enter picks and closes
    let path = |name: &str| format!("system:/nonexistent/{name}.ttf");
    for k in [
        egui::Key::ArrowDown,
        egui::Key::ArrowDown,
        egui::Key::ArrowUp,
        egui::Key::ArrowUp,
        egui::Key::Enter,
    ] {
        for events in [vec![key(k)], vec![]] {
            draw(events, &mut state, &mut settings);
        }
    }
    assert_eq!(settings.font, path("Delta"), "Down, Down, Up, Up (wrapped), Enter");
    assert!(!egui::Popup::is_any_open(&ctx), "Enter closes the list");
    // reopened on the chosen font: Down goes to the next one, wrapping
    for events in click(combo) {
        draw(events, &mut state, &mut settings);
    }
    for k in [egui::Key::ArrowDown, egui::Key::Enter] {
        for events in [vec![key(k)], vec![]] {
            draw(events, &mut state, &mut settings);
        }
    }
    assert_eq!(settings.font, path("Alpha"), "from Delta, Down wraps to Alpha");
    // typing selects the first font found
    for events in click(combo) {
        draw(events, &mut state, &mut settings);
    }
    for events in typed() {
        draw(events, &mut state, &mut settings);
    }
    for events in [vec![key(egui::Key::Enter)], vec![]] {
        draw(events, &mut state, &mut settings);
    }
    assert_eq!(settings.font, path("Beta"), "Enter picks the first font found");
    assert!(!egui::Popup::is_any_open(&ctx));
    // nothing found: Enter does nothing, and the field keeps the keyboard
    for events in click(combo) {
        draw(events, &mut state, &mut settings);
    }
    for events in [vec![egui::Event::Text("zz".into())], vec![], vec![key(egui::Key::Enter)], vec![]] {
        draw(events, &mut state, &mut settings);
    }
    assert_eq!(settings.font, path("Beta"));
    assert!(egui::Popup::is_any_open(&ctx), "the list stays open");
    for events in [vec![egui::Event::Text("x".into())], vec![]] {
        draw(events, &mut state, &mut settings);
    }
    assert_eq!(state.font_filter, "zzx", "typing still filters");
}

#[test]
fn the_system_font_search_filters_and_resets() {
    font_search(1000.0);
}

#[test]
fn the_system_font_search_resets_above_its_button() {
    font_search(420.0);
}

#[test]
fn every_page_icon_is_built_in() {
    for page in Page::ALL {
        assert!(crate::ui::icons::embedded(page.icon()), "{page:?}: {}", page.icon());
    }
}

/// #2136: the font the keys selected is always on screen: after typing in
/// a list scrolled down, and on opening on a chosen font far down.
#[test]
fn the_selected_system_font_stays_in_view() {
    let ctx = egui::Context::default();
    let names: Vec<String> = (0..40).map(|i| format!("Font {i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut settings = Settings::default();
    let mut state = font_list_state(&refs);
    let mut frame = 0;
    let mut draw = |events: Vec<egui::Event>, state: &mut OptionsUi, settings: &mut Settings| {
        draw_preferences(&ctx, &mut frame, 1000.0, events, state, settings)
    };
    let mut texts = vec![];
    for _ in 0..12 {
        texts = draw(vec![], &mut state, &mut settings);
    }
    let none = aurora_i18n::tr!("ui-options-no-system-font");
    let combo = texts.iter().find(|(t, _)| t == none).expect("the System fonts list").1.center();
    let drawn = |texts: &[(String, egui::Rect)], name: &str| texts.iter().any(|(t, _)| t == name);
    for events in click_frames(combo) {
        texts = draw(events, &mut state, &mut settings);
    }
    let row = texts.iter().find(|(t, _)| t == "Font 00").expect("the first row").1.center();
    for events in [
        vec![egui::Event::PointerMoved(row)],
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }],
    ] {
        texts = draw(events, &mut state, &mut settings);
    }
    // the wheel scrolls smoothly: a second for it to stop
    for _ in 0..60 {
        texts = draw(vec![], &mut state, &mut settings);
    }
    assert!(!drawn(&texts, "Font 00") && drawn(&texts, "Font 39"), "scrolled to the end");
    // every font still matches: the selection goes back to the first
    // the scroll is animated: half a second
    texts = draw(vec![egui::Event::Text("o".into())], &mut state, &mut settings);
    for _ in 0..30 {
        texts = draw(vec![], &mut state, &mut settings);
    }
    assert!(drawn(&texts, "Font 00"), "the selected first font found is shown");
    for events in [vec![key_event(egui::Key::Enter)], vec![]] {
        draw(events, &mut state, &mut settings);
    }
    assert_eq!(settings.font, "system:/nonexistent/Font 00.ttf");
    // a chosen font far down: the list opens on it
    settings.font = "system:/nonexistent/Font 35.ttf".into();
    for events in click_frames(combo) {
        texts = draw(events, &mut state, &mut settings);
    }
    for _ in 0..30 {
        texts = draw(vec![], &mut state, &mut settings);
    }
    assert!(drawn(&texts, "Font 35"), "the list opens on the chosen font");
}

/// Every "Copy link to setting" destination can be shared and leads to one
/// row (#5146): a link id must be a valid link, never ambiguous.
#[test]
fn every_preference_link_is_valid_and_leads_to_one_row() {
    let mut ids: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for (id, label, sole) in collect_links() {
        ids.entry(id).or_default().push((label, sole));
    }
    for (id, rows) in &ids {
        assert!(crate::slapp::preference_link(id).is_some(), "{id} is not a valid link");
        assert!(LinkDest::choose(rows).is_some(), "{id} is ambiguous: {rows:?}");
    }
}

/// The link table is built once per language and shared by the threads:
/// the one the viewer builds ahead at start (`prepare_setting_links`) is
/// the one the first frame of Preferences reads.
#[test]
fn the_link_table_is_built_once_and_shared_by_the_threads() {
    let key = LabelsKey::now();
    let (here, _) = build_setting_labels(key);
    let (there, _) = std::thread::spawn(move || build_setting_labels(key))
        .join()
        .expect("the thread ends");
    assert!(!here.is_empty(), "an empty table");
    // (a test choosing another language meanwhile keeps nothing: built twice)
    if LabelsKey::now() == key {
        assert!(std::sync::Arc::ptr_eq(&here, &there), "built twice");
    }
    // another money's labels, or the user's own catalogue of the language,
    // are not this table's: not kept when built for a key not in use
    let money = LabelsKey { currency: "OS$", ..key };
    let (other, kept) = build_setting_labels(money);
    assert!(
        !kept && !std::sync::Arc::ptr_eq(&here, &other),
        "the money's symbol is not in the key"
    );
    assert_ne!(
        key,
        LabelsKey {
            user_catalog: !key.user_catalog,
            ..key
        }
    );
    // a frame never builds: it reads the last table kept meanwhile (the
    // thread it starts sees that money is not in use and builds nothing)
    if let Some((_, exact)) = frame_setting_labels(money) {
        assert!(!exact, "a table kept for a money not in use");
    }
}

/// Every Preferences row that shows its label can copy a link to itself,
/// so a row added later is shareable without a follow-up (#5146). A row
/// failing here needs `cx.link_as("<page>.<row>")` before its `row`/
/// `row_with`: an id of its own, letters, digits, `_` and `.`, unique.
#[test]
fn every_preference_row_has_a_link() {
    let (links, rows) = collect_link_rows();
    let mut ids: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    for (id, label, sole) in links {
        ids.entry(id).or_default().push((label, sole));
    }
    let dests: HashMap<String, Option<LinkDest>> = ids
        .into_iter()
        .map(|(id, rows)| {
            let dest = LinkDest::choose(&rows);
            (id, dest)
        })
        .collect();
    let mut missing: Vec<String> = rows
        .iter()
        .filter(|(_, label, links)| {
            !links.iter().any(|(id, sole)| {
                dests
                    .get(id)
                    .and_then(Option::as_ref)
                    .is_some_and(|dest| !dest.shared || (dest.label == *label && dest.sole == *sole))
            })
        })
        .map(|(page, label, links)| format!("{page:?} › {label} {links:?}"))
        .collect();
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "these rows cannot copy a link; give each its own id with cx.link_as(…):\n{}",
        missing.join("\n")
    );
}

#[test]
fn link_ids_take_indexes_and_stable_keys() {
    let mut out = String::new();
    cx::link_id("joystick.mapping[0]", &mut out);
    assert_eq!(out, "joystick.mapping.0");
    cx::link_id("gamepad.flycam.gain[5]", &mut out);
    assert_eq!(out, "gamepad.flycam.gain.5");
    assert_eq!(cx::LinkPart("Strafe left/right").to_string(), "strafe_left_right");
    assert_eq!(cx::LinkPart("  Zoom -/+ ").to_string(), "zoom_minus_plus");
    assert_eq!(cx::LinkPart("Zoom +").to_string(), "zoom_plus");
    assert_eq!(cx::LinkPart("Push-to-talk").to_string(), "push_to_talk");
}

#[test]
fn a_setting_on_two_rows_links_to_the_row_that_edits_it_alone() {
    let row = |label: &str, sole| (label.to_owned(), sole);
    // Camera position edits the offset alone; the preset moves it too.
    let dest = LinkDest::choose(&[row("Preset", false), row("Camera position", true)]).expect("one row");
    assert_eq!((dest.label.as_str(), dest.sole, dest.shared), ("Camera position", true, true));
    // The same row on two pages: the first.
    let dest = LinkDest::choose(&[row("Colored sky ambient", true), row("Colored sky ambient", true)]).expect("one row");
    assert_eq!(dest.label, "Colored sky ambient");
    // Two different rows of one setting: no link.
    assert!(LinkDest::choose(&[row("Main", true), row("Voice", true)]).is_none());
    assert!(LinkDest::choose(&[row("Only", true)]).is_some_and(|dest| !dest.shared));
}

/// The rows #4414 could not link: one that edits no saved setting, one of
/// many sharing a setting, one setting on two rows, an indexed setting;
/// and the rows only some states draw (another game-control mode than the
/// edited one, a controller, a maturity, SOCKS credentials, a window kind of
/// the resident's own title-bar choices).
#[test]
fn rows_without_a_path_of_their_own_open_from_their_link() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    settings.proxy.socks_auth = aurora_proxy::SocksAuth::UserPass;
    // a kind no window of the tests draws: a drawn one is named after its title
    settings.title_buttons.windows.insert(
        "link_test_window".to_owned(),
        [(crate::ui::widgets::title_buttons::COLLAPSE.to_owned(), false)].into(),
    );
    let defaults = Settings::default();
    // (link, page, tab); the very row is the one the link is copied from,
    // in whatever language the tests run
    let mut cases = vec![
        ("system.backup_save", Page::System, 0),
        ("privacy.show_in_search", Page::Privacy, 0),
        ("network.clear_cache", Page::Network, 0),
        ("keybinds.Forward", Page::Shortcuts, 0),
        ("audio.volume.music", Page::Sound, 0),
        ("audio.ui.TeleportOut", Page::Sound, 1),
        ("game_control.avatar.strafe_left_right", Page::GameControls, 0),
        ("joystick.mapping.0", Page::Controls, 1),
        ("camera.camera_offset", Page::Camera, 0),
        // another mode than the one edited, and two bindings side by side
        ("game_control.flycam.enabled", Page::GameControls, 0),
        ("game_control.flycam.zoom_in", Page::GameControls, 0),
        ("game_control.flycam.zoom_out", Page::GameControls, 0),
        ("game_control.flycam_allow_roll", Page::GameControls, 0),
        ("game_controls.restore_actions.flycam", Page::GameControls, 0),
        ("game_controls.device", Page::GameControls, 1),
        ("privacy.content_rated", Page::Privacy, 0),
        ("proxy.credentials", Page::Network, 0),
        ("spelling.auto_replace_keywords", Page::Chat, 6),
        ("title_buttons.sync", Page::Layout, 0),
        ("title_buttons.window.link_test_window", Page::Layout, 0),
    ];
    if crate::url_scheme::supported() {
        cases.push(("system.slurl_links", Page::System, 0));
    }
    let preferences = aurora_i18n::tr!("common-preferences");
    for (id, page, tab) in cases {
        // logged in: the account rows of Privacy show only then
        let mut st = OptionsUi {
            account: Some(privacy::Account::default()),
            maturity: Some(aurora_net::search::AgentAccess::default()),
            ..Default::default()
        };
        st.game_control.devices.push(crate::game_control::DeviceView {
            id: "pad".to_owned(),
            ..Default::default()
        });
        let mut result = OptionsResult::default();
        st.open_setting(id.into());
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
        });
        assert!(
            matches!(st.go_to, Some((found, t, Some(RowFlash::Link(_)))) if found == page && t == tab),
            "{id}: {:?}",
            st.go_to.map(|(page, tab, _)| (page, tab))
        );
        let row = st.link_row.clone().unwrap_or_else(|| panic!("{id} opened no row"));
        if id.starts_with("title_buttons.window.") {
            // (a window kind is the resident's own: the catalogue cannot name it)
            assert_eq!(row, "link_test_window");
        } else {
            assert_eq!(
                setting_link_label(id),
                format!("{preferences} › {row}"),
                "{id}: not the row copied from"
            );
        }
        if let Some(mode) = pages::game_controls::mode_of_link(id) {
            assert_eq!(st.game_control_mode, Some(mode), "{id} shows its mode");
        }
        assert!(!result.setting_unavailable, "{id}");
        assert!(!result.changed, "{id} changed a value");
    }
}

/// A game-control link that finds no row leaves the editor as it was: the
/// mode edited and a binding waiting for input.
#[test]
fn a_refused_game_control_link_keeps_the_editor() {
    use crate::game_control::Mode as Gc;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let capture = pages::game_controls::Capture {
        mode: Gc::Captive,
        axis: false,
        action: crate::game_control::mappings::button_choices(Gc::Captive)[0],
    };
    let mut st = OptionsUi {
        game_control_mode: Some(Gc::Captive),
        game_control_capture: Some(capture),
        ..Default::default()
    };
    let mut result = OptionsResult::default();
    st.open_setting("game_control.flycam.no_such_binding".into());
    // (still waiting before the link is checked: the controller's input
    // stays away from the world)
    assert_eq!(st.game_control_capture, Some(capture));
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(result.setting_unavailable);
    assert_eq!(st.game_control_mode, Some(Gc::Captive));
    assert_eq!(st.game_control_capture, Some(capture));
}

/// A binding waiting for input keeps the editor on its mode: a link to
/// another mode (it may come from outside the viewer) is refused, never
/// cancels the capture.
#[test]
fn a_game_control_link_never_cancels_a_waiting_capture() {
    use crate::game_control::Mode as Gc;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let capture = pages::game_controls::Capture {
        mode: Gc::Captive,
        axis: false,
        action: crate::game_control::mappings::button_choices(Gc::Captive)[0],
    };
    let mut st = OptionsUi {
        game_control_mode: Some(Gc::Captive),
        game_control_capture: Some(capture),
        ..Default::default()
    };
    let mut result = OptionsResult::default();
    st.open_setting("game_control.flycam.zoom_in".into());
    assert_eq!(st.game_control_mode, Some(Gc::Captive));
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(result.setting_unavailable);
    assert_eq!(st.game_control_mode, Some(Gc::Captive));
    assert_eq!(st.game_control_capture, Some(capture));
}

/// Another window that opens a page of its own before a found link opens
/// drops the link and puts back the mode it showed.
#[test]
fn a_page_opened_by_another_window_drops_a_waiting_link() {
    use crate::game_control::Mode as Gc;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi {
        game_control_mode: Some(Gc::Avatar),
        ..Default::default()
    };
    let mut result = OptionsResult::default();
    st.open_setting("game_control.flycam.zoom_in".into());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(st.go_to.is_some());
    // the folded section the link would unfold is dropped with it
    st.open_parent = vec![egui::Id::unique("folded section of the link")];
    st.open_videos();
    assert!(st.go_to.is_none() && st.pending_setting.is_none());
    assert!(st.open_parent.is_empty());
    assert_eq!(st.game_control_mode, Some(Gc::Avatar));
    assert_eq!((st.page, st.tab), (Page::Chat, 0));
    // the same for a page opened plainly (the sound panel's cog), and the
    // next frame stays on it
    st.open_setting("game_control.flycam.zoom_in".into());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(st.go_to.is_some());
    st.open(Page::Sound, 0);
    let mut close = false;
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        body(ui, &p, &mut settings, &defaults, &mut st, &mut result, &mut close);
    });
    assert_eq!((st.page, st.tab), (Page::Sound, 0));
    assert_eq!(st.game_control_mode, Some(Gc::Avatar));
}

/// A link to a row behind a folded cog unfolds it and lights that very row.
#[test]
fn a_folded_row_link_unfolds_and_lights_that_row() {
    folded_row_link_lights("name_tag_show_seconds", Page::Avatars, 1);
}

/// A row behind two folded cogs (a cog's row inside another cog) opens
/// both: with its own cog only, it stayed hidden behind the outer one.
#[test]
fn a_row_behind_two_folded_cogs_opens_both() {
    folded_row_link_lights("script_editor.include_directory", Page::Build, 2);
    folded_row_link_lights("camera.mouselook_iff_range", Page::Camera, 2);
}

/// Opens the link to `path` with every cog closed, and checks it opens its
/// `cogs` cogs, shows `page` and lights that very row.
fn folded_row_link_lights(path: &str, page: Page, cogs: usize) {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut close = false;
    let mut st = OptionsUi::default();
    let mut result = OptionsResult::default();
    st.open_setting(path.to_owned());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    let parents = st.open_parent.clone();
    assert_eq!(parents.len(), cogs, "`{path}`: the cogs around its row");
    let row = st.link_row.clone().expect("the link found its row");
    for _ in 0..2 {
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            body(ui, &p, &mut settings, &defaults, &mut st, &mut result, &mut close);
        });
    }
    assert!(parents.iter().all(|cog| st.open_subs.contains(cog)), "`{path}`: every cog open");
    assert!(!result.setting_unavailable);
    assert_eq!(st.page, page);
    assert_eq!(st.flashed_row.as_deref(), Some(row.as_str()), "`{path}`: its row lit");
}

/// Closing Preferences drops a link found but not opened yet: the next
/// opening shows the page left, with the mode the resident had.
#[test]
fn closing_preferences_drops_a_waiting_link() {
    use crate::game_control::Mode as Gc;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let mut st = OptionsUi {
        game_control_mode: Some(Gc::Avatar),
        ..Default::default()
    };
    st.open(Page::System, 0);
    let mut result = OptionsResult::default();
    st.open_setting("game_control.flycam.zoom_in".into());
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
    });
    assert!(st.go_to.is_some());
    let mut open = false;
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        show(ui.ctx(), &p, &Icons::default(), &mut settings, &mut st, &mut open);
    });
    crate::ui::login::test_output(output);
    assert!(st.go_to.is_none() && st.pending_setting.is_none());
    assert_eq!(st.page, Page::System);
    assert_eq!(st.game_control_mode, Some(Gc::Avatar));
}

/// While a binding waits for input or a device calibrates, every link is
/// refused: one to another Game Controls tab would end them too.
#[test]
fn no_link_opens_while_game_controls_capture_or_calibrate() {
    use crate::game_control::Mode as Gc;
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut settings = Settings::default();
    let defaults = Settings::default();
    let capture = pages::game_controls::Capture {
        mode: Gc::Avatar,
        axis: false,
        action: crate::game_control::mappings::button_choices(Gc::Avatar)[0],
    };
    let calibration = || pages::game_controls::Calibration {
        device: "pad".to_owned(),
        samples: Vec::new(),
    };
    for (capture, calibration) in [(Some(capture), None), (None, Some(calibration()))] {
        for id in ["game_controls.device", "game_control.avatar.enabled", "system.backup_save"] {
            let mut st = OptionsUi {
                game_control_mode: Some(Gc::Avatar),
                game_control_capture: capture,
                game_control_calibration: calibration.clone(),
                ..Default::default()
            };
            st.game_control.devices.push(crate::game_control::DeviceView {
                id: "pad".to_owned(),
                ..Default::default()
            });
            let mut result = OptionsResult::default();
            st.open_setting(id.into());
            run_ui(&ctx, egui::RawInput::default(), |ui| {
                count(ui, &p, &mut settings, &defaults, &mut st, &mut result);
            });
            assert!(result.setting_unavailable, "{id}");
            assert!(st.go_to.is_none(), "{id}");
            assert_eq!(st.game_control_capture, capture, "{id}");
            assert_eq!(st.game_control_mode, Some(Gc::Avatar), "{id}");
        }
    }
}

#[test]
fn a_game_control_link_names_its_mode() {
    use crate::game_control::Mode as Gc;
    assert_eq!(pages::game_controls::mode_of_link("game_control.flycam.zoom_in"), Some(Gc::Flycam));
    assert_eq!(
        pages::game_controls::mode_of_link("game_controls.restore_actions.captive"),
        Some(Gc::Captive)
    );
    assert_eq!(pages::game_controls::mode_of_link("game_control.cursor.enabled"), Some(Gc::Cursor));
    // the switches drawn only in Flycam's section
    for id in [
        "game_control.flycam_allow_roll",
        "game_control.flycam_hide_cursor",
        "game_control.flycam_crosshair",
    ] {
        assert_eq!(pages::game_controls::mode_of_link(id), Some(Gc::Flycam), "{id}");
    }
    assert_eq!(pages::game_controls::mode_of_link("game_controls.device"), None);
    assert_eq!(pages::game_controls::mode_of_link("keybinds.Forward"), None);
}

#[test]
fn legacy_layout_status_shows_shared_folder_append_rule_and_login_prompt() {
    fn render(s: &mut Settings, st: &mut OptionsUi) -> Vec<String> {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let d = Settings::default();
        let mut r = OptionsResult::default();
        frames
            .run(Vec::new(), |ui| {
                ui.set_width(700.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut cx = Cx::new(ui, p, s, &d, st, &mut r, Mode::Show, "");
                run_page(&mut cx, Page::Chat, Some(3));
            })
            .into_iter()
            .map(|t| t.source)
            .collect()
    }

    let mut s = Settings::default();
    let mut st = OptionsUi::default();
    let no_account_line = aurora_i18n::tr!("ui-options-chat-logs-no-account");
    let append_line = aurora_i18n::tr!("ui-options-chat-logs-legacy-append-only");
    let sharing_line = aurora_i18n::tr!("ui-options-chat-logs-legacy-sharing", folder = "jane_doe");
    let switch_label = aurora_i18n::tr!("ui-options-chat-logs-switch-to", folder = "jane_doe");
    let rejected_line = aurora_i18n::tr!("ui-options-chat-logs-other-account", folder = "other_resident");

    // Logged out: Account folder row prompts login and no sharing status or switch offer is shown
    let off_texts = render(&mut s, &mut st);
    assert!(off_texts.iter().any(|t| t == no_account_line), "{off_texts:?}");
    assert!(!off_texts.iter().any(|t| t == &sharing_line));
    assert!(!off_texts.iter().any(|t| t == &switch_label));

    // Logged in on Aurora's default folder: sharing status stays absent and login note clears
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni"));
    let default_texts = render(&mut s, &mut st);
    assert!(!default_texts.iter().any(|t| t == no_account_line));
    assert!(!default_texts.iter().any(|t| t == &sharing_line));

    // Sharing an empty or existing Legacy folder shows sharing status & append-only rule
    st.chat_log_custom = true;
    st.chat_log_shared = true;
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/SecondLife/jane_doe"));
    let logged_in_texts = render(&mut s, &mut st);
    assert!(logged_in_texts.iter().any(|t| t == &sharing_line), "{logged_in_texts:?}");
    assert!(logged_in_texts.iter().any(|t| t == append_line), "{logged_in_texts:?}");

    // A Legacy Viewer's folder picked: the question, with Share and Cancel
    st.chat_log_custom = false;
    st.chat_log_shared = false;
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni"));
    let question = aurora_i18n::tr!("ui-options-chat-logs-legacy-found", folder = "jane_doe", count = 3);
    st.chat_log_share_offer = Some(crate::ui::options::ShareOffer {
        root: std::path::PathBuf::from("/data/SecondLife"),
        folder: "jane_doe".into(),
        count: 3,
    });
    let question_texts = render(&mut s, &mut st);
    for line in [
        question.as_str(),
        aurora_i18n::tr!("common-share"),
        aurora_i18n::tr!("common-cancel"),
    ] {
        assert!(question_texts.iter().any(|t| t == line), "{line:?} in {question_texts:?}");
    }
    assert!(!question_texts.iter().any(|t| t == &sharing_line));
    // a Legacy root without the account's folder yet: the same question, worded for it
    st.chat_log_share_offer = Some(crate::ui::options::ShareOffer {
        root: std::path::PathBuf::from("/data/SecondLife"),
        folder: "jane_doe".into(),
        count: 0,
    });
    let empty_question = aurora_i18n::tr!("ui-options-chat-logs-legacy-folder-found", folder = "jane_doe");
    let empty_texts = render(&mut s, &mut st);
    assert!(empty_texts.iter().any(|t| t == &empty_question), "{empty_texts:?}");
    st.chat_log_share_offer = None;

    // Foreign folder rejected while on default folder: warning callout & switch button render
    st.chat_log_custom = false;
    st.chat_log_shared = false;
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni"));
    st.chat_log_status = rejected_line.clone();
    st.chat_log_status_warn = true;
    st.chat_log_switch_offer = Some((std::path::PathBuf::from("/data/SecondLife"), "jane_doe".into()));
    let offer_texts = render(&mut s, &mut st);
    assert!(offer_texts.iter().any(|t| t == &rejected_line), "{offer_texts:?}");
    assert!(offer_texts.iter().any(|t| t == &switch_label), "{offer_texts:?}");

    let mut frames = Frames::new();
    let p = crate::theme::Theme::default().palette();
    let d = Settings::default();
    let mut r = OptionsResult::default();
    let shapes = frames.shapes(Vec::new(), |ui| {
        ui.set_width(700.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Show, "");
        run_page(&mut cx, Page::Chat, Some(3));
    });
    assert!(
        shapes.iter().any(|shape| matches!(
            shape,
            egui::Shape::Rect(rect)
                if rect.fill == p.warn.gamma_multiply(0.16) && rect.stroke.color == p.warn.gamma_multiply(0.75)
        )),
        "expected the shared warning notice around rejected folder status"
    );
}

#[test]
fn dated_files_is_greyed_while_sharing_and_keeps_its_value() {
    // Chat › History as painted
    fn frame(frames: &mut Frames, s: &mut Settings, st: &mut OptionsUi, events: Vec<egui::Event>) -> Vec<egui::Shape> {
        let p = crate::theme::Theme::default().palette();
        let d = Settings::default();
        let mut r = OptionsResult::default();
        frames.shapes(events, |ui| {
            ui.set_width(700.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            count(ui, &p, s, &d, st, &mut r);
            let mut cx = Cx::new(ui, p, s, &d, st, &mut r, Mode::Show, "");
            run_page(&mut cx, Page::Chat, Some(3));
        })
    }
    fn settled(frames: &mut Frames, s: &mut Settings, st: &mut OptionsUi) -> Vec<egui::Shape> {
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(frames, s, st, Vec::new());
        }
        shapes
    }
    // the switch at the right of the Dated files label: its place and its
    // face (a disabled switch is painted faded)
    fn switch(shapes: &[egui::Shape]) -> (egui::Pos2, egui::Color32) {
        let label = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("ui-options-chat-logs-dated") => {
                    Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .expect("the row of Dated files");
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r)
                    if r.rect.size() == crate::ui::widgets::SWITCH_SIZE
                        && r.rect.left() > label.right()
                        && (r.rect.center().y - label.center().y).abs() < 2.0 =>
                {
                    Some((r.rect, r.fill))
                }
                _ => None,
            })
            .min_by(|a, b| a.0.left().total_cmp(&b.0.left()))
            .map(|(rect, fill)| (rect.center(), fill))
            .expect("its switch")
    }
    fn shown(shapes: &[egui::Shape], text: &str) -> bool {
        shapes
            .iter()
            .any(|shape| matches!(shape, egui::Shape::Text(t) if t.galley.text() == text))
    }
    let hint = aurora_i18n::tr!("ui-options-chat-logs-dated-shared");
    let mut frames = Frames::new();
    let mut s = Settings::default();
    let mut st = OptionsUi {
        chat_log_dir: Some(std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni")),
        ..Default::default()
    };

    // Aurora's own folder: the switch works, no hint
    let shapes = settled(&mut frames, &mut s, &mut st);
    assert!(!shown(&shapes, hint));
    for events in click(switch(&shapes).0) {
        frame(&mut frames, &mut s, &mut st, events);
    }
    assert!(s.log_dated_names, "turned on in Aurora's own folder");
    let (_, on) = switch(&settled(&mut frames, &mut s, &mut st));

    // sharing: greyed, the click changes nothing, and the sharing status
    // says why
    st.chat_log_custom = true;
    st.chat_log_shared = true;
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/SecondLife/jane_doe"));
    let shapes = settled(&mut frames, &mut s, &mut st);
    let (at, greyed) = switch(&shapes);
    assert_ne!(greyed, on, "the switch is painted greyed");
    assert!(shown(&shapes, hint), "the hint under the sharing status");
    for events in click(at) {
        frame(&mut frames, &mut s, &mut st, events);
    }
    assert!(s.log_dated_names, "the stored value is kept while sharing");

    // sharing stopped: the same value applies again
    st.chat_log_custom = false;
    st.chat_log_shared = false;
    st.chat_log_dir = Some(std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni"));
    let shapes = settled(&mut frames, &mut s, &mut st);
    assert_eq!(switch(&shapes).1, on);
    assert!(!shown(&shapes, hint));
    assert!(s.log_dated_names);
}

#[test]
fn clicking_switch_to_offer_updates_account_folder_row() {
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let icons = Icons::load(&ctx, None);
    let mut settings = Settings::default();
    let mut st = OptionsUi::default();
    let initial_dir = std::path::PathBuf::from("/data/aurora/accounts/0001/chat_logs/agni");
    let switched_root = std::path::PathBuf::from("/data/SecondLife");
    let switched_dir = switched_root.join("jane_doe");
    st.open(Page::Chat, 3);
    st.chat_log_dir = Some(initial_dir.clone());
    st.chat_log_status = aurora_i18n::tr!("ui-options-chat-logs-other-account", folder = "other_resident");
    st.chat_log_status_warn = true;
    st.chat_log_switch_offer = Some((switched_root.clone(), "jane_doe".into()));

    let switch_label = aurora_i18n::tr!("ui-options-chat-logs-switch-to", folder = "jane_doe");
    let default_label = aurora_i18n::tr!("ui-options-default-folder");
    let mut draw = |events: Vec<egui::Event>, settings: &mut Settings, st: &mut OptionsUi| {
        let mut accepted = false;
        let shapes = frames.shapes(events, |ui| {
            let mut open = true;
            let res = show(ui.ctx(), &p, &icons, settings, st, &mut open);
            accepted |= res.accept_chat_log_offer;
        });
        let texts: Vec<(String, egui::Rect)> = shapes
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
                _ => None,
            })
            .collect();
        (accepted, texts)
    };

    let mut texts = Vec::new();
    for _ in 0..4 {
        (_, texts) = draw(Vec::new(), &mut settings, &mut st);
    }
    let initial_text = initial_dir.to_string_lossy().into_owned();
    assert!(texts.iter().any(|(t, _)| t == &initial_text), "{texts:?}");
    let button_rect = texts
        .iter()
        .find(|(t, _)| t == &switch_label)
        .expect("Switch to button in Preferences › Chat")
        .1;

    let pos = button_rect.center();
    let pointer_button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut accepted = false;
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![pointer_button(true)],
        vec![pointer_button(false)],
    ] {
        let (clicked, latest) = draw(events, &mut settings, &mut st);
        accepted |= clicked;
        texts = latest;
    }
    assert!(accepted, "clicking {switch_label:?} should set accept_chat_log_offer");

    settings.chat_log_location = switched_root.to_string_lossy().into_owned();
    st.chat_log_dir = Some(switched_dir.clone());
    st.chat_log_custom = true;
    st.chat_log_shared = true;
    st.chat_log_switch_offer = None;
    st.set_chat_log_status(aurora_i18n::tr!("ui-options-chat-logs-legacy-sharing", folder = "jane_doe"), false);

    for _ in 0..3 {
        (_, texts) = draw(Vec::new(), &mut settings, &mut st);
    }
    let switched_text = switched_dir.to_string_lossy().into_owned();
    assert!(
        texts.iter().any(|(t, _)| t == &switched_text),
        "expected switched path {switched_text:?} in Account folder row, got {texts:?}"
    );
    assert!(!texts.iter().any(|(t, _)| t == &initial_text), "{texts:?}");
    assert!(!texts.iter().any(|(t, _)| t == &switch_label), "{texts:?}");
    assert!(texts.iter().any(|(t, _)| t == default_label), "{texts:?}");
}

/// #4942: the Chat page leads to the Conversations style of the Aurora page
/// (Compact: one row per message), which its search finds too, without
/// changing it.
#[test]
fn the_chat_page_leads_to_the_conversations_style() {
    let mut s = Settings::default();
    // A row not translated yet is in English: its word is the English one.
    let hint = aurora_i18n::tr!("ui-options-chat-people-look-hint");
    let query = if hint == aurora_i18n::text_in("en", "ui-options-chat-people-look-hint") {
        aurora_i18n::text_in("en", "ui-options-aurora-compact")
    } else {
        aurora_i18n::tr!("ui-options-aurora-compact")
    };
    // The new row itself answers the search (the page already had other
    // rows naming "compact", so the page's hit count alone proves nothing).
    let row = format!("{} {hint}", aurora_i18n::tr!("ui-options-chat-people-look"));
    assert!(cx::found(&row, &cx::words(query)), "{row}");
    // How many of the page's other rows share the word depends on the
    // language ("compacts" does not start with "compacte" in French): the
    // row checked above is the one that matters, the page only has to answer.
    assert!(counts(&mut s, query).hits(Page::Chat) >= 1, "the Chat page answers the search");

    let mut frames = Frames::new();
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Chat, 0, Vec::new());
    }
    let label = texts
        .iter()
        .find(|t| t.source == aurora_i18n::tr!("ui-options-chat-people-look"))
        .expect("the link row")
        .rect;
    let button = texts
        .iter()
        .filter(|t| t.source == Page::Aurora.name())
        .min_by(|a, b| {
            (a.rect.center().y - label.center().y)
                .abs()
                .total_cmp(&(b.rect.center().y - label.center().y).abs())
        })
        .expect("the link's button")
        .rect
        .center();
    let style = s.chat_style;
    for events in click(button).into_iter().chain([Vec::new()]) {
        page_frame(&mut frames, &mut s, &mut st, &mut r, Page::Chat, 0, events);
    }
    assert!(
        matches!(st.go_to, Some((Page::Aurora, 0, Some(RowFlash::Link(_))))),
        "{:?}",
        st.go_to.map(|g| (g.0, g.1))
    );
    assert_eq!(s.chat_style, style);
    assert!(!r.changed);
}

/// #6169: "Raise anyway" before Deluxe (RT)'s first warning answers for the
/// close risk it was given for; a GPU recovery while Deluxe (RT)'s warning
/// is open renews the risk, and confirming it asks again.
#[test]
fn a_recovery_while_deluxe_waits_asks_before_raising_again() {
    let t = std::time::Instant::now();
    let later = t + std::time::Duration::from_secs(240);
    // no risk: Deluxe applies at once
    assert!(!resets_ask_before_deluxe(None, None));
    assert!(!resets_ask_before_deluxe(None, Some(t)));
    // the second loss came while Deluxe (RT)'s warning was open
    assert!(resets_ask_before_deluxe(Some(t), None));
    // answered for that risk: one question only
    assert!(!resets_ask_before_deluxe(Some(t), Some(t)));
    // another recovery since the answer: asked again
    assert!(resets_ask_before_deluxe(Some(later), Some(t)));
}

/// #3239, #5166: Preferences are saved once each time they close, closed by
/// their cross (within the frame) or by the toolbar button, the menu entry
/// and Ctrl+P (`toggle_floater`, between two frames), and never while they
/// stay open or closed.
#[test]
fn preferences_save_once_whatever_closes_them() {
    let ctx = egui::Context::default();
    let mut watch = SaveOnClose::default();
    let mut panel = false;
    let mut saves = 0;
    let frame = |panel: bool, watch: &mut SaveOnClose| usize::from(watch.closed(&ctx, panel, false));
    for _ in 0..3 {
        saves += frame(panel, &mut watch);
    }
    assert_eq!(saves, 0, "never opened: nothing to save");
    // the toolbar button, the menu entry or Ctrl+P
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(panel);
    for _ in 0..3 {
        saves += frame(panel, &mut watch);
    }
    assert_eq!(saves, 0, "open: no save every frame");
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(!panel, "closed between two frames");
    for _ in 0..3 {
        saves += frame(panel, &mut watch);
    }
    assert_eq!(saves, 1, "the toggle's closing saves once");
    // opened again, then closed by the cross or Close within a frame
    panel = true;
    saves += frame(panel, &mut watch);
    panel = false;
    watch.note_close();
    for _ in 0..3 {
        saves += frame(panel, &mut watch);
    }
    assert_eq!(saves, 2, "the cross's closing saves once too");
}

/// #3239, #5166: a close followed by an opening before the next frame (the
/// toolbar button or Ctrl+P pressed twice between two frames, the cross then
/// a link) still saves once: the close is recorded where it happens, not
/// read from the window's state, which is open at both frames.
#[test]
fn a_close_and_an_opening_between_two_frames_save_once() {
    let ctx = egui::Context::default();
    let mut watch = SaveOnClose::default();
    let mut panel = false;
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(!watch.closed(&ctx, panel, false));
    // another window's toggles are not Preferences' closes
    let mut other = false;
    crate::ui::widgets::toggle_floater(&ctx, "perf", &mut other);
    crate::ui::widgets::toggle_floater(&ctx, "perf", &mut other);
    assert!(!watch.closed(&ctx, panel, false), "another window closed");
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(panel, "open again before the frame");
    assert!(watch.closed(&ctx, panel, false), "the toggle's closing saves");
    assert!(!watch.closed(&ctx, panel, false), "once");
    // the cross, then an opening before the app's look at the state
    watch.note_close();
    assert!(watch.closed(&ctx, panel, false), "the cross's closing saves");
    assert!(!watch.closed(&ctx, panel, false), "once");
    // two closes between two frames: one save holds every change
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(!panel);
    assert!(watch.closed(&ctx, panel, false));
    assert!(!watch.closed(&ctx, panel, false));
    // a close recorded nowhere (RLVa, a logout): found by the state
    panel = true;
    assert!(!watch.closed(&ctx, panel, false));
    panel = false;
    assert!(watch.closed(&ctx, panel, false), "found closed after being open");
    assert!(!watch.closed(&ctx, panel, false));
}

/// #3239, #5166: a close while Preferences are not drawn (the Loading screen,
/// the interface hidden: `draw_options` is skipped, Ctrl+P still toggles)
/// is seen by the app's per-frame check, once, even when they open again
/// before they are drawn.
#[test]
fn a_close_while_preferences_are_not_drawn_saves_once() {
    let ctx = egui::Context::default();
    let mut watch = SaveOnClose::default();
    let mut panel = false;
    let mut saves = 0;
    // drawn and open
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    saves += usize::from(watch.closed(&ctx, panel, false));
    // not drawn from now on: Ctrl+P closes, the frames go on
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    for _ in 0..3 {
        saves += usize::from(watch.closed(&ctx, panel, false));
    }
    assert_eq!(saves, 1, "closed while not drawn: saved once");
    // opened and closed again, a frame apart, still not drawn
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    saves += usize::from(watch.closed(&ctx, panel, false));
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    saves += usize::from(watch.closed(&ctx, panel, false));
    assert_eq!(saves, 2);
}

/// #3239: the cross of Preferences' window outside the viewer's while their
/// code does not run (Ctrl+Alt+F1 hides the interface: `outside::keep`)
/// closes that window at once and saves then, once; when the interface
/// comes back, their code runs the close it was told of without a second
/// save. A close their code then drops leaves the next close saving.
#[test]
fn a_close_outside_while_the_interface_is_hidden_saves_once() {
    let ctx = egui::Context::default();
    let mut watch = SaveOnClose::default();
    let mut saves = 0;
    let mut frame = |watch: &mut SaveOnClose, open: bool, outside: bool| saves += usize::from(watch.closed(&ctx, open, outside));
    // open, outside the viewer's window, the interface hidden
    frame(&mut watch, true, false);
    frame(&mut watch, true, false);
    // its cross: the window outside gone, their code not told yet
    for _ in 0..3 {
        frame(&mut watch, true, true);
    }
    // the interface back: their code runs the close (the frame after,
    // the window is no longer listed as closed outside)
    watch.note_close();
    frame(&mut watch, false, true);
    for _ in 0..3 {
        frame(&mut watch, false, false);
    }
    drop(frame);
    assert_eq!(saves, 1, "saved when the window outside closed, not again");
    // opened again and closed by its cross inside: saved as usual
    assert!(!watch.closed(&ctx, true, false));
    watch.note_close();
    assert!(watch.closed(&ctx, false, false), "the next close saves");
    // closed outside, then the close dropped by their code (still open)
    assert!(!watch.closed(&ctx, true, false));
    assert!(watch.closed(&ctx, true, true), "saved at the close outside");
    assert!(!watch.closed(&ctx, true, true));
    assert!(!watch.closed(&ctx, true, false), "their code kept them open");
    watch.note_close();
    assert!(watch.closed(&ctx, false, false), "the next close saves again");
    // Ctrl+P closes them before their code runs again: one save in all
    assert!(!watch.closed(&ctx, true, false));
    assert!(watch.closed(&ctx, true, true));
    let mut panel = true;
    crate::ui::widgets::toggle_floater(&ctx, WINDOW, &mut panel);
    assert!(!panel);
    assert!(!watch.closed(&ctx, panel, true), "saved already");
    assert!(!watch.closed(&ctx, panel, false));
}

/// Click the row's list, whose value reads `shown`; the texts once it is open.
fn open_list(frames: &mut Frames, s: &mut Settings, page: Page, tab: usize, shown: &str) -> Vec<crate::ui::widgets::elide_tests::Text> {
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let mut frame = |frames: &mut Frames, events| page_frame(frames, s, &mut st, &mut r, page, tab, events);
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(frames, Vec::new());
    }
    let at = texts.iter().find(|t| t.source == shown).expect("the list's value").rect.center();
    for events in click(at) {
        frame(frames, events);
    }
    for _ in 0..4 {
        texts = frame(frames, Vec::new());
    }
    texts
}

#[test]
fn the_language_list_opens_on_the_current_language() {
    let mut frames = Frames::new();
    // (the system's own language is at the top of the list)
    let code = if aurora_i18n::system_language().starts_with("uk") {
        "tr"
    } else {
        "uk"
    };
    let mut s = Settings {
        language: code.to_owned(),
        ..Default::default()
    };
    let name = format!("{} ({code})", aurora_i18n::text_in(code, "language-name"));
    let texts = open_list(&mut frames, &mut s, Page::System, 0, &name);
    let first = aurora_i18n::tr!("language-system");
    // (its row shows it too)
    assert_eq!(
        texts.iter().filter(|t| t.source == name).count(),
        2,
        "the current language is in view"
    );
    assert!(!texts.iter().any(|t| t.source == first), "the list is longer than it shows");
}

#[test]
fn a_list_of_the_shared_rows_opens_on_its_current_choice() {
    use crate::world::names::GroupTitles;

    let mut frames = Frames::new();
    // (short enough for the four choices to need scrolling)
    frames.ctx.all_styles_mut(|style| style.spacing.combo_height = 40.0);
    let [first, .., last] = GroupTitles::ALL;
    let mut s = Settings {
        group_titles: last,
        ..Default::default()
    };
    let texts = open_list(&mut frames, &mut s, Page::Avatars, 1, last.label());
    assert_eq!(
        texts.iter().filter(|t| t.source == last.label()).count(),
        2,
        "the current choice is in view"
    );
    assert!(!texts.iter().any(|t| t.source == first.label()), "the list is longer than it shows");
}

/// Debug Settings takes any text for the language: what the list shows as
/// current is where it opens and where the arrows start.
#[test]
fn the_language_list_knows_the_current_language_by_its_other_names() {
    let code = if aurora_i18n::system_language().starts_with("uk") {
        "tr"
    } else {
        "uk"
    };
    let name = format!("{} ({code})", aurora_i18n::text_in(code, "language-name"));
    let region = format!("{code}-{}", if code == "uk" { "UA" } else { "TR" });
    let system = aurora_i18n::tr!("language-system");
    // the entry below the current one
    let next = |saved: &str, shown: &str| {
        let mut frames = Frames::new();
        let mut s = Settings {
            language: saved.to_owned(),
            ..Default::default()
        };
        let texts = open_list(&mut frames, &mut s, Page::System, 0, shown);
        assert_eq!(texts.iter().filter(|t| t.source == shown).count(), 2, "{saved:?} is in view");
        assert_eq!(s.language, saved, "opening the list changes nothing");
        let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
        for key in [egui::Key::ArrowDown, egui::Key::Enter] {
            for pressed in [true, false] {
                let press = egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                };
                page_frame(&mut frames, &mut s, &mut st, &mut r, Page::System, 0, vec![press]);
            }
        }
        assert!(r.changed);
        s.language
    };
    assert_eq!(next(&region, &name), next(code, &name));
    assert_eq!(next("", system), next("default", system));
}

#[test]
fn a_sound_device_found_while_its_list_is_open_comes_into_view() {
    let mut frames = Frames::new();
    let mut s = Settings::default();
    s.audio.output_device = "Device 25".to_owned();
    let mut st = OptionsUi {
        devices_listing: true,
        ..Default::default()
    };
    let mut r = OptionsResult::default();
    let mut frame = |st: &mut OptionsUi, events| page_frame(&mut frames, &mut s, st, &mut r, Page::Sound, 0, events);
    let shown = |texts: &[crate::ui::widgets::elide_tests::Text]| texts.iter().filter(|t| t.source == "Device 25").count();
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frame(&mut st, Vec::new());
    }
    let at = texts
        .iter()
        .find(|t| t.source == "Device 25")
        .expect("the device's row")
        .rect
        .center();
    for events in click(at) {
        frame(&mut st, events);
    }
    for _ in 0..4 {
        texts = frame(&mut st, Vec::new());
    }
    assert_eq!(shown(&texts), 1, "only its row shows it");
    let looking = aurora_i18n::tr!("ui-options-listing-devices");
    assert!(texts.iter().any(|t| t.source == looking), "the list is open");

    st.output_devices = (0..40).map(|i| format!("Device {i}")).collect();
    st.devices_listing = false;
    for _ in 0..4 {
        texts = frame(&mut st, Vec::new());
    }
    assert_eq!(shown(&texts), 2, "the current device is in view");
    // the page behind the list has not moved
    assert!(texts.iter().any(|t| t.source == "Device 25" && t.rect.center().distance(at) < 1.0));
}

/// The catalogue key of every row's label, with its page.
fn label_keys() -> Vec<(Page, &'static str)> {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut s = Settings::default();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    let mut out = Vec::new();
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Collect, "");
        for page in Page::ALL {
            run_page(&mut cx, page, None);
        }
        out = std::mem::take(&mut cx.label_keys);
    });
    out
}

/// The search's counts for `query`, typos forgiven as the window does.
fn search_counts(query: &str) -> Counts {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut s = Settings::default();
    let d = Settings::default();
    let mut st = OptionsUi::default();
    let mut r = OptionsResult::default();
    let mut counts = Counts::default();
    run_ui(&ctx, egui::RawInput::default(), |ui| {
        let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Count, query);
        for page in Page::ALL {
            run_page(&mut cx, page, None);
        }
        counts = std::mem::take(&mut cx.counts);
    });
    counts.forgive_typos();
    counts
}

/// Every `prefs-keywords-<key>` of the English catalogue names the label
/// of a Preferences row: a key renamed, a typo or a label the row builds
/// itself (out of `key_of`'s reach) would leave its words unused.
#[test]
fn preferences_search_keywords_name_preferences_rows() {
    let rows: std::collections::HashSet<&str> = label_keys().into_iter().map(|(_, key)| key).collect();
    let english = aurora_i18n::SOURCES
        .iter()
        .find(|(code, _)| *code == "en")
        .map(|(_, source)| *source)
        .expect("English catalogue");
    let keys: Vec<&str> = english
        .lines()
        .filter_map(|line| line.strip_prefix("prefs-keywords-"))
        .filter_map(|line| line.split(" = ").next())
        .collect();
    assert!(keys.len() > 100, "{}", keys.len());
    let unknown: Vec<&&str> = keys.iter().filter(|key| !rows.contains(**key)).collect();
    assert!(unknown.is_empty(), "keywords for no Preferences row: {unknown:?}");
}

/// Each query is in no label or hint of English: only its row's keywords
/// can find it.
#[test]
fn preferences_search_finds_a_setting_by_its_other_names() {
    for (query, page) in [
        ("view distance", Page::Graphics),
        ("jelly dolls", Page::Graphics),
        ("vsync", Page::Graphics),
        ("timestamps", Page::Chat),
        ("voice key", Page::Sound),
        ("colorblind", Page::Accessibility),
    ] {
        let counts = search_counts(query);
        assert!(counts.hits(page) > 0, "{query}: {:?}", counts.hits);
        assert!(!counts.typos, "{query}");
    }
}

#[test]
fn preferences_search_forgives_a_typo_only_when_nothing_is_found() {
    // as typed: no row, so the rows a letter off are the hits
    let typo = search_counts("shadwos");
    assert!(typo.typos);
    assert!(typo.hits(Page::Graphics) > 0, "{:?}", typo.hits);
    // found as typed: a near word adds nothing
    let exact = search_counts("shadows");
    assert!(!exact.typos);
    assert!(exact.hits(Page::Graphics) > 0);
    // two letters off, nothing
    let far = search_counts("shdwaos");
    assert!(far.hits.is_empty(), "{:?}", far.hits);
}

/// The font's other names lead to the font, not to the colour of the chat
/// mentions, whose row is labelled "Font" too.
#[test]
fn preferences_search_finds_the_font_by_its_other_names() {
    let names = |label: &str| crate::ui::search_words::keywords("prefs-keywords", aurora_i18n::key_of(label).expect("a catalogue label"));
    let font = names(aurora_i18n::tr!("ui-options-bundled-fonts"));
    assert!(
        font.iter().any(|n| n == "typeface") && font.iter().any(|n| n == "font family"),
        "{font:?}"
    );
    assert!(names(aurora_i18n::tr!("ui-options-font")).is_empty());
}

/// A search works each row out once, when it is counted: the frames that
/// draw it, and the counts taken again, read the answers. Another search
/// starts over, and a row whose choices change is looked at again.
#[test]
fn preferences_search_works_each_row_out_once() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let (mut s, d) = (Settings::default(), Settings::default());
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let mut pass = |st: &mut OptionsUi, mode: Mode, query: &str| {
        let mut drawn = 0;
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            let mut cx = Cx::new(ui, p, &mut s, &d, st, &mut r, mode, query);
            for page in Page::ALL {
                run_page(&mut cx, page, None);
            }
            drawn = cx.drawn;
            if mode == Mode::Count {
                let mut counts = std::mem::take(&mut cx.counts);
                counts.forgive_typos();
                st.counts = counts;
                st.counted = Some((0.0, query.to_owned()));
            }
        });
        drawn
    };
    let mut before = 0;
    for query in ["view distance", "distnace"] {
        pass(&mut st, Mode::Count, query);
        let counted = st.answers.worked;
        assert!(counted > before + 100, "{query}: another search is worked out");
        let hits: usize = st.counts.hits.iter().map(|(_, n)| n).sum();
        for _ in 0..3 {
            assert_eq!(pass(&mut st, Mode::Search, query), hits, "{query}: the rows counted are drawn");
        }
        pass(&mut st, Mode::Count, query);
        assert_eq!(st.answers.worked, counted, "{query}: nothing worked out again");
        before = counted;
    }

    // the choices of a row change under the same search
    let row = |st: &mut OptionsUi, choices: &str| {
        let mut hits = 0;
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            let (mut s, d) = (Settings::default(), Settings::default());
            let mut r = OptionsResult::default();
            let mut cx = Cx::new(ui, p, &mut s, &d, st, &mut r, Mode::Count, "qzxwv");
            cx.keywords(choices)
                .row("A row", "", &crate::ui::options::cx::field!(font), |_, _| false);
            hits = cx.counts.hits.iter().map(|(_, n)| n).sum();
        });
        hits
    };
    assert_eq!(row(&mut st, "first"), 0);
    assert_eq!(row(&mut st, "qzxwvk"), 1);
    assert_eq!(row(&mut st, "first"), 0);
}

/// The user's language file may have the code of the catalogue it replaces
/// (`en`) and change only an entry's other names: the search under way takes
/// them at the switch. A setting named after the money keeps its other names
/// on a grid with a money of its own.
#[test]
fn preferences_search_follows_the_language_file_and_the_money() {
    // the catalogue and the money are shared by every test of a run: a
    // process of its own
    const ALONE: &str = "AURORA_TEST_SEARCH_CATALOGUE_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let path = concat!(module_path!(), "::preferences_search_follows_the_language_file_and_the_money");
        let (_, name) = path.split_once("::").expect("test module path");
        let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([name, "--exact", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .expect("the test binary starts");
        let stdout = String::from_utf8_lossy(&run.stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "the run on its own failed:\n{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "the run on its own ran this test:\n{stdout}");
        return;
    }
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let (mut s, d) = (Settings::default(), Settings::default());
    // the same window all along: it keeps its answers
    let (mut st, mut r) = (OptionsUi::default(), OptionsResult::default());
    let mut hits = |query: &str| {
        let mut hits = 0;
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            let mut cx = Cx::new(ui, p, &mut s, &d, &mut st, &mut r, Mode::Count, query);
            for page in Page::ALL {
                run_page(&mut cx, page, None);
            }
            hits = cx.counts.hits.iter().map(|(_, n)| n).sum::<usize>();
        });
        hits
    };

    // `en.ftl`: the language of the bundled catalogue it stands in for
    aurora_i18n::install_user_catalog("en", "prefs-keywords-common-draw-distance = qzxwvk").expect("a readable file");
    for file in [false, true, false] {
        aurora_i18n::select_with("en", file, None);
        assert_eq!(aurora_i18n::language(), "en");
        assert_eq!(hits("qzxwvk") > 0, file, "with the language file: {file}");
    }

    let balance = hits("linden dollars");
    assert!(balance > 0);
    aurora_i18n::set_currency("KC");
    assert_eq!(hits("linden dollars"), balance, "{}", aurora_i18n::tr!("ui-options-show-balance"));
    aurora_i18n::set_currency("");
    aurora_i18n::select("default", None);
}

/// The page of game controls draws the rows of one mode: Quick Find opens it
/// on the mode of the row it found, whatever was edited or waited for before.
#[test]
fn a_row_of_another_game_control_mode_shows_its_mode() {
    use crate::game_control::Mode as Gc;
    let index = palette_index().expect("built at once in a test");
    let rows = index.iter().map(|r| &r.row).filter(|r| r.page == Page::GameControls && r.tab == 0);
    let mut modes = HashSet::new();
    for row in rows {
        let mode = row
            .key
            .split_once(':')
            .and_then(|(_, link)| pages::game_controls::mode_of_link(link));
        let edited = if mode == Some(Gc::Captive) { Gc::Avatar } else { Gc::Captive };
        let mut st = OptionsUi {
            game_control_mode: Some(edited),
            game_control_capture: Some(pages::game_controls::Capture {
                mode: edited,
                axis: false,
                action: crate::game_control::mappings::button_choices(edited)[0],
            }),
            ..Default::default()
        };
        st.open_row(row);
        assert_eq!(st.game_control_mode, Some(mode.unwrap_or(edited)), "{}", row.key);
        assert_eq!(st.game_control_capture.is_some(), mode.is_none(), "{}", row.key);
        modes.extend(mode.map(|mode| mode as u8));
    }
    assert_eq!(modes.len(), Gc::ALL.len(), "a row of each mode");

    // on the page itself
    let row = index
        .iter()
        .map(|r| &r.row)
        .find(|r| r.key.ends_with(":game_control.flycam_allow_roll"));
    let mut st = OptionsUi {
        game_control_mode: Some(Gc::Avatar),
        ..Default::default()
    };
    st.open_row(row.expect("the row"));
    let (mut s, mut r) = (Settings::default(), OptionsResult::default());
    let texts = page_frame(&mut Frames::new(), &mut s, &mut st, &mut r, Page::GameControls, 0, Vec::new());
    let label = aurora_i18n::tr!("game-control-allow-roll");
    assert!(texts.iter().any(|t| t.source == label), "the page shows it");
}
