//! No picture is shown while a buffer in use gets memory or loses some.
//!
//! With NVIDIA's driver such an order (`vkQueueBindSparse`, sent by
//! geometry_memory.rs) that meets a display (`vkQueuePresentKHR`) holds both
//! until the frames on their way are drawn. On a GTX 660, 46 orders of 76 sent
//! within a millisecond of a display held it: 160 ms with frames of 54, 270
//! with frames of 90. In a crowd the window stood still for up to 380 ms, as
//! those orders came at the worst moment: wgpu says that the GPU is through
//! with a frame while the next one is submitted, just before its display.
//!
//! The end of an order is enough: with the call alone kept apart, 120 of 195
//! still held a display. Kept apart until their end, a millisecond later, none
//! of 225 did. Memory asked for or freed, and the pages of the textures, hold
//! nothing whenever they come (238 calls beside a display, on a full card).
//!
//! A display never waits for long: a driver may keep an order for seconds.

use parking_lot::{RwLock, RwLockReadGuard};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The longest that a display waits for an order, once for each. The end of an
/// order waits for what the GPU is at: 105 ms were measured in a crowd, with
/// frames of 99. Their meeting would have cost three of those frames.
const SHOW_WAITS: Duration = Duration::from_millis(250);
/// The longest that an order waits for the displays, which may wait for the
/// screen.
#[cfg(any(test, not(target_vendor = "apple")))]
const ORDER_WAITS: Duration = Duration::from_millis(250);

struct Apart {
    /// Read by the displays (there may be several windows), written by an
    /// order.
    lock: RwLock<()>,
    /// The last display did not wait for the end of the order.
    gave_up: AtomicBool,
}

static APART: Apart = Apart::new();

impl Apart {
    const fn new() -> Self {
        Self {
            lock: RwLock::new(()),
            gave_up: AtomicBool::new(false),
        }
    }

    fn showing(&self) -> Option<RwLockReadGuard<'_, ()>> {
        let wait = if self.gave_up.load(Ordering::Relaxed) {
            Duration::ZERO
        } else {
            SHOW_WAITS
        };
        let apart = self.lock.try_read_for(wait);
        self.gave_up.store(apart.is_none(), Ordering::Relaxed);
        apart
    }

    #[cfg(any(test, not(target_vendor = "apple")))]
    fn ordering(&self) -> Option<parking_lot::RwLockWriteGuard<'_, ()>> {
        self.lock.try_write_for(ORDER_WAITS)
    }
}

/// Held around a display.
pub(crate) fn showing() -> Option<RwLockReadGuard<'static, ()>> {
    APART.showing()
}

/// Held around an order about the memory of a buffer, until its end.
#[cfg(not(target_vendor = "apple"))]
pub(crate) fn ordering() -> Option<parking_lot::RwLockWriteGuard<'static, ()>> {
    APART.ordering()
}

/// Shows this picture in its window.
pub(crate) fn show(queue: &wgpu::Queue, picture: wgpu::SurfaceTexture) {
    let _apart = showing();
    queue.present(picture);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn a_display_and_an_order_never_meet() {
        let apart = Apart::new();
        let (shows, orders, met) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let begin = std::sync::Barrier::new(3);
        std::thread::scope(|s| {
            // (two windows)
            for _ in 0..2 {
                s.spawn(|| {
                    begin.wait();
                    for _ in 0..300 {
                        if let Some(_apart) = apart.showing() {
                            shows.fetch_add(1, Ordering::SeqCst);
                            met.fetch_add(orders.load(Ordering::SeqCst), Ordering::SeqCst);
                            std::thread::yield_now();
                            met.fetch_add(orders.load(Ordering::SeqCst), Ordering::SeqCst);
                            shows.fetch_sub(1, Ordering::SeqCst);
                        }
                        std::thread::yield_now();
                    }
                });
            }
            begin.wait();
            for _ in 0..300 {
                if let Some(_apart) = apart.ordering() {
                    orders.fetch_add(1, Ordering::SeqCst);
                    met.fetch_add(shows.load(Ordering::SeqCst), Ordering::SeqCst);
                    std::thread::yield_now();
                    orders.fetch_sub(1, Ordering::SeqCst);
                }
            }
        });
        assert_eq!(met.into_inner(), 0);
    }

    #[test]
    fn an_order_that_lasts_holds_one_display_only() {
        let apart = Apart::new();
        let order = apart.ordering().expect("nothing is shown");
        assert!(apart.showing().is_none());
        assert!(apart.gave_up.load(Ordering::Relaxed), "the next one does not wait");
        assert!(apart.showing().is_none());
        drop(order);
        assert!(apart.showing().is_some());
        assert!(!apart.gave_up.load(Ordering::Relaxed), "the next order is waited for again");
    }

    #[test]
    fn a_window_that_shows_for_long_does_not_stop_an_order() {
        let apart = Apart::new();
        let (one, other) = (apart.showing(), apart.showing());
        assert!(one.is_some() && other.is_some(), "two windows show together");
        assert!(apart.ordering().is_none(), "it goes on without waiting more");
        drop((one, other));
        assert!(apart.ordering().is_some());
    }

    /// A window that shows its pictures by itself would meet the orders.
    #[test]
    fn every_window_shows_its_pictures_here() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut left, mut shown) = (vec![src], 0);
        while let Some(path) = left.pop() {
            if path.is_dir() {
                left.extend(
                    std::fs::read_dir(&path)
                        .expect("a folder")
                        .map(|entry| entry.expect("an entry").path()),
                );
            } else if path.extension().is_some_and(|kind| kind == "rs") && !path.ends_with("present_apart.rs") {
                let source = std::fs::read_to_string(&path).expect("a source");
                assert!(!source.contains("queue.present("), "{}: use present_apart::show", path.display());
                let (raw, apart) = (
                    source.matches(".queue_present(").count(),
                    source.matches("present_apart::showing()").count(),
                );
                assert_eq!(raw, apart, "{}: a display without present_apart::showing", path.display());
                shown += source.matches("present_apart::show(").count() + apart;
            }
        }
        assert!(shown >= 8, "{shown}");
    }
}
