// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerwindow.cpp, newview/llfloatertools.cpp,
//   newview/lltoolcomp.cpp, newview/lltoolselectrect.cpp,
//   newview/lltoolface.cpp, newview/lltoolplacer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/qtoolalign.cpp
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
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
//! - Grab, Land (select and brush) and the camera (`LLToolCamera`, the Focus
//!   tool and Alt drags);
//! - not Select Face (`LLToolFace`, lltoolface.cpp), Align (`QToolAlign`,
//!   qtoolalign.cpp) nor Create (`LLToolPlacer`, lltoolplacer.cpp): they pick
//!   on the press and capture nothing, so the window stays.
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
    /// The left button went down on the world (not on a window) and is
    /// still held.
    pub press: bool,
    /// A camera or steering drag holds the mouse (Alt, the Focus tool,
    /// object view, steering the avatar).
    pub camera: bool,
    /// A worn HUD is being moved by hand (`hud_drag.rs`).
    pub hud: bool,
}

/// Whether the build windows step aside this frame (LLViewerWindow::updateLayout).
pub fn hides(tool: Tool, mode: EditMode, manip_drag: bool, hold: WorldHold) -> bool {
    if manip_drag || hold.camera || hold.hud {
        return true;
    }
    hold.press
        && match tool {
            Tool::Edit => mode.is_manip(),
            Tool::Grab | Tool::Land | Tool::Focus => true,
            Tool::Create => false,
        }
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
    let hidden = hides(tool.tool, tool.edit_mode, tool.manip.dragging(), hold);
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
    };

    #[test]
    fn move_rotate_and_stretch_hide_the_windows_while_the_world_is_pressed() {
        for mode in [EditMode::Move, EditMode::Rotate, EditMode::Stretch] {
            assert!(
                hides(Tool::Edit, mode, false, PRESS),
                "{mode:?}: a press, a click or a drag selection"
            );
            assert!(hides(Tool::Edit, mode, true, PRESS), "{mode:?}: a handle dragged");
            assert!(!hides(Tool::Edit, mode, false, WorldHold::default()), "{mode:?}: released");
        }
    }

    #[test]
    fn select_face_align_and_create_capture_nothing_and_keep_the_windows() {
        assert!(!hides(Tool::Edit, EditMode::Face, false, PRESS));
        assert!(!hides(Tool::Edit, EditMode::Align, false, PRESS));
        assert!(!hides(Tool::Create, EditMode::Move, false, PRESS));
    }

    #[test]
    fn grab_land_and_the_camera_hide_the_windows_like_any_world_capture() {
        for tool in [Tool::Grab, Tool::Land, Tool::Focus] {
            assert!(hides(tool, EditMode::Move, false, PRESS), "{tool:?}");
        }
        let camera = WorldHold {
            camera: true,
            ..WorldHold::default()
        };
        // an Alt drag, whatever the tool
        assert!(hides(Tool::Create, EditMode::Face, false, camera));
        let hud = WorldHold {
            hud: true,
            ..WorldHold::default()
        };
        assert!(hides(Tool::Edit, EditMode::Face, false, hud));
    }

    #[test]
    fn nothing_held_keeps_the_windows() {
        for tool in [Tool::Edit, Tool::Grab, Tool::Land, Tool::Focus, Tool::Create] {
            assert!(!hides(tool, EditMode::Move, false, WorldHold::default()), "{tool:?}");
        }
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
