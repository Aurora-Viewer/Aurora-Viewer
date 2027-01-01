//! DLSS's first start while the viewer runs (chosen in Preferences). Through
//! sl-ngx, NVIDIA's library starts only then and holds the render thread
//! meanwhile (0.6 to 0.9 s with an RTX 5090, about 13 s after a driver
//! update, the feature's making included: setup_work.rs), and the window with
//! it. So that Preferences can say so first (`crate::dlss_starting`), the
//! choice waits for a few frames, drawn as before it. The line then stays
//! until DLSS is made or refused ([`over`]), or the choice is taken back:
//! the pipelines may compile for seconds before the library starts (from
//! MSAA), or between its start and the feature (Ray Reconstruction's).
//! At the viewer's own start nothing waits: no frame was shown yet. Nor does
//! anything with Streamline ([`HOLDS`]), nor once another view (the second
//! camera, a headset) has started the library ([`begun`]). An open second
//! camera waits with the window ([`waiting`]).

use std::sync::{Mutex, MutexGuard, PoisonError};

/// The frames the choice waits for: the one being drawn when DLSS is chosen
/// and one the interface may have made already do not hold the line yet.
const FRAMES: u8 = 4;

/// Whether the first start holds the window. Through sl-ngx it does;
/// Streamline (Windows) starts NVIDIA's library with the viewer, and DLSS
/// comes on without a stop when chosen (the longest frame 63 ms, RTX 4080;
/// the first time after a driver update was not measured).
pub(crate) const HOLDS: bool = !cfg!(windows);

static FIRST: Mutex<FirstStart> = Mutex::new(FirstStart::new(HOLDS));

#[derive(Debug)]
struct FirstStart {
    /// A frame of the viewer's window was drawn.
    drawn: bool,
    /// The first start is over, or is none of the window's: later ones
    /// (chosen again, after a lost device, a retry) neither wait nor say
    /// anything. Set from the beginning where no start holds the window.
    over: bool,
    /// DLSS was chosen and is not there yet: Preferences shows its line.
    said: bool,
    /// The frames still to draw as before, while the choice waits.
    left: u8,
}

impl FirstStart {
    const fn new(holds: bool) -> Self {
        Self {
            drawn: false,
            over: !holds,
            said: false,
            left: 0,
        }
    }

    fn waits(&mut self, wanted: bool) -> bool {
        // (wanted at the viewer's own start)
        self.over |= wanted && !self.drawn;
        self.drawn = true;
        if !wanted || self.over {
            (self.said, self.left) = (false, 0);
        } else if self.said {
            self.left = self.left.saturating_sub(1);
        } else {
            (self.said, self.left) = (true, FRAMES);
        }
        self.left > 0
    }

    fn begun(&mut self) {
        self.over |= !self.said;
    }

    fn over(&mut self) {
        (self.over, self.said, self.left) = (true, false, 0);
    }
}

fn first() -> MutexGuard<'static, FirstStart> {
    FIRST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asked once for each frame of the viewer's own view, photos and films
/// included, `wanted`: its settings ask for DLSS. True while the choice waits.
pub(crate) fn waits(wanted: bool) -> bool {
    first().waits(wanted)
}

/// The window's choice waits: the second camera's does with it.
pub(crate) fn waiting() -> bool {
    first().left > 0
}

/// NVIDIA's library starts now, whichever view asked. Unless the window's
/// choice is under way, nothing of its own is left to wait for.
#[cfg_attr(
    not(all(feature = "dlss", any(target_os = "linux", all(windows, target_arch = "x86_64")))),
    allow(dead_code, reason = "DLSS only")
)]
pub(crate) fn begun() {
    first().begun();
}

/// The window's DLSS is made, or was refused: the line goes, for good.
pub(crate) fn over() {
    first().over();
}

/// What Preferences shows its line by.
pub(crate) fn starting() -> bool {
    first().said
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A viewer with frames drawn before DLSS is chosen.
    fn running() -> FirstStart {
        let mut first = FirstStart::new(true);
        assert!(!first.waits(false));
        first
    }

    /// DLSS chosen: the frames it waits for, the line on screen.
    fn chosen(first: &mut FirstStart) {
        for _ in 0..FRAMES {
            assert!(first.waits(true));
            assert!(first.said, "Preferences shows its line");
        }
        assert!(!first.waits(true), "DLSS starts");
    }

    #[test]
    fn a_choice_while_the_viewer_runs_waits_for_a_few_frames_once() {
        let mut first = running();
        chosen(&mut first);
        first.begun();
        first.over();
        assert!(!first.said);
        for wanted in [true, false, true, true] {
            assert!(!first.waits(wanted), "only the first start waits");
            assert!(!first.said);
        }
    }

    #[test]
    fn the_line_stays_until_dlss_is_made_or_refused() {
        let mut first = running();
        chosen(&mut first);
        // (from MSAA: the pipelines compile before the library starts)
        for _ in 0..500 {
            assert!(!first.waits(true));
            assert!(first.said, "nothing started yet");
        }
        first.begun();
        // (Ray Reconstruction: its pipelines compile after that start)
        for _ in 0..500 {
            assert!(!first.waits(true));
            assert!(first.said, "the library alone is not DLSS");
        }
        first.over();
        assert!(!first.waits(true));
        assert!(!first.said);
    }

    #[test]
    fn nothing_waits_at_the_viewers_own_start() {
        let mut first = FirstStart::new(true);
        for wanted in [true, true, false, true] {
            assert!(!first.waits(wanted));
            assert!(!first.said);
        }
    }

    #[test]
    fn a_choice_taken_back_says_nothing_and_waits_again() {
        // (while it waits)
        let mut first = running();
        assert!(first.waits(true));
        assert!(!first.waits(false));
        assert!(!first.said);
        chosen(&mut first);
        // (while the pipelines compile, before the library's start and after)
        assert!(!first.waits(false));
        assert!(!first.said);
        chosen(&mut first);
        first.begun();
        assert!(!first.waits(false));
        assert!(!first.said);
        chosen(&mut first);
    }

    #[test]
    fn nothing_waits_once_another_view_started_the_library() {
        // (chosen in VR, where the window's own view does not draw)
        let mut first = running();
        first.begun();
        assert!(!first.waits(true));
        assert!(!first.said);
        // (the second camera's, started while the window's pipelines still
        // compile: the window's own DLSS is to come)
        let mut first = running();
        assert!(first.waits(true));
        first.begun();
        assert!(first.said);
        first.over();
        assert!(!first.waits(true));
        assert!(!first.said);
    }

    #[test]
    fn with_streamline_nothing_waits_and_nothing_is_said() {
        let mut first = FirstStart::new(false);
        for wanted in [false, true, true, false, true] {
            assert!(!first.waits(wanted));
            assert!(!first.said);
        }
    }
}
