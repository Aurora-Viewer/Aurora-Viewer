//! What the screen under the viewer's window offers above the interface's
//! white, for HDR screen output (aurora-render's edr.rs).
//!
//! On a Mac, `NSScreen` says it: the value the screen can reach
//! (`maximumPotentialExtendedDynamicRangeColorComponentValue`, 1 for a
//! standard screen) and the one it shows now
//! (`maximumExtendedDynamicRangeColorComponentValue`). Per Apple's
//! documentation, the second moves with the display's brightness setting
//! ("Displaying HDR content in a Metal layer") and is 1 while no content
//! on screen provides extended values (that property's page). It is read
//! on every frame, on the main thread: the window may also have been
//! dragged to another screen.
//! Elsewhere nothing is read, and the output stays standard.

use winit::window::Window;

/// The headroom of the screen `window` is on; `None` off a Mac, off the
/// main thread, or for a window on no screen.
pub fn read(window: &Window) -> Option<aurora_render::ScreenHeadroom> {
    #[cfg(target_os = "macos")]
    {
        let screen = crate::window_show::native(window)?.screen()?;
        Some(aurora_render::ScreenHeadroom {
            current: screen.maximumExtendedDynamicRangeColorComponentValue() as f32,
            potential: screen.maximumPotentialExtendedDynamicRangeColorComponentValue() as f32,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}
