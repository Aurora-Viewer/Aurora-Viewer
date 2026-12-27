//! Threads that have nothing to do until they are called, as those of a viewer.

use super::*;

pub struct Crew {
    /// Calls that nobody has answered.
    calls: AtomicUsize,
    idle: AtomicUsize,
    is_over: AtomicBool,
}

impl Crowd for Crew {
    fn idle(&self) -> usize {
        self.idle.load(Relaxed)
    }
    fn invite(&self, count: usize) {
        self.calls.fetch_add(count, Relaxed);
    }
}

impl Crew {
    /// Runs `body` with so many threads around it: each one that is called does `work`, then waits again.
    pub fn around<T>(count: usize, work: impl Fn(&Crew) + Sync, body: impl FnOnce(&Crew) -> T) -> T {
        /// They leave even if `body` panics.
        struct Over<'a>(&'a AtomicBool);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                self.0.store(true, Release)
            }
        }
        let crew = Crew {
            calls: AtomicUsize::new(0),
            idle: AtomicUsize::new(count),
            is_over: AtomicBool::new(false),
        };
        std::thread::scope(|scope| {
            let _over = Over(&crew.is_over);
            for _ in 0..count {
                scope.spawn(|| {
                    while !crew.is_over.load(Acquire) {
                        if crew.calls.try_update(Relaxed, Relaxed, |calls| calls.checked_sub(1)).is_ok() {
                            crew.idle.fetch_sub(1, Relaxed);
                            work(&crew);
                            crew.idle.fetch_add(1, Relaxed);
                        } else {
                            std::thread::yield_now();
                        }
                    }
                });
            }
            body(&crew)
        })
    }
}

#[test]
fn they_come_when_they_are_called() {
    let came = AtomicUsize::new(0);
    let work = |_: &Crew| _ = came.fetch_add(1, Relaxed);
    Crew::around(3, work, |crew| {
        for calls in 1..100 {
            crew.invite(2);
            while came.load(Relaxed) < 2 * calls || crew.idle() < 3 {
                std::thread::yield_now();
            }
        }
    });
    assert_eq!(came.into_inner(), 2 * 99);
}
