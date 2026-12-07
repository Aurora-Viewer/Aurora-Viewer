// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A window's title bar with the choice of its buttons
//! (`title_buttons`): what it draws, and its right-click menu.

use super::title_buttons::{self as tb, Edit, TitleButtons};
use super::*;

/// One of many windows of its kind: its choices are the kind's.
const ID: &str = "title_buttons_fixture_7";
const KIND: &str = "title_buttons_fixture";

fn text_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == label => Some(egui::Rect::from_min_size(t.pos, t.galley.size())),
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_rect(s, label)),
        _ => None,
    }
}

struct Harness {
    ctx: egui::Context,
    p: Palette,
    time: f64,
    exported: bool,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        place_floater(&ctx, ID, egui::pos2(200.0, 120.0), Vec2::new(480.0, 300.0));
        let mut h = Self {
            ctx,
            p: theme.palette(),
            time: 0.0,
            exported: false,
        };
        for _ in 0..4 {
            h.frame(Vec::new());
        }
        h
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.time += 0.1;
        let mut export = false;
        let output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |_| {
                Floater::new(ID, "Fixture title", egui::pos2(200.0, 120.0), Vec2::new(480.0, 300.0))
                    .silent()
                    .help("Fixture help")
                    .action("file-export", "Export the fixture", &mut export)
                    .show(&self.ctx, &self.p, &mut true, |ui| {
                        ui.label("body");
                    });
            },
        );
        self.exported |= export;
        crate::ui::login::test_output(output)
    }

    /// The test rects of the buttons drawn at the next frame.
    fn drawn(&mut self) -> Vec<&'static str> {
        let marks: [(&str, egui::Id); 4] = [
            ("collapse", egui::Id::unique(("floater_minimize", ID))),
            ("reset", egui::Id::unique(("floater_reset", ID))),
            ("help", egui::Id::unique(("floater_help", ID))),
            ("export", egui::Id::unique(("floater_action", ID, "file-export"))),
        ];
        self.ctx.data_mut(|d| {
            for (_, id) in &marks {
                d.remove::<egui::Rect>(*id);
            }
        });
        self.frame(Vec::new());
        marks
            .iter()
            .filter(|(_, id)| self.ctx.data(|d| d.get_temp::<egui::Rect>(*id)).is_some())
            .map(|(name, _)| *name)
            .collect()
    }

    /// Clicks the last text `label` drawn (a sub-menu's over its menu's).
    fn click(&mut self, label: &str, button: egui::PointerButton) {
        let out = self.frame(Vec::new());
        let pos = out
            .shapes
            .iter()
            .rev()
            .find_map(|s| text_rect(&s.shape, label))
            .unwrap_or_else(|| panic!("missing: {label}"))
            .center();
        let event = |pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    pressed,
                    button,
                    modifiers: Default::default(),
                },
            ]
        };
        self.frame(event(true));
        self.frame(event(false));
    }

    fn hover(&mut self, label: &str) {
        let out = self.frame(Vec::new());
        let pos = out
            .shapes
            .iter()
            .find_map(|s| text_rect(&s.shape, label))
            .unwrap_or_else(|| panic!("missing: {label}"))
            .center();
        for _ in 0..6 {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
        }
    }

    fn shows_text(&mut self, label: &str) -> bool {
        self.texts(label) > 0
    }

    /// How many times the text `label` is drawn.
    fn texts(&mut self, label: &str) -> usize {
        let out = self.frame(Vec::new());
        out.shapes.iter().filter(|s| text_rect(&s.shape, label).is_some()).count()
    }
}

fn hiding(keys: &[&str]) -> TitleButtons {
    let mut c = TitleButtons::default();
    for key in keys {
        c.apply(Edit::Window {
            kind: KIND.into(),
            key: (*key).into(),
            shown: false,
        });
    }
    c
}

#[test]
fn the_bar_draws_only_the_buttons_its_kind_shows() {
    tb::publish(&TitleButtons::default());
    let mut h = Harness::new();
    assert_eq!(h.drawn(), ["collapse", "reset", "help", "export"], "nothing chosen: every button");
    tb::publish(&hiding(&["help"]));
    assert_eq!(h.drawn(), ["collapse", "reset", "export"]);
    // (a key for its own button: an earlier test build's settings)
    tb::publish(&hiding(&[tb::COLLAPSE, tb::RESET, tb::HELP, "export"]));
    assert_eq!(h.drawn(), ["export"], "the window's own button always stays");
    // another kind of window's choice changes nothing here
    let mut other = TitleButtons::default();
    other.apply(Edit::Window {
        kind: "inventory".into(),
        key: tb::HELP.into(),
        shown: false,
    });
    tb::publish(&other);
    assert_eq!(h.drawn(), ["collapse", "reset", "help", "export"]);
    // every window's choice reaches it
    let mut all = TitleButtons::default();
    all.apply(Edit::All {
        key: tb::HELP.into(),
        shown: false,
    });
    tb::publish(&all);
    assert_eq!(h.drawn(), ["collapse", "reset", "export"]);
    tb::publish(&TitleButtons::default());
}

#[test]
fn expand_is_a_button_of_its_own() {
    tb::publish(&hiding(&[tb::EXPAND]));
    let mut h = Harness::new();
    assert!(h.drawn().contains(&"collapse"), "an open window keeps its collapse button");
    // collapse it with that button
    let at = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("floater_minimize", ID))))
        .expect("the collapse button")
        .center();
    let event = |pressed| {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            },
        ]
    };
    h.frame(event(true));
    h.frame(event(false));
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    assert!(!h.drawn().contains(&"collapse"), "its bar shows no expand button");
    // and the menu still expands it
    h.click("Fixture title", egui::PointerButton::Secondary);
    h.click(aurora_i18n::tr!("common-expand"), egui::PointerButton::Primary);
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    assert!(
        h.drawn().contains(&"collapse"),
        "expanded again from the menu, its collapse button back"
    );
    tb::publish(&TitleButtons::default());
}

#[test]
fn a_hidden_buttons_action_stays_in_the_right_click_menu() {
    tb::publish(&hiding(&[tb::COLLAPSE, tb::RESET, tb::HELP]));
    let mut h = Harness::new();
    assert_eq!(h.drawn(), ["export"]);
    h.click("Fixture title", egui::PointerButton::Secondary);
    for label in [
        aurora_i18n::tr!("common-collapse"),
        "Export the fixture",
        aurora_i18n::tr!("ui-title-buttons-help"),
        aurora_i18n::tr!("common-window-reset"),
        aurora_i18n::tr!("common-close"),
    ] {
        assert!(h.shows_text(label), "the menu offers {label}");
    }
    h.click("Export the fixture", egui::PointerButton::Primary);
    assert!(h.exported, "the window's own action runs from the menu too");
    tb::publish(&TitleButtons::default());
}

#[test]
fn the_menu_shows_or_hides_a_button_for_its_kind() {
    tb::publish(&TitleButtons::default());
    let _ = tb::take_edits();
    let mut h = Harness::new();
    h.click("Fixture title", egui::PointerButton::Secondary);
    h.hover(aurora_i18n::tr!("ui-title-buttons-menu"));
    assert_eq!(
        h.texts("Export the fixture"),
        1,
        "the window's own button: an action of the menu, no switch"
    );
    h.click(aurora_i18n::tr!("ui-title-buttons-collapse"), egui::PointerButton::Primary);
    assert_eq!(
        tb::take_edits(),
        [Edit::Window {
            kind: KIND.into(),
            key: tb::COLLAPSE.into(),
            shown: false,
        }]
    );
}

#[test]
fn synced_the_menu_changes_every_window_and_turns_sync_off() {
    tb::publish(&TitleButtons {
        sync: true,
        ..TitleButtons::default()
    });
    let _ = tb::take_edits();
    let mut h = Harness::new();
    h.click("Fixture title", egui::PointerButton::Secondary);
    h.hover(aurora_i18n::tr!("ui-title-buttons-menu"));
    h.click(aurora_i18n::tr!("ui-title-buttons-collapse"), egui::PointerButton::Primary);
    assert_eq!(
        tb::take_edits(),
        [Edit::All {
            key: tb::COLLAPSE.into(),
            shown: false,
        }],
        "synced: every window's change"
    );
    h.click("Fixture title", egui::PointerButton::Secondary);
    h.hover(aurora_i18n::tr!("ui-title-buttons-menu"));
    h.click(aurora_i18n::tr!("ui-title-buttons-sync"), egui::PointerButton::Primary);
    let edits = tb::take_edits();
    assert!(
        matches!(edits.as_slice(), [Edit::Sync { on: false, from: Some((kind, _)) }] if kind == KIND),
        "{edits:?}"
    );
}

#[test]
fn sync_turned_on_from_the_menu_sends_its_window() {
    tb::publish(&TitleButtons::default());
    let _ = tb::take_edits();
    let mut h = Harness::new();
    h.click("Fixture title", egui::PointerButton::Secondary);
    h.hover(aurora_i18n::tr!("ui-title-buttons-menu"));
    h.click(aurora_i18n::tr!("ui-title-buttons-sync"), egui::PointerButton::Primary);
    let edits = tb::take_edits();
    assert!(
        matches!(edits.as_slice(), [Edit::Sync { on: true, from: Some((kind, keys)) }]
            if kind == KIND && keys.iter().any(|k| k == tb::COLLAPSE) && !keys.iter().any(|k| k == "export")),
        "{edits:?}"
    );
}
