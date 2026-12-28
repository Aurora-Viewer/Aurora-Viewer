//! Cores kept for the frame on a hybrid processor (performance and
//! efficiency cores, as on Intel's processors since the 12th generation),
//! and the kind of core a thread runs on.
//!
//! The general walk of 2026-12-13 (an i9-14900K: 8 performance cores with
//! two threads each, 16 efficiency cores) found almost every slow frame at
//! KB while the background pools decoded (`aurora-jobs` at 400 to 1,200 %
//! of a core) and none while they rested. The main thread stayed on the
//! performance cores, but every lap of it took 15 to 30 % longer while the
//! pools decoded, nothing of it off the processor: a decode on the other
//! thread of its core, or on its core between two of its turns.
//!
//! So on a hybrid processor the background pool (`aurora-jobs`) keeps off
//! the last two performance cores, both threads of each, and the main and
//! the render thread are kept on them
//! (CPU sets: `SetThreadSelectedCpuSets`). Windows did not move the main
//! thread there by itself: 4 to 10 % of its laps when only the pools were
//! kept off. The pool workers that help the frame (frame_par.rs) still run
//! on any core. At KB, while the pools loaded, the frames of 15 ms or more
//! went from 2.4 to 0.4 % and the frame rate from 127 to 145 fps; a large
//! arrival of the streaming demo loaded in the same time (4.4 and 4.7 s).
//! Tried before and left: the pools on EcoQoS (Windows 11 runs them on the
//! efficiency cores first, at a lower clock) smoothed as much but loaded in
//! 5.9 s; on the efficiency cores only at full clock, 5.9 s as well.
//!
//! AURORA_FRAME_CORES: `off` leaves every thread to the system's choice,
//! `on` keeps the cores on any processor of at least six cores, `alt` does
//! so two seconds in three (`xmode=old` the third). The frame profile notes
//! the kind of core each lap of the main thread ended on
//! ([`on_efficient_core`]: `cores: main_e=` in the summary, `e_laps:` in a
//! `slow frame` line), and whether it was a kept one ([`on_reserved_core`]:
//! `main_r=`, `off_r:`).
//!
//! Windows only: elsewhere a thread's core is not read and every thread
//! runs where the system puts it.

use std::sync::atomic::{AtomicU8, Ordering};

/// AURORA_FRAME_CORES: where cores are kept for the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameCores {
    /// On a hybrid processor (the default).
    Auto,
    /// Nowhere: the system's choice.
    Off,
    /// On any processor of at least six cores.
    On,
    /// As `On`, two seconds in three, the system's choice the third.
    Alternate,
}

/// Performance cores kept for the frame: one for the main thread, one for
/// the render thread.
#[cfg_attr(not(windows), allow(dead_code))]
const KEPT_CORES: usize = 2;

impl FrameCores {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("off" | "0") => FrameCores::Off,
            Some("on" | "1") => FrameCores::On,
            Some("alt") => FrameCores::Alternate,
            _ => FrameCores::Auto,
        }
    }

    pub fn from_env() -> Self {
        static MODE: std::sync::OnceLock<FrameCores> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_FRAME_CORES").ok().as_deref()))
    }

    /// Whether cores are kept on this processor (if it has enough of them).
    #[cfg_attr(not(windows), allow(dead_code))]
    fn keeps(self, hybrid: bool) -> bool {
        match self {
            FrameCores::Auto => hybrid,
            FrameCores::Off => false,
            FrameCores::On | FrameCores::Alternate => true,
        }
    }
}

/// Whether the cores are kept now (0 or 1); `alt` changes it.
static KEPT_NOW: AtomicU8 = AtomicU8::new(1);

#[cfg_attr(not(windows), allow(dead_code))]
fn kept_now() -> bool {
    KEPT_NOW.load(Ordering::Relaxed) != 0
}

/// Start of a background pool's thread (`aurora-jobs`): kept off the
/// frame's cores, when there are some.
pub fn register_background_thread() {
    #[cfg(windows)]
    win::register();
}

/// The logical processors that the background pools run on; `None` when no
/// core is kept off them.
pub fn background_processors() -> Option<usize> {
    #[cfg(windows)]
    {
        win::reserved().as_ref().map(|_| win::pool_ids().len())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Keep the frame's cores, or give every thread back to the system's
/// choice (AURORA_FRAME_CORES=alt).
pub fn set_kept(kept: bool) {
    let was = KEPT_NOW.swap(u8::from(kept), Ordering::Relaxed);
    #[cfg(windows)]
    if was != u8::from(kept) {
        win::apply_all(kept);
    }
    #[cfg(not(windows))]
    let _ = was;
}

/// A turn of the main or the render thread: on the cores kept for the
/// frame while they are kept, on any core otherwise. A load and a compare
/// when nothing changed.
pub fn frame_thread_turn() {
    #[cfg(windows)]
    {
        // what this thread was last given: kept (1), not kept (0), or
        // nothing yet
        thread_local! {
            static GIVEN: std::cell::Cell<u8> = const { std::cell::Cell::new(u8::MAX) };
        }
        if win::reserved().is_none() {
            return;
        }
        let want = u8::from(kept_now());
        if GIVEN.with(std::cell::Cell::get) == want {
            return;
        }
        // (remembered once Windows took it: a refusal is tried again at the
        // next turn)
        if win::keep_current_on_reserved(want == 1) {
            GIVEN.with(|g| g.set(want));
        }
    }
}

/// Whether the calling thread runs on an efficiency core now; `None` when
/// the processor has only one kind of core, or where it is not read.
pub fn on_efficient_core() -> Option<bool> {
    #[cfg(windows)]
    {
        win::on_efficient_core()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Whether the calling thread runs on one of the cores designated for the
/// frame; `None` when none are. In `alt`'s seconds of the system's choice
/// it still answers for those cores: where the system put the thread, the
/// comparison's reference.
pub fn on_reserved_core() -> Option<bool> {
    #[cfg(windows)]
    {
        win::on_reserved_core()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// A logical processor, as Windows' CPU sets describe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Processor {
    group: u16,
    /// Its number in the group.
    number: u8,
    /// Its core, in the group: the core's two threads share it.
    core: u8,
    /// Efficiency class: the efficiency cores have the lower one.
    class: u8,
    /// Its CPU set id.
    id: u32,
}

/// A flag per logical processor, by group and number in the group.
#[cfg_attr(not(windows), allow(dead_code))]
fn table_of(flags: impl Iterator<Item = (u16, u8, bool)>) -> Vec<Vec<bool>> {
    let mut table: Vec<Vec<bool>> = Vec::new();
    for (group, number, flag) in flags {
        let (group, number) = (usize::from(group), usize::from(number));
        if table.len() <= group {
            table.resize(group + 1, Vec::new());
        }
        let row = &mut table[group];
        if row.len() <= number {
            row.resize(number + 1, false);
        }
        row[number] = flag;
    }
    table
}

/// Which logical processors are on efficiency cores; `None` when every
/// processor has the same class (not hybrid).
#[cfg_attr(not(windows), allow(dead_code))]
fn efficiency_table(processors: &[Processor]) -> Option<Vec<Vec<bool>>> {
    let best = processors.iter().map(|p| p.class).max()?;
    if processors.iter().all(|p| p.class == best) {
        return None;
    }
    Some(table_of(processors.iter().map(|p| (p.group, p.number, p.class < best))))
}

/// The logical processors of `cores` performance cores, the last ones (the
/// first core takes most of the system's interrupts); `None` when the
/// processor has fewer than `cores` + 4 cores, too few to give some away,
/// or fewer than `cores` performance cores (a firmware can turn some off).
#[cfg_attr(not(windows), allow(dead_code))]
fn reserved_processors(processors: &[Processor], cores: usize) -> Option<Vec<Processor>> {
    let best = processors.iter().map(|p| p.class).max()?;
    let mut all: Vec<(u16, u8)> = processors.iter().map(|p| (p.group, p.core)).collect();
    all.sort_unstable();
    all.dedup();
    if all.len() < cores + 4 {
        return None;
    }
    let mut fast: Vec<(u16, u8)> = processors.iter().filter(|p| p.class == best).map(|p| (p.group, p.core)).collect();
    fast.sort_unstable();
    fast.dedup();
    if fast.len() < cores {
        return None;
    }
    let kept = &fast[fast.len() - cores..];
    Some(processors.iter().filter(|p| kept.contains(&(p.group, p.core))).copied().collect())
}

#[cfg(windows)]
mod win {
    use super::{FrameCores, KEPT_CORES, Processor, efficiency_table, kept_now, reserved_processors, table_of};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use windows_sys::Win32::Foundation::HANDLE;

    /// The background threads' handles (as integers, to be shared between
    /// threads); each leaves the list and is closed when its thread ends.
    static THREADS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    /// A background thread's registration: its handle leaves [`THREADS`]
    /// and is closed when the thread ends (a pool dropped, as in the
    /// tests).
    struct Registration(usize);

    impl Drop for Registration {
        fn drop(&mut self) {
            use windows_sys::Win32::Foundation::CloseHandle;
            let mut threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
            threads.retain(|&h| h != self.0);
            // SAFETY: the handle was opened by `register` and is closed
            // once, here, under the lock, after it left the list `apply_all`
            // reads.
            unsafe { CloseHandle(self.0 as HANDLE) };
        }
    }

    thread_local! {
        static REGISTERED: std::cell::RefCell<Option<Registration>> = const { std::cell::RefCell::new(None) };
    }

    pub fn register() {
        use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_SET_LIMITED_INFORMATION};
        // (once a thread)
        if reserved().is_none() || REGISTERED.with(|r| r.borrow().is_some()) {
            return;
        }
        // SAFETY: `GetCurrentThreadId` has no precondition; `OpenThread`
        // only reads integers, and its null result is checked.
        let handle = unsafe { OpenThread(THREAD_SET_LIMITED_INFORMATION, 0, GetCurrentThreadId()) };
        if handle.is_null() {
            log::warn!("frame cores: a background thread could not be opened");
            return;
        }
        {
            let mut threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
            // (under the lock: a change of `alt` then reaches it too)
            set_cpu_sets(handle, kept_now().then(pool_ids));
            threads.push(handle as usize);
        }
        REGISTERED.with(|r| *r.borrow_mut() = Some(Registration(handle as usize)));
    }

    pub fn apply_all(kept: bool) {
        let threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
        for &handle in threads.iter() {
            set_cpu_sets(handle as HANDLE, kept.then(pool_ids));
        }
    }

    /// The calling thread (the main or the render thread) on the kept
    /// processors, or on any again; whether Windows took it.
    pub fn keep_current_on_reserved(kept: bool) -> bool {
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        static IDS: OnceLock<Vec<u32>> = OnceLock::new();
        let ids = IDS.get_or_init(|| reserved().as_ref().map(|r| r.iter().map(|p| p.id).collect()).unwrap_or_default());
        // SAFETY: `GetCurrentThread` has no precondition; it returns the
        // calling thread's pseudo-handle, always valid for that thread.
        let current = unsafe { GetCurrentThread() };
        set_cpu_sets(current, kept.then_some(ids.as_slice()))
    }

    /// The thread on those CPU sets only, or on any core again (`None`);
    /// false when Windows refused it.
    fn set_cpu_sets(handle: HANDLE, ids: Option<&[u32]>) -> bool {
        use windows_sys::Win32::System::Threading::SetThreadSelectedCpuSets;
        let (ptr, len) = match ids {
            Some([]) => return true,
            Some(ids) => (ids.as_ptr(), ids.len() as u32),
            None => (std::ptr::null(), 0),
        };
        // SAFETY: the handle allows THREAD_SET_LIMITED_INFORMATION (an
        // opened thread's, closed only once it left `THREADS`, or the
        // calling thread's pseudo-handle); `len` ids are read from `ptr`,
        // which outlives the call.
        let ok = unsafe { SetThreadSelectedCpuSets(handle, ptr, len) };
        if ok == 0 {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!(
                    "frame cores: SetThreadSelectedCpuSets refused ({})",
                    std::io::Error::last_os_error()
                );
            }
        }
        ok != 0
    }

    /// The logical processors kept for the frame; `None` when no core is
    /// kept (AURORA_FRAME_CORES, a processor of one kind, too few cores,
    /// the process's affinity restricted).
    pub fn reserved() -> &'static Option<Vec<Processor>> {
        static RESERVED: OnceLock<Option<Vec<Processor>>> = OnceLock::new();
        RESERVED.get_or_init(|| {
            let mode = FrameCores::from_env();
            let processors = processors();
            if !mode.keeps(efficient_table().is_some()) {
                log::info!("frame cores: none kept, every thread where the system puts it ({mode:?}, AURORA_FRAME_CORES)");
                return None;
            }
            // (someone chose the viewer's cores, a tool or Task Manager: the
            // kept cores might be outside them, and the choice is theirs)
            if !affinity_unrestricted(processors) {
                log::info!(
                    "frame cores: none kept, the process's affinity is restricted or not known ({mode:?}, AURORA_FRAME_CORES)"
                );
                return None;
            }
            let reserved = reserved_processors(processors, KEPT_CORES);
            match &reserved {
                Some(r) => log::info!(
                    "frame cores: {KEPT_CORES} performance cores ({} processors) kept for the main and render threads, {} processors for the background pools ({mode:?}, AURORA_FRAME_CORES)",
                    r.len(),
                    processors.len() - r.len()
                ),
                None => log::info!("frame cores: none kept, too few cores ({mode:?}, AURORA_FRAME_CORES)"),
            }
            reserved
        })
    }

    /// Whether the process may run on every processor of the system, as far
    /// as Windows tells. Its affinity masks describe one processor group: a
    /// system of several (over 64 logical processors) is not known, nor
    /// are masks read as zero.
    fn affinity_unrestricted(processors: &[Processor]) -> bool {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask};
        if processors.is_empty() || processors.iter().any(|p| p.group != processors[0].group) {
            return false;
        }
        let (mut process, mut system) = (0usize, 0usize);
        // SAFETY: `GetCurrentProcess` has no precondition and returns a
        // pseudo-handle always valid for this process; the call only writes
        // the two masks it is given.
        let ok = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) };
        ok != 0 && process != 0 && process == system
    }

    /// The CPU set ids the background pools run on: every one but the kept
    /// processors'.
    pub fn pool_ids() -> &'static [u32] {
        static IDS: OnceLock<Vec<u32>> = OnceLock::new();
        IDS.get_or_init(|| match reserved() {
            Some(r) => processors().iter().filter(|p| !r.contains(p)).map(|p| p.id).collect(),
            None => Vec::new(),
        })
    }

    /// The calling thread's processor: its group and number.
    fn current() -> (usize, usize) {
        use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
        use windows_sys::Win32::System::Threading::GetCurrentProcessorNumberEx;
        let mut number = PROCESSOR_NUMBER::default();
        // SAFETY: the call only writes the processor number it is given.
        unsafe { GetCurrentProcessorNumberEx(&mut number) };
        (usize::from(number.Group), usize::from(number.Number))
    }

    fn lookup(table: &[Vec<bool>]) -> Option<bool> {
        let (group, number) = current();
        table.get(group).and_then(|row| row.get(number)).copied()
    }

    pub fn on_efficient_core() -> Option<bool> {
        lookup(efficient_table().as_ref()?)
    }

    pub fn on_reserved_core() -> Option<bool> {
        static TABLE: OnceLock<Option<Vec<Vec<bool>>>> = OnceLock::new();
        let table = TABLE.get_or_init(|| {
            let reserved = reserved().as_ref()?;
            Some(table_of(processors().iter().map(|p| (p.group, p.number, reserved.contains(p)))))
        });
        lookup(table.as_ref()?)
    }

    fn efficient_table() -> &'static Option<Vec<Vec<bool>>> {
        static TABLE: OnceLock<Option<Vec<Vec<bool>>>> = OnceLock::new();
        TABLE.get_or_init(|| {
            let processors = processors();
            let table = efficiency_table(processors);
            let efficient = processors
                .iter()
                .filter(|p| table.as_ref().is_some_and(|t| t[usize::from(p.group)][usize::from(p.number)]))
                .count();
            log::info!(
                "cpu cores: {} logical processors, {}",
                processors.len(),
                if table.is_some() {
                    format!(
                        "hybrid: {} on performance cores, {efficient} on efficiency cores",
                        processors.len() - efficient
                    )
                } else {
                    "one kind".to_string()
                }
            );
            table
        })
    }

    /// Every logical processor, read once.
    fn processors() -> &'static [Processor] {
        static PROCESSORS: OnceLock<Vec<Processor>> = OnceLock::new();
        PROCESSORS.get_or_init(read_processors)
    }

    fn read_processors() -> Vec<Processor> {
        use windows_sys::Win32::System::SystemInformation::{CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
        let mut length = 0u32;
        // SAFETY: with no buffer the call only writes the length it needs.
        unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut length, std::ptr::null_mut(), 0) };
        if length == 0 {
            return Vec::new();
        }
        // (u64 words: the entries hold a u64, so the buffer is aligned for them)
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: the buffer holds `length` bytes, aligned for the entries.
        let ok = unsafe { GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), length, &mut length, std::ptr::null_mut(), 0) };
        if ok == 0 {
            return Vec::new();
        }
        let bytes = buffer.as_ptr().cast::<u8>();
        let mut out = Vec::new();
        let mut at = 0usize;
        let header = std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>();
        while at + 8 <= length as usize {
            // SAFETY: the entry's size and type, its first 8 bytes, are
            // inside the `length` bytes written.
            let (size, kind) = unsafe {
                (
                    bytes.add(at).cast::<u32>().read_unaligned() as usize,
                    bytes.add(at + 4).cast::<i32>().read_unaligned(),
                )
            };
            if size == 0 {
                break;
            }
            if kind == CpuSetInformation && size >= header && at + header <= length as usize {
                // SAFETY: the whole entry is inside the bytes written, and a
                // CpuSetInformation entry's union holds its CpuSet.
                let set = unsafe {
                    let entry = bytes.add(at).cast::<SYSTEM_CPU_SET_INFORMATION>().read_unaligned();
                    entry.Anonymous.CpuSet
                };
                out.push(Processor {
                    group: set.Group,
                    number: set.LogicalProcessorIndex,
                    core: set.CoreIndex,
                    class: set.EfficiencyClass,
                    id: set.Id,
                });
            }
            at += size;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu(number: u8, core: u8, class: u8) -> Processor {
        Processor {
            group: 0,
            number,
            core,
            class,
            id: 256 + u32::from(number),
        }
    }

    /// 4 performance cores with two threads each (class 1), then 4
    /// efficiency cores (class 0).
    fn hybrid() -> Vec<Processor> {
        let mut p: Vec<Processor> = (0..8).map(|n| cpu(n, n / 2, 1)).collect();
        p.extend((8..12).map(|n| cpu(n, n - 4, 0)));
        p
    }

    #[test]
    fn cores_are_kept_on_a_hybrid_processor_unless_asked_otherwise() {
        assert_eq!(FrameCores::parse(None), FrameCores::Auto);
        assert_eq!(FrameCores::parse(Some("whatever")), FrameCores::Auto);
        assert_eq!(FrameCores::parse(Some(" off ")), FrameCores::Off);
        assert_eq!(FrameCores::parse(Some("on")), FrameCores::On);
        assert_eq!(FrameCores::parse(Some("alt")), FrameCores::Alternate);
        assert!(FrameCores::Auto.keeps(true));
        assert!(!FrameCores::Auto.keeps(false), "a processor of one kind keeps none by default");
        assert!(!FrameCores::Off.keeps(true));
        assert!(FrameCores::On.keeps(false) && FrameCores::Alternate.keeps(false));
    }

    #[test]
    fn the_efficiency_cores_are_those_of_the_lower_class() {
        let table = efficiency_table(&hybrid()).expect("hybrid");
        assert_eq!(table, vec![[vec![false; 8], vec![true; 4]].concat()]);
        // a second processor group
        let mut far = cpu(1, 9, 0);
        far.group = 1;
        let table = efficiency_table(&[cpu(0, 0, 1), far]).expect("hybrid");
        assert_eq!(table, vec![vec![false], vec![false, true]]);
    }

    #[test]
    fn a_processor_of_one_kind_is_not_hybrid() {
        assert_eq!(efficiency_table(&[cpu(0, 0, 0), cpu(1, 1, 0)]), None);
        assert_eq!(efficiency_table(&[]), None);
    }

    #[test]
    fn the_last_performance_cores_are_kept_whole_for_the_frame() {
        let reserved = reserved_processors(&hybrid(), KEPT_CORES).expect("enough cores");
        // cores 2 and 3, both threads of each
        let numbers: Vec<u8> = reserved.iter().map(|p| p.number).collect();
        assert_eq!(numbers, [4, 5, 6, 7]);
        // a processor of one kind keeps its last cores as well
        let even: Vec<Processor> = (0..12).map(|n| cpu(n, n / 2, 0)).collect();
        let numbers: Vec<u8> = reserved_processors(&even, KEPT_CORES)
            .expect("enough cores")
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, [8, 9, 10, 11]);
    }

    #[test]
    fn two_performance_cores_are_needed() {
        // one performance core with two threads, six efficiency cores
        let mut one: Vec<Processor> = (0..2).map(|n| cpu(n, 0, 1)).collect();
        one.extend((2..8).map(|n| cpu(n, n - 1, 0)));
        assert_eq!(
            reserved_processors(&one, KEPT_CORES),
            None,
            "both frame threads would share one core"
        );
        // two performance cores and four efficiency cores: both kept
        let mut two: Vec<Processor> = (0..4).map(|n| cpu(n, n / 2, 1)).collect();
        two.extend((4..8).map(|n| cpu(n, n - 2, 0)));
        let numbers: Vec<u8> = reserved_processors(&two, KEPT_CORES)
            .expect("six cores")
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, [0, 1, 2, 3]);
    }

    #[test]
    fn a_small_processor_keeps_every_core_for_the_pools() {
        let small: Vec<Processor> = (0..10).map(|n| cpu(n, n / 2, 0)).collect();
        assert_eq!(reserved_processors(&small, KEPT_CORES), None, "5 cores: 2 kept would leave 3");
        assert_eq!(reserved_processors(&[], KEPT_CORES), None);
    }
}
