//! A memory request the system refused: waited for, then asked again.
//!
//! Windows refuses memory once what all the programs have reserved reaches
//! the RAM and the page file together (#6931, #6941: a request of 4 MB, half
//! of the RAM still free). That often lasts a moment: the page file grows,
//! another program or another of our threads gives memory back. So a refused
//! request sleeps a little, frees what the allocator holds free and asks
//! again, for [`BACKGROUND_WAIT`] in all; only then is it reported as out of
//! memory, and the caller ends the viewer as before.
//!
//! This runs inside the allocator, in any thread and under any lock the
//! caller holds. So nothing here allocates, takes a lock, logs or panics:
//! counters are atomics, a thread's own notes are plain cells without a
//! destructor (they need no registration), the system is asked through
//! `VirtualAlloc` / `mmap` and the thread sleeps with `Sleep` / `nanosleep`.
//! The log and the crash report tell what happened later, from
//! [`counts`] (crash/watchdog.rs).
//!
//! Every request waits, those of `try_reserve` too: the allocator can't tell
//! them apart, and what they load (a texture, an imported file, an answer of
//! the grid) is lost when they fail. They can't add up to a long wait: a
//! thread waits for its limit once in [`WINDOW`], whatever it asks for.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The most a thread waits within [`WINDOW`].
const BACKGROUND_WAIT: Duration = Duration::from_secs(2);
/// The same for the main thread and the one that renders. Each may wait for
/// the other, and for a background thread: the three together stay under the
/// 5 s after which Windows calls a window "not responding" and the watchdog
/// notes a freeze (crash/watchdog.rs `HUNG_AFTER`).
const FRAME_WAIT: Duration = Duration::from_secs(1);
/// The most a thread that gave up waits for another one to write its own out
/// of memory down, once in [`WINDOW`]: its abort would cut that record short.
const RECORD_WAIT: Duration = Duration::from_millis(250);
/// A thread's waits are added up over this long, from the first of them: a
/// PC that stays at its limit slows the viewer down for a while, then ends
/// it as before, instead of holding it for good.
const WINDOW: Duration = Duration::from_secs(10);
/// The first sleep, and what each one adds to the one before, up to
/// [`LONGEST_PAUSE`].
const PAUSE: Duration = Duration::from_millis(10);
const LONGEST_PAUSE: Duration = Duration::from_millis(50);
/// No single block of the viewer comes near this size: a larger request is a
/// corrupted length (#5287 asked for 5 TB) and fails at once.
const NEVER_FITS: u64 = 4 << 30;
/// Under the 16 MB of the largest block mimalloc 2 cuts out of a segment
/// (types.h `MI_LARGE_OBJ_SIZE_MAX`), by a megabyte for what it adds to align
/// a block (nothing in the viewer is aligned to more). A larger one has a segment of its own, in whole
/// arena blocks of [`ARENA_BLOCK`]; when Windows refuses to commit it but
/// still gives its 64 KB header, mimalloc hands the block out uncommitted
/// (segment.c `mi_segment_commit_mask` gives nothing to commit for such a
/// segment), and the first write to it is an access violation. That can
/// happen on any request; here such a block is only asked for with
/// [`LARGE_ROOM`] to spare, so that the threads that take memory between the
/// question and the request don't lead to it.
const LARGE: usize = 15 << 20;
const ARENA_BLOCK: usize = 32 << 20;
const LARGE_ROOM: usize = 64 << 20;
/// Asked of the system on top of a smaller block: what mimalloc commits
/// around it.
const ROOM: usize = 256 << 10;

static REFUSED: AtomicU32 = AtomicU32::new(0);
static SAVED: AtomicU32 = AtomicU32::new(0);
static LONGEST_MS: AtomicU32 = AtomicU32::new(0);

/// What a thread waited since the first refusal of its window.
#[derive(Clone, Copy)]
struct Spent {
    since: Instant,
    waited: Duration,
    /// It gave way once to a thread writing its out of memory down.
    gave_way: bool,
}

thread_local! {
    static MAIN: Cell<bool> = const { Cell::new(false) };
    static SPENT: Cell<Option<Spent>> = const { Cell::new(None) };
}

/// The memory requests the system refused this session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Refused when first asked.
    pub refused: u32,
    /// Of them, those given after a wait.
    pub saved: u32,
    /// The longest wait, given or not.
    pub longest_ms: u32,
}

/// As `alive.txt` and `oom.txt` write it, and the crash report shows it.
impl std::fmt::Display for Counts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.refused, self.saved, self.longest_ms)
    }
}

pub fn counts() -> Counts {
    // those given first: each was counted as refused before
    let saved = SAVED.load(Ordering::Acquire);
    Counts {
        refused: REFUSED.load(Ordering::Relaxed),
        saved,
        longest_ms: LONGEST_MS.load(Ordering::Relaxed),
    }
}

/// Called by the main thread as it starts: it waits less ([`FRAME_WAIT`]).
pub fn this_is_the_main_thread() {
    MAIN.set(true);
}

/// `ask` was refused `size` bytes: asked again for a while, then noted for
/// the crash report. Null once the wait is over.
pub(super) fn recover(size: usize, ask: &mut dyn FnMut() -> *mut u8) -> *mut u8 {
    let limit = thread_limit();
    let start = Instant::now();
    let mut collected = false;
    let mut has_room = || {
        // Once, halfway: the refused request made mimalloc collect already,
        // and this gives back what the others freed since. Not on the threads
        // of the frame: a collection's time has no limit of its own, and the
        // main thread's takes over the segments of every thread that ended.
        if limit == BACKGROUND_WAIT && !collected && (limit / 2..limit).contains(&start.elapsed()) {
            collected = true;
            collect_alone();
        }
        system_has(room_for(size))
    };
    recover_with(size, limit, &mut has_room, ask)
}

/// [`recover`], with the thread's limit and the question to the system
/// given: `has_room` says whether asking again is worth it.
fn recover_with(size: usize, limit: Duration, has_room: &mut dyn FnMut() -> bool, ask: &mut dyn FnMut() -> *mut u8) -> *mut u8 {
    REFUSED.fetch_add(1, Ordering::Relaxed);
    let now = Instant::now();
    let mut spent = window(SPENT.get(), now);
    let allowed = if size as u64 > NEVER_FITS {
        Duration::ZERO
    } else {
        limit.saturating_sub(spent.waited)
    };
    let (block, waited) = wait(allowed, size <= LARGE, &mut System(now), has_room, ask);
    spent.waited = spent.waited.saturating_add(waited);
    let waited_ms = u32::try_from(waited.as_millis()).unwrap_or(u32::MAX);
    LONGEST_MS.fetch_max(waited_ms, Ordering::Relaxed);
    if block.is_null() {
        // (never a sound device's thread, whose limit is zero)
        let give_way = if limit.is_zero() || spent.gave_way {
            Duration::ZERO
        } else {
            RECORD_WAIT
        };
        spent.gave_way |= crate::crash::out_of_memory(size, waited_ms, give_way);
    } else {
        SAVED.fetch_add(1, Ordering::Release);
    }
    SPENT.set(Some(spent));
    block
}

/// The window `now` belongs to: the last one, or a new one.
fn window(last: Option<Spent>, now: Instant) -> Spent {
    last.filter(|spent| now.saturating_duration_since(spent.since) < WINDOW)
        .unwrap_or(Spent {
            since: now,
            waited: Duration::ZERO,
            gave_way: false,
        })
}

/// How long this thread may wait: not at all in the callback of a sound
/// device, which has a few milliseconds to fill or empty its buffer.
fn thread_limit() -> Duration {
    if aurora_audio::on_device_thread() {
        Duration::ZERO
    } else if MAIN.get() || aurora_render::on_render_thread() {
        FRAME_WAIT
    } else {
        BACKGROUND_WAIT
    }
}

/// Time, replaced by the tests.
trait Clock {
    /// Since the request was refused.
    fn elapsed(&self) -> Duration;
    fn sleep(&mut self, pause: Duration);
}

struct System(Instant);

impl Clock for System {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&mut self, pause: Duration) {
        // `std::thread::sleep` makes a timer object first, which a system
        // out of memory may refuse
        #[cfg(windows)]
        // SAFETY: only suspends the calling thread.
        unsafe {
            windows_sys::Win32::System::Threading::Sleep(pause.as_millis() as u32);
        }
        #[cfg(not(windows))]
        std::thread::sleep(pause);
    }
}

/// Sleeps and asks again until a block comes or `limit` is over; returns it
/// (or null) with the time waited. A request is only repeated when the
/// system `has_room`: a refused one costs mimalloc a collection of the
/// thread's whole heap. At the end it is repeated once anyway when
/// `last_try`: it may fit in a block freed meanwhile.
fn wait(
    limit: Duration,
    last_try: bool,
    clock: &mut dyn Clock,
    has_room: &mut dyn FnMut() -> bool,
    ask: &mut dyn FnMut() -> *mut u8,
) -> (*mut u8, Duration) {
    if limit.is_zero() {
        return (std::ptr::null_mut(), Duration::ZERO);
    }
    let mut pause = PAUSE;
    loop {
        // (a millisecond at least: `Sleep` counts in them)
        let left = limit.saturating_sub(clock.elapsed());
        clock.sleep(pause.min(left).max(Duration::from_millis(1)));
        pause = (pause + PAUSE).min(LONGEST_PAUSE);
        let over = clock.elapsed() >= limit;
        if has_room() || (over && last_try) {
            let block = ask();
            if !block.is_null() {
                return (block, clock.elapsed());
            }
        }
        if over {
            return (std::ptr::null_mut(), clock.elapsed());
        }
    }
}

/// Has mimalloc give back what it holds free, from one thread at a time: the
/// others go on without. Not a lock: a thread stopped in here holds nobody
/// up.
fn collect_alone() {
    static COLLECTING: AtomicBool = AtomicBool::new(false);
    if !COLLECTING.swap(true, Ordering::Acquire) {
        super::collect();
        COLLECTING.store(false, Ordering::Release);
    }
}

/// What the system must have for mimalloc to give a block of `size` bytes.
fn room_for(size: usize) -> usize {
    if size <= LARGE {
        size + ROOM
    } else {
        // (its header first)
        size.saturating_add(ROOM)
            .checked_next_multiple_of(ARENA_BLOCK)
            .map_or(usize::MAX, |blocks| blocks.saturating_add(LARGE_ROOM))
    }
}

/// Whether the system would give `size` bytes now: takes them and gives them
/// back, without touching them.
fn system_has(size: usize) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a new range, placed by the system and used by nobody.
        let range = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if range.is_null() {
            return false;
        }
        // SAFETY: the range just made, released whole.
        unsafe { VirtualFree(range, 0, MEM_RELEASE) };
        true
    }
    #[cfg(unix)]
    {
        // SAFETY: a new private range, placed by the system and used by nobody.
        let range = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if range == libc::MAP_FAILED {
            return false;
        }
        // SAFETY: the range just made, with its size.
        unsafe { libc::munmap(range, size) };
        true
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = size;
        true
    }
}

/// A request of 4 MB that the system refuses for `refused_for` (`None`: for
/// good), on the calling thread, for the offline demo
/// (`AURORA_DEMO_CRASH=oom-wait|oom-full`, crash/mod.rs). Returns whether it
/// was given.
pub fn demo(refused_for: Option<Duration>) -> bool {
    let layout = std::alloc::Layout::new::<[u8; 4 << 20]>();
    let since = Instant::now();
    let given = || refused_for.is_some_and(|time| since.elapsed() >= time);
    let block = recover_with(layout.size(), thread_limit(), &mut || given(), &mut || {
        if given() {
            // SAFETY: the layout is not empty.
            unsafe { std::alloc::alloc(layout) }
        } else {
            std::ptr::null_mut()
        }
    });
    if block.is_null() {
        return false;
    }
    // SAFETY: allocated above with this layout.
    unsafe { std::alloc::dealloc(block, layout) };
    true
}

#[cfg(test)]
thread_local! {
    /// The requests of this thread still to refuse (`u32::MAX`: all).
    static TO_REFUSE: Cell<u32> = const { Cell::new(0) };
}

/// Tests only: whether this request is one to refuse.
#[cfg(test)]
pub(super) fn refused_by_a_test() -> bool {
    let left = TO_REFUSE.get();
    if left != 0 && left != u32::MAX {
        TO_REFUSE.set(left - 1);
    }
    left != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::Layout;
    use std::sync::{Mutex, MutexGuard};

    /// The counters are the process's: one test at a time.
    fn alone() -> MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        SPENT.set(None);
        ALONE.lock().unwrap_or_else(|held| held.into_inner())
    }

    /// Refuses the next `count` requests of this thread while `run` runs.
    fn refusing<T>(count: u32, run: impl FnOnce() -> T) -> T {
        TO_REFUSE.set(count);
        let result = run();
        TO_REFUSE.set(0);
        result
    }

    #[derive(Default)]
    struct Fake {
        now: Duration,
        pauses: Vec<u64>,
    }

    impl Clock for Fake {
        fn elapsed(&self) -> Duration {
            self.now
        }
        fn sleep(&mut self, pause: Duration) {
            self.now += pause;
            self.pauses.push(pause.as_millis() as u64);
        }
    }

    const BLOCK: *mut u8 = std::ptr::dangling_mut();

    #[test]
    fn the_pauses_grow_and_end_at_the_limit() {
        let mut clock = Fake::default();
        let mut asked = 0;
        let (block, waited) = wait(BACKGROUND_WAIT, true, &mut clock, &mut || false, &mut || {
            asked += 1;
            std::ptr::null_mut()
        });
        assert!(block.is_null());
        assert_eq!(waited, BACKGROUND_WAIT);
        assert_eq!(clock.pauses[..6], [10, 20, 30, 40, 50, 50]);
        assert_eq!(clock.pauses.iter().sum::<u64>(), 2000);
        // no room all along: only the last try reaches the allocator
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_large_block_is_never_asked_for_without_room() {
        let (block, waited) = wait(FRAME_WAIT, false, &mut Fake::default(), &mut || false, &mut || BLOCK);
        assert!(block.is_null());
        assert_eq!(waited, FRAME_WAIT);
    }

    #[test]
    fn a_request_given_later_ends_the_wait() {
        let mut clock = Fake::default();
        let mut left = 3;
        let (block, waited) = wait(BACKGROUND_WAIT, true, &mut clock, &mut || true, &mut || {
            left -= 1;
            if left == 0 { BLOCK } else { std::ptr::null_mut() }
        });
        assert_eq!(block, BLOCK);
        assert_eq!(waited, Duration::from_millis(60));
    }

    #[test]
    fn no_limit_no_wait() {
        let mut clock = Fake::default();
        let (block, waited) = wait(Duration::ZERO, true, &mut clock, &mut || true, &mut || BLOCK);
        assert!(block.is_null() && waited.is_zero() && clock.pauses.is_empty());
    }

    #[test]
    fn a_thread_s_waits_add_up_within_a_window() {
        let since = Instant::now();
        let spent = Spent {
            since,
            waited: Duration::from_millis(700),
            gave_way: false,
        };
        assert_eq!(window(Some(spent), since + WINDOW / 2).waited, spent.waited);
        assert!(window(Some(spent), since + WINDOW).waited.is_zero());
        assert!(window(None, since).waited.is_zero());

        let _alone = alone();
        SPENT.set(Some(Spent {
            since: Instant::now(),
            waited: BACKGROUND_WAIT,
            gave_way: false,
        }));
        let before = counts();
        let block = recover_with(64, BACKGROUND_WAIT, &mut || true, &mut || BLOCK);
        assert!(block.is_null(), "nothing left to wait");
        assert_eq!(counts().refused, before.refused + 1);
        assert_eq!(counts().saved, before.saved);
        SPENT.set(None);
    }

    /// The frame's threads and a background one waiting for one another stay
    /// under what Windows and the watchdog call a freeze.
    #[test]
    fn the_waits_together_are_no_freeze() {
        assert!(FRAME_WAIT * 2 + BACKGROUND_WAIT + RECORD_WAIT * 3 < Duration::from_secs(crate::crash::HUNG_AFTER));
    }

    #[test]
    fn the_main_thread_waits_less_than_a_background_one() {
        let limits = std::thread::spawn(|| {
            let background = thread_limit();
            this_is_the_main_thread();
            (background, thread_limit())
        });
        assert_eq!(limits.join().unwrap(), (BACKGROUND_WAIT, FRAME_WAIT));
    }

    #[test]
    fn a_block_refused_a_few_times_is_given_and_counted() {
        let _alone = alone();
        let before = counts();
        let layout = Layout::from_size_align(5000, 16).unwrap();
        // SAFETY: each block is freed below with the layout it has by then.
        unsafe {
            // refused at first, and once more after the first pause
            let block = refusing(2, || std::alloc::alloc(layout));
            assert!(!block.is_null());
            block.write_bytes(7, layout.size());
            let block = refusing(2, || std::alloc::realloc(block, layout, 90_000));
            assert!(!block.is_null());
            assert!(std::slice::from_raw_parts(block, layout.size()).iter().all(|&byte| byte == 7));
            std::alloc::dealloc(block, Layout::from_size_align(90_000, 16).unwrap());
            let block = refusing(2, || std::alloc::alloc_zeroed(layout));
            assert!(!block.is_null());
            assert!(std::slice::from_raw_parts(block, layout.size()).iter().all(|&byte| byte == 0));
            std::alloc::dealloc(block, layout);
        }
        let after = counts();
        assert_eq!((after.refused, after.saved), (before.refused + 3, before.saved + 3));
    }

    /// `try_reserve` waits as any other request, then gives its error; the
    /// block a refused `realloc` was to replace is still there.
    #[test]
    fn a_block_refused_for_good_fails_after_the_wait() {
        let _alone = alone();
        SPENT.set(Some(Spent {
            since: Instant::now(),
            waited: BACKGROUND_WAIT - Duration::from_millis(100),
            gave_way: false,
        }));
        let before = counts();
        let start = Instant::now();
        let mut kept = vec![3u8; 100];
        let refused = refusing(u32::MAX, || kept.try_reserve_exact(1 << 20).is_err());
        assert!(refused);
        assert!(start.elapsed() >= Duration::from_millis(100));
        assert!(kept.iter().all(|&byte| byte == 3));
        assert_eq!((counts().refused, counts().saved), (before.refused + 1, before.saved));
        SPENT.set(None);
    }

    /// Past the size any block has, there is no wait.
    #[test]
    fn a_size_that_can_never_fit_fails_at_once() {
        let _alone = alone();
        let mut asked = false;
        let block = recover_with(5 << 40, BACKGROUND_WAIT, &mut || true, &mut || {
            asked = true;
            BLOCK
        });
        assert!(block.is_null() && !asked);
        assert!(SPENT.get().is_some_and(|spent| spent.waited.is_zero()));
        SPENT.set(None);
    }

    #[test]
    fn the_system_is_asked_without_keeping_anything() {
        assert!(system_has(4 << 20));
        assert!(!system_has(usize::MAX));
        assert!(!system_has(1 << 60));
        assert_eq!(room_for(4 << 20), (4 << 20) + ROOM);
        assert_eq!(room_for(20 << 20), ARENA_BLOCK + LARGE_ROOM);
        assert_eq!(room_for(ARENA_BLOCK), 2 * ARENA_BLOCK + LARGE_ROOM);
        assert_eq!(room_for(usize::MAX), usize::MAX);
    }
}
