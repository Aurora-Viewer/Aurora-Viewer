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
//! On Windows the blocks over 16 MB come from the system all the same
//! ([`apart`]).
//!
//! The choice is read once, at the first allocation (before `main`, on the
//! only thread there is), without allocating; it never changes afterwards,
//! so every block goes back to the allocator that gave it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU64, Ordering};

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

/// mimalloc, and the system for the blocks set [`apart`] (Windows).
static MIMALLOC_OR_APART: Apart<{ cfg!(windows) }> = Apart::new();

/// The largest block mimalloc 2 cuts out of a segment it shares between
/// blocks (types.h `MI_LARGE_OBJ_SIZE_MAX`, half a segment of 32 MB). It
/// rounds the sizes around it up to a whole megabyte (os.c
/// `_mi_os_good_alloc_size`): this one stays as it is, one byte more doesn't.
/// A level of a 2048 x 2048 texture has just this size.
const LARGEST_SHARED: usize = 16 << 20;
/// mimalloc counts a smaller block as this much when it aligns it
/// (types.h `MI_MAX_ALIGN_SIZE`).
const SMALLEST_ALIGNED: usize = 16;

/// Whether mimalloc would give this block a segment of its own. Windows can
/// refuse the memory of such a segment and still give its first 64 KB: up to
/// 2.4.3, mimalloc then goes on as if it had the whole (arena.c
/// `mi_arena_try_alloc_at` and segment.c `mi_segment_os_alloc` only note it,
/// `mi_segment_commit_mask` has nothing to note it in for these segments)
/// and writes to the missing part itself, an access violation inside `malloc`
/// (page.c `mi_page_free_list_extend`, or the `memset` of `mi_segment_alloc`
/// past 42 MB; #3363, #3873, #5144, #5860, #6469). Nothing after the call can
/// catch it, so these blocks are asked of the system, whose refusal is a
/// null. Not needed any more with mimalloc 2.4.4 (its issue 1345). Only on
/// Windows: Linux and macOS promise more memory than they have by default,
/// and don't refuse it there.
///
/// Told from the layout alone: a block is freed where it came from. Rounded
/// towards the system by up to 15 bytes, as mimalloc adds nothing to align a
/// block to 16 or less.
#[inline(always)]
const fn apart(size: usize, align: usize) -> bool {
    let size = if size < SMALLEST_ALIGNED { SMALLEST_ALIGNED } else { size };
    // (no overflow: neither is over `isize::MAX`)
    size + (align - 1) > LARGEST_SHARED
}

/// mimalloc, with the blocks set [`apart`] taken from the system when `ON`
/// (off, it is mimalloc alone: the tests run it on every system).
struct Apart<const ON: bool> {
    /// The bytes asked for in the system's blocks held now: mimalloc doesn't
    /// count them. Without what the system adds to align a block to more than
    /// 16 bytes, which no block of this size in the viewer is.
    bytes: AtomicU64,
}

impl<const ON: bool> Apart<ON> {
    const fn new() -> Self {
        Self { bytes: AtomicU64::new(0) }
    }

    /// Counts a block the system gave, if it did.
    fn counted(&self, block: *mut u8, size: usize) -> *mut u8 {
        if !block.is_null() {
            self.bytes.fetch_add(size as u64, Ordering::Relaxed);
        }
        block
    }

    /// A block that changes size across the limit moves to the other
    /// allocator. Refused, the old one stays as it was.
    ///
    /// # Safety
    /// As [`GlobalAlloc::realloc`].
    #[cold]
    unsafe fn moved(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract: `new_size` is a valid size for this
        // alignment and not zero. The new block is another one, and both
        // hold the bytes copied.
        unsafe {
            let new = self.alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
            if !new.is_null() {
                std::ptr::copy_nonoverlapping(block, new, layout.size().min(new_size));
                self.dealloc(block, layout);
            }
            new
        }
    }
}

// SAFETY: `apart` depends on the size and the alignment only, which are the
// same when a block is freed or resized as when it was given (`realloc` moves
// it when the new size falls on the other side), so it always goes back to
// the allocator that gave it; both implement `GlobalAlloc` correctly.
unsafe impl<const ON: bool> GlobalAlloc for Apart<ON> {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on unchanged
        unsafe {
            if ON && apart(layout.size(), layout.align()) {
                self.counted(System.alloc(layout), layout.size())
            } else {
                MiMalloc.alloc(layout)
            }
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on unchanged
        unsafe {
            if ON && apart(layout.size(), layout.align()) {
                self.counted(System.alloc_zeroed(layout), layout.size())
            } else {
                MiMalloc.alloc_zeroed(layout)
            }
        }
    }

    #[inline]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on unchanged
        unsafe {
            if ON && apart(layout.size(), layout.align()) {
                System.dealloc(block, layout);
                self.bytes.fetch_sub(layout.size() as u64, Ordering::Relaxed);
            } else {
                MiMalloc.dealloc(block, layout);
            }
        }
    }

    #[inline]
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract, passed on unchanged
        unsafe {
            if !ON {
                return MiMalloc.realloc(block, layout, new_size);
            }
            match (apart(layout.size(), layout.align()), apart(new_size, layout.align())) {
                (false, false) => MiMalloc.realloc(block, layout, new_size),
                (true, true) => {
                    let block = self.counted(System.realloc(block, layout, new_size), new_size);
                    if !block.is_null() {
                        self.bytes.fetch_sub(layout.size() as u64, Ordering::Relaxed);
                    }
                    block
                }
                _ => self.moved(block, layout, new_size),
            }
        }
    }
}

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

/// What mimalloc has committed and what the blocks set [`apart`] hold, in
/// bytes, for the crash report: the viewer's own part of the memory the
/// process has committed, whether it is in use or kept free for the next
/// allocation. The rest comes from outside this allocator: the graphics
/// driver, the libraries, the threads' stacks, mapped files, large mesh
/// parts (`scene/mesh_bytes/block.rs`); how much each has is not measured.
/// How much of the allocator's part is in use is not known: mimalloc counts
/// that only in a build that slows every allocation down.
///
/// Windows only, and None with the system's allocator. On Linux and macOS
/// mimalloc gives memory back without having to commit it again: it takes
/// off what it gives back and never adds what it takes again, so its count
/// falls to nothing while the viewer holds gigabytes.
pub fn committed() -> Option<u64> {
    if !cfg!(windows) || use_system() {
        return None;
    }
    let mimalloc = u64::try_from(stats().1.current).ok().filter(|bytes| *bytes > 0)?;
    Some(mimalloc.saturating_add(MIMALLOC_OR_APART.bytes.load(Ordering::Relaxed)))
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
// resized by the allocator that gave it (`Apart` sees to its own two).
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
                        MIMALLOC_OR_APART.alloc(layout)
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
                        MIMALLOC_OR_APART.alloc_zeroed(layout)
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
                MIMALLOC_OR_APART.dealloc(ptr, layout)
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
                        MIMALLOC_OR_APART.realloc(ptr, layout, new_size)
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

    /// What aligns a block counts, as mimalloc adds it to the size. Checked
    /// against mimalloc itself: the largest block of a shared segment has
    /// just the limit's size, and the next one is a megabyte more.
    #[test]
    fn a_block_with_a_segment_of_its_own_is_set_apart() {
        const LIMIT: usize = 16 << 20;
        unsafe extern "C" {
            fn mi_usable_size(block: *const std::ffi::c_void) -> usize;
        }
        for (size, align) in [(LIMIT, 1), (LIMIT + 1, 1), (LIMIT - 4095, 4096), (LIMIT - 4094, 4096)] {
            let layout = Layout::from_size_align(size, align).unwrap();
            // SAFETY: a block of mimalloc's, freed with its layout.
            let usable = unsafe {
                let block = MiMalloc.alloc(layout);
                assert!(!block.is_null());
                let usable = mi_usable_size(block.cast());
                MiMalloc.dealloc(block, layout);
                usable
            };
            let expected = if apart(size, align) { LIMIT + (1 << 20) } else { LIMIT };
            assert_eq!(usable, expected, "{size} aligned to {align}");
        }

        for (size, align, expected) in [
            (1, 1, false),
            (4 << 20, 16, false),
            (LIMIT - 1, 1, false),
            (LIMIT, 1, false),
            (LIMIT + 1, 1, true),
            (LIMIT - 15, 16, false),
            (LIMIT - 14, 16, true),
            (LIMIT - 4095, 4096, false),
            (LIMIT - 4094, 4096, true),
            (LIMIT / 2, LIMIT / 2, false),
            (LIMIT / 2 + 2, LIMIT / 2, true),
            // a small block, rounded up to 16 bytes before it is aligned
            (1, LIMIT / 2, false),
            (1, LIMIT, true),
            (1, 2 * LIMIT, true),
            (isize::MAX as usize, 1, true),
            (isize::MAX as usize - 4095, 4096, true),
        ] {
            assert_eq!(apart(size, align), expected, "{size} aligned to {align}");
        }
    }

    /// A pattern that tells a byte's place, so that a block copied to the
    /// wrong place shows.
    fn mark(at: usize) -> u8 {
        (at / 251) as u8 ^ at as u8
    }

    /// Each resize, on both sides of the limit and across it, keeps the
    /// contents, the alignment and the count of the system's bytes.
    #[test]
    fn a_block_resized_across_the_limit_keeps_its_contents() {
        const MB: usize = 1 << 20;
        for align in [1, 8, 16, 64, 4096] {
            let blocks = Apart::<true>::new();
            let layout = |size| Layout::from_size_align(size, align).unwrap();
            let mut size = 1000;
            // SAFETY: the block always has the layout of `size`, `size`
            // bytes written, and is freed with it at the end.
            unsafe {
                let mut block = blocks.alloc(layout(size));
                assert!(!block.is_null());
                (0..size).for_each(|at| block.add(at).write(mark(at)));
                // up and across, up, down, down and across, down, across again
                for new in [17 * MB, 34 * MB, 18 * MB, 15 * MB, MB, 20 * MB, 500] {
                    block = blocks.realloc(block, layout(size), new);
                    assert!(!block.is_null());
                    assert_eq!(block.addr() % align, 0);
                    let kept = std::slice::from_raw_parts(block, size.min(new));
                    assert!(
                        kept.iter().enumerate().all(|(at, &byte)| byte == mark(at)),
                        "{size} to {new}, aligned to {align}"
                    );
                    (size.min(new)..new).for_each(|at| block.add(at).write(mark(at)));
                    size = new;
                    let held = if new > 16 * MB { new as u64 } else { 0 };
                    assert_eq!(blocks.bytes.load(Ordering::Relaxed), held);
                }
                blocks.dealloc(block, layout(size));
            }
        }
    }

    #[test]
    fn a_large_zeroed_block_is_zero_and_counted_until_it_is_freed() {
        let blocks = Apart::<true>::new();
        let layout = Layout::from_size_align(20 << 20, 64).unwrap();
        // twice: the second may get the memory the first one wrote to
        for _ in 0..2 {
            // SAFETY: written and read within its size, then freed with its
            // layout.
            unsafe {
                let block = blocks.alloc_zeroed(layout);
                assert!(!block.is_null());
                assert!(std::slice::from_raw_parts(block, layout.size()).iter().all(|&byte| byte == 0));
                assert_eq!(blocks.bytes.load(Ordering::Relaxed), layout.size() as u64);
                block.write_bytes(9, layout.size());
                blocks.dealloc(block, layout);
            }
            assert_eq!(blocks.bytes.load(Ordering::Relaxed), 0);
        }
    }

    /// What the system refuses is a null, and the block a refused resize was
    /// to replace is still there, on either side of the limit.
    #[test]
    fn a_refused_large_block_changes_nothing() {
        const NEVER: usize = 1 << 60;
        let blocks = Apart::<true>::new();
        // SAFETY: the blocks keep their layout: every resize is refused.
        unsafe {
            assert!(blocks.alloc(Layout::from_size_align(NEVER, 1).unwrap()).is_null());
            for size in [100, 17 << 20] {
                let layout = Layout::from_size_align(size, 1).unwrap();
                let block = blocks.alloc(layout);
                assert!(!block.is_null());
                block.write_bytes(5, size);
                let held = blocks.bytes.load(Ordering::Relaxed);
                assert!(blocks.realloc(block, layout, NEVER).is_null());
                assert_eq!(blocks.bytes.load(Ordering::Relaxed), held);
                assert!(std::slice::from_raw_parts(block, size).iter().all(|&byte| byte == 5));
                blocks.dealloc(block, layout);
            }
        }
        assert_eq!(blocks.bytes.load(Ordering::Relaxed), 0);
    }

    /// Off (every system but Windows), nothing goes to the system.
    #[test]
    fn nothing_is_set_apart_when_off() {
        let blocks = Apart::<false>::new();
        let layout = Layout::from_size_align(17 << 20, 16).unwrap();
        // SAFETY: freed with the layout of its last size.
        unsafe {
            let block = blocks.alloc(layout);
            assert!(!block.is_null());
            let block = blocks.realloc(block, layout, 1000);
            assert!(!block.is_null());
            assert_eq!(blocks.bytes.load(Ordering::Relaxed), 0);
            blocks.dealloc(block, Layout::from_size_align(1000, 16).unwrap());
        }
    }
}
