//! The system cursor kept inside the viewer's window while a window of the
//! interface is dragged by its title bar inside it: pushed against an edge
//! the window slides off the screen, and the cursor stops at that edge
//! instead of running onto another screen (human request of 2026-12-03).
//! Aurora's own: Firestorm confines the cursor in mouselook only
//! (LLWindowWin32::setMouseClipping, called by LLToolGun). A drag that may
//! send its window outside (`Settings::windows_tear_off`) is not confined,
//! its pointer has to leave the window.
//!
//! The floater marks such a drag during the interface's pass
//! (`ui::layout::window_dragged`); the next frame, which has the window,
//! confines or releases the cursor. Only a real held button confines it: a
//! demo's scripted drag never takes the cursor of someone using the PC.
//! The camera's hold (`cursor_hold.rs`) owns the cursor while it holds it.

use super::App;
use winit::window::CursorGrabMode;

impl App {
    /// Confine the cursor while the last interface pass marked a title drag,
    /// release it once the drag ends.
    pub(super) fn update_window_drag_cursor(&mut self) {
        let dragged = crate::ui::layout::take_window_dragged(&self.egui_ctx);
        self.confine_window_drag_cursor(dragged && self.focused && self.alt_cursor.left_down());
    }

    /// `on`: confined to the window; released otherwise (the focus lost).
    pub(super) fn confine_window_drag_cursor(&mut self, on: bool) {
        // Free-pointer mouselook must allow reaching another window or
        // monitor even while a floater's title bar is held.
        let on = on && !self.free_mouselook_pointer();
        if on == self.window_drag_confined {
            return;
        }
        if self.cursor_hold.held() {
            // the camera's lock replaced the confinement, and releases it
            self.window_drag_confined = false;
            return;
        }
        let Some(g) = &self.gfx else {
            return;
        };
        let mode = if on { CursorGrabMode::Confined } else { CursorGrabMode::None };
        match g.window.set_cursor_grab(mode) {
            Ok(()) => self.window_drag_confined = on,
            Err(e) => {
                // (macOS cannot confine: the cursor stays free there)
                log::debug!("window drag: cursor grab {mode:?} refused: {e}");
                self.window_drag_confined = false;
            }
        }
    }
}
