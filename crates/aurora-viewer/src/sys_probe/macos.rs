//! What macOS knows of the process and the machine, through the Mach and
//! `libproc` calls (the resource monitor and `cpu summary`): the threads
//! with their names and CPU time, the process's memory, the machine's
//! memory and each core's ticks, and the media plugins' processes.
//! Every call is checked: a failed one gives nothing, never a panic.

use super::{ProcessMemory, SystemMemory, ThreadTime};
use std::collections::HashMap;
use std::sync::OnceLock;

// (not declared by `libc`, or declared there as deprecated)
unsafe extern "C" {
    /// The task port, which `mach_task_self()` reads in C.
    #[allow(non_upper_case_globals)]
    static mach_task_self_: libc::mach_port_t;
    fn mach_host_self() -> libc::mach_port_t;
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> libc::kern_return_t;
    fn mach_timebase_info(info: *mut Timebase) -> libc::kern_return_t;
}

/// `mach_timebase_info_data_t`.
#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

/// `TASK_VM_INFO` (mach/task_info.h).
const TASK_VM_INFO: libc::task_flavor_t = 22;

/// `task_vm_info` up to `phys_footprint` (its first revision, macOS 10.11);
/// the kernel fills what the count given covers. Every field after the two
/// `integer_t` falls on 8 bytes, so the C layout matches the header's
/// `#pragma pack(4)`.
#[repr(C)]
#[derive(Default)]
struct TaskVmInfo {
    virtual_size: u64,
    region_count: i32,
    page_size: i32,
    resident_size: u64,
    resident_size_peak: u64,
    device: u64,
    device_peak: u64,
    internal: u64,
    internal_peak: u64,
    external: u64,
    external_peak: u64,
    reusable: u64,
    reusable_peak: u64,
    purgeable_volatile_pmap: u64,
    purgeable_volatile_resident: u64,
    purgeable_volatile_virtual: u64,
    compressed: u64,
    compressed_peak: u64,
    compressed_lifetime: u64,
    /// What Activity Monitor shows as the process's memory.
    phys_footprint: u64,
}

fn task() -> libc::mach_port_t {
    // SAFETY: reads the task port the system set at start, never changed.
    unsafe { mach_task_self_ }
}

/// The host port, asked once: each `mach_host_self` adds a reference to it.
fn host() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: no argument, returns a send right to the host port.
    *HOST.get_or_init(|| unsafe { mach_host_self() })
}

/// The calling thread's system-wide id, the one `task_threads` reports
/// through `THREAD_IDENTIFIER_INFO` (kept to 32 bits, as the ids of the
/// other systems).
pub(super) fn current_thread_id() -> u32 {
    let mut id = 0u64;
    // SAFETY: a null thread means the calling one; the call writes one u64.
    unsafe { libc::pthread_threadid_np(0, &mut id) };
    id as u32
}

/// The process's memory: resident set, its peak, and the physical
/// footprint (what it holds whether resident or compressed: Activity
/// Monitor's figure, and the nearest to Windows' private bytes).
pub(super) fn process_memory() -> Option<ProcessMemory> {
    let mut info = TaskVmInfo::default();
    let mut count = (size_of::<TaskVmInfo>() / size_of::<libc::natural_t>()) as libc::mach_msg_type_number_t;
    // SAFETY: `info` is a TaskVmInfo and `count` its size in natural_t, so
    // the call writes inside it.
    let kr = unsafe { libc::task_info(task(), TASK_VM_INFO, (&raw mut info).cast(), &mut count) };
    if kr != libc::KERN_SUCCESS {
        return None;
    }
    Some(ProcessMemory {
        working_set: info.resident_size,
        peak_working_set: info.resident_size_peak,
        // (a kernel too old for the footprint leaves it at 0)
        private: if info.phys_footprint > 0 {
            info.phys_footprint
        } else {
            info.internal + info.compressed
        },
        page_faults: super::rusage_faults(),
    })
}

/// The machine's memory. Available is what Activity Monitor does not count
/// as used: the RAM minus the apps' memory (anonymous pages that cannot be
/// purged), the wired memory and the compressor's. macOS commits lazily, as
/// Linux: no commit limit (0).
pub(super) fn system_memory() -> Option<SystemMemory> {
    let mut total = 0u64;
    let mut len = size_of::<u64>();
    // SAFETY: the name ends with a zero; the call writes at most `len`
    // bytes into `total`.
    let ok = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut total).cast(), &mut len, std::ptr::null_mut(), 0) };
    if ok != 0 || total == 0 {
        return None;
    }
    // SAFETY: plain-old-data structure, all zeroes is a valid value.
    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: `vm` is a vm_statistics64 and `count` its size in integer_t.
    let kr = unsafe { libc::host_statistics64(host(), libc::HOST_VM_INFO64, (&raw mut vm).cast(), &mut count) };
    if kr != libc::KERN_SUCCESS {
        return None;
    }
    // SAFETY: no pointer, no state changed.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    let used = u64::from(vm.internal_page_count.saturating_sub(vm.purgeable_count))
        + u64::from(vm.wire_count)
        + u64::from(vm.compressor_page_count);
    Some(SystemMemory {
        total,
        available: total.saturating_sub(used.saturating_mul(page)),
        committed: 0,
        commit_limit: 0,
    })
}

/// Every thread of the process now (its name, its CPU time in
/// nanoseconds), the CPU time of the whole process (that of finished
/// threads included), the threads listed whose counters could not be
/// read (a thread gone between the listing and the read, or a transient
/// read failure), and whether the listing itself was complete (false
/// when the task's threads could not be listed or identified).
pub(super) fn read_threads() -> (Vec<ThreadTime>, u64, Vec<u32>, bool) {
    let process = super::process_cpu_ns();
    let mut out = Vec::new();
    let mut unread = Vec::new();
    let mut complete = true;
    let task = task();
    let mut list: libc::thread_act_array_t = std::ptr::null_mut();
    let mut n: libc::mach_msg_type_number_t = 0;
    // SAFETY: the call writes an array of `n` thread ports, which are read
    // here, each released, and the array handed back with vm_deallocate as
    // task_threads asks; the info structures are sized by their counts.
    unsafe {
        if libc::task_threads(task, &mut list, &mut n) != libc::KERN_SUCCESS || list.is_null() {
            return (out, process, unread, false);
        }
        for &port in std::slice::from_raw_parts(list, n as usize) {
            let mut id: libc::thread_identifier_info = std::mem::zeroed();
            let mut id_count = libc::THREAD_IDENTIFIER_INFO_COUNT;
            let mut ext: libc::thread_extended_info = std::mem::zeroed();
            let mut ext_count = libc::THREAD_EXTENDED_INFO_COUNT;
            let named = libc::thread_info(
                port,
                libc::THREAD_IDENTIFIER_INFO as libc::thread_flavor_t,
                (&raw mut id).cast(),
                &mut id_count,
            ) == libc::KERN_SUCCESS;
            let read = named
                && libc::thread_info(
                    port,
                    libc::THREAD_EXTENDED_INFO as libc::thread_flavor_t,
                    (&raw mut ext).cast(),
                    &mut ext_count,
                ) == libc::KERN_SUCCESS;
            mach_port_deallocate(task, port);
            if read {
                out.push(ThreadTime {
                    id: id.thread_id as u32,
                    name: thread_name(&ext.pth_name),
                    cycles: ext.pth_user_time.saturating_add(ext.pth_system_time),
                });
            } else if named {
                unread.push(id.thread_id as u32);
            } else {
                complete = false;
            }
        }
        libc::vm_deallocate(task, list as libc::vm_address_t, n as usize * size_of::<libc::thread_act_t>());
    }
    (out, process, unread, complete)
}

/// A thread's name from the zero-ended bytes the kernel wrote (empty when
/// it has none).
fn thread_name(raw: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = raw.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The machine's (idle, total) ticks and each core's, in core order.
pub(super) fn cpu_ticks() -> Option<((u64, u64), Vec<(u64, u64)>)> {
    let mut cpus: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut count: libc::mach_msg_type_number_t = 0;
    let states = libc::CPU_STATE_MAX as usize;
    let mut cores = Vec::new();
    // SAFETY: the call writes an array of `count` integers, CPU_STATE_MAX
    // per core, read here and handed back with vm_deallocate as
    // host_processor_info asks.
    unsafe {
        if libc::host_processor_info(host(), libc::PROCESSOR_CPU_LOAD_INFO, &mut cpus, &mut info, &mut count) != libc::KERN_SUCCESS
            || info.is_null()
        {
            return None;
        }
        let words = std::slice::from_raw_parts(info, count as usize);
        for ticks in words.chunks_exact(states).take(cpus as usize) {
            // (each counter is unsigned and wraps: read as such)
            let t: Vec<u64> = ticks.iter().map(|&v| u64::from(v as u32)).collect();
            cores.push((t[libc::CPU_STATE_IDLE as usize], t.iter().sum()));
        }
        libc::vm_deallocate(task(), info as libc::vm_address_t, count as usize * size_of::<libc::integer_t>());
    }
    let machine = cores.iter().fold((0, 0), |(i, t), &(ci, ct)| (i + ci, t + ct));
    Some((machine, cores))
}

/// Each of `roots` that still runs, with every process it started.
pub(super) fn process_trees(roots: &[u32]) -> HashMap<u32, Vec<u32>> {
    // SAFETY: a null buffer asks for the number of processes only.
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 {
        return HashMap::new();
    }
    // (room for processes started in between)
    let mut pids = vec![0 as libc::pid_t; n as usize + 64];
    // SAFETY: the buffer holds `pids.len()` pids and its size is given in bytes.
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<libc::pid_t>()) as libc::c_int) };
    if n <= 0 {
        return HashMap::new();
    }
    pids.truncate(n as usize);
    let size = size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    let parents: Vec<(u32, u32)> = pids
        .iter()
        .filter(|&&pid| pid > 0)
        .filter_map(|&pid| {
            // SAFETY: plain-old-data structure, all zeroes is a valid value.
            let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
            // SAFETY: the call writes at most `size` bytes into `info`.
            let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), size) };
            (got == size).then_some((pid as u32, info.pbsi_ppid))
        })
        .collect();
    super::descendants(roots, &parents)
}

/// A child process's CPU time (100 ns, the unit of Windows' process times
/// the sampler counts in) and resident set, None once it has ended.
pub(super) fn child_times(pid: u32) -> Option<(u64, u64)> {
    // SAFETY: plain-old-data structure, all zeroes is a valid value.
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: the call writes at most `size` bytes into `info`.
    let got = unsafe { libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDTASKINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    // the task's times are in Mach time units (not nanoseconds on Apple silicon)
    let ns = mach_to_ns(info.pti_total_user.saturating_add(info.pti_total_system));
    Some((ns / 100, info.pti_resident_size))
}

/// Mach time units to nanoseconds (the timebase is 1/1 on Intel, 125/3 on
/// Apple silicon).
fn mach_to_ns(t: u64) -> u64 {
    static TIMEBASE: OnceLock<(u32, u32)> = OnceLock::new();
    let &(numer, denom) = TIMEBASE.get_or_init(|| {
        let mut tb = Timebase::default();
        // SAFETY: the call writes one mach_timebase_info_data_t.
        let ok = unsafe { mach_timebase_info(&mut tb) } == libc::KERN_SUCCESS;
        if ok && tb.numer > 0 && tb.denom > 0 {
            (tb.numer, tb.denom)
        } else {
            (1, 1)
        }
    });
    (u128::from(t) * u128::from(numer) / u128::from(denom)) as u64
}
