//! Hybrid processors (performance and efficiency cores, as on Intel's
//! processors since the 12th generation): which kind of core a thread runs
//! on, and which cores the background pools are asked to use.
//!
//! The general walk of 2026-12-13 (an i9-14900K: 8 performance cores with
//! two threads each, 16 efficiency cores) found almost every slow frame at
//! KB while the background pools decoded (`aurora-jobs` at 400 to 1,200 %
//! of a core) and none while they rested. The next reading showed the main
//! thread on the performance cores all along, every lap of it 15 to 30 %
//! longer while the pools decoded: a decode on the other thread of its
//! core.
//!
//! - The frame profile notes the kind of core each lap of the main thread
//!   ended on ([`on_efficient_core`]: `cores:` in the summary, `e_laps:` in
//!   a `slow frame` line), and with `reserve` whether it was a reserved one
//!   ([`on_reserved_core`]: `main_r=`, and `off_r:` in a `slow frame` line).
//! - AURORA_BACKGROUND_QOS asks the threads of the `aurora-jobs` and
//!   `aurora-j2k` pools for other cores:
//!   - `eco`: EcoQoS (`SetThreadInformation`, `ThreadPowerThrottling`);
//!     Windows 11 runs them on the efficiency cores first, and lowers their
//!     clock. At KB the frames of 15 ms or more while loading went from 6.1
//!     to 0.13 %, but a large arrival in the streaming demo loaded in 5.9 s
//!     instead of 4.3;
//!   - `ecores`: the efficiency cores only, at full clock (CPU sets,
//!     `SetThreadSelectedCpuSets`): loaded in 5.9 s as well;
//!   - `reserve`: every core but two performance cores, which the pools
//!     leave to the frame's threads (CPU sets). Windows did not move the
//!     main thread there by itself (4 to 10 % of its laps in the demo), so
//!     the main and the render thread are kept on them too
//!     ([`frame_thread_turn`]); the pool workers that help the frame stay
//!     on any core;
//!   - `alt` and `reserve-alt`: `eco` or `reserve` two seconds in three,
//!     the system's choice the third (`xmode=old`).
//!
//! Windows only: elsewhere a thread's core is not read and the pools keep
//! their threads as they are.

use std::sync::atomic::{AtomicU8, Ordering};

/// AURORA_BACKGROUND_QOS: the cores the background pools are asked to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundQos {
    /// As the system decides (the default).
    Default,
    /// EcoQoS: the efficiency cores first, at a lower clock.
    Eco,
    /// EcoQoS two seconds in three, the system's choice the third.
    Alternate,
    /// The efficiency cores only, at their full clock (CPU sets).
    ECores,
    /// Every core but [`RESERVED_CORES`] performance cores (CPU sets).
    Reserve,
    /// `Reserve` two seconds in three, the system's choice the third.
    ReserveAlternate,
}

/// Performance cores the pools leave to the frame's threads with `reserve`:
/// the main thread and the render thread, a whole core each.
pub const RESERVED_CORES: usize = 2;

impl BackgroundQos {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("eco" | "1" | "on") => BackgroundQos::Eco,
            Some("alt") => BackgroundQos::Alternate,
            Some("ecores" | "e-cores") => BackgroundQos::ECores,
            Some("reserve") => BackgroundQos::Reserve,
            Some("reserve-alt") => BackgroundQos::ReserveAlternate,
            _ => BackgroundQos::Default,
        }
    }

    pub fn from_env() -> Self {
        static MODE: std::sync::OnceLock<BackgroundQos> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_BACKGROUND_QOS").ok().as_deref()))
    }

    /// Changed second after second, for a comparison (`xmode=`).
    pub fn alternates(self) -> bool {
        matches!(self, BackgroundQos::Alternate | BackgroundQos::ReserveAlternate)
    }

    /// Cores kept for the frame's threads.
    pub fn reserves(self) -> bool {
        matches!(self, BackgroundQos::Reserve | BackgroundQos::ReserveAlternate)
    }
}

const UNSET: u8 = u8::MAX;

/// Whether the mode is applied to the background threads now (0 or 1), or
/// [`UNSET`] for what AURORA_BACKGROUND_QOS starts with.
static APPLIED: AtomicU8 = AtomicU8::new(UNSET);

#[cfg_attr(not(windows), allow(dead_code))]
fn applied() -> bool {
    match APPLIED.load(Ordering::Relaxed) {
        UNSET => BackgroundQos::from_env() != BackgroundQos::Default,
        v => v == 1,
    }
}

/// Start of a background pool's thread (`aurora-jobs`, `aurora-j2k`): kept
/// to have its cores set, and given those asked now. Nothing when
/// AURORA_BACKGROUND_QOS is not set.
pub fn register_background_thread() {
    if BackgroundQos::from_env() == BackgroundQos::Default {
        return;
    }
    #[cfg(windows)]
    win::register();
}

/// Apply AURORA_BACKGROUND_QOS's mode to the background threads, or give
/// them back to the system's choice (the alternating modes).
pub fn set_background_mode(on: bool) {
    if APPLIED.swap(u8::from(on), Ordering::Relaxed) == u8::from(on) {
        return;
    }
    #[cfg(windows)]
    win::apply_all(on);
}

/// A turn of the main or the render thread: with AURORA_BACKGROUND_QOS=
/// reserve (`reserve-alt` while it applies) the thread runs on the cores
/// kept from the pools, else on any core. A load and a compare when nothing
/// changed.
pub fn frame_thread_turn() {
    if !BackgroundQos::from_env().reserves() {
        return;
    }
    thread_local! {
        static KEPT: std::cell::Cell<u8> = const { std::cell::Cell::new(UNSET) };
    }
    let want = u8::from(applied());
    if KEPT.with(std::cell::Cell::get) == want {
        return;
    }
    KEPT.with(|k| k.set(want));
    #[cfg(windows)]
    win::keep_current_on_reserved(want == 1);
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

/// Whether the calling thread runs on a core kept from the pools; `None`
/// unless AURORA_BACKGROUND_QOS reserves cores.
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
/// processor has fewer than `cores` + 4 cores, too few to give some away.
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
    let kept = &fast[fast.len().saturating_sub(cores)..];
    Some(processors.iter().filter(|p| kept.contains(&(p.group, p.core))).copied().collect())
}

#[cfg(windows)]
mod win {
    use super::{BackgroundQos, Processor, RESERVED_CORES, applied, efficiency_table, reserved_processors, table_of};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use windows_sys::Win32::Foundation::HANDLE;

    /// The background threads' handles (as integers, to be shared between
    /// threads); never closed, the pools live as long as the process.
    static THREADS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    pub fn register() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThreadId, OpenThread, THREAD_SET_INFORMATION, THREAD_SET_LIMITED_INFORMATION,
        };
        // SAFETY: `GetCurrentThreadId` has no precondition; `OpenThread`
        // only reads integers, and its null result is checked.
        let handle = unsafe { OpenThread(THREAD_SET_INFORMATION | THREAD_SET_LIMITED_INFORMATION, 0, GetCurrentThreadId()) };
        if handle.is_null() {
            log::warn!("background cores: this thread could not be opened");
            return;
        }
        let mut threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
        // (under the lock: a change of mode then reaches it too)
        set(handle, applied());
        if threads.is_empty() {
            log::info!("background cores: {:?} (AURORA_BACKGROUND_QOS)", BackgroundQos::from_env());
        }
        threads.push(handle as usize);
    }

    pub fn apply_all(on: bool) {
        let threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
        for &handle in threads.iter() {
            set(handle as HANDLE, on);
        }
    }

    /// The mode's cores for the thread, or back to the system's choice.
    fn set(handle: HANDLE, on: bool) {
        match BackgroundQos::from_env() {
            BackgroundQos::ECores => set_cpu_sets(handle, on.then(efficient_ids)),
            BackgroundQos::Reserve | BackgroundQos::ReserveAlternate => set_cpu_sets(handle, on.then(pool_ids)),
            _ => set_power_throttling(handle, on),
        }
    }

    /// The thread runs on those CPU sets only, or on any core again (`None`).
    /// Nothing when there are no such CPU sets (a processor that cannot
    /// spare them).
    fn set_cpu_sets(handle: HANDLE, ids: Option<&'static [u32]>) {
        use windows_sys::Win32::System::Threading::SetThreadSelectedCpuSets;
        if efficient_ids().is_empty() && pool_ids().is_empty() {
            return;
        }
        let (ptr, len) = match ids {
            Some([]) => return,
            Some(ids) => (ids.as_ptr(), ids.len() as u32),
            None => (std::ptr::null(), 0),
        };
        // SAFETY: the handle was opened with THREAD_SET_LIMITED_INFORMATION
        // and is never closed; the ids live in a static, `len` of them.
        let ok = unsafe { SetThreadSelectedCpuSets(handle, ptr, len) };
        if ok == 0 {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!(
                    "background cores: SetThreadSelectedCpuSets refused ({})",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    /// The CPU set ids of the efficiency cores' logical processors; none on
    /// a processor of one kind.
    fn efficient_ids() -> &'static [u32] {
        static IDS: OnceLock<Vec<u32>> = OnceLock::new();
        IDS.get_or_init(|| {
            let processors = processors();
            let table = efficiency_table(processors);
            let ids: Vec<u32> = processors
                .iter()
                .filter(|p| table.as_ref().is_some_and(|t| t[usize::from(p.group)][usize::from(p.number)]))
                .map(|p| p.id)
                .collect();
            if BackgroundQos::from_env() == BackgroundQos::ECores {
                log::info!("background cores: {} efficiency processors for the pools", ids.len());
            }
            ids
        })
    }

    /// The logical processors kept from the pools with `reserve`.
    fn reserved() -> &'static Option<Vec<Processor>> {
        static RESERVED: OnceLock<Option<Vec<Processor>>> = OnceLock::new();
        RESERVED.get_or_init(|| {
            if !BackgroundQos::from_env().reserves() {
                return None;
            }
            let reserved = reserved_processors(processors(), RESERVED_CORES);
            match &reserved {
                Some(r) => log::info!(
                    "background cores: {} processors of {RESERVED_CORES} performance cores kept for the frame, {} for the pools",
                    r.len(),
                    processors().len() - r.len()
                ),
                None => log::info!("background cores: too few cores to keep {RESERVED_CORES} for the frame"),
            }
            reserved
        })
    }

    /// The calling thread (the main or the render thread) on the reserved
    /// processors, or on any again.
    pub fn keep_current_on_reserved(on: bool) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadSelectedCpuSets};
        static IDS: OnceLock<Vec<u32>> = OnceLock::new();
        let ids = IDS.get_or_init(|| reserved().as_ref().map(|r| r.iter().map(|p| p.id).collect()).unwrap_or_default());
        if ids.is_empty() {
            return;
        }
        let (ptr, len) = if on {
            (ids.as_ptr(), ids.len() as u32)
        } else {
            (std::ptr::null(), 0)
        };
        // SAFETY: the pseudo-handle of the calling thread is always valid;
        // the ids live in a static, `len` of them.
        let ok = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), ptr, len) };
        if ok == 0 {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!(
                    "background cores: the frame's thread could not be kept on its cores ({})",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    /// The CPU set ids the pools run on with `reserve`: every one but the
    /// reserved processors'; none when nothing is reserved.
    fn pool_ids() -> &'static [u32] {
        static IDS: OnceLock<Vec<u32>> = OnceLock::new();
        IDS.get_or_init(|| match reserved() {
            Some(r) => processors().iter().filter(|p| !r.contains(p)).map(|p| p.id).collect(),
            None => Vec::new(),
        })
    }

    /// EcoQoS (execution speed throttled), or back to the system's choice.
    fn set_power_throttling(handle: HANDLE, eco: bool) {
        use windows_sys::Win32::System::Threading::{
            SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
        };
        let mask = if eco { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 };
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: mask,
            StateMask: mask,
        };
        // SAFETY: the handle was opened with THREAD_SET_INFORMATION and is
        // never closed; the state lives for the call, with its size given.
        let ok = unsafe {
            SetThreadInformation(
                handle,
                ThreadPowerThrottling,
                (&raw const state).cast(),
                std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
            )
        };
        if ok == 0 {
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!(
                    "background cores: SetThreadInformation refused ({})",
                    std::io::Error::last_os_error()
                );
            }
        }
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
    fn the_mode_is_the_systems_unless_asked() {
        assert_eq!(BackgroundQos::parse(None), BackgroundQos::Default);
        assert_eq!(BackgroundQos::parse(Some("normal")), BackgroundQos::Default);
        assert_eq!(BackgroundQos::parse(Some(" eco ")), BackgroundQos::Eco);
        assert_eq!(BackgroundQos::parse(Some("alt")), BackgroundQos::Alternate);
        assert_eq!(BackgroundQos::parse(Some("ecores")), BackgroundQos::ECores);
        assert_eq!(BackgroundQos::parse(Some("reserve")), BackgroundQos::Reserve);
        assert_eq!(BackgroundQos::parse(Some("reserve-alt")), BackgroundQos::ReserveAlternate);
        assert!(BackgroundQos::ReserveAlternate.alternates() && BackgroundQos::ReserveAlternate.reserves());
        assert!(!BackgroundQos::Eco.alternates() && !BackgroundQos::Eco.reserves());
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
        let reserved = reserved_processors(&hybrid(), 2).expect("enough cores");
        // cores 2 and 3, both threads of each
        let numbers: Vec<u8> = reserved.iter().map(|p| p.number).collect();
        assert_eq!(numbers, [4, 5, 6, 7]);
        // a processor of one kind keeps its last cores as well
        let even: Vec<Processor> = (0..12).map(|n| cpu(n, n / 2, 0)).collect();
        let numbers: Vec<u8> = reserved_processors(&even, 2)
            .expect("enough cores")
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, [8, 9, 10, 11]);
    }

    #[test]
    fn a_small_processor_keeps_every_core_for_the_pools() {
        let small: Vec<Processor> = (0..10).map(|n| cpu(n, n / 2, 0)).collect();
        assert_eq!(reserved_processors(&small, 2), None, "5 cores: 2 kept would leave 3");
        assert_eq!(reserved_processors(&[], 2), None);
    }
}
