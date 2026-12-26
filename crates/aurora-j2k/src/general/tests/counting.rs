//! What a call costs the thread that makes it: bytes held, and cycles of the processor. The clock would tell what the rest of the machine
//! is doing as well.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Counts the bytes that each thread holds, and the most that it held.
struct Counting;

thread_local!(static HELD: Cell<(isize, isize)> = const { Cell::new((0, 0)) });

fn count(change: isize) {
    // (a thread that ends has no count any more)
    let _ = HELD.try_with(|held| {
        let (now, most) = held.get();
        held.set((now + change, most.max(now + change)));
    });
}

// SAFETY: everything goes to the allocator of the system, as the caller gives it.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        // SAFETY: as the caller vouches.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        // SAFETY: as the caller vouches.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        // SAFETY: as the caller vouches.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// What a call cost.
#[derive(Clone, Copy, Debug)]
pub struct Cost {
    /// The most bytes that it held at a time, and those that are still there after it.
    pub bytes: isize,
    pub kept: isize,
    pub cycles: u64,
}

pub fn cost<T>(call: impl FnOnce() -> T) -> (T, Cost) {
    let before = HELD.get().0;
    HELD.set((before, before));
    let start = cycles();
    let result = call();
    let cycles = cycles() - start;
    let (now, most) = HELD.get();
    let cost = Cost {
        bytes: most - before,
        kept: now - before,
        cycles,
    };
    (result, cost)
}

/// Cycles that this thread has run for.
#[cfg(windows)]
fn cycles() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: the handle of the calling thread is always good, and the count goes to a variable of ours.
    assert!(unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) } != 0);
    cycles
}

/// Only Windows tells them without another crate. Elsewhere there are none, and only the memory is held to its bounds: so two counts
/// are compared with `<=`.
#[cfg(not(windows))]
fn cycles() -> u64 {
    0
}
