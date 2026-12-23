// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, build mode checks)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Build and its tools' buttons, menu entries and shortcuts: which windows
//! they open or close, the tool in use and the lit buttons, in the Aurora
//! style (a window per tool) and the Legacy style (one window).

use super::*;
use std::sync::Arc;

struct Bench {
    tool: BuildTool,
    world: World,
    settings: BuildSettings,
}

impl Bench {
    fn new(legacy: bool) -> Self {
        let mut tool = BuildTool::default();
        tool.ui.set_legacy(legacy);
        Self {
            tool,
            world: World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load())),
            settings: BuildSettings::default(),
        }
    }

    /// A toolbar button (or Build, Ctrl+B): `toggle`.
    fn button(&mut self, mode: Option<Tool>) {
        self.tool.bar_click(mode, true, true, &mut self.world, &mut self.settings);
    }

    /// A menu entry or its shortcut (Ctrl+1 to Ctrl+5).
    fn key(&mut self, mode: Tool) {
        self.tool.bar_click(Some(mode), false, true, &mut self.world, &mut self.settings);
    }

    /// A bench whose Create window neither opens nor closes with the main
    /// window ("Open Build too" and "Close with Build" off).
    fn apart() -> Self {
        let mut b = Self::new(false);
        b.settings.create_opens_main = false;
        b.settings.create_closes_with_main = false;
        b
    }

    fn close_main(&mut self) {
        self.tool.close_main(&mut self.world, &mut self.settings);
    }

    fn lit(&self) -> Vec<Option<Tool>> {
        [
            None,
            Some(Tool::Focus),
            Some(Tool::Grab),
            Some(Tool::Edit),
            Some(Tool::Create),
            Some(Tool::Land),
        ]
        .into_iter()
        .filter(|mode| self.tool.lit(*mode))
        .collect()
    }
}

#[test]
fn aurora_build_opens_and_closes_the_main_window_on_edit() {
    let mut b = Bench::new(false);
    b.button(None);
    assert!(b.tool.open && b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Edit);
    assert_eq!(b.tool.main_tool(), Some(Tool::Edit));
    assert!(b.tool.tool_windows().is_empty());
    assert_eq!(b.lit(), [None, Some(Tool::Edit)]);
    b.button(None);
    assert!(!b.tool.open && !b.tool.main_open);
    assert!(b.lit().is_empty());
    // Build - Edit's button does the same, and so do Ctrl+3 and its menu
    // entry (human request, 2026-11-26)
    b.button(Some(Tool::Edit));
    assert!(b.tool.main_open);
    b.button(Some(Tool::Edit));
    assert!(!b.tool.open);
    b.key(Tool::Edit);
    assert!(b.tool.open && b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Edit);
    b.key(Tool::Edit);
    assert!(!b.tool.open, "Ctrl+3 closes the window it opened");
    b.button(None);
    b.key(Tool::Edit);
    assert!(!b.tool.open, "and the one Build opened");
    // while another tool's window holds the tool, Ctrl+3 first gives Edit
    // back, then closes
    b.button(None);
    b.key(Tool::Focus);
    assert_eq!(b.tool.tool, Tool::Focus);
    b.key(Tool::Edit);
    assert!(b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Edit);
    b.key(Tool::Edit);
    assert!(!b.tool.main_open);
}

#[test]
fn aurora_each_tool_opens_and_closes_its_own_window_alone() {
    for which in [Tool::Focus, Tool::Grab, Tool::Create, Tool::Land] {
        let mut b = Bench::apart();
        b.button(Some(which));
        assert!(b.tool.open, "{which:?}");
        assert!(!b.tool.main_open, "{which:?}: the main window stays closed");
        assert_eq!(b.tool.tool_windows(), [which]);
        assert_eq!(b.tool.tool, which);
        assert_eq!(b.tool.main_tool(), None);
        assert_eq!(b.lit(), [Some(which)], "{which:?}");
        // lit: the button closes it, and the build tools with it
        b.button(Some(which));
        assert!(!b.tool.open, "{which:?}");
        assert!(b.lit().is_empty());
        // its shortcut (Ctrl+1, 2, 4, 5) and menu entry also open and close it
        b.key(which);
        assert_eq!(b.tool.tool_windows(), [which]);
        b.key(which);
        assert!(!b.tool.open, "{which:?}");
    }
}

#[test]
fn aurora_tool_windows_stay_open_together_and_the_last_one_holds_the_tool() {
    let mut b = Bench::new(false);
    b.button(None);
    b.button(Some(Tool::Create));
    b.button(Some(Tool::Land));
    assert_eq!(b.tool.tool_windows(), [Tool::Create, Tool::Land]);
    assert_eq!(b.tool.tool, Tool::Land, "the window opened last");
    assert_eq!(b.lit(), [None, Some(Tool::Edit), Some(Tool::Create), Some(Tool::Land)]);
    // a press in a window: its tool is the one in use, the windows stay
    b.tool.activate(Tool::Create);
    assert_eq!(b.tool.tool, Tool::Create);
    b.tool.activate(Tool::Edit);
    assert_eq!(b.tool.tool, Tool::Edit);
    assert_eq!(b.tool.tool_windows(), [Tool::Create, Tool::Land]);
    // closing the window of the tool in use gives it to the last one left,
    // never to Create, which comes back only from its shapes: Edit
    b.tool.activate(Tool::Land);
    b.button(Some(Tool::Land));
    assert_eq!(b.tool.tool, Tool::Edit);
    b.button(Some(Tool::Focus));
    b.button(Some(Tool::Land));
    b.button(Some(Tool::Land));
    assert_eq!(b.tool.tool, Tool::Focus, "the last one left that is not Create");
    b.button(Some(Tool::Focus));
    assert_eq!(b.tool.tool, Tool::Edit);
    b.button(Some(Tool::Create));
    assert_eq!(b.tool.tool, Tool::Edit);
    assert!(b.tool.open && b.tool.main_open);
}

#[test]
fn aurora_closing_the_main_window_never_makes_create_the_tool_in_use() {
    // the human's report of 2026-11-24: the main window closed beside the
    // Create window put a shape under the pointer to rez
    let mut b = Bench::apart();
    b.button(None);
    b.button(Some(Tool::Create));
    b.tool.activate(Tool::Edit);
    b.tool.close_main(&mut b.world, &mut b.settings);
    assert!(b.tool.open && !b.tool.main_open);
    assert_eq!(b.tool.tool_windows(), [Tool::Create]);
    assert_ne!(b.tool.tool, Tool::Create);
    assert!(!b.tool.lit(None) && b.tool.lit(Some(Tool::Create)));
    // a Move window beside it takes over instead
    let mut b = Bench::apart();
    b.button(None);
    b.button(Some(Tool::Grab));
    b.button(Some(Tool::Create));
    b.tool.activate(Tool::Edit);
    b.tool.close_main(&mut b.world, &mut b.settings);
    assert_eq!(b.tool.tool, Tool::Grab);
}

#[test]
fn aurora_closing_the_main_window_keeps_the_tool_windows() {
    let mut b = Bench::new(false);
    b.button(None);
    b.button(Some(Tool::Focus));
    b.tool.activate(Tool::Edit);
    // its cross, Build or Build - Edit
    b.tool.close_main(&mut b.world, &mut b.settings);
    assert!(b.tool.open && !b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Focus, "the tool windows take over from Edit");
    assert_eq!(b.tool.main_tool(), None);
    assert_eq!(b.lit(), [Some(Tool::Focus)]);
    // Build brings it back on Edit; the camera window stays
    b.button(None);
    assert!(b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Edit);
    assert_eq!(b.tool.tool_windows(), [Tool::Focus]);
    // the last window closed: the build tools close
    b.button(None);
    b.button(Some(Tool::Focus));
    assert!(!b.tool.open);
}

#[test]
fn aurora_the_create_window_opens_the_main_window_too() {
    // both options on by default, for settings saved before them too
    let s: BuildSettings = serde_json::from_str("{}").expect("empty settings");
    assert!(s.create_opens_main && s.create_closes_with_main);
    // its button, its shortcut and the world menu's Create
    let opens: [fn(&mut Bench); 3] = [
        |b| b.button(Some(Tool::Create)),
        |b| b.key(Tool::Create),
        |b| b.tool.open_by_user(Tool::Create, &b.settings),
    ];
    for open in opens {
        let mut b = Bench::new(false);
        open(&mut b);
        assert!(b.tool.main_open && b.tool.tool_window_open(Tool::Create));
        assert_eq!(b.tool.tool, Tool::Create, "Create is in use, not Edit");
        // off: the Create window alone
        let mut b = Bench::apart();
        open(&mut b);
        assert!(!b.tool.main_open && b.tool.tool_window_open(Tool::Create));
        assert_eq!(b.tool.tool, Tool::Create);
    }
    // the other tools' windows still open alone
    for which in [Tool::Focus, Tool::Grab, Tool::Land] {
        let mut b = Bench::new(false);
        b.button(Some(which));
        assert!(!b.tool.main_open, "{which:?}");
    }
    // the Create window closed leaves the main window; shown already, it
    // does not bring a closed main window back
    let mut b = Bench::new(false);
    b.button(Some(Tool::Create));
    b.button(Some(Tool::Create));
    assert!(b.tool.main_open && b.tool.tool_windows().is_empty());
    assert_eq!(b.tool.tool, Tool::Edit);
    b.settings.create_closes_with_main = false;
    b.button(Some(Tool::Create));
    b.close_main();
    b.tool.open_by_user(Tool::Create, &b.settings);
    assert!(!b.tool.main_open && b.tool.tool_window_open(Tool::Create));
    // nor under RLVa
    let mut b = Bench::new(false);
    b.tool.bar_click(Some(Tool::Create), true, false, &mut b.world, &mut b.settings);
    assert!(!b.tool.open && !b.tool.main_open);
}

#[test]
fn aurora_closing_the_main_window_closes_the_create_window_too() {
    // alone with it, whichever is in use: the build tools close
    for active in [Tool::Create, Tool::Edit] {
        let mut b = Bench::new(false);
        b.button(Some(Tool::Create));
        b.tool.activate(active);
        b.tool.shape_capture = true;
        b.close_main();
        assert!(!b.tool.open && !b.tool.main_open && !b.tool.shape_capture);
        assert!(b.tool.tool_windows().is_empty());
    }
    // by Build's button too
    let mut b = Bench::new(false);
    b.button(Some(Tool::Create));
    b.button(None);
    assert!(!b.tool.open);
    // another tool's window stays, and takes over from Create or Edit
    for active in [Tool::Create, Tool::Edit] {
        let mut b = Bench::new(false);
        b.button(Some(Tool::Grab));
        b.button(Some(Tool::Create));
        b.tool.activate(active);
        b.tool.shape_capture = true;
        b.close_main();
        assert!(b.tool.open && !b.tool.main_open && !b.tool.shape_capture);
        assert_eq!(b.tool.tool_windows(), [Tool::Grab]);
        assert_eq!(b.tool.tool, Tool::Grab);
    }
    // off: it stays, and the tool in use with it
    let mut b = Bench::new(false);
    b.settings.create_closes_with_main = false;
    b.button(Some(Tool::Create));
    b.close_main();
    assert!(b.tool.open && !b.tool.main_open);
    assert_eq!(b.tool.tool_windows(), [Tool::Create]);
    assert_eq!(b.tool.tool, Tool::Create);
}

#[test]
fn aurora_under_rlva_no_window_opens_and_an_open_one_still_closes() {
    let mut b = Bench::new(false);
    b.tool.bar_click(Some(Tool::Create), true, false, &mut b.world, &mut b.settings);
    b.tool.bar_click(None, true, false, &mut b.world, &mut b.settings);
    assert!(!b.tool.open);
    b.button(Some(Tool::Land));
    b.tool.bar_click(Some(Tool::Land), true, false, &mut b.world, &mut b.settings);
    assert!(!b.tool.open);
}

#[test]
fn legacy_keeps_its_single_window() {
    let mut b = Bench::new(true);
    // LLToolMgr::enterBuildMode: Build opens it on Create
    b.button(None);
    assert!(b.tool.open && b.tool.main_open);
    assert_eq!(b.tool.tool, Tool::Create);
    assert!(b.tool.tool_windows().is_empty());
    assert_eq!(b.tool.main_tool(), Some(Tool::Create));
    assert_eq!(b.lit(), [None, Some(Tool::Create)]);
    // another tool's button switches the window to it, no window of its own
    b.button(Some(Tool::Land));
    assert_eq!(b.tool.tool, Tool::Land);
    assert!(b.tool.tool_windows().is_empty());
    // lit: it closes the window
    b.button(Some(Tool::Land));
    assert!(!b.tool.open);
    // a menu entry or shortcut only selects its tool (Tools.SelectTool)
    b.key(Tool::Focus);
    b.key(Tool::Focus);
    assert!(b.tool.open);
    assert_eq!(b.tool.tool, Tool::Focus);
    b.button(None);
    assert!(!b.tool.open);
}

/// The build windows closed by a button or a shortcut open inside the
/// viewer's window the next time, as with their cross; the ones it leaves
/// open stay outside.
#[test]
fn a_build_window_outside_closed_by_its_button_opens_inside_the_next_time() {
    let ctx = egui::Context::default();
    let main = egui::Id::unique(ui::INSPECTOR_ID);
    let focus = egui::Id::unique(ui::TOOL_WINDOWS[0]);
    let mut b = Bench::new(false);
    b.button(None);
    b.button(Some(Tool::Focus));
    assert!(b.tool.main_open && b.tool.tool_window_open(Tool::Focus));
    crate::outside::want(&ctx, main, true);
    crate::outside::want(&ctx, focus, true);
    let press = |b: &mut Bench, mode| {
        let Bench { tool, world, settings } = b;
        ui::user_step(&ctx, tool, |tool| tool.bar_click(mode, true, true, world, settings));
    };
    press(&mut b, Some(Tool::Focus));
    assert!(b.tool.main_open && !b.tool.tool_window_open(Tool::Focus));
    assert!(crate::outside::wanted(&ctx, main) && !crate::outside::wanted(&ctx, focus));
    press(&mut b, None);
    assert!(!b.tool.main_open);
    assert!(!crate::outside::wanted(&ctx, main));
}
