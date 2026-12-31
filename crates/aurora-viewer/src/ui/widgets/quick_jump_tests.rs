use std::cell::Cell;

use super::quick_jump::{help_text, label};
use super::{Floater, icon_button, icon_menu};
use egui::{Context, Event, Id, Key, Modifiers, Pos2, Rect, Vec2};

fn key_event(key: Key, ctrl: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            ctrl,
            command: ctrl,
            ..Default::default()
        },
    }
}

#[test]
fn floater_quick_jump_finds_and_focuses_matching_control_and_escape_restores_focus() {
    let help_note = aurora_i18n::tr!(
        "floater-quick-jump-help",
        cmd = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }
    );
    assert!(help_text("Sample help").contains(&help_note));
    assert_eq!(help_text(&help_note), help_note);

    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let create_id = Cell::new(Id::NULL);
    let phys_id = Cell::new(Id::NULL);
    let temp_id = Cell::new(Id::NULL);
    let sphere_id = Cell::new(Id::NULL);
    let mut phys = false;
    let mut temp = false;

    let mut frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("qj_test", "Build", egui::pos2(20.0, 20.0), Vec2::new(300.0, 240.0))
                    .help("Sample help")
                    .show(ui.ctx(), &p, &mut open, |ui| {
                        create_id.set(ui.button("Create").id);
                        phys_id.set(ui.checkbox(&mut phys, "Physical").id);
                        temp_id.set(ui.checkbox(&mut temp, "Temporary").id);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
                        ui.painter().rect_filled(rect, 4.0, p.field);
                        label(ui.ctx(), resp.id, "Sphere");
                        sphere_id.set(resp.id);
                    });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    // Initial render focuses "Create" when opened via focus_floater.
    super::focus_floater(&ctx, "qj_test");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(create_id.get()));

    // Ctrl+/ opens Quick-Jump, typing "phys" and pressing Enter on the very next frame
    // (no idle frame) refreshes matches first and focuses "Physical".
    frame(vec![key_event(Key::Slash, true)]);
    frame(vec![Event::Text("phys".into())]);
    frame(vec![key_event(Key::Enter, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(phys_id.get()));

    // Ctrl+/ + "sph" matches the icon-only "Sphere" control registered via quick_jump_label.
    frame(vec![key_event(Key::Slash, true)]);
    frame(vec![Event::Text("sph".into())]);
    frame(vec![key_event(Key::Enter, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(sphere_id.get()));

    // One-letter typo ("phyiscal") still matches "Physical" via search_words::near.
    frame(vec![key_event(Key::Slash, true)]);
    frame(vec![Event::Text("phyiscal".into())]);
    frame(vec![key_event(Key::Enter, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(phys_id.get()));

    // Ctrl+/ + Escape closes Quick-Jump and restores focus to "Physical".
    frame(vec![key_event(Key::Slash, true)]);
    frame(Vec::new());
    frame(vec![key_event(Key::Escape, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(phys_id.get()));
}

#[test]
fn floater_quick_jump_finds_icon_buttons_and_icon_menus() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let voice_id = Cell::new(Id::NULL);
    let more_id = Cell::new(Id::NULL);

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("qj_icons", "Conversations", egui::pos2(20.0, 20.0), Vec2::new(300.0, 200.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open,
                    |ui| {
                        ui.horizontal(|ui| {
                            let _ = icon_button(ui, &p, "phone-filled", "Voice call", true);
                            let v_id = ui
                                .ctx()
                                .viewport(|v| {
                                    v.this_pass
                                        .widgets
                                        .get_layer(ui.layer_id())
                                        .filter(|w| w.sense.is_focusable())
                                        .last()
                                        .map(|w| w.id)
                                })
                                .unwrap();
                            voice_id.set(v_id);
                            icon_menu(ui, &p, "dots-filled", "More", |_| {});
                            let m_id = ui
                                .ctx()
                                .viewport(|v| {
                                    v.this_pass
                                        .widgets
                                        .get_layer(ui.layer_id())
                                        .filter(|w| w.sense.is_focusable())
                                        .last()
                                        .map(|w| w.id)
                                })
                                .unwrap();
                            more_id.set(m_id);
                        });
                    },
                );
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    frame(Vec::new());
    frame(Vec::new());

    frame(vec![key_event(Key::Slash, true)]);
    frame(vec![Event::Text("voi".into())]);
    frame(Vec::new());
    frame(vec![key_event(Key::Enter, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(voice_id.get()));

    frame(vec![key_event(Key::Slash, true)]);
    frame(vec![Event::Text("mor".into())]);
    frame(Vec::new());
    frame(vec![key_event(Key::Enter, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(more_id.get()));
}

#[test]
fn ctrl_f6_cycles_focus_across_open_floaters_in_both_directions() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let ids = [Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)];

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                for (i, (id, title, x)) in [("f6_a", "Alpha", 20.0), ("f6_b", "Beta", 260.0), ("f6_c", "Gamma", 500.0)]
                    .into_iter()
                    .enumerate()
                {
                    let mut open = true;
                    Floater::new(id, title, egui::pos2(x, 20.0), Vec2::new(220.0, 140.0)).show(ui.ctx(), &p, &mut open, |ui| {
                        ids[i].set(ui.button(title).id);
                    });
                }
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    let f6 = |shift: bool| Event::Key {
        key: Key::F6,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            ctrl: true,
            command: true,
            shift,
            ..Default::default()
        },
    };

    frame(Vec::new());
    super::focus_floater(&ctx, "f6_a");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(ids[0].get()));

    // Forward: A -> B -> C -> A
    for expected in [1, 2, 0] {
        frame(vec![f6(false)]);
        frame(Vec::new());
        frame(Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(ids[expected].get()));
    }

    // Backward: A -> C -> B
    for expected in [2, 1] {
        frame(vec![f6(true)]);
        frame(Vec::new());
        frame(Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(ids[expected].get()));
    }
}

#[test]
fn shift_f10_opens_context_menu_on_focused_control() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let btn_id = Cell::new(Id::NULL);
    let fired = Cell::new(false);

    let frame = |events: Vec<Event>| {
        let mut all = super::take_synthetic_context_click(&ctx);
        all.extend(events);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events: all,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("sf10_test", "Contacts", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open,
                    |ui| {
                        let resp = ui.button("Neon Lyter");
                        btn_id.set(resp.id);
                        crate::ui::menu::context_menu(&resp, &p, |ui| {
                            if crate::ui::menu::item(ui, &p, "message-circle-filled", "Send IM") {
                                fired.set(true);
                            }
                        });
                    },
                );
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    let key = |k: Key, shift: bool| Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Default::default()
        },
    };

    super::focus_floater(&ctx, "sf10_test");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_id.get()));

    frame(vec![key(Key::F10, true)]);
    frame(Vec::new());
    frame(Vec::new());
    // Escape dismisses the context menu and restores focus to the owner button.
    frame(vec![key(Key::Escape, false)]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_id.get()), "Escape restores owner focus");

    // Reopening with Shift+F10 immediately works again and ArrowDown+Enter runs the first item.
    frame(vec![key(Key::F10, true)]);
    frame(Vec::new());
    frame(Vec::new());
    frame(vec![key(Key::ArrowDown, false)]);
    frame(vec![key(Key::Enter, false)]);
    frame(Vec::new());
    assert!(fired.get(), "Shift+F10 opens context menu and ArrowDown+Enter runs first item");
}

#[test]
fn shift_f10_raises_covered_floater_and_opens_owner_context_menu() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let owner_btn = Cell::new(Id::NULL);
    let owner_fired = Cell::new(false);
    let cover_fired = Cell::new(false);

    let frame = |events: Vec<Event>| {
        let mut all = super::take_synthetic_context_click(&ctx);
        all.extend(events);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events: all,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open_a = true;
                Floater::new("sf10_owner", "Owner", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open_a,
                    |ui| {
                        let resp = ui.button("Target");
                        owner_btn.set(resp.id);
                        crate::ui::menu::context_menu(&resp, &p, |ui| {
                            if crate::ui::menu::item(ui, &p, "star", "Owner item") {
                                owner_fired.set(true);
                            }
                        });
                    },
                );
                let mut open_b = true;
                Floater::new("sf10_cover", "Cover", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open_b,
                    |ui| {
                        let resp = ui.button("Cover button");
                        crate::ui::menu::context_menu(&resp, &p, |ui| {
                            if crate::ui::menu::item(ui, &p, "star", "Cover item") {
                                cover_fired.set(true);
                            }
                        });
                    },
                );
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    let key = |k: Key, shift: bool| Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Default::default()
        },
    };

    frame(Vec::new());
    super::focus_floater(&ctx, "sf10_owner");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(owner_btn.get()));

    // Place the cover floater on top without moving keyboard focus.
    super::to_front_id(
        &ctx,
        Id::unique("sf10_cover"),
        egui::LayerId::new(egui::Order::Middle, Id::unique("sf10_cover")),
    );
    frame(Vec::new());

    frame(vec![key(Key::F10, true)]);
    frame(Vec::new());
    frame(Vec::new());
    frame(vec![key(Key::ArrowDown, false)]);
    frame(vec![key(Key::Enter, false)]);
    frame(Vec::new());
    assert!(owner_fired.get(), "Shift+F10 opens the focused owner's menu even when covered");
    assert!(!cover_fired.get(), "covering floater must not receive the synthetic click");
}

#[test]
fn ctrl_f6_advances_past_floater_with_no_focusable_controls() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let btn_a = Cell::new(Id::NULL);
    let btn_c = Cell::new(Id::NULL);

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open_a = true;
                Floater::new("cyc_a", "A", egui::pos2(20.0, 20.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, &mut open_a, |ui| {
                    btn_a.set(ui.button("Button A").id);
                });
                let mut open_b = true;
                Floater::new("cyc_b", "B", egui::pos2(80.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, &mut open_b, |ui| {
                    ui.label("No controls");
                });
                let mut open_c = true;
                Floater::new("cyc_c", "C", egui::pos2(140.0, 60.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, &mut open_c, |ui| {
                    btn_c.set(ui.button("Button C").id);
                });
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };
    let tap_ctrl_f6 = || {
        let modifiers = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        vec![
            Event::Key {
                key: Key::F6,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Key {
                key: Key::F6,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };
    let top_middle = || {
        ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| m.areas().is_visible(l) && l.order == egui::Order::Middle)
                .last()
        })
        .map(|l| l.id)
    };

    frame(Vec::new());
    super::focus_floater(&ctx, "cyc_a");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_a.get()));

    // First Ctrl+F6 raises B (which has no focusable body controls) and releases A's focus.
    frame(tap_ctrl_f6());
    frame(Vec::new());
    assert_eq!(top_middle(), Some(Id::unique("cyc_b")));
    assert_eq!(
        ctx.memory(|m| m.focused()),
        None,
        "cycling to an empty floater releases focus from the departing floater"
    );

    // Second Ctrl+F6 advances past B to C instead of repeating B from stale focus in A.
    frame(tap_ctrl_f6());
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(top_middle(), Some(Id::unique("cyc_c")));
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_c.get()));
}

#[test]
fn quick_jump_excludes_fully_clipped_scroll_controls() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let top_id = Cell::new(Id::NULL);
    let hidden_id = Cell::new(Id::NULL);

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("qj_clip", "Clip", egui::pos2(20.0, 20.0), Vec2::new(260.0, 140.0)).show(ui.ctx(), &p, &mut open, |ui| {
                    egui::ScrollArea::vertical().max_height(60.0).show(ui, |ui| {
                        top_id.set(ui.button("Top button").id);
                        ui.add_space(200.0);
                        let resp = ui.button("Hidden bottom");
                        label(ui.ctx(), resp.id, "Hidden bottom");
                        hidden_id.set(resp.id);
                    });
                });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };
    let tap = |key: Key, ctrl: bool| {
        let modifiers = Modifiers {
            ctrl,
            command: ctrl,
            ..Default::default()
        };
        vec![
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };

    super::focus_floater(&ctx, "qj_clip");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(top_id.get()));

    // Fully clipped "Hidden bottom" is excluded even when explicitly labeled.
    frame(tap(Key::Slash, true));
    frame(vec![Event::Text("Hidden bottom".into())]);
    frame(tap(Key::Enter, false));
    frame(Vec::new());
    assert_ne!(ctx.memory(|m| m.focused()), Some(hidden_id.get()));
    let state = super::quick_jump::load(&ctx, Id::unique("qj_clip"));
    assert!(state.has_no_matches(), "clipped control must not appear in Quick-Jump matches");

    // Dismiss and confirm the visible "Top button" still matches and focuses.
    frame(tap(Key::Escape, false));
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(top_id.get()));

    frame(tap(Key::Slash, true));
    frame(vec![Event::Text("Top button".into())]);
    frame(tap(Key::Enter, false));
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(top_id.get()));
}

#[test]
fn ctrl_f6_follows_independent_focus_navigation_back_to_earlier_floater() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let btn_a = Cell::new(Id::NULL);
    let btn_b = Cell::new(Id::NULL);
    let btn_c = Cell::new(Id::NULL);

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                for (id, title, pos, btn) in [
                    ("nav_a", "A", egui::pos2(20.0, 20.0), &btn_a),
                    ("nav_b", "B", egui::pos2(80.0, 40.0), &btn_b),
                    ("nav_c", "C", egui::pos2(140.0, 60.0), &btn_c),
                ] {
                    let mut open = true;
                    Floater::new(id, title, pos, Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, &mut open, |ui| {
                        btn.set(ui.button(title).id);
                    });
                }
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };
    let tap_ctrl_f6 = || {
        let modifiers = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        vec![
            Event::Key {
                key: Key::F6,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Key {
                key: Key::F6,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };

    frame(Vec::new());
    super::focus_floater(&ctx, "nav_a");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_a.get()));

    // Ctrl+F6 moves A -> B.
    frame(tap_ctrl_f6());
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_b.get()));

    // Independent focus movement returns to A without raising A.
    ctx.memory_mut(|m| m.request_focus(btn_a.get()));
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_a.get()));

    // Next Ctrl+F6 advances from the focused A back to B, not C.
    frame(tap_ctrl_f6());
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_b.get()));
}

#[test]
fn ctrl_f6_closes_departing_quick_jump_so_enter_belongs_to_destination() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let alpha_id = Cell::new(Id::NULL);
    let phys_id = Cell::new(Id::NULL);
    let beta_id = Cell::new(Id::NULL);
    let beta_clicked = Cell::new(false);

    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open_a = true;
                Floater::new("qj_dep_a", "A", egui::pos2(20.0, 20.0), Vec2::new(220.0, 140.0)).show(ui.ctx(), &p, &mut open_a, |ui| {
                    alpha_id.set(ui.button("Alpha").id);
                    phys_id.set(ui.button("Physical").id);
                });
                let mut open_b = true;
                Floater::new("qj_dep_b", "B", egui::pos2(280.0, 20.0), Vec2::new(220.0, 140.0)).show(ui.ctx(), &p, &mut open_b, |ui| {
                    let resp = ui.button("Beta");
                    beta_id.set(resp.id);
                    if resp.clicked() {
                        beta_clicked.set(true);
                    }
                });
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };
    let tap = |key: Key, ctrl: bool| {
        let modifiers = Modifiers {
            ctrl,
            command: ctrl,
            ..Default::default()
        };
        vec![
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };

    super::focus_floater(&ctx, "qj_dep_a");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(alpha_id.get()));

    // Open Quick-Jump in A and search for "Physical".
    frame(tap(Key::Slash, true));
    frame(vec![Event::Text("Physical".into())]);

    // Cycle to B and press Enter immediately (no idle frame).
    frame(tap(Key::F6, true));
    frame(tap(Key::Enter, false));
    frame(Vec::new());

    assert_ne!(
        ctx.memory(|m| m.focused()),
        Some(phys_id.get()),
        "Enter after Ctrl+F6 must not jump back to A's departed Quick-Jump match"
    );
    assert_eq!(ctx.memory(|m| m.focused()), Some(beta_id.get()));
    assert!(
        beta_clicked.get(),
        "Enter immediately after Ctrl+F6 activates the destination button"
    );
    assert!(!super::quick_jump::load(&ctx, Id::unique("qj_dep_a")).open);
}

#[test]
fn quick_jump_matches_drag_value_by_adjacent_caption() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let mut dist = 1.0_f32;
    let dist_id = Cell::new(Id::NULL);
    let apply_id = Cell::new(Id::NULL);

    let mut frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("qj_val", "Values", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(ui.ctx(), &p, &mut open, |ui| {
                    apply_id.set(ui.button("Apply").id);
                    ui.horizontal(|ui| {
                        ui.label("Distance");
                        dist_id.set(ui.add(egui::DragValue::new(&mut dist)).id);
                    });
                });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };
    let tap = |key: Key, ctrl: bool| {
        let modifiers = Modifiers {
            ctrl,
            command: ctrl,
            ..Default::default()
        };
        vec![
            Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };

    super::focus_floater(&ctx, "qj_val");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(apply_id.get()));

    frame(tap(Key::Slash, true));
    frame(vec![Event::Text("Distance".into())]);
    frame(tap(Key::Enter, false));
    frame(Vec::new());
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(dist_id.get()),
        "DragValue matches its adjacent caption instead of its painted value"
    );

    frame(tap(Key::Slash, true));
    frame(vec![Event::Text("Apply".into())]);
    frame(tap(Key::Enter, false));
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(apply_id.get()));
}

#[test]
fn auto_focus_skips_scrolled_out_control_and_focuses_visible_one() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let above_id = Cell::new(Id::NULL);
    let visible_id = Cell::new(Id::NULL);

    let frame = || {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("af_clip", "Scroll", egui::pos2(20.0, 20.0), Vec2::new(260.0, 140.0)).show(ui.ctx(), &p, &mut open, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(60.0)
                        .vertical_scroll_offset(200.0)
                        .show(ui, |ui| {
                            above_id.set(ui.button("Scrolled above").id);
                            ui.add_space(180.0);
                            visible_id.set(ui.button("Visible button").id);
                        });
                });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    // Let the scroll offset settle before requesting auto-focus.
    frame();
    frame();
    super::focus_floater(&ctx, "af_clip");
    frame();
    frame();
    assert_ne!(ctx.memory(|m| m.focused()), Some(above_id.get()));
    assert_eq!(ctx.memory(|m| m.focused()), Some(visible_id.get()));
}

#[test]
fn shift_f10_converts_bar_scaled_target_to_screen_coordinates() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let btn_id = Cell::new(Id::NULL);
    let local_center = Cell::new(Pos2::ZERO);
    let layer = egui::LayerId::new(egui::Order::Foreground, Id::unique("sf10_scaled_bar"));

    let frame = || {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                ui.ctx().set_transform_layer(layer, egui::emath::TSTransform::from_scaling(1.5));
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fade_in(false)
                    .fixed_pos(egui::pos2(40.0, 60.0))
                    .show(ui.ctx(), |ui| {
                        let resp = ui.button("Scaled toolbar button");
                        btn_id.set(resp.id);
                        local_center.set(resp.interact_rect.center());
                    });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    frame();
    ctx.memory_mut(|m| m.request_focus(btn_id.get()));
    frame();
    super::request_context_menu_for_focused(&ctx);
    let events = super::take_synthetic_context_click(&ctx);
    let pos = events.iter().find_map(|ev| match ev {
        Event::PointerMoved(p) => Some(*p),
        _ => None,
    });
    let expected = local_center.get() * 1.5;
    let pos = pos.expect("emits synthetic secondary click");
    assert!(
        (pos - expected).length() < 1.0,
        "expected scaled screen position {expected:?}, got {pos:?} (local {:?})",
        local_center.get()
    );
}

#[test]
fn auto_focus_enables_keyboard_focus_indicator_after_pointer_press() {
    let ctx = Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let btn_id = Cell::new(Id::NULL);
    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("af_ring", "Ring", egui::pos2(20.0, 20.0), Vec2::new(220.0, 120.0)).show(ui.ctx(), &p, &mut open, |ui| {
                    btn_id.set(ui.button("Target").id);
                });
            },
        );
        crate::ui::login::test_output(out)
    };
    let has_focus_ring = |out: &egui::FullOutput| {
        out.shapes.iter().any(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Rect(rect)
                    if (rect.stroke == egui::Stroke::new(2.0, p.ink) || rect.stroke == egui::Stroke::new(1.0, p.ink))
                        && rect.fill == egui::Color32::TRANSPARENT
            )
        })
    };

    frame(Vec::new());
    frame(Vec::new());
    // Pointer press hides the keyboard focus indicator.
    frame(vec![
        Event::PointerButton {
            pos: egui::pos2(700.0, 500.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos: egui::pos2(700.0, 500.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    super::focus_floater(&ctx, "af_ring");
    frame(Vec::new());
    let out = frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_id.get()));
    assert!(
        has_focus_ring(&out),
        "auto-focus should enable the visible keyboard focus indicator after a pointer press"
    );
}

#[test]
fn clear_pending_context_click_cancels_queued_click_without_arming_menu_mode() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let btn_id = Cell::new(Id::NULL);
    let layer = egui::LayerId::new(egui::Order::Foreground, Id::unique("sf10_cancel_test"));
    let frame = || {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fade_in(false)
                    .fixed_pos(egui::pos2(40.0, 60.0))
                    .show(ui.ctx(), |ui| {
                        btn_id.set(ui.button("Owner").id);
                    });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    frame();
    ctx.memory_mut(|m| m.request_focus(btn_id.get()));
    frame();
    super::request_context_menu_for_focused(&ctx);
    super::clear_pending_context_click(&ctx);
    assert!(super::take_synthetic_context_click(&ctx).is_empty());
}

#[test]
fn shift_f10_escape_restores_owner_focus_and_visible_focus_indicator() {
    let ctx = Context::default();
    let theme = crate::theme::Theme::default();
    theme.apply(&ctx, 1.0);
    let p = theme.palette();
    let btn_id = Cell::new(Id::NULL);
    let frame = |events: Vec<Event>| {
        let mut all = super::take_synthetic_context_click(&ctx);
        all.extend(events);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events: all,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("sf10_ring", "Ring", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(ui.ctx(), &p, &mut open, |ui| {
                    let resp = ui.button("Target");
                    btn_id.set(resp.id);
                    crate::ui::menu::context_menu(&resp, &p, |ui| {
                        let _ = crate::ui::menu::item(ui, &p, "star", "Action");
                    });
                });
                super::finish_floater_navigation(ui.ctx());
            },
        );
        crate::ui::login::test_output(out)
    };
    let has_focus_ring = |out: &egui::FullOutput| {
        out.shapes.iter().any(|shape| {
            matches!(
                &shape.shape,
                egui::Shape::Rect(rect)
                    if (rect.stroke == egui::Stroke::new(2.0, p.ink) || rect.stroke == egui::Stroke::new(1.0, p.ink))
                        && rect.fill == egui::Color32::TRANSPARENT
            )
        })
    };
    let key = |k: Key, shift: bool| Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Default::default()
        },
    };

    super::focus_floater(&ctx, "sf10_ring");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_id.get()));

    // Shift+F10 injects a synthetic secondary click (which clears KeyboardFocus);
    // Escape must restore both focus and the visible focus outline on the owner.
    frame(vec![key(Key::F10, true)]);
    frame(Vec::new());
    frame(Vec::new());
    frame(vec![key(Key::Escape, false)]);
    let out = frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_id.get()));
    assert!(
        has_focus_ring(&out),
        "Escape closing a Shift+F10 context menu should restore the visible keyboard focus indicator"
    );
}

#[test]
fn ctrl_slash_and_text_in_same_frame_routes_text_to_quick_jump_not_body_text_edit() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let body_text_id = Id::unique("qj_same_frame_body_edit");
    let mut body_text = String::new();
    let mut frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open = true;
                Floater::new("qj_same_frame", "Same Frame", egui::pos2(20.0, 20.0), Vec2::new(260.0, 160.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open,
                    |ui| {
                        ui.add(egui::TextEdit::singleline(&mut body_text).id(body_text_id));
                        let _ = ui.button("Execute");
                    },
                );
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    frame(Vec::new());
    ctx.memory_mut(|m| m.request_focus(body_text_id));
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(body_text_id));

    frame(vec![
        Event::Key {
            key: Key::Slash,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        },
        Event::Text("x".into()),
    ]);
    assert_eq!(body_text, "", "body TextEdit must not consume characters typed with Ctrl+/");
    let qj = super::quick_jump::load(&ctx, Id::unique("qj_same_frame"));
    assert!(qj.open, "Quick-Jump should open on Ctrl+/");
    assert_eq!(qj.query(), "x", "Quick-Jump should consume text typed in the same frame as Ctrl+/");
}

#[test]
fn stale_quick_jump_does_not_hijack_escape_after_another_floater_takes_focus() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let floater_a_btn = Cell::new(Id::NULL);
    let floater_b_edit_id = Id::unique("stale_qj_b_edit");
    let mut b_text = String::new();
    let escape_left_for_others = Cell::new(false);
    let mut show_b = false;

    let mut frame = |show_b: bool, events: Vec<Event>| {
        escape_left_for_others.set(false);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open_a = true;
                Floater::new("stale_qj_a", "Floater A", egui::pos2(20.0, 20.0), Vec2::new(240.0, 140.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open_a,
                    |ui| {
                        floater_a_btn.set(ui.button("Alpha action").id);
                    },
                );
                escape_left_for_others.set(ui.ctx().input(|i| i.key_pressed(Key::Escape)));
                if show_b {
                    let mut open_b = true;
                    Floater::new("stale_qj_b", "Floater B", egui::pos2(300.0, 20.0), Vec2::new(240.0, 140.0)).show(
                        ui.ctx(),
                        &p,
                        &mut open_b,
                        |ui| {
                            let resp = ui.add(egui::TextEdit::singleline(&mut b_text).id(floater_b_edit_id));
                            if !resp.has_focus() {
                                resp.request_focus();
                            }
                        },
                    );
                }
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    // Focus Floater A's button and open Quick-Jump there.
    super::focus_floater(&ctx, "stale_qj_a");
    frame(show_b, Vec::new());
    frame(show_b, Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(floater_a_btn.get()));
    frame(
        show_b,
        vec![Event::Key {
            key: Key::Slash,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    frame(show_b, Vec::new());
    assert!(super::quick_jump::load(&ctx, Id::unique("stale_qj_a")).open);

    // Floater B opens later in the same pass and takes focus from Quick-Jump.
    show_b = true;
    frame(show_b, Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(floater_b_edit_id));
    assert!(super::quick_jump::load(&ctx, Id::unique("stale_qj_a")).open);

    // Escape must NOT be consumed by Floater A's stale Quick-Jump and must NOT restore A's button.
    frame(
        show_b,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(escape_left_for_others.get(), "stale Quick-Jump must not consume Escape");
    assert!(!super::quick_jump::load(&ctx, Id::unique("stale_qj_a")).open);
    assert_ne!(
        ctx.memory(|m| m.focused()),
        Some(floater_a_btn.get()),
        "stale Quick-Jump must not restore Floater A's previous button focus"
    );
}

#[test]
fn drag_value_edit_history_does_not_change_auto_focus_or_ctrl_f6_targets() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let mixed_drag_id = Cell::new(Id::NULL);
    let mixed_btn_id = Cell::new(Id::NULL);
    let numeric_drag_id = Cell::new(Id::NULL);
    let mut mixed_val = 1.0f32;
    let mut numeric_val = 2.0f32;

    let mut frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                let mut open_mixed = true;
                Floater::new("dv_mixed", "Mixed", egui::pos2(20.0, 20.0), Vec2::new(220.0, 120.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open_mixed,
                    |ui| {
                        mixed_drag_id.set(ui.add(egui::DragValue::new(&mut mixed_val)).id);
                        mixed_btn_id.set(ui.button("Apply").id);
                    },
                );
                let mut open_numeric = true;
                Floater::new("dv_numeric", "Numeric", egui::pos2(280.0, 20.0), Vec2::new(220.0, 120.0)).show(
                    ui.ctx(),
                    &p,
                    &mut open_numeric,
                    |ui| {
                        numeric_drag_id.set(ui.add(egui::DragValue::new(&mut numeric_val)).id);
                    },
                );
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    let ctrl_f6 = || Event::Key {
        key: Key::F6,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };

    // Initial pass before either DragValue has ever been edited.
    frame(Vec::new());
    super::focus_floater(&ctx, "dv_mixed");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(mixed_btn_id.get()));

    // Enter edit mode on both DragValues so egui persists TextEditState for each ID.
    ctx.memory_mut(|m| m.request_focus(mixed_drag_id.get()));
    frame(Vec::new());
    ctx.memory_mut(|m| m.request_focus(numeric_drag_id.get()));
    frame(Vec::new());
    ctx.memory_mut(|m| m.surrender_focus(numeric_drag_id.get()));
    frame(Vec::new());
    assert!(egui::text_edit::TextEditState::load(&ctx, mixed_drag_id.get()).is_some());
    assert!(egui::text_edit::TextEditState::load(&ctx, numeric_drag_id.get()).is_some());

    // After editing, auto-focus on Mixed still skips DragValue and chooses Apply.
    super::focus_floater(&ctx, "dv_mixed");
    frame(Vec::new());
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(mixed_btn_id.get()));

    // Ctrl+F6 reaches the numeric-only floater even after its DragValue was edited.
    frame(vec![ctrl_f6()]);
    frame(Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(numeric_drag_id.get()));
}

#[test]
fn ctrl_f6_skips_floater_closing_in_same_pass() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let p = crate::theme::Theme::default().palette();
    let btn_a = Cell::new(Id::NULL);
    let btn_b = Cell::new(Id::NULL);
    let btn_c = Cell::new(Id::NULL);
    let mut open_a = true;
    let mut open_b = true;
    let mut open_c = true;

    let frame = |open_a: &mut bool, open_b: &mut bool, open_c: &mut bool, events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                if *open_a {
                    Floater::new("f6_close_a", "Floater A", egui::pos2(20.0, 20.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_a,
                        |ui| {
                            btn_a.set(ui.button("Action A").id);
                        },
                    );
                }
                if *open_b {
                    Floater::new("f6_close_b", "Floater B", egui::pos2(240.0, 20.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_b,
                        |ui| {
                            btn_b.set(ui.button("Action B").id);
                        },
                    );
                }
                if *open_c {
                    Floater::new("f6_close_c", "Floater C", egui::pos2(460.0, 20.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_c,
                        |ui| {
                            btn_c.set(ui.button("Action C").id);
                        },
                    );
                }
                super::finish_floater_navigation(ui.ctx());
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    super::focus_floater(&ctx, "f6_close_a");
    frame(&mut open_a, &mut open_b, &mut open_c, Vec::new());
    frame(&mut open_a, &mut open_b, &mut open_c, Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_a.get()));

    // Closing B on the same pass as Ctrl+F6 must skip B and focus C.
    super::close_floater(&ctx, "f6_close_b");
    frame(
        &mut open_a,
        &mut open_b,
        &mut open_c,
        vec![Event::Key {
            key: Key::F6,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    assert!(!open_b, "Floater B should close on this pass");
    frame(&mut open_a, &mut open_b, &mut open_c, Vec::new());
    assert_eq!(ctx.memory(|m| m.focused()), Some(btn_c.get()));
    assert_ne!(ctx.memory(|m| m.focused()), Some(btn_b.get()));
}

#[test]
fn shift_f10_dropped_while_pointer_button_held() {
    let ctx = Context::default();
    crate::theme::Theme::default().apply(&ctx, 1.0);
    let btn_id = Cell::new(Id::NULL);
    let layer = egui::LayerId::new(egui::Order::Foreground, Id::unique("sf10_drag_test"));
    let frame = |events: Vec<Event>| {
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fade_in(false)
                    .fixed_pos(egui::pos2(40.0, 60.0))
                    .show(ui.ctx(), |ui| {
                        btn_id.set(ui.button("Owner").id);
                    });
            },
        );
        let _ = crate::ui::login::test_output(out);
    };

    frame(Vec::new());
    ctx.memory_mut(|m| m.request_focus(btn_id.get()));
    frame(Vec::new());
    // Queue before pointer press, then hold primary button down: drain must drop it
    // and never replay it after release.
    super::request_context_menu_for_focused(&ctx);
    frame(vec![Event::PointerButton {
        pos: egui::pos2(500.0, 400.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    assert!(
        super::take_synthetic_context_click(&ctx).is_empty(),
        "synthetic context click must drop while a pointer button is held"
    );
    frame(vec![Event::PointerButton {
        pos: egui::pos2(500.0, 400.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(
        super::take_synthetic_context_click(&ctx).is_empty(),
        "dropped context click must not replay after pointer release"
    );
}
