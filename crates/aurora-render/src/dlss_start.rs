//! DLSS's first start while the viewer runs (chosen in Preferences). NVIDIA's
//! library holds the render thread while it starts, seconds at times, and the
//! window with it. So that Preferences can say so first
//! (`crate::dlss_starting`), the start waits for a few frames, which FSR
//! draws. At the viewer's own start nothing waits: no frame was shown yet.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The frames the start waits for: the one being drawn when DLSS is chosen
/// and one the interface may have made already do not hold the line yet.
const FRAMES: u8 = 4;

static FIRST: Mutex<FirstStart> = Mutex::new(FirstStart::NEW);

#[derive(Debug)]
struct FirstStart {
    /// A frame of the viewer's window was drawn.
    drawn: bool,
    /// The library was asked to start, whatever it answered: later starts
    /// (after a lost device, a retry) do not wait.
    asked: bool,
    /// The frames still to draw before the start, while it waits; 0 when it
    /// is due.
    left: Option<u8>,
}

impl FirstStart {
    const NEW: Self = Self {
        drawn: false,
        asked: false,
        left: None,
    };

    fn waits(&mut self) -> bool {
        self.drawn && !self.asked && *self.left.get_or_insert(FRAMES) > 0
    }

    fn frame(&mut self, wanted: bool) {
        self.drawn = true;
        self.left = self.left.filter(|_| wanted).map(|left| left.saturating_sub(1));
    }

    fn asked(&mut self) {
        (self.asked, self.left) = (true, None);
    }
}

fn first() -> MutexGuard<'static, FirstStart> {
    FIRST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The viewer's window is about to start DLSS: true while that waits.
pub(crate) fn waits() -> bool {
    first().waits()
}

/// A frame of the viewer's window is being drawn, DLSS chosen or not.
pub(crate) fn frame(wanted: bool) {
    first().frame(wanted);
}

/// The library was asked to start.
pub(crate) fn asked() {
    first().asked();
}

/// What Preferences shows its line by.
pub(crate) fn starting() -> bool {
    first().left.is_some()
}

#[cfg(test)]
mod tests {
    use super::{FRAMES, FirstStart};

    #[test]
    fn a_start_with_the_viewer_does_not_wait() {
        let mut first = FirstStart::NEW;
        assert!(!first.waits());
        assert_eq!(first.left, None, "no line");
        first.asked();
        first.frame(true);
        assert!(!first.waits(), "nor one on another device later");
    }

    #[test]
    fn chosen_while_the_viewer_runs_it_waits_for_the_line_to_be_drawn() {
        let mut first = FirstStart::NEW;
        first.frame(false);
        for frame in 0..FRAMES {
            assert!(first.waits(), "frame {frame}");
            first.frame(true);
            assert!(first.left.is_some(), "the line stays");
        }
        assert!(!first.waits(), "due");
        assert_eq!(first.left, Some(0), "the line is up while the library starts");
        first.asked();
        assert_eq!(first.left, None, "and goes with the answer");
        assert!(!first.waits());
    }

    #[test]
    fn switched_off_meanwhile_it_is_forgotten() {
        let mut first = FirstStart::NEW;
        first.frame(false);
        assert!(first.waits());
        first.frame(false);
        assert_eq!(first.left, None);
        assert!(first.waits(), "chosen again, it waits again");
        assert_eq!(first.left, Some(FRAMES));
    }
}
