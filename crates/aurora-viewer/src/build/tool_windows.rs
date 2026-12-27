// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatertools.cpp, newview/llfloatertools.h,
//   newview/lltoolmgr.cpp, newview/lltoolmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, build mode checks)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Aurora style's tools in windows of their own (human request,
//! 2026-11-24): the main build window keeps the Edit tool and its
//! sections; Camera, Move, Create and Land each open a window of their
//! own, from the main window's rail, their toolbar buttons, their menu
//! entries and Ctrl+1, 2, 4, 5. Several can be open together: the tool in
//! use is the one of the window last opened or pressed (the main window's
//! is Edit). The build tools stay open while any of these windows is.
//!
//! The Legacy style keeps the Legacy Viewer's single window
//! (LLFloaterTools), whose tool buttons switch its panel.

use super::{BuildSettings, BuildTool, Tool};
use crate::world::World;

impl BuildTool {
    /// Whether the window of `tool` (Camera, Move, Create, Land) is shown.
    pub fn tool_window_open(&self, tool: Tool) -> bool {
        self.tool_windows.contains(&tool)
    }

    /// The tool windows shown, in the order they opened.
    /// The Create window's shape picker waits for a world click.
    pub fn capturing_shape(&self) -> bool {
        self.shape_capture && self.open && !self.ui.legacy() && self.tool_windows.contains(&Tool::Create)
    }

    /// Off the screen for the photo mode, which gives the windows back
    /// (`reopen`, app/photo_edit.rs): the settings stay.
    /// Nothing stays selected, held or asked: unseen, a picker or a question
    /// would still take Escape. A replacement that waits for the simulator
    /// goes on.
    pub fn put_away(&mut self, world: &mut World) {
        self.cancel_color_picker(world);
        self.commit_color_edit();
        self.dismiss_texture_picker();
        self.cancel_replacement(world);
        self.let_go(world);
        self.shape_capture = false;
        self.place.stop();
        self.ui.link_error = None;
        self.ui.object_delete = None;
        self.ui.contents_delete = None;
        self.ui.rename = None;
        self.ui.notecards.open = None;
        self.ui.layout.organizing = false;
        self.ui.layout.drag = None;
        self.open = false;
        self.main_open = false;
        self.tool_windows.clear();
    }

    /// Nothing selected nor held any more: a button let go in another view
    /// ends no drag.
    pub fn let_go(&mut self, world: &World) {
        self.drop_press();
        self.grab_up();
        self.land.cancel();
        self.manip.cancel();
        self.deselect_all(world);
        self.faces.clear();
    }

    /// Open again on these windows, `tool` in use.
    pub fn reopen(&mut self, tool: Tool, main: bool, windows: Vec<Tool>) {
        self.open = true;
        self.activate(tool);
        self.main_open = main;
        self.tool_windows = windows;
    }

    pub fn tool_windows(&self) -> &[Tool] {
        &self.tool_windows
    }

    /// The tool the main window shows, while it is shown: the Aurora
    /// style's is always Edit (the others have their own windows).
    pub fn main_tool(&self) -> Option<Tool> {
        if !self.open || !self.main_open {
            None
        } else if self.ui.legacy() {
            Some(self.tool)
        } else {
            Some(Tool::Edit)
        }
    }

    /// The tool of a window just pressed becomes the one in use.
    pub fn activate(&mut self, tool: Tool) {
        if self.tool != tool {
            self.set_tool(tool);
        }
    }

    /// The tool in use once its window closed: the window opened last, but
    /// never Create, which comes back only from its shapes (it puts a shape
    /// under the pointer to rez: human request, 2026-11-24); else Edit.
    fn fallback_tool(&self) -> Tool {
        self.tool_windows
            .iter()
            .rev()
            .copied()
            .find(|t| *t != Tool::Create)
            .unwrap_or(Tool::Edit)
    }

    /// Create no longer the tool in use, its window staying open (its
    /// chosen shape clicked again): the tool goes to `fallback_tool`.
    pub fn deactivate_create(&mut self) {
        if self.tool == Tool::Create {
            self.set_tool(self.fallback_tool());
        }
    }

    /// Closes the window of `tool`. The tool in use then goes to
    /// `fallback_tool`; with no window left the build tools close
    /// (LLFloaterTools::onClose).
    pub fn close_tool_window(&mut self, tool: Tool, world: &mut World, s: &mut BuildSettings) {
        self.tool_windows.retain(|t| *t != tool);
        if tool == Tool::Create {
            self.shape_capture = false;
        }
        if !self.main_open && self.tool_windows.is_empty() {
            self.close_all(world, s);
        } else if self.tool == tool {
            self.set_tool(self.fallback_tool());
        }
    }

    /// Opens the tools on `tool` as the user asks for it (`open_build`):
    /// the Create window opening brings the main window with it while
    /// "Open Build too" is on. Shown already, it leaves the main window
    /// as it is.
    pub fn open_by_user(&mut self, tool: Tool, s: &BuildSettings) {
        let with_main = tool == Tool::Create && s.create_opens_main && !self.tool_window_open(Tool::Create);
        self.open_build(tool);
        if with_main {
            self.main_open = true;
        }
    }

    /// Closes the Aurora main window, and the Create window with it while
    /// "Close with Build" is on; the other tool windows stay, the last one
    /// opened (Create aside: `fallback_tool`) taking over.
    pub fn close_main(&mut self, world: &mut World, s: &mut BuildSettings) {
        let create_goes = s.create_closes_with_main && self.tool_window_open(Tool::Create);
        let left = self.tool_windows.iter().any(|t| !(create_goes && *t == Tool::Create));
        if self.ui.legacy() || !left {
            self.close_all(world, s);
            return;
        }
        self.main_open = false;
        if create_goes {
            self.tool_windows.retain(|t| *t != Tool::Create);
            self.shape_capture = false;
        }
        if self.tool == Tool::Edit || (create_goes && self.tool == Tool::Create) {
            let next = self.fallback_tool();
            if next != Tool::Edit {
                self.set_tool(next);
            }
        }
    }

    /// The whole build tools closed; a close the replacement holds keeps
    /// the main window, where its notice shows.
    fn close_all(&mut self, world: &mut World, s: &mut BuildSettings) {
        self.close(world, s);
        if self.open {
            self.main_open = true;
        }
    }

    /// What Build and its tools' toolbar buttons, menu entries and
    /// shortcuts do. `mode` `None` is Build (Ctrl+B), which opens or
    /// closes the main window on Edit. `toggle` is a toolbar button's or
    /// Build's click: lit, it closes its window.
    ///
    /// Aurora style: Camera, Move, Create and Land open or close their own
    /// window from every path (Ctrl+1, 2, 4, 5 too); Edit's menu entry and
    /// Ctrl+3 open the main window on Edit, give Edit back while another
    /// tool is in use, and close the window when it shows Edit (human
    /// request, 2026-11-26).
    ///
    /// Legacy style, its single window as the Legacy Viewer has it: Build
    /// opens it on Create (LLToolMgr::enterBuildMode) or closes it; a lit
    /// tool button closes it; a menu entry or shortcut selects the tool
    /// (Tools.SelectTool).
    ///
    /// `can_build` is false under RLVa's @edit and @rez
    /// (LLToolMgr::buildEnabledOrActive): the tools do not open, open ones
    /// still change and close.
    pub fn bar_click(&mut self, mode: Option<Tool>, toggle: bool, can_build: bool, world: &mut World, s: &mut BuildSettings) {
        let allowed = self.open || can_build;
        if self.ui.legacy() {
            match mode {
                None if self.open => self.close(world, s),
                Some(tool) if toggle && self.lit(Some(tool)) => self.close(world, s),
                _ if !allowed => {}
                None => self.open_build(Tool::Create),
                Some(tool) => self.open_build(tool),
            }
            return;
        }
        match mode {
            None | Some(Tool::Edit) if self.lit(mode) && (toggle || mode.is_none() || self.tool == Tool::Edit) => self.close_main(world, s),
            Some(tool) if tool != Tool::Edit && self.tool_window_open(tool) => self.close_tool_window(tool, world, s),
            _ if !allowed => {}
            None => self.open_build(Tool::Edit),
            Some(tool) => self.open_by_user(tool, s),
        }
    }

    /// Whether the button of Build (`None`) or of a tool lights: in the
    /// Aurora style while its window is shown (Build and Edit: the main
    /// window), in the Legacy style while the window shows the tool.
    pub fn lit(&self, mode: Option<Tool>) -> bool {
        if !self.open {
            return false;
        }
        match mode {
            None => self.ui.legacy() || self.main_open,
            Some(tool) if self.ui.legacy() => self.tool == tool,
            Some(Tool::Edit) => self.main_open,
            Some(tool) => self.tool_window_open(tool),
        }
    }
}
