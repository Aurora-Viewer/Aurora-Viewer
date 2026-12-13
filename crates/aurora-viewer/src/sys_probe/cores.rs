//! Hybrid processors (performance and efficiency cores, as on Intel's
//! processors since the 12th generation): which kind of core a thread runs
//! on, and whether the background pools are asked to stay on the
//! efficiency cores.
//!
//! The general walk of 2026-12-13 (an i9-14900K: 8 performance cores with
//! two threads each, 16 efficiency cores) found almost every slow frame at
//! KB while the background pools decoded (`aurora-jobs` at 400 to 1,200 %
//! of a core) and none while they rested. In those frames every lap of the
//! main thread took two to three times its usual time, none of it off the
//! processor. Either the main thread then ran on an efficiency core, or it
//! shared its performance core with a decode on that core's other thread.
//!
//! - The frame profile notes the kind of core each lap of the main thread
//!   ended on ([`on_efficient_core`]: `cores:` in the summary, `e_laps:` in
//!   a `slow frame` line).
//! - AURORA_BACKGROUND_QOS=eco puts the threads of the `aurora-jobs` and
//!   `aurora-j2k` pools on EcoQoS (`SetThreadInformation`,
//!   `ThreadPowerThrottling`). Windows 11 then runs them on the
//!   efficiency cores first, leaving the performance cores to the frame's
//!   threads. `alt` does so two seconds in three (`xmode=old` the third).
//!   EcoQoS also lowers their clock: a decode took two to three times
//!   longer at KB. `ecores` keeps them on the efficiency cores at full
//!   clock instead (`SetThreadSelectedCpuSets`), to compare.
//!
//! Windows only: elsewhere a thread's core kind is not read and the pools
//! keep their threads as they are.

use std::sync::atomic::{AtomicU8, Ordering};

/// AURORA_BACKGROUND_QOS: what the background pools are asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundQos {
    /// As the system decides (the default).
    Default,
    /// EcoQoS: the efficiency cores first.
    Eco,
    /// EcoQoS two seconds in three, the system's choice the third.
    Alternate,
    /// The efficiency cores only, at their full clock (CPU sets).
    ECores,
}

impl BackgroundQos {
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("eco" | "1" | "on") => BackgroundQos::Eco,
            Some("alt") => BackgroundQos::Alternate,
            Some("ecores" | "e-cores") => BackgroundQos::ECores,
            _ => BackgroundQos::Default,
        }
    }

    pub fn from_env() -> Self {
        static MODE: std::sync::OnceLock<BackgroundQos> = std::sync::OnceLock::new();
        *MODE.get_or_init(|| Self::parse(std::env::var("AURORA_BACKGROUND_QOS").ok().as_deref()))
    }
}

const UNSET: u8 = u8::MAX;

/// EcoQoS asked of the background threads (0 or 1), or [`UNSET`] for what
/// AURORA_BACKGROUND_QOS starts with.
static ECO: AtomicU8 = AtomicU8::new(UNSET);

#[cfg_attr(not(windows), allow(dead_code))]
fn eco_wanted() -> bool {
    match ECO.load(Ordering::Relaxed) {
        UNSET => BackgroundQos::from_env() != BackgroundQos::Default,
        v => v == 1,
    }
}

/// Start of a background pool's thread (`aurora-jobs`, `aurora-j2k`): kept
/// to have its quality of service set, and given the one asked now.
/// Nothing when AURORA_BACKGROUND_QOS is not set.
pub fn register_background_thread() {
    if BackgroundQos::from_env() == BackgroundQos::Default {
        return;
    }
    #[cfg(windows)]
    win::register();
}

/// Ask the background threads for EcoQoS, or the system's choice.
pub fn set_background_eco(eco: bool) {
    if ECO.swap(u8::from(eco), Ordering::Relaxed) == u8::from(eco) {
        return;
    }
    #[cfg(windows)]
    win::apply_all(eco);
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

/// The efficiency flag of each logical processor, by processor group and
/// number in the group, from `(group, number, efficiency class)`; `None`
/// when every processor has the same class (not hybrid). Windows gives the
/// efficiency cores the lower class.
#[cfg_attr(not(windows), allow(dead_code))]
fn efficiency_table(processors: &[(u16, u8, u8)]) -> Option<Vec<Vec<bool>>> {
    let best = processors.iter().map(|p| p.2).max()?;
    if processors.iter().all(|p| p.2 == best) {
        return None;
    }
    let mut table: Vec<Vec<bool>> = Vec::new();
    for &(group, number, class) in processors {
        let (group, number) = (usize::from(group), usize::from(number));
        if table.len() <= group {
            table.resize(group + 1, Vec::new());
        }
        let row = &mut table[group];
        if row.len() <= number {
            row.resize(number + 1, false);
        }
        row[number] = class < best;
    }
    Some(table)
}

#[cfg(windows)]
mod win {
    use super::{eco_wanted, efficiency_table};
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
            log::warn!("background quality of service: this thread could not be opened");
            return;
        }
        let mut threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
        // (under the lock: a change of the asked QoS then reaches it too)
        set(handle, eco_wanted());
        if threads.is_empty() {
            log::info!(
                "background quality of service: {:?} (AURORA_BACKGROUND_QOS)",
                super::BackgroundQos::from_env()
            );
        }
        threads.push(handle as usize);
    }

    pub fn apply_all(eco: bool) {
        let threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
        for &handle in threads.iter() {
            set(handle as HANDLE, eco);
        }
    }

    /// The efficiency cores for the thread (EcoQoS, or their CPU sets with
    /// AURORA_BACKGROUND_QOS=ecores), or back to the system's choice.
    fn set(handle: HANDLE, eco: bool) {
        if super::BackgroundQos::from_env() == super::BackgroundQos::ECores {
            set_cpu_sets(handle, eco);
        } else {
            set_power_throttling(handle, eco);
        }
    }

    /// The thread runs on the efficiency cores only (their CPU set ids), or
    /// on any core again.
    fn set_cpu_sets(handle: HANDLE, efficient: bool) {
        use windows_sys::Win32::System::Threading::SetThreadSelectedCpuSets;
        let ids = efficient_ids();
        if ids.is_empty() {
            return;
        }
        let (ptr, len) = if efficient {
            (ids.as_ptr(), ids.len() as u32)
        } else {
            (std::ptr::null(), 0)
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
            let Some(best) = processors.iter().map(|p| p.2).max() else {
                return Vec::new();
            };
            let ids: Vec<u32> = processors.iter().filter(|p| p.2 < best).map(|p| p.3).collect();
            log::info!(
                "background cores: {} efficiency processors kept for the background pools",
                ids.len()
            );
            ids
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
                    "background quality of service: SetThreadInformation refused ({})",
                    std::io::Error::last_os_error()
                );
            }
        }
    }

    pub fn on_efficient_core() -> Option<bool> {
        use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
        use windows_sys::Win32::System::Threading::GetCurrentProcessorNumberEx;
        let table = table().as_ref()?;
        let mut number = PROCESSOR_NUMBER::default();
        // SAFETY: the call only writes the processor number it is given.
        unsafe { GetCurrentProcessorNumberEx(&mut number) };
        table
            .get(usize::from(number.Group))
            .and_then(|row| row.get(usize::from(number.Number)))
            .copied()
    }

    fn table() -> &'static Option<Vec<Vec<bool>>> {
        static TABLE: OnceLock<Option<Vec<Vec<bool>>>> = OnceLock::new();
        TABLE.get_or_init(|| {
            let processors: Vec<(u16, u8, u8)> = processors().iter().map(|p| (p.0, p.1, p.2)).collect();
            let table = efficiency_table(&processors);
            let efficient = processors
                .iter()
                .filter(|p| table.as_ref().is_some_and(|t| t[usize::from(p.0)][usize::from(p.1)]))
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

    /// `(group, number, efficiency class, CPU set id)` of each logical
    /// processor.
    fn processors() -> Vec<(u16, u8, u8, u32)> {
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
                out.push((set.Group, set.LogicalProcessorIndex, set.EfficiencyClass, set.Id));
            }
            at += size;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_the_systems_unless_asked() {
        assert_eq!(BackgroundQos::parse(None), BackgroundQos::Default);
        assert_eq!(BackgroundQos::parse(Some("normal")), BackgroundQos::Default);
        assert_eq!(BackgroundQos::parse(Some(" eco ")), BackgroundQos::Eco);
        assert_eq!(BackgroundQos::parse(Some("alt")), BackgroundQos::Alternate);
        assert_eq!(BackgroundQos::parse(Some("ecores")), BackgroundQos::ECores);
    }

    #[test]
    fn the_efficiency_cores_are_those_of_the_lower_class() {
        // two performance threads (class 1), then two efficiency cores (class 0)
        let table = efficiency_table(&[(0, 0, 1), (0, 1, 1), (0, 2, 0), (0, 3, 0)]).expect("hybrid");
        assert_eq!(table, vec![vec![false, false, true, true]]);
        // a second processor group
        let table = efficiency_table(&[(0, 0, 1), (1, 1, 0)]).expect("hybrid");
        assert_eq!(table, vec![vec![false], vec![false, true]]);
    }

    #[test]
    fn a_processor_of_one_kind_is_not_hybrid() {
        assert_eq!(efficiency_table(&[(0, 0, 0), (0, 1, 0)]), None);
        assert_eq!(efficiency_table(&[]), None);
    }
}
