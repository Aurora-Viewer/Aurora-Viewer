//! DLSS's first start while the viewer runs (chosen in Preferences). Through
//! sl-ngx, NVIDIA's library starts only then and holds the render thread
//! meanwhile (0.2 to 0.8 s with an RTX 5090), and the window with it. So that
//! Preferences can say so first (`crate::dlss_starting`), the choice waits
//! for a few frames, drawn as before it. At the viewer's own start nothing
//! waits: no frame was shown yet. Nor does anything with Streamline
//! ([`HOLDS`]).

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The frames the choice waits for: the one being drawn when DLSS is chosen
/// and one the interface may have made already do not hold the line yet.
const FRAMES: u8 = 4;

/// Whether the first start holds the window. Through sl-ngx it does;
/// Streamline (Windows) starts NVIDIA's library with the viewer, and DLSS
/// comes on at once when chosen.
pub(crate) const HOLDS: bool = !cfg!(windows);

static FIRST: Mutex<FirstStart> = Mutex::new(FirstStart::new(HOLDS));

#[derive(Debug)]
struct FirstStart {
    /// A frame of the viewer's window was drawn.
    drawn: bool,
    /// DLSS was due once: whatever came of it, later starts (chosen again,
    /// after a lost device, a retry) do not wait. Set from the beginning
    /// where no start holds the window.
    due: bool,
    /// The frames still to draw as before, while the choice waits.
    left: u8,
}

impl FirstStart {
    const fn new(holds: bool) -> Self {
        Self {
            drawn: false,
            due: !holds,
            left: 0,
        }
    }

    fn waits(&mut self, wanted: bool) -> bool {
        let first = !std::mem::replace(&mut self.drawn, true);
        if !wanted || self.due {
            self.left = 0;
            return false;
        }
        self.left = if self.left == 0 && !first {
            FRAMES
        } else {
            self.left.saturating_sub(1)
        };
        self.due = self.left == 0;
        !self.due
    }
}

fn first() -> MutexGuard<'static, FirstStart> {
    FIRST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asked once for each frame of the viewer's window, `wanted`: its settings
/// ask for DLSS. True while the choice waits.
pub(crate) fn waits(wanted: bool) -> bool {
    first().waits(wanted)
}

/// What Preferences shows its line by.
pub(crate) fn starting() -> bool {
    first().left > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_while_the_viewer_runs_waits_for_a_few_frames_once() {
        let mut first = FirstStart::new(true);
        assert!(!first.waits(false));
        for _ in 0..FRAMES {
            assert!(first.waits(true));
            assert!(first.left > 0, "Preferences shows its line");
        }
        assert!(!first.waits(true), "DLSS starts");
        assert_eq!(first.left, 0);
        for wanted in [true, false, true, true] {
            assert!(!first.waits(wanted), "only the first start waits");
        }
    }

    #[test]
    fn nothing_waits_at_the_viewers_own_start() {
        let mut first = FirstStart::new(true);
        for wanted in [true, true, false, true] {
            assert!(!first.waits(wanted));
            assert_eq!(first.left, 0);
        }
    }

    #[test]
    fn a_choice_taken_back_while_it_waits_says_nothing_and_waits_again() {
        let mut first = FirstStart::new(true);
        assert!(!first.waits(false));
        assert!(first.waits(true));
        assert!(!first.waits(false));
        assert_eq!(first.left, 0);
        for _ in 0..FRAMES {
            assert!(first.waits(true));
        }
        assert!(!first.waits(true));
    }

    #[test]
    fn with_streamline_nothing_waits_and_nothing_is_said() {
        let mut first = FirstStart::new(false);
        for wanted in [false, true, true, false, true] {
            assert!(!first.waits(wanted));
            assert_eq!(first.left, 0);
        }
    }
}
