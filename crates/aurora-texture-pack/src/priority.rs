//! The priority of a thread that others wait for, as long as they do.
//!
//! On Windows a thread has a processor only when no thread above it wants one.
//! The viewer's background threads are below normal: while something else keeps
//! every processor busy (a compiler, or the start of the viewer itself), they get
//! one for a moment every four seconds or so. The threads of the viewer's frame
//! are one step above normal; the pack's own goes back to normal by itself
//! (`writer`).
//!
//! Elsewhere the processors are shared by weight, and a thread may not raise
//! itself: nothing is done.

use std::marker::PhantomData;
use std::thread::JoinHandle;

/// That of most threads, whatever the program.
pub const NORMAL: i32 = 0;
/// That of the threads of the viewer's frame.
pub const QUICK: i32 = 1;

/// Makes the thread that has it quick, as long as it has it: others wait for
/// what it does.
///
/// Not for what a worker does often. Going up begins its turn on the processor
/// again, and Windows does not end it when the thread goes down: twelve threads
/// below normal that did so every 10 ms took 6 to 11 processors from 24 normal
/// ones, 0.3 without it (i9-12900K, December 2026).
pub struct Quick {
    /// What the thread goes back to; None: it was as quick.
    before: Option<i32>,
    _here: PhantomData<*const ()>,
}

impl Quick {
    pub fn this() -> Quick {
        let before = system::priority(system::this());
        let raised = before < QUICK && system::set_priority(system::this(), QUICK);
        Quick {
            before: raised.then_some(before),
            _here: PhantomData,
        }
    }
}

impl Drop for Quick {
    fn drop(&mut self) {
        if let Some(before) = self.before {
            system::set_priority(system::this(), before);
        }
    }
}

/// Makes another thread quick, until it goes to another priority by itself.
pub fn hasten<T>(thread: &JoinHandle<T>) {
    let thread = system::of(thread);
    if system::priority(thread) < QUICK {
        system::set_priority(thread, QUICK);
    }
}

/// The priority that a thread was given, for one that goes from one to another.
#[derive(Default)]
pub struct Given(i32);

impl Given {
    /// That of the thread that calls.
    pub fn now() -> Given {
        Given(system::priority(system::this()))
    }

    /// The thread that calls goes to this one, never under the one it was given.
    pub fn at_least(&self, priority: i32) {
        system::set_priority(system::this(), self.0.max(priority));
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, RawHandle};
    use std::thread::JoinHandle;

    pub type Thread<'a> = BorrowedHandle<'a>;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> RawHandle;
        fn GetThreadPriority(thread: RawHandle) -> i32;
        fn SetThreadPriority(thread: RawHandle, priority: i32) -> i32;
    }

    pub fn this<'a>() -> Thread<'a> {
        // SAFETY: what this gives is a number that stands for whichever thread
        // uses it: there is nothing to close.
        unsafe { BorrowedHandle::borrow_raw(GetCurrentThread()) }
    }

    pub fn of<T>(thread: &JoinHandle<T>) -> Thread<'_> {
        thread.as_handle()
    }

    /// (An error is a number above every priority.)
    pub fn priority(thread: Thread) -> i32 {
        // SAFETY: the handle of a thread, open as long as it is borrowed.
        unsafe { GetThreadPriority(thread.as_raw_handle()) }
    }

    pub fn set_priority(thread: Thread, priority: i32) -> bool {
        // SAFETY: as above.
        unsafe { SetThreadPriority(thread.as_raw_handle(), priority) != 0 }
    }
}

#[cfg(not(windows))]
mod system {
    use std::marker::PhantomData;
    use std::thread::JoinHandle;

    pub type Thread<'a> = PhantomData<&'a ()>;

    pub fn this<'a>() -> Thread<'a> {
        PhantomData
    }

    pub fn of<T>(_: &JoinHandle<T>) -> Thread<'_> {
        PhantomData
    }

    pub fn priority(_: Thread) -> i32 {
        super::NORMAL
    }

    pub fn set_priority(_: Thread, _: i32) -> bool {
        false
    }
}

#[cfg(all(test, windows))]
pub mod tests {
    use super::*;

    /// The priority of the thread that calls.
    pub fn mine() -> i32 {
        system::priority(system::this())
    }

    pub fn priority_of(thread: &JoinHandle<()>) -> i32 {
        system::priority(system::of(thread))
    }

    /// Gives it another one. (The thread of a test is its own.)
    pub fn become_(priority: i32) {
        assert!(system::set_priority(system::this(), priority));
    }

    #[test]
    fn a_thread_is_raised_and_goes_back() {
        // what the viewer gives: its background threads, others, its frame's
        for (own, normal, quick) in [(-1, 0, 1), (0, 0, 1), (2, 2, 2)] {
            become_(own);
            let raised = Quick::this();
            assert_eq!(mine(), quick);
            // one within another changes nothing
            drop(Quick::this());
            assert_eq!(mine(), quick);
            drop(raised);
            assert_eq!(mine(), own);
            let given = Given::now();
            for (priority, wanted) in [(QUICK, quick), (NORMAL, normal)] {
                given.at_least(priority);
                assert_eq!(mine(), wanted);
            }
        }
    }

    #[test]
    fn a_thread_is_raised_by_another() {
        let (ask, asked) = std::sync::mpsc::channel();
        let (say, said) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            become_(-1);
            for () in asked {
                say.send(mine()).unwrap();
            }
        });
        let priority = || {
            ask.send(()).unwrap();
            said.recv().unwrap()
        };
        assert_eq!(priority(), -1);
        hasten(&thread);
        assert_eq!(priority(), 1);
        drop(ask);
        thread.join().unwrap();
    }
}
