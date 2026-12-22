//! The process's memory allocator: mimalloc, or the system's with
//! `AURORA_ALLOCATOR=system`.
//!
//! The system allocator (on Windows the process heap) serves every thread
//! from one heap behind one lock. When the background jobs decode and build
//! in a burst (the camera turning in a dense place: hundreds of jobs, up to
//! 13 cores busy), the main thread queued behind them at almost every
//! allocation and free of its frame. In an ETW trace of such a stall at KB
//! (frames of 26 to 110 ms), the main thread spent 530 ms of 700 off the
//! processor, in thousands of waits of about 0.3 ms on the heap's lock:
//! growing a `Vec` alone was 196 ms of it, the rest the frees of the draw
//! lists and of the sync, egui's sorts, the lights and the poses. The render
//! thread's `frame writes` slowed down at the same moments. mimalloc gives
//! each thread its own heap: a thread frees into another's without taking a
//! lock, and a burst of jobs no longer holds the frame. Version 2 of
//! mimalloc (Cargo.toml): with version 3 the render thread lost 20 to 43 ms
//! now and then during the same bursts.
//!
//! The choice is read once, at the first allocation (before `main`, on the
//! only thread there is), without allocating; it never changes afterwards,
//! so every block goes back to the allocator that gave it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};

use mimalloc::MiMalloc;

pub mod refused;

const UNSET: u8 = 0;
const MIMALLOC: u8 = 1;
const SYSTEM: u8 = 2;

static CHOICE: AtomicU8 = AtomicU8::new(UNSET);

/// mimalloc, or the system's allocator when asked for.
pub struct Allocator;

#[global_allocator]
static GLOBAL: Allocator = Allocator;

/// The allocator in use, for the log.
pub fn name() -> &'static str {
    if use_system() { "system" } else { "mimalloc" }
}

/// Gives back to the system the memory mimalloc holds free (gaming mode,
/// app/gaming_mode.rs): `mi_collect(true)` returns the calling thread's
/// free pages and those of the heaps of threads that ended; the other
/// threads' heaps return theirs as they free. Nothing with the system's
/// allocator, which keeps no such pages.
pub fn collect() {
    if use_system() {
        return;
    }
    // mimalloc's C library, compiled in by libmimalloc-sys (Cargo.toml);
    // the crate exposes it only behind a feature that adds nothing else
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: mimalloc is the process's allocator (`use_system` is false
    // and never changes); mi_collect takes no pointer and may be called
    // from any thread at any time.
    unsafe { mi_collect(true) }
}

/// What mimalloc has committed, in bytes, for the crash report: the viewer's
/// own part of the memory the process has committed, whether it is in use or
/// kept free for the next allocation. The rest comes from outside this
/// allocator: the graphics driver, the libraries, the threads' stacks,
/// mapped files; how much each has is not measured. How much of the
/// allocator's part is in use is not known: mimalloc counts that only in a
/// build that slows every allocation down.
///
/// Windows only, and None with the system's allocator. On Linux and macOS
/// mimalloc gives memory back without having to commit it again: it takes
/// off what it gives back and never adds what it takes again, so its count
/// falls to nothing while the viewer holds gigabytes.
pub fn committed() -> Option<u64> {
    if !cfg!(windows) || use_system() {
        return None;
    }
    u64::try_from(stats().1.current).ok().filter(|bytes| *bytes > 0)
}

/// A number that mimalloc follows (`mi_stat_count_t`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    total: i64,
    peak: i64,
    current: i64,
}

impl Count {
    /// # Safety
    /// `at` is an aligned count that lives as long as the process and only
    /// changes with atomic operations.
    unsafe fn read(at: *const Count) -> Count {
        // SAFETY: as above; nothing is written through these pointers.
        let load = |n: *const i64| unsafe { AtomicI64::from_ptr(n.cast_mut()) }.load(Ordering::Relaxed);
        // SAFETY: the fields of a valid count.
        unsafe {
            Count {
                total: load(&raw const (*at).total),
                peak: load(&raw const (*at).peak),
                current: load(&raw const (*at).current),
            }
        }
    }
}

/// `mi_stats_t`, version 4 (mimalloc-stats.h): only its start is read.
#[allow(dead_code)]
#[repr(C)]
struct Stats {
    size: usize,
    version: usize,
    pages: Count,
    reserved: Count,
    committed: Count,
    rest: [i64; 510],
}

/// mimalloc's counts of the memory it reserved and committed, for the whole
/// process. Read where mimalloc keeps them, as its own `mi_process_info`
/// does: `mi_stats_get` copies them all while other threads change them.
/// Its layout is that of the library compiled in (`Cargo.lock`), checked by
/// `mimalloc_gives_its_counts`: mimalloc zeroes the whole block when it
/// starts, its size and version too, so they can't be checked here.
fn stats() -> (Count, Count) {
    // as `collect`: compiled in, not exposed by the crate
    // (`mut`: mimalloc changes it all the time)
    unsafe extern "C" {
        static mut _mi_stats_main: Stats;
    }
    let main = &raw const _mi_stats_main;
    // SAFETY: two aligned counts inside a static of the library, which only
    // ever changes them with atomic operations, as `Count::read` reads them;
    // no reference to it is made.
    unsafe { (Count::read(&raw const (*main).reserved), Count::read(&raw const (*main).committed)) }
}

#[inline]
fn use_system() -> bool {
    match CHOICE.load(Ordering::Relaxed) {
        MIMALLOC => false,
        SYSTEM => true,
        _ => {
            // two threads racing here read the same environment
            let system = system_wanted();
            CHOICE.store(if system { SYSTEM } else { MIMALLOC }, Ordering::Relaxed);
            system
        }
    }
}

/// `AURORA_ALLOCATOR=system`, read without allocating.
#[cfg(windows)]
fn system_wanted() -> bool {
    use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;
    const fn wide<const N: usize>(s: &str) -> [u16; N] {
        let (bytes, mut out, mut i) = (s.as_bytes(), [0u16; N], 0);
        while i < bytes.len() {
            out[i] = bytes[i] as u16;
            i += 1;
        }
        out
    }
    const NAME: [u16; 17] = wide("AURORA_ALLOCATOR");
    const SYSTEM_VALUE: [u16; 6] = wide("system");
    let mut value = [0u16; 8];
    // SAFETY: NAME ends with a NUL, and the buffer's length in characters
    // is the one passed; the call writes at most that many.
    let len = unsafe { GetEnvironmentVariableW(NAME.as_ptr(), value.as_mut_ptr(), value.len() as u32) };
    len as usize == SYSTEM_VALUE.len() && value[..SYSTEM_VALUE.len()] == SYSTEM_VALUE
}

/// `AURORA_ALLOCATOR=system`, read without allocating.
#[cfg(unix)]
fn system_wanted() -> bool {
    // SAFETY: the name is a NUL-terminated literal; getenv returns null or
    // a NUL-terminated string that stays valid while nobody sets the
    // environment, which no thread does before the first allocation.
    let value = unsafe { libc::getenv(c"AURORA_ALLOCATOR".as_ptr()) };
    // SAFETY: not null, and NUL-terminated (above)
    !value.is_null() && unsafe { std::ffi::CStr::from_ptr(value) } == c"system"
}

#[cfg(not(any(windows, unix)))]
fn system_wanted() -> bool {
    false
}

// SAFETY: every call goes to one of two allocators that implement
// `GlobalAlloc` correctly, always the same one for the whole process
// (`CHOICE` is set once, before any block exists), so a block is freed or
// resized by the allocator that gave it.
unsafe impl GlobalAlloc for Allocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        given(
            layout.size(),
            #[inline(always)]
            move || {
                // SAFETY: the caller's contract, passed on unchanged
                unsafe {
                    if use_system() {
                        System.alloc(layout)
                    } else {
                        MiMalloc.alloc(layout)
                    }
                }
            },
        )
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        given(
            layout.size(),
            #[inline(always)]
            move || {
                // SAFETY: the caller's contract, passed on unchanged
                unsafe {
                    if use_system() {
                        System.alloc_zeroed(layout)
                    } else {
                        MiMalloc.alloc_zeroed(layout)
                    }
                }
            },
        )
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on unchanged; `ptr` comes
        // from the same allocator (see the impl)
        unsafe {
            if use_system() {
                System.dealloc(ptr, layout)
            } else {
                MiMalloc.dealloc(ptr, layout)
            }
        }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        given(
            new_size,
            #[inline(always)]
            move || {
                // SAFETY: the caller's contract, passed on unchanged; `ptr` comes
                // from the same allocator (see the impl), and a refused request
                // leaves it as it was, so it can be asked again
                unsafe {
                    if use_system() {
                        System.realloc(ptr, layout, new_size)
                    } else {
                        MiMalloc.realloc(ptr, layout, new_size)
                    }
                }
            },
        )
    }
}

/// `ask`'s block; one the system refuses is asked for again for a while
/// (refused.rs), and noted for the crash report (crash/native.rs) when it
/// stays refused: out of memory used to end the viewer with no stack at all.
/// `ask` is copied to the slow path, not borrowed: a borrow would keep its
/// size and pointer in memory on every allocation (0.6 ns of 6).
#[inline(always)]
fn given(size: usize, ask: impl Fn() -> *mut u8 + Copy) -> *mut u8 {
    #[cfg(test)]
    let ask = || {
        if refused::refused_by_a_test() {
            std::ptr::null_mut()
        } else {
            ask()
        }
    };
    let block = ask();
    if block.is_null() { ask_again(size, ask) } else { block }
}

#[cold]
#[inline(never)]
fn ask_again(size: usize, mut ask: impl FnMut() -> *mut u8) -> *mut u8 {
    refused::recover(size, &mut ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_made_once_and_kept() {
        // the test binary allocated long before this line
        let first = name();
        let v: Vec<u64> = (0..10_000).collect();
        assert_eq!(v.iter().sum::<u64>(), 49_995_000);
        assert_eq!(name(), first);
        assert_ne!(CHOICE.load(Ordering::Relaxed), UNSET);
    }

    /// The counts read are those of the library compiled in, on every
    /// system: another layout would read other numbers.
    #[test]
    fn mimalloc_gives_its_counts() {
        const BLOCK: usize = 200 << 20;
        let layout = Layout::from_size_align(BLOCK, 16).unwrap();
        // SAFETY: freed below with the same layout.
        let block = unsafe { MiMalloc.alloc_zeroed(layout) };
        assert!(!block.is_null());
        let (reserved, before) = stats();
        // (each count on its own: the other tests' threads change them
        // meanwhile, one after the other)
        assert!(reserved.current >= BLOCK as i64 && reserved.current < 1 << 40, "{reserved:?}");
        assert!(reserved.peak >= BLOCK as i64 && reserved.total >= BLOCK as i64, "{reserved:?}");
        assert!(before.peak >= BLOCK as i64 && before.peak < 1 << 40, "{before:?}");
        if cfg!(windows) && !use_system() {
            assert!(committed().is_some_and(|bytes| bytes >= BLOCK as u64));
        } else {
            assert_eq!(committed(), None);
        }
        // the same number as mimalloc's own reading (on Windows that one
        // gives the system's count instead), which only grows meanwhile
        if !cfg!(windows) {
            unsafe extern "C" {
                fn mi_process_info(
                    elapsed: *mut usize,
                    user: *mut usize,
                    system: *mut usize,
                    rss: *mut usize,
                    peak_rss: *mut usize,
                    commit: *mut usize,
                    peak_commit: *mut usize,
                    faults: *mut usize,
                );
            }
            let mut peak = 0;
            let none = std::ptr::null_mut();
            // SAFETY: every pointer is null, which it skips, or writable.
            unsafe { mi_process_info(none, none, none, none, none, none, &mut peak, none) };
            let after = stats().1;
            assert!((before.peak..=after.peak).contains(&(peak as i64)), "{before:?} {peak} {after:?}");
        }
        // SAFETY: allocated above, with this layout.
        unsafe { MiMalloc.dealloc(block, layout) };
    }
}
