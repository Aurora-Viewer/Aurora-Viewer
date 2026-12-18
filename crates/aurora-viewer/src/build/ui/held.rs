// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerwindow.cpp, newview/llfloatertools.cpp,
//   newview/lltoolcomp.cpp, newview/lltoolselectrect.cpp,
//   newview/lltoolface.cpp, newview/lltoolplacer.cpp,
//   newview/lltoolpipette.cpp, newview/lltoolgrab.cpp,
//   newview/lltoolselectland.cpp, newview/lltoolbrush.cpp,
//   newview/lltoolfocus.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/qtoolalign.cpp
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
//     with changes by Qarl Fizz (Qarl's align tool) and Liny Odell (FS:LO,
//     Firestorm port)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The build windows step aside while a world tool holds the mouse.
//!
//! Port of `LLViewerWindow::updateLayout` (indra/newview/llviewerwindow.cpp,
//! originally LGPL 2.1): every frame, `gFloaterTools` is hidden while
//! `gFocusMgr.getMouseCapture()` is a world tool rather than a view, and
//! shown again, as it was, once the button is released. Unless minimised:
//! a minimised Build window stays on its bar. `LLFloaterTools` is silent for
//! that reason (`setSoundFlags(LLView::SILENT)`, llfloatertools.cpp), as the
//! Aurora build windows already are.
//!
//! Which presses capture the mouse, in Firestorm:
//! - the Edit tool's move, rotate and stretch modes (`LLToolCompTranslate`,
//!   `LLToolCompRotate`, `LLToolCompScale`, lltoolcomp.cpp): a press on a
//!   handle goes to the manipulator, any other press to `LLToolSelectRect`
//!   (lltoolselectrect.cpp), which captures it too, a plain click on an
//!   object included;
//! - Grab (`LLToolGrab`, lltoolgrab.cpp), Land (`LLToolSelectLand`,
//!   lltoolselectland.cpp, and `LLToolBrushLand`, lltoolbrush.cpp) and the
//!   camera (`LLToolCamera`, lltoolfocus.cpp: the Focus tool and Alt drags);
//! - the texture and colour pipette (`LLToolPipette::handleMouseDown`,
//!   lltoolpipette.cpp), whatever the edit mode;
//! - Create with Shift or Ctrl, which selects instead of placing
//!   (`LLToolCompCreate::handleMouseDown` hands the press to
//!   `LLToolSelectRect`, which captures it);
//! - not Select Face (`LLToolFace`, lltoolface.cpp), Align (`QToolAlign`,
//!   qtoolalign.cpp) nor a Create press that places (`LLToolPlacer`,
//!   lltoolplacer.cpp): they pick on the press and capture nothing, so the
//!   window stays.
//!
//! An Aurora difference: a press on the world steps the windows aside only
//! once it drags, when it has left the click's slop (`PressDrag`,
//! `build::CLICK_SLOP_POINTS`). Firestorm hides the Build window at the
//! press, so a plain click (selecting an object, a pipette sample, a Create
//! click with Shift) flashed it off and back on; the human found that
//! flicker disturbing on the grid (2026-12-07). A drag hides it as in
//! Firestorm. The handle drags, the camera and HUD drags keep stepping aside
//! from their start: the camera ones lock the cursor, which then does not
//! move.
//!
//! A value typed in a build field is committed before the windows step
//! aside. egui forgets the focus of a widget that is not drawn and reports
//! `lost_focus` only in the pass right after the focus went, so a field
//! hidden in that pass would never commit. It is drawn in it: a world press
//! made while a field has the keyboard takes the focus at once and waits for
//! one interface pass before the world tool runs (`press_while_typing`,
//! app/click_pick.rs), and only then does the world hold the mouse. Test
//! `a_value_typed_before_a_world_drag_is_kept_while_the_windows_step_aside`.
//!
//! Firestorm's Build window holds every tool's panel; Aurora's are the main
//! window, its sections in windows of their own and the tool windows, which
//! all step aside together (`hide_this_frame`). Windows the Build window
//! opens as floaters of their own in Firestorm (texture and colour pickers,
//! object weights, the particle editor, notecards) stay, as there. A window
//! sent outside the viewer's stays as well: it covers nothing of the world.

use super::{BuildTool, EditMode, INSPECTOR_ID, Tool, detach, tool_floaters};
use crate::build::layout::Block;

/// What the mouse is doing in the world this frame, read by the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorldHold {
    /// The left button went down on the world (not on a window), is still
    /// held, and has dragged past the click's slop (`PressDrag`).
    pub press: bool,
    /// A camera or steering drag holds the mouse (Alt, the Focus tool,
    /// object view, steering the avatar).
    pub camera: bool,
    /// A worn HUD is being moved by hand (`hud_drag.rs`).
    pub hud: bool,
    /// The press samples with the texture or colour pipette
    /// (`LLToolPipette`).
    pub pipette: bool,
}

/// Whether a world press has become a drag: the cursor left the click's slop
/// (`build::CLICK_SLOP_POINTS`, the radius that tells a click from a
/// rectangle selection) since the press, and it stays a drag until the
/// release. A click never does, so it leaves the windows in place.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PressDrag {
    /// Where the press was first seen, in UI points.
    start: Option<(f32, f32)>,
    dragged: bool,
}

impl PressDrag {
    /// `held`: the left button is down on the world; `at`: the cursor, in
    /// UI points. Returns whether the press has dragged.
    pub fn update(&mut self, held: bool, at: (f32, f32)) -> bool {
        if !held {
            *self = Self::default();
            return false;
        }
        let start = *self.start.get_or_insert(at);
        let (dx, dy) = (at.0 - start.0, at.1 - start.1);
        // (a cursor that is not a number never counts as a drag)
        self.dragged |= dx * dx + dy * dy >= crate::build::CLICK_SLOP_POINTS * crate::build::CLICK_SLOP_POINTS;
        self.dragged
    }
}

/// Whether the build windows step aside this frame (LLViewerWindow::updateLayout).
/// `create_selects`: the Create tool's press was made with Shift or Ctrl.
pub fn hides(tool: Tool, mode: EditMode, manip_drag: bool, create_selects: bool, hold: WorldHold) -> bool {
    if manip_drag || hold.camera || hold.hud {
        return true;
    }
    hold.press
        && (hold.pipette
            || match tool {
                Tool::Edit => mode.is_manip(),
                Tool::Grab | Tool::Land | Tool::Focus => true,
                Tool::Create => create_selects,
            })
}

/// Every build window that steps aside: the main one, its sections in
/// windows of their own and the tool windows.
fn window_ids() -> impl Iterator<Item = &'static str> {
    std::iter::once(INSPECTOR_ID)
        .chain(Block::ALL.into_iter().map(detach::floater_id))
        .chain(tool_floaters::TOOL_WINDOWS)
}

/// Keep the build windows off screen this frame when the world holds the
/// mouse. Returns whether it does.
pub(super) fn apply(ctx: &egui::Context, tool: &BuildTool, hold: WorldHold) -> bool {
    let hidden = hides(tool.tool, tool.edit_mode, tool.manip.dragging(), tool.create_selects, hold);
    if hidden {
        for id in window_ids() {
            crate::ui::widgets::hide_this_frame(ctx, id);
        }
    }
    hidden
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESS: WorldHold = WorldHold {
        press: true,
        camera: false,
        hud: false,
        pipette: false,
    };

    #[test]
    fn move_rotate_and_stretch_hide_the_windows_while_the_world_is_pressed() {
        for mode in [EditMode::Move, EditMode::Rotate, EditMode::Stretch] {
            assert!(
                hides(Tool::Edit, mode, false, false, PRESS),
                "{mode:?}: a press, a click or a drag selection"
            );
            assert!(hides(Tool::Edit, mode, true, false, PRESS), "{mode:?}: a handle dragged");
            assert!(!hides(Tool::Edit, mode, false, false, WorldHold::default()), "{mode:?}: released");
        }
    }

    #[test]
    fn select_face_align_and_create_capture_nothing_and_keep_the_windows() {
        assert!(!hides(Tool::Edit, EditMode::Face, false, false, PRESS));
        assert!(!hides(Tool::Edit, EditMode::Align, false, false, PRESS));
        assert!(!hides(Tool::Create, EditMode::Move, false, false, PRESS));
    }

    #[test]
    fn the_pipette_and_a_create_press_that_selects_hide_the_windows() {
        let pipette = WorldHold { pipette: true, ..PRESS };
        // LLToolPipette captures the press, whatever the edit mode
        for mode in [EditMode::Face, EditMode::Align, EditMode::Move] {
            assert!(hides(Tool::Edit, mode, false, false, pipette), "{mode:?}");
        }
        assert!(hides(Tool::Create, EditMode::Move, false, false, pipette));
        // Create with Shift or Ctrl goes to LLToolSelectRect
        assert!(hides(Tool::Create, EditMode::Move, false, true, PRESS));
        assert!(!hides(Tool::Create, EditMode::Move, false, true, WorldHold::default()), "released");
    }

    #[test]
    fn grab_land_and_the_camera_hide_the_windows_like_any_world_capture() {
        for tool in [Tool::Grab, Tool::Land, Tool::Focus] {
            assert!(hides(tool, EditMode::Move, false, false, PRESS), "{tool:?}");
        }
        let camera = WorldHold {
            camera: true,
            ..WorldHold::default()
        };
        // an Alt drag, whatever the tool
        assert!(hides(Tool::Create, EditMode::Face, false, false, camera));
        let hud = WorldHold {
            hud: true,
            ..WorldHold::default()
        };
        assert!(hides(Tool::Edit, EditMode::Face, false, false, hud));
    }

    #[test]
    fn nothing_held_keeps_the_windows() {
        for tool in [Tool::Edit, Tool::Grab, Tool::Land, Tool::Focus, Tool::Create] {
            assert!(!hides(tool, EditMode::Move, false, false, WorldHold::default()), "{tool:?}");
        }
    }

    #[test]
    fn a_click_inside_the_slop_keeps_the_windows_and_a_drag_past_it_steps_them_aside() {
        let slop = crate::build::CLICK_SLOP_POINTS;
        let mut press = PressDrag::default();
        assert!(!press.update(true, (100.0, 100.0)), "the press itself");
        assert!(!press.update(true, (100.0 + slop * 0.6, 100.0 + slop * 0.6)), "a hand that wavers");
        assert!(!press.update(false, (100.0, 100.0)), "released: a click, never stepped aside");
        assert_eq!(press, PressDrag::default(), "the next press starts afresh");

        assert!(!press.update(true, (10.0, 10.0)));
        assert!(press.update(true, (10.0 + slop, 10.0)), "past the slop: a drag");
        assert!(press.update(true, (10.0, 10.0)), "back inside the slop, still the same drag");
        assert!(!press.update(false, (10.0, 10.0)), "released");
        assert!(!press.update(true, (10.0 + slop, 10.0)), "a new press starts where it is");
    }

    #[test]
    fn a_cursor_that_is_not_a_number_never_makes_a_drag() {
        let mut press = PressDrag::default();
        assert!(!press.update(true, (f32::NAN, 0.0)));
        assert!(!press.update(true, (500.0, 500.0)), "from a NaN start");
        let mut press = PressDrag::default();
        assert!(!press.update(true, (0.0, 0.0)));
        assert!(!press.update(true, (f32::INFINITY, f32::NAN)));
        assert!(!press.update(true, (f32::NAN, f32::NAN)));
    }

    #[test]
    fn every_build_window_steps_aside_together() {
        let ids: Vec<_> = window_ids().collect();
        assert!(ids.contains(&INSPECTOR_ID));
        assert!(ids.contains(&"build_detached_transform"));
        assert!(ids.contains(&"build_tool_create"));
        assert_eq!(ids.len(), 1 + Block::ALL.len() + tool_floaters::TOOL_WINDOWS.len());
    }
}
