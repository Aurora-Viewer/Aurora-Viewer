// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h, llui/llfloaterreg.cpp,
//   llui/llfloaterreg.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::ui::layout::{EDGE_GRIP, Edges, keep_title_in};

struct Fixture {
    ctx: egui::Context,
    frame: usize,
    fixed: bool,
    framed: bool,
    details: bool,
    auto_height: bool,
    compact: Option<f32>,
    /// A size button and another button of the window's own
    actions: bool,
    body_height: f32,
    open: bool,
    text: String,
    bodies: usize,
}

impl Fixture {
    fn new(fixed: bool) -> Self {
        Self::with_header(fixed, false)
    }

    fn with_header(fixed: bool, framed: bool) -> Self {
        let mut fixture = Self {
            ctx: egui::Context::default(),
            frame: 0,
            fixed,
            framed,
            details: false,
            auto_height: false,
            compact: None,
            actions: false,
            body_height: 180.0,
            open: true,
            text: "kept contents".into(),
            bodies: 0,
        };
        // as the theme sets it: the short title of a minimized bar is
        // dragged, not selected
        fixture.ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
        for _ in 0..8 {
            fixture.show(vec![]);
        }
        fixture
    }

    fn show(&mut self, events: Vec<egui::Event>) -> egui::Rect {
        self.frame += 1;
        let p = crate::theme::Theme::default().palette();
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                time: Some(self.frame as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                let mut floater = Floater::new(
                    "collapse_fixture",
                    "Window title",
                    egui::pos2(300.0, 200.0),
                    egui::vec2(440.0, 300.0),
                )
                .silent();
                if self.fixed {
                    floater = floater.fixed();
                }
                if self.framed {
                    floater = floater.framed_header("box");
                }
                if self.details {
                    floater.header_status.push(("check", "Owned and modifiable".into(), p.ink));
                    floater.header_summary = Some("Impact 1 - 14951 available    1 object - 1 prim".into());
                }
                if self.auto_height {
                    floater = floater.auto_height();
                }
                if let Some(width) = self.compact {
                    floater = floater.compact_when_minimized(width);
                }
                let (mut narrow, mut export) = (false, false);
                if self.actions {
                    floater =
                        floater
                            .size_action("arrows-minimize", "Compact view", &mut narrow)
                            .action("file-export", "Export", &mut export);
                }
                floater.show(ui.ctx(), &p, &mut self.open, |ui| {
                    self.bodies += 1;
                    ui.text_edit_singleline(&mut self.text);
                    ui.set_min_height(self.body_height);
                });
            },
        );
        output.textures_delta.clear();
        self.ctx.memory(|m| m.area_rect(egui::Id::unique("collapse_fixture")).unwrap())
    }

    /// Minimize with the title bar's own button (a double-click there
    /// maximizes now, not hides).
    fn minimize(&mut self) -> egui::Rect {
        let rect = self
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("floater_minimize", "collapse_fixture"))))
            .expect("the minimize button");
        self.show(vec![egui::Event::PointerMoved(rect.center())]);
        self.button(rect.center(), true);
        self.button(rect.center(), false);
        self.show(vec![])
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        self.show(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn double_click(&mut self, pos: egui::Pos2) -> egui::Rect {
        self.show(vec![egui::Event::PointerMoved(pos)]);
        for _ in 0..2 {
            self.button(pos, true);
            self.button(pos, false);
        }
        self.show(vec![])
    }

    fn title(&self) -> egui::Pos2 {
        self.ctx
            .read_response(egui::Id::unique("collapse_fixture").with("title_double_click"))
            .unwrap()
            .rect
            .center()
    }
}

#[test]
fn inspector_height_follows_content_after_growth_and_title_restoration() {
    let mut f = Fixture::with_header(false, true);
    f.auto_height = true;
    f.body_height = 80.0;
    for _ in 0..8 {
        f.show(vec![]);
    }
    let short = f.show(vec![]);
    f.body_height = 340.0;
    for _ in 0..8 {
        f.show(vec![]);
    }
    let tall = f.show(vec![]);
    assert!(tall.height() > short.height() + 250.0, "{short:?} -> {tall:?}");
    assert!((tall.width() - short.width()).abs() < 1.0);
    let collapsed = f.minimize();
    assert!(collapsed.height() < 50.0);
    f.body_height = 80.0;
    for _ in 0..40 {
        f.show(vec![]);
    }
    f.double_click(f.title());
    for _ in 0..8 {
        f.show(vec![]);
    }
    let restored = f.show(vec![]);
    assert!((restored.size() - short.size()).length() < 1.0, "{short:?} -> {restored:?}");
}

/// Double-clicking the title bar maximizes (fills the work area) and
/// double-clicking again restores the free rect; contents keep running
/// throughout. A fixed window does not maximize.
#[test]
fn title_double_click_maximizes_and_restores_size_and_contents() {
    for fixed in [false, true] {
        let mut f = Fixture::new(fixed);
        let expanded = f.show(vec![]);
        let title = f.title();
        let maxed = f.double_click(title);
        if fixed {
            assert!((maxed.size() - expanded.size()).length() < 1.0, "fixed: {expanded:?} -> {maxed:?}");
            continue;
        }
        let work = crate::ui::layout::work_area(&f.ctx);
        assert_eq!(maxed, work, "fills the work area");
        let bodies = f.bodies;
        f.show(vec![]);
        assert!(f.bodies > bodies, "contents keep running maximized");
        // Let the first double click expire before the restoration gesture.
        for _ in 0..40 {
            f.show(vec![]);
        }
        let restored = f.double_click(f.title());
        assert!((restored.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {restored:?}");
        assert!((restored.min - expanded.min).length() < 1.0, "{expanded:?} -> {restored:?}");
        assert_eq!(f.text, "kept contents");
        assert!(f.open);
    }
}

/// Dragging a maximized window's title takes its free size back under
/// the pointer instead of staying pinned to the work area.
#[test]
fn dragging_a_maximized_window_restores_its_free_size() {
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    let maxed = f.double_click(f.title());
    assert!(maxed.width() > expanded.width(), "maximized first");
    for _ in 0..40 {
        f.show(vec![]);
    }
    let start = f.title();
    let delta = egui::vec2(80.0, 60.0);
    f.show(vec![egui::Event::PointerMoved(start)]);
    f.button(start, true);
    f.show(vec![egui::Event::PointerMoved(start + delta)]);
    f.button(start + delta, false);
    let restored = f.show(vec![]);
    assert!((restored.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {restored:?}");
}

#[test]
fn minimized_title_can_be_dragged_and_does_not_expand_on_single_click() {
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    let collapsed = f.minimize();
    for _ in 0..40 {
        f.show(vec![]);
    }
    let start = f.title();
    let delta = egui::vec2(80.0, 60.0);
    f.show(vec![egui::Event::PointerMoved(start)]);
    f.button(start, true);
    f.show(vec![egui::Event::PointerMoved(start + delta)]);
    f.button(start + delta, false);
    let moved = f.show(vec![]);
    assert!((moved.min - collapsed.min - delta).length() < 1.0, "{collapsed:?} -> {moved:?}");
    assert!(moved.height() < 40.0);
    for _ in 0..40 {
        f.show(vec![]);
    }
    let restored = f.double_click(f.title());
    assert!((restored.size() - expanded.size()).length() < 1.0);
    assert!((restored.min - moved.min).length() < 1.0);
}

#[test]
fn inspector_header_restores_geometry_and_preserves_hidden_contents() {
    let mut f = Fixture::with_header(false, true);
    f.details = true;
    for _ in 0..8 {
        f.show(vec![]);
    }
    let expanded = f.show(vec![]);
    let collapsed = f.minimize();
    assert!(collapsed.height() >= 40.0 && collapsed.height() < 50.0, "{collapsed:?}");
    assert!((collapsed.width() - MINIMIZED_W).abs() < 1.0, "{collapsed:?}");
    let bodies = f.bodies;
    for _ in 0..40 {
        f.show(vec![]);
    }
    assert_eq!(f.bodies, bodies);
    let restored = f.double_click(f.title());
    assert!((restored.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {restored:?}");
    assert_eq!(f.text, "kept contents");
    assert!(f.open);
}

/// The toolbar button of a minimized window expands it instead of closing
/// it (issue #269, LLFloaterReg::toggleInstance); shown, it closes.
#[test]
fn toggling_a_minimized_floater_expands_it_and_a_shown_one_closes() {
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    f.minimize();
    assert!(floater_minimized(&f.ctx, "collapse_fixture"));
    let bodies = f.bodies;
    toggle_floater(&f.ctx, "collapse_fixture", &mut f.open);
    assert!(f.open, "a minimized window stays open");
    for _ in 0..8 {
        f.show(vec![]);
    }
    let restored = f.show(vec![]);
    assert!(!floater_minimized(&f.ctx, "collapse_fixture"));
    assert!((restored.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {restored:?}");
    assert!(f.bodies > bodies, "the contents are shown again");
    toggle_floater(&f.ctx, "collapse_fixture", &mut f.open);
    assert!(!f.open, "a window shown closes");
}

/// The button that sends a window outside the viewer is rare and easy to hit
/// by mistake next to minimize: a gap separates them, and the minimized bar
/// does not show it (it opens at full size anyway). A compact view goes
/// outside as it is and keeps it.
#[test]
fn the_outside_button_has_a_gap_from_minimize_and_is_hidden_on_the_bar() {
    let rect = |f: &Fixture, name: &str| {
        f.ctx
            .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique((name, "collapse_fixture"))))
    };
    for compact in [None, Some(220.0)] {
        let mut f = Fixture::new(false);
        f.compact = compact;
        for _ in 0..4 {
            f.show(vec![]);
        }
        let (minimize, outside) = (
            rect(&f, "floater_minimize").expect("minimize button"),
            rect(&f, "floater_outside").expect("outside button"),
        );
        assert!(
            minimize.left() - outside.right() >= OUTSIDE_GAP,
            "a gap between minimize and outside ({compact:?})"
        );
        f.show(vec![egui::Event::PointerMoved(minimize.center())]);
        f.button(minimize.center(), true);
        f.button(minimize.center(), false);
        assert!(floater_minimized(&f.ctx, "collapse_fixture"), "{compact:?}");
        f.ctx
            .data_mut(|d| d.remove::<egui::Rect>(egui::Id::unique(("floater_outside", "collapse_fixture"))));
        for _ in 0..4 {
            f.show(vec![]);
        }
        let shown = rect(&f, "floater_outside").is_some();
        if compact.is_some() {
            assert!(shown, "a compact view keeps the outside button");
        } else {
            assert!(!shown, "no outside button on the minimized bar");
        }
    }
}

/// A compact-capable window is out of the Window tray in both states:
/// expanded it records its capability, so the tray's Minimize all never
/// takes it (minimized in the tray it would drop out as compact, and
/// Restore all could not reach it). A plain window stays in.
#[test]
fn a_compact_capable_window_stays_out_of_the_tray_in_both_states() {
    let mut f = Fixture::new(false);
    f.compact = Some(220.0);
    for _ in 0..4 {
        f.show(vec![]);
    }
    let entries = tray::entries(&f.ctx);
    let entry = entries
        .iter()
        .find(|entry| entry.id == "collapse_fixture")
        .expect("the expanded window is recorded");
    assert!(entry.compact && !entry.minimized, "capability recorded while expanded");
    assert!(
        tray::orphans(&entries, &std::collections::HashSet::new(), uuid::Uuid::nil()).is_empty(),
        "expanded: no chicklet"
    );
    minimize_floater(&f.ctx, "collapse_fixture");
    for _ in 0..4 {
        f.show(vec![]);
    }
    let entries = tray::entries(&f.ctx);
    let entry = entries
        .iter()
        .find(|entry| entry.id == "collapse_fixture")
        .expect("the compact window is still recorded");
    assert!(entry.compact && entry.minimized, "compact view recorded");
    assert!(
        tray::orphans(&entries, &std::collections::HashSet::new(), uuid::Uuid::nil()).is_empty(),
        "minimized: still no chicklet to lose"
    );

    // the same window without a compact view is an ordinary tray orphan
    let mut f = Fixture::new(false);
    for _ in 0..2 {
        f.show(vec![]);
    }
    let entries = tray::entries(&f.ctx);
    assert_eq!(
        tray::orphans(&entries, &std::collections::HashSet::new(), uuid::Uuid::nil()).len(),
        1,
        "a plain expanded window keeps its chicklet"
    );
}

/// A button that widens or narrows the window does nothing visible on the
/// minimized bar (the window stays minimized): the bar and its right-click
/// menu leave it out, as they leave out help and reset; the window's other
/// buttons stay, and so does the size button on a compact view.
#[test]
fn the_minimized_bar_leaves_the_size_buttons_out() {
    let shown = |f: &Fixture, icon: &str| {
        f.ctx.data(|d| {
            d.get_temp::<egui::Rect>(egui::Id::unique(("floater_action", "collapse_fixture", icon)))
                .is_some()
        })
    };
    for compact in [None, Some(220.0)] {
        let mut f = Fixture::new(false);
        f.compact = compact;
        f.actions = true;
        for _ in 0..4 {
            f.show(vec![]);
        }
        assert!(shown(&f, "arrows-minimize") && shown(&f, "file-export"), "{compact:?}");
        f.minimize();
        assert!(floater_minimized(&f.ctx, "collapse_fixture"), "{compact:?}");
        f.ctx.data_mut(|d| {
            for icon in ["arrows-minimize", "file-export"] {
                d.remove::<egui::Rect>(egui::Id::unique(("floater_action", "collapse_fixture", icon)));
            }
        });
        for _ in 0..4 {
            f.show(vec![]);
        }
        assert!(shown(&f, "file-export"), "the other button stays ({compact:?})");
        assert_eq!(shown(&f, "arrows-minimize"), compact.is_some(), "{compact:?}");
    }
    // the right-click menu keeps each button's place in the window's list
    let (mut narrow, mut export) = (false, false);
    let floater = Floater::new("menu_fixture", "Window title", egui::pos2(0.0, 0.0), egui::vec2(440.0, 300.0))
        .size_action("arrows-minimize", "Compact view", &mut narrow)
        .action("file-export", "Export", &mut export);
    let listed = |minimized, compact, outside| -> Vec<usize> {
        floater
            .menu_window(minimized, compact, outside)
            .actions
            .iter()
            .map(|a| a.0)
            .collect()
    };
    assert_eq!(listed(false, false, false), [0, 1]);
    assert_eq!(listed(true, false, false), [1], "the bar's menu");
    assert_eq!(listed(true, true, false), [0, 1], "a compact view's menu");
}

/// The toolbar button of a window the app opens itself (issue #2143):
/// closed, it asks the app to open it; minimized, it expands; shown, it
/// closes through the window's own close, as its cross would.
#[test]
fn toggling_a_floater_the_app_opens_closes_it_as_its_cross_does() {
    let mut f = Fixture::new(false);
    f.minimize();
    assert!(floater_minimized(&f.ctx, "collapse_fixture"));
    assert!(!toggle_floater_closing(&f.ctx, "collapse_fixture", f.open));
    for _ in 0..8 {
        f.show(vec![]);
    }
    assert!(f.open, "a minimized window stays open");
    assert!(!floater_minimized(&f.ctx, "collapse_fixture"));
    assert!(!toggle_floater_closing(&f.ctx, "collapse_fixture", f.open));
    assert!(f.open, "the window closes itself, when it is drawn");
    f.show(vec![]);
    assert!(!f.open, "a window shown closes");
    assert!(
        toggle_floater_closing(&f.ctx, "collapse_fixture", f.open),
        "a closed one asks to be opened"
    );
}

/// A close asked for a window not drawn on that frame nor the next is
/// dropped: it does not close the window when it opens later.
#[test]
fn a_close_asked_of_a_window_not_drawn_is_forgotten() {
    let mut f = Fixture::new(false);
    f.open = false;
    f.show(vec![]);
    close_floater(&f.ctx, "collapse_fixture");
    f.show(vec![]);
    f.show(vec![]);
    f.open = true;
    f.show(vec![]);
    f.show(vec![]);
    assert!(f.open);
    // drawn on the next frame, it closes
    close_floater(&f.ctx, "collapse_fixture");
    f.show(vec![]);
    assert!(!f.open);
}

/// With the interface hidden, the toolbar button still closes the window,
/// as it does the windows it toggles itself.
#[test]
fn a_close_asked_of_a_hidden_window_closes_it() {
    let mut f = Fixture::new(false);
    hide_windows(&f.ctx, true, HideKeep::None);
    f.show(vec![]);
    let bodies = f.bodies;
    f.show(vec![]);
    assert_eq!(f.bodies, bodies, "the window is hidden");
    assert!(f.open);
    close_floater(&f.ctx, "collapse_fixture");
    f.show(vec![]);
    assert!(!f.open);
    hide_windows(&f.ctx, false, HideKeep::None);
    f.show(vec![]);
    assert!(!f.open, "it does not come back with the interface");
}

/// A window closed while minimized, by its close button or from outside,
/// opens again expanded (LLFloater::closeFloater and openFloater unminimize).
#[test]
fn a_floater_closed_minimized_opens_again_expanded() {
    // closed by its own close button
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    f.minimize();
    for _ in 0..40 {
        f.show(vec![]);
    }
    // the close button ends the bar, inside its margin
    let bar = f.show(vec![]);
    let close = egui::pos2(bar.right() - 18.0, f.title().y);
    f.show(vec![egui::Event::PointerMoved(close)]);
    f.button(close, true);
    f.button(close, false);
    f.show(vec![]);
    assert!(!f.open, "the close button closes the minimized window");
    toggle_floater(&f.ctx, "collapse_fixture", &mut f.open);
    assert!(f.open);
    for _ in 0..8 {
        f.show(vec![]);
    }
    let reopened = f.show(vec![]);
    assert!((reopened.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {reopened:?}");

    // closed from outside (an older layout, a command): opened by a menu entry
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    f.minimize();
    f.open = false;
    f.show(vec![]);
    open_floater(&f.ctx, "collapse_fixture", &mut f.open);
    for _ in 0..8 {
        f.show(vec![]);
    }
    let reopened = f.show(vec![]);
    assert!(f.open);
    assert!((reopened.size() - expanded.size()).length() < 1.0, "{expanded:?} -> {reopened:?}");
}

/// The bar of a minimized window is short (issue #276, UIMinimizedWidth);
/// a window narrower than it keeps its own width.
#[test]
fn a_minimized_floater_is_a_short_bar() {
    assert_eq!(minimized_width(440.0), MINIMIZED_W);
    assert_eq!(minimized_width(150.0), 150.0);
}

#[test]
fn double_click_in_body_does_not_collapse_window() {
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    let actual = f.double_click(expanded.center());
    assert!((actual.size() - expanded.size()).length() < 1.0);
}

#[test]
fn expanded_geometry_survives_serialized_layout_and_restoration() {
    let mut f = Fixture::new(false);
    let expanded = f.show(vec![]);
    f.minimize();
    let layout = f.ctx.memory(|m| ron::to_string(m).unwrap());
    let memory: egui::Memory = ron::from_str(&layout).unwrap();
    let ctx = egui::Context::default();
    ctx.memory_mut(|m| *m = memory);
    f.ctx = ctx;
    for _ in 0..8 {
        f.show(vec![]);
    }
    assert!(f.show(vec![]).height() < 40.0);
    let restored = f.double_click(f.title());
    assert!((restored.size() - expanded.size()).length() < 1.0);
    for _ in 0..10 {
        assert!((f.show(vec![]).size() - expanded.size()).length() < 1.0);
    }
}

#[test]
fn placed_floater_takes_the_asked_position_and_size_expanded() {
    let mut f = Fixture::new(false);
    let before = f.show(vec![]);
    // collapsed, as a previous run may have left it
    f.minimize();
    assert!(f.show(vec![]).height() < 40.0);
    let bodies = f.bodies;
    let (pos, size) = (egui::pos2(40.0, 60.0), egui::vec2(520.0, 340.0));
    place_floater(&f.ctx, "collapse_fixture", pos, size);
    let mut placed = f.show(vec![]);
    for _ in 0..8 {
        placed = f.show(vec![]);
    }
    assert!((placed.min - pos).length() < 1.0, "{before:?} -> {placed:?}");
    assert!((placed.size() - size).length() < 1.0, "{before:?} -> {placed:?}");
    assert!(f.bodies > bodies, "the contents are shown again");
}

/// The room the floaters of the fixture live in: its screen without the bars.
fn room() -> egui::Rect {
    crate::ui::layout::default_work_area(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0)))
}

#[test]
fn title_bar_positions_are_kept_in_the_room() {
    let area = egui::Rect::from_min_max(egui::pos2(0.0, 30.0), egui::pos2(1280.0, 860.0));
    let all = Edges::default();
    let open = Edges {
        left: false,
        right: false,
        bottom: false,
    };
    let keep = |x, y, edges| keep_title_in(area, egui::pos2(x, y), egui::vec2(440.0, 300.0), edges);
    // well inside: untouched
    assert_eq!(keep(300.0, 200.0, all), egui::pos2(300.0, 200.0));
    // by default the whole window comes back in
    assert_eq!(keep(300.0, -700.0, all).y, 30.0);
    assert_eq!(keep(300.0, 5000.0, all).y, 860.0 - 300.0);
    assert_eq!(keep(5000.0, 200.0, all).x, 1280.0 - 440.0);
    assert_eq!(keep(-5000.0, 200.0, all).x, 0.0);
    // edges let open: a strip of it to grab stays in, as a Firestorm
    // floater, never above the top
    assert_eq!(keep(300.0, -700.0, open).y, 30.0);
    assert_eq!(keep(300.0, 5000.0, open).y, 860.0 - EDGE_GRIP);
    assert_eq!(keep(5000.0, 200.0, open).x, 1280.0 - EDGE_GRIP);
    assert_eq!(keep(-5000.0, 200.0, open).x, -(440.0 - EDGE_GRIP));
    // a default place is brought back whole when the window fits
    assert_eq!(
        fit_in(area, egui::pos2(1100.0, 700.0), egui::vec2(440.0, 300.0)),
        egui::pos2(840.0, 560.0)
    );
    assert_eq!(
        fit_in(area, egui::pos2(100.0, 0.0), egui::vec2(440.0, 2000.0)),
        egui::pos2(100.0, 30.0)
    );
}

/// A window as tall as its content, with more content than the room is
/// high: it stops at the bars and its body scrolls.
#[test]
fn a_content_sized_floater_taller_than_the_room_stays_between_the_bars() {
    let mut f = Fixture::new(true);
    let short = f.show(vec![]);
    assert!(room().contains_rect(short), "{short:?}");
    f.body_height = 1400.0;
    for _ in 0..8 {
        f.show(vec![]);
    }
    let tall = f.show(vec![]);
    assert!(tall.height() <= room().height() + 0.5, "{tall:?}");
    assert!(
        tall.top() >= room().top() - 0.5 && tall.bottom() <= room().bottom() + 0.5,
        "{tall:?}"
    );
    assert!(room().contains(f.title()));
    // and it takes its own height again when its content fits
    f.body_height = 180.0;
    for _ in 0..8 {
        f.show(vec![]);
    }
    assert!((f.show(vec![]).height() - short.height()).abs() < 1.0);
}

/// Wherever a window is sent, and even larger than the room, its title bar
/// can be reached.
#[test]
fn a_floater_cannot_be_put_with_its_title_out_of_reach() {
    for (pos, size) in [
        (egui::pos2(300.0, -700.0), egui::vec2(440.0, 300.0)),
        (egui::pos2(300.0, 5000.0), egui::vec2(440.0, 300.0)),
        (egui::pos2(5000.0, 200.0), egui::vec2(440.0, 300.0)),
        (egui::pos2(-5000.0, 200.0), egui::vec2(440.0, 300.0)),
        (egui::pos2(300.0, -900.0), egui::vec2(440.0, 2000.0)),
        (egui::pos2(-900.0, -900.0), egui::vec2(3000.0, 2000.0)),
    ] {
        let mut f = Fixture::new(false);
        place_floater(&f.ctx, "collapse_fixture", pos, size);
        for _ in 0..6 {
            f.show(vec![]);
        }
        let rect = f.show(vec![]);
        // every edge stops it by default: the whole window comes back in
        assert!(
            room().expand(0.5).contains_rect(rect),
            "sent to {pos:?} at {size:?}: window {rect:?} out of {:?}",
            room()
        );
        // one larger than the room is brought down to it: nothing of it is
        // left under a bar
        assert!(
            rect.width() <= room().width() + 0.5 && rect.height() <= room().height() + 0.5,
            "sent to {pos:?} at {size:?}: {rect:?}"
        );
    }
}

/// What a window paints, and where it takes the pointer, stops at the bars:
/// a window never covers them, it passes behind.
#[test]
fn a_floater_paints_between_the_bars_only() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let (mut clip, mut open) = (egui::Rect::NOTHING, true);
    for _ in 0..4 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                Floater::new("clip_fixture", "Window title", egui::pos2(300.0, 200.0), egui::vec2(440.0, 300.0))
                    .silent()
                    .show(ui.ctx(), &p, &mut open, |ui| clip = ui.clip_rect());
            },
        );
        output.textures_delta.clear();
    }
    assert!(clip.is_positive(), "{clip:?}");
    assert!(
        clip.top() >= room().top() - 0.5 && clip.bottom() <= room().bottom() + 0.5,
        "{clip:?}"
    );
}

#[test]
fn ordinary_floater_title_icon_is_square_when_minimized_and_minus_when_expanded() {
    assert_eq!(minimize_title_icon(false, true), "square");
    assert_eq!(minimize_title_icon(false, false), "minus");
    assert_eq!(minimize_title_icon(true, true), "arrows-maximize");
    assert_eq!(minimize_title_icon(true, false), "arrows-minimize");
}
