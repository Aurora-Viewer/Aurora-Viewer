//! A Fifo present on Wayland that waits a bounded time for the compositor,
//! where the driver's own wait has no bound.
//!
//! On a compositor without `wp_fifo_manager_v1` (sway, other wlroots ones),
//! Mesa paces a Fifo swapchain with frame callbacks: each present first waits
//! for the callback of the one before (`wsi_common_wayland.c`,
//! `legacy_fifo_ready`), with no time limit. A compositor sends no callback to
//! a window it does not draw (on another workspace, the screen off), so the
//! render thread stayed inside `vkQueuePresentKHR`, holding wgpu's device-wide
//! locks, and the stall watchdog reported a GPU that was not stuck (#6975).
//!
//! The windowing side ([`PresentGate`], the viewer's on Wayland) asks for a
//! frame callback of its own right before each window present: it leaves
//! with the same commit as the driver's, so the compositor answers both on
//! the same repaint. The next present first waits for it, at most
//! [`WAIT`], at the point where Mesa would wait: a window that is shown
//! keeps the pacing it had. Unanswered, the image already drawn is kept
//! instead of presented (the driver's wait is never entered), and the next
//! frames wait for the card's earlier work, then are skipped, until the
//! compositor answers: the kept image is then the next frame's target. The
//! wait for the card's work keeps a real hang on the frame, where the stall
//! watchdog sees it.
//!
//! A frame that carries a capture (the picture of the login place at the
//! exit, asked of a window maybe hidden) is not skipped: it is drawn to the
//! kept image and read back, and its present keeps the image again.
//!
//! Only in the window's own Fifo presents: Mesa takes that path for
//! `FIFO_KHR` alone, and offers no `FIFO_RELAXED_KHR` on Wayland. sl-ngx's
//! presenter (DLSS frame generation) asks the same windowing side before
//! each of its own presents, on its thread ([`Gate::share`]). The other
//! ways frame generation presents, and the VR mirror, go without it; the
//! window present after one of them is not waited for.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The longest a window present waits for the compositor to show the last
/// one: three refreshes at 60 Hz, well past any repaint of a window that is
/// shown.
pub const WAIT: Duration = Duration::from_millis(50);

/// The windowing side: the frame callbacks of the window's surface. Called
/// from the render thread, or from sl-ngx's presenter's, one at a time
/// ([`Side`]).
pub trait PresentGate: Send {
    /// Asks the compositor to say when the surface's next commit is shown:
    /// right before the present that commits it.
    fn tag(&mut self);
    /// Whether the commit of the last [`tag`](Self::tag) was shown, waiting
    /// at most `wait` for it. True when nothing can answer (no callback could
    /// be asked): a present is then never held for it.
    fn shown(&mut self, wait: Duration) -> bool;
    /// Forgets the last tag: the swapchain is made again, or a present went
    /// to the window without one.
    fn forget(&mut self);
}

/// The windowing side, for the render thread and sl-ngx's presenter: one of
/// them presents to the window at a time.
pub(crate) type Side = Arc<Mutex<Box<dyn PresentGate>>>;

/// `f` with the windowing side.
pub(crate) fn with<T>(side: &Mutex<Box<dyn PresentGate>>, f: impl FnOnce(&mut dyn PresentGate) -> T) -> T {
    f(side.lock().unwrap_or_else(PoisonError::into_inner).as_mut())
}

/// Whether a present waits for the compositor: on the window's own
/// swapchain, with a windowing side (none where the compositor paces a
/// hidden window itself, through `wp_fifo_manager_v1`), in Fifo.
pub(crate) fn applies(side: bool, mode: wgpu::PresentMode) -> bool {
    side && mode == wgpu::PresentMode::Fifo
}

/// What a window present does with its image.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AtPresent {
    /// Presented, not waited for, nor waiting the next.
    Untagged,
    /// Presented, with a tag the next present waits for.
    Tagged,
    /// Kept: the compositor has not shown the last present.
    Hold,
}

/// A window present: `armed` when the present before was tagged.
pub(crate) fn at_present(applies: bool, armed: bool, shown: impl FnOnce() -> bool) -> AtPresent {
    if !applies {
        AtPresent::Untagged
    } else if !armed || shown() {
        AtPresent::Tagged
    } else {
        AtPresent::Hold
    }
}

/// What a frame does with a kept image, before the acquire.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// The image is this frame's target.
    Reuse,
    /// It is too, for a capture alone, the last present not asked about: the
    /// frame's own present asks, and keeps the image again.
    Read,
    /// The frame is skipped, after the card's earlier work is done.
    Skip,
}

/// A frame with an image kept: drawn to for a capture (`read`), or once the
/// compositor showed the last present; otherwise `work_done` waits for the
/// card's earlier work before the frame is skipped (a hang stays on the
/// frame, for the stall watchdog).
pub(crate) fn held(read: bool, shown: impl FnOnce() -> bool, work_done: impl FnOnce()) -> Held {
    if read {
        Held::Read
    } else if shown() {
        Held::Reuse
    } else {
        work_done();
        Held::Skip
    }
}

/// The window backend's gate: its windowing side, whether the last present
/// was tagged, and the image kept (`I`: the window's; the tests' own).
pub(crate) struct Gate<I = wgpu::SurfaceTexture> {
    side: Option<Side>,
    armed: bool,
    /// The image of a present the compositor had not shown the one before
    /// of: drawn, not presented, a later frame's target. Let go before the
    /// swapchain is made again ([`release`](Self::release)): wgpu refuses a
    /// configuration while one is out (`PreviousOutputExists`).
    kept: Option<I>,
    /// Since when, and the frames skipped meanwhile.
    holding: Option<(Instant, u32)>,
}

impl<I> Default for Gate<I> {
    fn default() -> Self {
        Self {
            side: None,
            armed: false,
            kept: None,
            holding: None,
        }
    }
}

impl<I> Gate<I> {
    /// The windowing side, from the next present on.
    pub(crate) fn install(&mut self, side: Box<dyn PresentGate>) {
        self.release();
        self.side = Some(Arc::new(Mutex::new(side)));
        log::info!(
            "presentation: a Fifo present waits at most {} ms for the compositor to show the one before",
            WAIT.as_millis()
        );
    }

    /// The windowing side, for sl-ngx's presenter; `None` where nothing is
    /// waited for.
    #[cfg_attr(
        not(all(feature = "dlss", target_os = "linux")),
        allow(dead_code, reason = "sl-ngx's presenter only")
    )]
    pub(crate) fn share(&self) -> Option<Side> {
        self.side.clone()
    }

    /// The window's image for a present: `Some` to present, `None` when
    /// kept.
    pub(crate) fn present(&mut self, mode: wgpu::PresentMode, image: I) -> Option<I> {
        let applies = applies(self.side.is_some(), mode);
        let side = &self.side;
        let step = at_present(applies, self.armed, || side.as_ref().is_none_or(|s| with(s, |s| s.shown(WAIT))));
        match step {
            AtPresent::Untagged => {
                self.armed = false;
                Some(image)
            }
            AtPresent::Tagged => {
                // (a frame drawn for a capture, the window shown meanwhile)
                self.shown_again();
                if let Some(side) = &self.side {
                    with(side, |s| s.tag());
                }
                self.armed = true;
                Some(image)
            }
            AtPresent::Hold => {
                self.kept = Some(image);
                // (kept again after a capture: still the same hold)
                if self.holding.is_none() {
                    log::info!(
                        "presentation: the compositor has not shown the window's last frame in {} ms (hidden?): frames wait for it",
                        WAIT.as_millis()
                    );
                    self.holding = Some((Instant::now(), 0));
                }
                None
            }
        }
    }

    /// Whether an image is kept, for the next frame's target.
    pub(crate) fn holds(&self) -> bool {
        self.kept.is_some()
    }

    /// The hold over: the compositor showed the last present.
    fn shown_again(&mut self) {
        if let Some((since, skipped)) = self.holding.take() {
            log::info!(
                "presentation: the compositor shows the window again after {} ms, {skipped} frames skipped",
                since.elapsed().as_millis()
            );
        }
    }

    /// The kept image, for a frame that reads it back (`read`: its
    /// [`present`](Self::present) still waits for the compositor), or once
    /// the compositor showed the last present; `None` after `work_done`
    /// waited for the card's earlier work: the frame is skipped.
    pub(crate) fn take_kept(&mut self, read: bool, work_done: impl FnOnce()) -> Option<I> {
        let side = &self.side;
        match held(read, || side.as_ref().is_some_and(|s| with(s, |s| s.shown(WAIT))), work_done) {
            Held::Reuse => {
                self.shown_again();
                self.kept.take()
            }
            Held::Read => self.kept.take(),
            Held::Skip => {
                if let Some((_, skipped)) = &mut self.holding {
                    *skipped += 1;
                }
                None
            }
        }
    }

    /// A present to the window without the gate (frame generation, the VR
    /// mirror): the next is not waited for. Only a tag of the window's own
    /// is forgotten: sl-ngx's presenter may be waiting for one of its own.
    pub(crate) fn untracked(&mut self) {
        if std::mem::take(&mut self.armed)
            && let Some(side) = &self.side
        {
            with(side, |s| s.forget());
        }
    }

    /// A device lost: the kept image is left to the process with the
    /// surface (renderer.rs `Drop`), the work that drew it never finishing.
    pub(crate) fn leak(&mut self) {
        std::mem::forget(self.kept.take());
    }

    /// Before the window's swapchain is made again or let go: the kept
    /// image let go, and the last tag forgotten (the driver's new swapchain
    /// waits for nothing).
    pub(crate) fn release(&mut self) {
        self.kept = None;
        self.holding = None;
        self.untracked();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use wgpu::PresentMode;

    #[test]
    fn only_fifo_with_a_windowing_side_waits() {
        // (a compositor with `wp_fifo_manager_v1` gives no side)
        for mode in [
            PresentMode::Fifo,
            PresentMode::FifoRelaxed,
            PresentMode::Mailbox,
            PresentMode::Immediate,
        ] {
            assert!(!applies(false, mode), "{mode:?}");
        }
        assert!(applies(true, PresentMode::Fifo));
        for mode in [PresentMode::FifoRelaxed, PresentMode::Mailbox, PresentMode::Immediate] {
            assert!(!applies(true, mode), "{mode:?}");
        }
    }

    #[test]
    fn a_present_outside_the_gate_never_asks_the_compositor() {
        let asked = AtomicBool::new(false);
        let step = at_present(false, true, || {
            asked.store(true, Ordering::Relaxed);
            false
        });
        assert_eq!(step, AtPresent::Untagged);
        assert!(!asked.load(Ordering::Relaxed));
    }

    #[test]
    fn the_first_present_after_a_new_swapchain_goes_without_waiting() {
        let step = at_present(true, false, || panic!("nothing to wait for"));
        assert_eq!(step, AtPresent::Tagged);
    }

    #[test]
    fn a_present_goes_once_the_last_was_shown() {
        assert_eq!(at_present(true, true, || true), AtPresent::Tagged);
    }

    #[test]
    fn a_present_is_kept_while_the_last_is_not_shown() {
        assert_eq!(at_present(true, true, || false), AtPresent::Hold);
    }

    #[test]
    fn a_kept_image_is_drawn_to_once_shown_without_waiting_for_the_card() {
        let step = held(false, || true, || panic!("the card's work is not waited for"));
        assert_eq!(step, Held::Reuse);
    }

    #[test]
    fn a_kept_image_unshown_waits_for_the_card_then_skips() {
        let waited = AtomicBool::new(false);
        let step = held(false, || false, || waited.store(true, Ordering::Relaxed));
        assert_eq!(step, Held::Skip);
        assert!(waited.load(Ordering::Relaxed));
    }

    /// Work that never completes keeps the frame: no skip, no present, for
    /// as long as it runs (the stall watchdog then sees a real hang).
    #[test]
    fn work_that_never_completes_holds_the_frame() {
        /// Ends the work when the test does, failed or not: the scope then
        /// joins the worker.
        struct End<'a>(&'a AtomicBool);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let done = AtomicBool::new(false);
        let polls = AtomicU32::new(0);
        std::thread::scope(|scope| {
            let end = End(&done);
            let worker = scope.spawn(|| {
                held(
                    false,
                    || false,
                    || {
                        while !done.load(Ordering::Acquire) {
                            polls.fetch_add(1, Ordering::Relaxed);
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    },
                )
            });
            // (many polls that found the work unfinished, however long the
            // machine takes for them)
            let deadline = Instant::now() + Duration::from_secs(30);
            while polls.load(Ordering::Relaxed) <= 10 {
                assert!(!worker.is_finished(), "the frame ended while the work ran");
                assert!(Instant::now() < deadline, "the work was not waited for");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(!worker.is_finished(), "the frame ended while the work ran");
            drop(end);
            assert_eq!(worker.join().expect("worker"), Held::Skip);
        });
    }

    /// A windowing side that records its calls.
    #[derive(Clone, Default)]
    struct Fake {
        shown: Arc<AtomicBool>,
        tags: Arc<AtomicU32>,
        forgets: Arc<AtomicU32>,
    }

    impl PresentGate for Fake {
        fn tag(&mut self) {
            self.tags.fetch_add(1, Ordering::Relaxed);
            self.shown.store(false, Ordering::Relaxed);
        }
        fn shown(&mut self, _: Duration) -> bool {
            self.shown.load(Ordering::Relaxed)
        }
        fn forget(&mut self) {
            self.forgets.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn untracked_present_and_release_disarm_and_forget() {
        let fake = Fake::default();
        let mut gate = Gate::<u32>::default();
        gate.install(Box::new(fake.clone()));
        gate.armed = true;
        gate.untracked();
        assert!(!gate.armed);
        gate.armed = true;
        gate.release();
        assert!(!gate.armed && !gate.holds());
        // (one each above: the install's release came before the side)
        assert_eq!(fake.forgets.load(Ordering::Relaxed), 2);
        assert_eq!(fake.tags.load(Ordering::Relaxed), 0);
    }

    /// Frame generation presenting: the render thread's frames leave the
    /// presenter's tag to it.
    #[test]
    fn a_tag_of_the_presenter_is_not_forgotten_by_the_window() {
        let fake = Fake::default();
        let mut gate = Gate::<u32>::default();
        assert!(gate.share().is_none());
        gate.install(Box::new(fake.clone()));
        let side = gate.share().expect("a side");
        with(&side, |s| s.tag());
        gate.untracked();
        gate.release();
        assert_eq!(fake.forgets.load(Ordering::Relaxed), 0);
        assert!(!with(&side, |s| s.shown(Duration::ZERO)));
    }

    /// The viewer closing on a hidden window: the frame that takes the
    /// login place's picture is drawn, and still nothing is presented.
    #[test]
    fn a_capture_is_drawn_to_the_kept_image_which_stays_kept() {
        let fake = Fake::default();
        let mut gate = Gate::<u32>::default();
        gate.install(Box::new(fake.clone()));
        assert_eq!(gate.present(PresentMode::Fifo, 1), Some(1));
        assert_eq!(gate.present(PresentMode::Fifo, 2), None);
        // (hidden: a plain frame is skipped)
        assert_eq!(gate.take_kept(false, || ()), None);
        for _ in 0..2 {
            let image = gate.take_kept(true, || panic!("a frame that is drawn waits for nothing"));
            assert_eq!(image, Some(2));
            assert_eq!(gate.present(PresentMode::Fifo, 2), None);
            assert!(gate.holds());
        }
        // (one present, one tag; the hold counted on through the captures)
        assert_eq!(fake.tags.load(Ordering::Relaxed), 1);
        assert_eq!(gate.holding.map(|(_, skipped)| skipped), Some(1));
        // shown again: the kept image is the next frame's target
        fake.shown.store(true, Ordering::Relaxed);
        assert_eq!(gate.take_kept(false, || panic!("shown")), Some(2));
        assert_eq!(gate.present(PresentMode::Fifo, 2), Some(2));
        assert!(!gate.holds() && gate.holding.is_none());
        assert_eq!(fake.tags.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_capture_as_the_window_shows_again_is_presented() {
        let fake = Fake::default();
        let mut gate = Gate::<u32>::default();
        gate.install(Box::new(fake.clone()));
        assert_eq!(gate.present(PresentMode::Fifo, 1), Some(1));
        assert_eq!(gate.present(PresentMode::Fifo, 2), None);
        assert_eq!(gate.take_kept(true, || ()), Some(2));
        fake.shown.store(true, Ordering::Relaxed);
        assert_eq!(gate.present(PresentMode::Fifo, 2), Some(2));
        assert!(!gate.holds() && gate.holding.is_none());
    }

    #[test]
    fn a_closed_side_never_hands_back_the_kept_image() {
        // (the viewer closing: its side answers nothing, the frames skip)
        let mut gate = Gate::<u32>::default();
        let mut waited = false;
        assert!(gate.take_kept(false, || waited = true).is_none());
        assert!(waited);
    }
}
