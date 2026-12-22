// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llapp.cpp, llcommon/llapp.h, newview/llappviewerlinux.cpp,
//   llcommon/llwatchdog.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The native stacks on Linux, written as on Windows (crash/native.rs):
//! `module+0xoffset` with each module's build ID, the only form that can be
//! symbolized after the process is gone.
//!
//! A fatal signal (SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT) writes its
//! number, its fault and the stack to the pre-opened `native.txt`, then
//! hands the signal on exactly as before: to the standard library's own
//! handler (its stack overflow message) when there was one, else to the
//! default action, which ends the process with that signal. The handler
//! runs on the thread's alternate signal stack when it has one (the
//! standard library gives one to each of its threads), so a stack overflow
//! is written too. It does not allocate, take application locks or log:
//! only `write`, `fsync`, the unwinder primed at install, and the loader's
//! module list, both under an alarm that ends the process should the crash
//! have happened while the loader was busy. Another thread crashing
//! meanwhile waits for the first one's file.
//!
//! A library can give a fatal signal its own handler well into the session,
//! and leave it there when it is unloaded: [`reclaim`] puts ours back. A
//! fault at an address where nothing is mapped (such a handler, a call
//! through a stale pointer) is written without the unwinder, which would
//! fault there in turn.
//!
//! Legacy Viewer reference: setupBreakpad (indra/newview/llappviewerlinux.cpp),
//! which writes a minidump on the same signals through Breakpad's
//! ExceptionHandler; Aurora writes the module + offset text its Windows
//! reports already use instead (no minidump, nothing sent by itself).

use super::native::{WALK_STARTED, WalkEnd};
use std::ffi::{CStr, c_int, c_void};
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

const FRAMES: usize = 64;
/// The signals that end the process with a crash.
const SIGNALS: [c_int; 5] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT];
/// Seconds the unwinder and the loader's module list may take inside the
/// handler.
const WRITE_ALARM: u32 = 5;
/// How long another thread that crashes meanwhile waits for the first one's
/// file, in 10 ms naps: longer than [`WRITE_ALARM`].
const OTHER_WAIT_NAPS: u32 = 800;

static TRACE: OnceLock<std::fs::File> = OnceLock::new();
/// The thread writing `native.txt`, 0 before the first fatal signal.
static WRITER: AtomicI32 = AtomicI32::new(0);
/// `native.txt` is complete.
static WRITTEN_TRACE: AtomicBool = AtomicBool::new(false);
static OOM: OnceLock<std::fs::File> = OnceLock::new();
static OOM_WRITING: AtomicBool = AtomicBool::new(false);
/// The handlers found at install, one per [`SIGNALS`], handed the signal on.
static PREVIOUS: [OnceLock<libc::sigaction>; SIGNALS.len()] = [const { OnceLock::new() }; SIGNALS.len()];
/// The executable's file name: the loader lists it without one.
static EXE: OnceLock<Name> = OnceLock::new();
/// [`install`] gave the signals to [`on_fatal`]: [`reclaim`] keeps them there.
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// No handler in [`SEEN`]: no handler has this address.
const NO_HANDLER: usize = usize::MAX;
/// The handler other than ours that [`reclaim_lasting`] last found on each
/// of [`SIGNALS`].
static SEEN: [AtomicUsize; SIGNALS.len()] = [const { AtomicUsize::new(NO_HANDLER) }; SIGNALS.len()];
/// The bytes the unwinder may read at an address it has no unwind table
/// for, to tell a signal frame (9 on x86-64, 8 on AArch64).
const PROBE: usize = 16;

pub fn install(dir: &Path) -> anyhow::Result<()> {
    let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("native.txt"))?;
    let _ = TRACE.set(file);
    let oom = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("oom.txt"))?;
    let _ = OOM.set(oom);
    if let Some(name) = std::env::current_exe().ok().as_deref().and_then(Path::file_name) {
        let _ = EXE.set(Name::new(name.as_encoded_bytes()));
    }
    // Once outside any handler: the unwinder and the loader's list resolve
    // their symbols and caches at their first use, which may allocate.
    let mut primer = Vec::new();
    write_stack(&mut primer);
    for (index, &signal) in SIGNALS.iter().enumerate() {
        // SAFETY: plain sigaction calls on zeroed structs we own; the
        // handler only touches static storage and async-signal-safe calls.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            anyhow::ensure!(
                libc::sigaction(signal, std::ptr::null(), &mut old) == 0,
                "cannot read signal {signal}"
            );
            let _ = PREVIOUS[index].set(old);
            anyhow::ensure!(
                libc::sigaction(signal, &ours(), std::ptr::null_mut()) == 0,
                "cannot handle signal {signal}"
            );
        }
    }
    INSTALLED.store(true, Ordering::Release);
    install_snapshot()
}

/// [`on_fatal`] as `sigaction` holds it, on the thread's alternate stack.
fn ours() -> libc::sigaction {
    // SAFETY: a zeroed sigaction is a valid one, and the set is ours.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_fatal as extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) as libc::sighandler_t;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        action
    }
}

/// Puts [`on_fatal`] back on the fatal signals that another handler took
/// since [`install`], and logs what held each one. NVIDIA's shader compiler
/// (libnvidia-gpucomp) gives SIGABRT a handler of its own, an empty
/// function, at its first compile: an abort then left no report, and once
/// the driver was unloaded at exit the signal pointed at unmapped memory,
/// where an abort became a SIGSEGV. Called once the renderer is dropped at
/// exit; the watchdog calls [`reclaim_lasting`] every second.
///
/// The handler found is not kept to be handed the signal: its library can
/// be unloaded at any time. Nothing is done while a crash is being written:
/// the signal is then on another handler on purpose ([`hand_on`]). Not in
/// the Legacy Viewer, which sets its handlers once, at start
/// (LLApp::setupErrorHandling, indra/llcommon/llapp.cpp).
pub fn reclaim() {
    log_taken(&take_back(false));
}

/// [`reclaim`] for a handler that stays: one found at two calls in a row.
/// A library that borrows a signal for an instant (a processor feature
/// probed under a SIGILL handler) has put the previous handler back by the
/// next call, and is left alone.
pub fn reclaim_lasting() {
    log_taken(&take_back(true));
}

fn log_taken(taken: &[(c_int, String)]) {
    for (signal, holder) in taken {
        log::warn!(
            "crash reports: {} had been given another handler ({holder}); ours is back",
            signal_name(*signal).unwrap_or("?")
        );
    }
}

/// The signals given back to [`on_fatal`], each with what held it: a
/// module's file name, or what the signal was left to.
fn take_back(lasting: bool) -> Vec<(c_int, String)> {
    let mut taken = Vec::new();
    if !INSTALLED.load(Ordering::Acquire) || WRITER.load(Ordering::Acquire) != 0 {
        return taken;
    }
    let ours = ours();
    for (index, &signal) in SIGNALS.iter().enumerate() {
        // SAFETY: a plain sigaction call on a zeroed struct we own.
        let held = unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 {
                continue;
            }
            current.sa_sigaction
        };
        if held == ours.sa_sigaction {
            SEEN[index].store(NO_HANDLER, Ordering::Relaxed);
            continue;
        }
        if SEEN[index].swap(held, Ordering::Relaxed) != held && lasting {
            continue;
        }
        // SAFETY: as in `install`.
        if unsafe { libc::sigaction(signal, &ours, std::ptr::null_mut()) } != 0 {
            continue;
        }
        SEEN[index].store(NO_HANDLER, Ordering::Relaxed);
        let holder = match held {
            libc::SIG_DFL => "the default action".to_owned(),
            libc::SIG_IGN => "ignored".to_owned(),
            handler => find(handler).map_or_else(|| "code outside every module".to_owned(), |module| module.name.as_str().to_owned()),
        };
        taken.push((signal, holder));
    }
    taken
}

extern "C" fn on_fatal(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    // SAFETY: no argument; async-signal-safe.
    let me = unsafe { libc::gettid() };
    match WRITER.compare_exchange(0, me, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            if let Some(file) = TRACE.get() {
                // SAFETY: the kernel's records for this handler, handed on unchanged.
                unsafe { write_signal(file, signal, info, context) };
            }
            WRITTEN_TRACE.store(true, Ordering::Release);
        }
        // Another thread crashing meanwhile (a corrupted heap often takes
        // several down) waits for the first one's file: handed on now, its
        // signal would end the process in the middle of it. The first
        // one's own end, or the alarm, ends this one too.
        Err(writer) if writer != me => {
            let nap = libc::timespec {
                tv_sec: 0,
                tv_nsec: 10_000_000,
            };
            for _ in 0..OTHER_WAIT_NAPS {
                if WRITTEN_TRACE.load(Ordering::Acquire) {
                    break;
                }
                // SAFETY: nanosleep is async-signal-safe; the timespec is ours.
                unsafe { libc::nanosleep(&nap, std::ptr::null_mut()) };
            }
        }
        // The writing thread itself again: the standard library's overflow
        // handler, handed the signal, aborts.
        Err(_) => {}
    }
    // SAFETY: the arguments are the ones the kernel gave this handler.
    unsafe { hand_on(signal, info, context) };
}

/// The signal, its fault and the stack, raw then by module. Apart from the
/// handler so that its arrays are off the alternate stack (8 KB) before the
/// signal is handed on: the standard library's overflow handler then aborts,
/// and SIGABRT comes back here on what is left of it.
///
/// # Safety
/// `info` and `context` are null or the live records of an SA_SIGINFO handler.
#[inline(never)]
unsafe fn write_signal(mut file: &std::fs::File, signal: c_int, info: *const libc::siginfo_t, context: *const c_void) {
    // SAFETY: see the function's contract; both are checked for null.
    let (code, address, pc) = unsafe { fault(info, context) };
    let _ = writeln!(
        file,
        "Native signal {signal} ({})\nSignal code: {code}",
        signal_name(signal).unwrap_or("?")
    );
    // Only a fault raised by the processor has an address; a sent signal
    // (abort, kill) carries the sender there.
    if code > 0 {
        let _ = writeln!(file, "Fault address: {address:#x}");
    }
    // The line that says the walk began goes first: should this handler
    // stop before the end line, the report tells.
    let _ = writeln!(file, "{WALK_STARTED}\nNative stack (addresses):");
    let _ = file.sync_all();
    // The unwinder and the module list both go through the loader's list,
    // under its lock: should the crash have happened while another thread
    // held it (loading a library), the alarm's default action ends the
    // process instead of a hang.
    // SAFETY: alarm is async-signal-safe.
    unsafe { libc::alarm(WRITE_ALARM) };
    let mut frames = [0usize; FRAMES];
    // A fault at an address where nothing is mapped (the handler or a
    // callback of a library since unloaded, a call through a stale pointer)
    // is not unwound: with no unwind table for that address, the unwinder
    // reads its instructions to tell a signal frame, faults there in turn,
    // and that second fault ends the process before any stack is written.
    // The stack is then that address and its caller.
    let (count, end) = match pc.filter(|&pc| unmapped(pc)) {
        Some(pc) => {
            let _ = writeln!(file, "Not unwound: nothing is mapped at the faulting instruction");
            frames[0] = pc;
            // SAFETY: the contract of this function.
            let count = match unsafe { caller(context) } {
                Some(caller) => {
                    frames[1] = caller;
                    2
                }
                None => 1,
            };
            (count, WalkEnd::NotUnwound)
        }
        None => {
            let count = capture(&mut frames);
            (count, captured_end(count))
        }
    };
    for (index, address) in frames[..count].iter().enumerate() {
        let _ = writeln!(file, "{index:02}: {address:#x}");
    }
    // The module headers are read once the raw stack is on disk.
    let _ = file.sync_all();
    write_modules(&mut file, &frames[..count], pc);
    let _ = writeln!(file, "{}", end.line());
    let _ = file.sync_all();
    // SAFETY: as above.
    unsafe { libc::alarm(0) };
}

/// The signal code, the faulting address and the faulting instruction: 0
/// after a call through a null pointer, which is then written as a call
/// where nothing is mapped (the address and its caller), not unwound from
/// this handler, whose own frames would be all the stack showed.
///
/// # Safety
/// `info` and `context` are null or the live records of an SA_SIGINFO handler.
unsafe fn fault(info: *const libc::siginfo_t, context: *const c_void) -> (c_int, usize, Option<usize>) {
    // SAFETY: checked for null; si_addr is meaningful for the fault signals
    // and harmless to read for the others.
    let (code, address) = unsafe { info.as_ref().map_or((0, 0), |info| (info.si_code, info.si_addr() as usize)) };
    let context = context.cast::<libc::ucontext_t>();
    // SAFETY: checked for null; the machine context is the interrupted
    // thread's registers.
    #[cfg(target_arch = "x86_64")]
    let pc = unsafe { context.as_ref().map(|c| c.uc_mcontext.gregs[libc::REG_RIP as usize] as usize) };
    // SAFETY: as above.
    #[cfg(target_arch = "aarch64")]
    let pc = unsafe { context.as_ref().map(|c| c.uc_mcontext.pc as usize) };
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let pc = {
        let _ = context;
        None
    };
    (code, address, pc)
}

/// Reads this process's memory through the kernel, which answers an
/// unmapped address with an error where a plain read would fault: the bytes
/// read, fewer than asked when a mapping ends within them, or -1 with the
/// reason in errno when none could be. Async-signal-safe: one system call.
fn read_some(address: usize, into: &mut [u8]) -> isize {
    let local = libc::iovec {
        iov_base: into.as_mut_ptr().cast(),
        iov_len: into.len(),
    };
    let remote = libc::iovec {
        iov_base: address as *mut c_void,
        iov_len: into.len(),
    };
    // SAFETY: the kernel writes at most `into.len()` bytes into `into`, and
    // only reads the other range, with an error if it cannot.
    unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) }
}

/// False when not all of `into` could be read.
fn read(address: usize, into: &mut [u8]) -> bool {
    usize::try_from(read_some(address, into)).is_ok_and(|count| count == into.len())
}

/// Whether nothing is mapped at `address`. errno is this read's only when
/// it failed: one that stops short, where the mapping ends within the bytes
/// the unwinder may read, sets none, and the instruction is then mapped. A
/// read refused for another reason (a sandbox without this system call)
/// tells nothing: the address is taken as mapped too, as before.
fn unmapped(address: usize) -> bool {
    read_some(address, &mut [0; PROBE]) < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
}

/// The return address of the code that jumped where nothing is mapped: no
/// instruction ran there, so it is still where the call left it, on top of
/// the stack on x86-64 and in the link register on AArch64.
///
/// # Safety
/// `context` is null or the live record of an SA_SIGINFO handler.
unsafe fn caller(context: *const c_void) -> Option<usize> {
    let context = context.cast::<libc::ucontext_t>();
    #[cfg(target_arch = "x86_64")]
    let caller = {
        // SAFETY: checked for null; the interrupted thread's registers.
        let sp = unsafe { context.as_ref() }?.uc_mcontext.gregs[libc::REG_RSP as usize] as usize;
        let mut word = [0; size_of::<usize>()];
        read(sp, &mut word).then(|| usize::from_ne_bytes(word))
    };
    // SAFETY: as above.
    #[cfg(target_arch = "aarch64")]
    let caller = unsafe { context.as_ref() }.map(|c| c.uc_mcontext.regs[30] as usize);
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let caller = {
        let _ = context;
        None
    };
    caller.filter(|&caller| caller != 0)
}

/// Gives the signal the handling it had before ours: the standard
/// library's handler when there was one (it prints the stack overflow
/// message and aborts, or restores the default action and returns), else
/// the default action. A fault returns into the faulting instruction, which
/// faults again under it; a signal that was sent (abort, kill) is raised
/// again.
///
/// # Safety
/// The arguments are those of a running SA_SIGINFO handler for `signal`.
unsafe fn hand_on(signal: c_int, info: *mut libc::siginfo_t, context: *mut c_void) {
    let previous = SIGNALS.iter().position(|&s| s == signal).and_then(|index| PREVIOUS[index].get());
    // SAFETY: plain sigaction calls on structs we own; the previous handler
    // is called with the arguments the kernel gave ours, with the ABI its
    // flags declare.
    unsafe {
        let mut default: libc::sigaction = std::mem::zeroed();
        default.sa_sigaction = libc::SIG_DFL;
        let handler = match previous {
            Some(previous) if previous.sa_sigaction != libc::SIG_IGN => {
                libc::sigaction(signal, previous, std::ptr::null_mut());
                previous.sa_sigaction
            }
            _ => {
                libc::sigaction(signal, &default, std::ptr::null_mut());
                libc::SIG_DFL
            }
        };
        if handler != libc::SIG_DFL {
            if previous.is_some_and(|p| p.sa_flags & libc::SA_SIGINFO != 0) {
                let handler: extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) = std::mem::transmute(handler);
                handler(signal, info, context);
            } else {
                let handler: extern "C" fn(c_int) = std::mem::transmute(handler);
                handler(signal);
            }
        }
        if info.as_ref().is_none_or(|info| info.si_code <= 0) {
            // Sent rather than raised by the processor: nothing faults again.
            libc::sigaction(signal, &default, std::ptr::null_mut());
            libc::raise(signal);
        }
    }
}

/// The usual name of a fatal signal.
pub(super) fn signal_name(signal: c_int) -> Option<&'static str> {
    Some(match signal {
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGFPE => "SIGFPE",
        libc::SIGABRT => "SIGABRT",
        _ => return None,
    })
}

/// From the allocator, when an allocation fails: its size and the failing
/// thread's stack, before the standard library aborts. No allocation: the
/// file was opened at start and the stack goes through fixed arrays.
pub fn out_of_memory(size: usize) {
    if let Some(mut file) = OOM.get()
        && !OOM_WRITING.swap(true, Ordering::Relaxed)
    {
        let _ = writeln!(file, "Out of memory: {size} bytes");
        write_stack(&mut file);
        let _ = file.sync_all();
        OOM_WRITING.store(false, Ordering::Relaxed);
    }
}

/// The current thread's stack as module + offset, for a Rust panic.
pub fn write_stack(out: &mut impl Write) {
    let mut frames = [0usize; FRAMES];
    let count = capture(&mut frames);
    // Begun before the frames: a process ended while writing them leaves
    // a stack cut short, not one from a build without the lines.
    let _ = writeln!(out, "{WALK_STARTED}");
    // The first frame is `capture`'s caller, this function.
    write_modules(out, frames[..count].get(1..).unwrap_or(&[]), None);
    let _ = writeln!(out, "{}", captured_end(count).line());
}

/// How a walk of [`capture`] that gave `count` frames ended: it fills
/// the array with its own frame first, which it drops.
fn captured_end(count: usize) -> WalkEnd {
    super::native::captured_end(count + 1, FRAMES, true)
}

/// The calling thread's return addresses, through the unwinder the
/// standard library links (libgcc_s), into a fixed array. From a signal
/// handler it walks through the kernel's signal frame into the interrupted
/// code; the frame that faulted is its exact instruction. Never inlined:
/// its own frame is the first one, dropped.
#[inline(never)]
fn capture(frames: &mut [usize; FRAMES]) -> usize {
    struct Walk<'a> {
        frames: &'a mut [usize; FRAMES],
        count: usize,
    }
    extern "C" fn step(context: *mut c_void, walk: *mut c_void) -> c_int {
        // SAFETY: `walk` is the Walk below, alive for the whole backtrace;
        // the context is the unwinder's own for this callback.
        let walk = unsafe { &mut *walk.cast::<Walk>() };
        if walk.count == FRAMES {
            return URC_END_OF_STACK;
        }
        // SAFETY: as above.
        let ip = unsafe { _Unwind_GetIP(context) };
        if ip == 0 {
            return URC_END_OF_STACK;
        }
        walk.frames[walk.count] = ip;
        walk.count += 1;
        URC_NO_REASON
    }
    let mut walk = Walk { frames, count: 0 };
    // SAFETY: the callback only writes inside the fixed array it is given.
    unsafe { _Unwind_Backtrace(step, (&raw mut walk).cast()) };
    // The first frame is this function.
    let count = walk.count;
    if count > 0 {
        walk.frames.copy_within(1..count, 0);
    }
    count.saturating_sub(1)
}

const URC_NO_REASON: c_int = 0;
const URC_END_OF_STACK: c_int = 5;

unsafe extern "C" {
    fn _Unwind_Backtrace(trace: extern "C" fn(*mut c_void, *mut c_void) -> c_int, argument: *mut c_void) -> c_int;
    fn _Unwind_GetIP(context: *mut c_void) -> usize;
}

/// `name+0xoffset` per frame, the offset being the ELF virtual address
/// (what `addr2line -e <file>` and the symbol files read), then each
/// module's identity. Writes nothing but `out`.
fn write_modules(out: &mut impl Write, frames: &[usize], fault: Option<usize>) {
    // Load biases only: this may run on an alternate signal stack of 8 KB,
    // so each module is looked up again for its identity at the end.
    let mut bases = [0usize; FRAMES + 1];
    let mut known = 0;
    let mut location = |out: &mut dyn Write, address: usize| match find(address) {
        Some(module) => {
            let _ = writeln!(out, "{}+0x{:x}", module.name.as_str(), address - module.bias);
            if known < bases.len() && !bases[..known].contains(&module.bias) {
                bases[known] = module.bias;
                known += 1;
            }
        }
        None => {
            let _ = writeln!(out, "?");
        }
    };
    if let Some(fault) = fault {
        let _ = write!(out, "Fault: ");
        location(out, fault);
    }
    let _ = writeln!(out, "Native stack (modules):");
    for (index, &address) in frames.iter().enumerate() {
        let _ = write!(out, "{index:02}: ");
        location(out, address);
    }
    let _ = writeln!(out, "Modules:");
    for &bias in &bases[..known] {
        let Some(module) = find_by_bias(bias) else { continue };
        let _ = write!(out, "{}", module.name.as_str());
        if let Some(build_id) = module.build_id() {
            write_identity(out, build_id);
        }
        let _ = writeln!(out);
    }
}

/// ` id=<debug id> code=<build ID>`: the debug id symbol files are filed
/// under (the build ID's first 16 bytes read as a GUID, then age 0, as
/// Breakpad's dump_syms names an ELF file), and the build ID itself.
fn write_identity(out: &mut (impl Write + ?Sized), build_id: &[u8]) {
    let mut guid = [0u8; 16];
    let used = build_id.len().min(16);
    guid[..used].copy_from_slice(&build_id[..used]);
    let data1 = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
    let data2 = u16::from_le_bytes([guid[4], guid[5]]);
    let data3 = u16::from_le_bytes([guid[6], guid[7]]);
    let _ = write!(out, " id={data1:08X}{data2:04X}{data3:04X}");
    for byte in &guid[8..] {
        let _ = write!(out, "{byte:02X}");
    }
    let _ = write!(out, "0 code=");
    for byte in build_id.iter().take(32) {
        let _ = write!(out, "{byte:02x}");
    }
}

/// A module file name of the shape the report accepts (`summary.rs`).
#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; 64],
    len: usize,
}

impl Name {
    /// Only the file name, with anything but letters, digits, `_`, `-` and
    /// `.` replaced: a path names the user's folders.
    fn new(path: &[u8]) -> Name {
        let file = &path[path.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1)..];
        let mut name = Name { bytes: [0; 64], len: 0 };
        for &byte in file.iter().take(name.bytes.len()) {
            let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.');
            name.bytes[name.len] = if allowed { byte } else { b'_' };
            name.len += 1;
        }
        name
    }

    fn as_str(&self) -> &str {
        match std::str::from_utf8(&self.bytes[..self.len]) {
            Ok(name) if !name.is_empty() => name,
            _ => "module",
        }
    }
}

struct Module {
    /// The load bias: an address minus it is the ELF virtual address.
    bias: usize,
    name: Name,
    id: [u8; 32],
    id_len: usize,
}

impl Module {
    fn build_id(&self) -> Option<&[u8]> {
        (self.id_len > 0).then(|| &self.id[..self.id_len])
    }
}

/// The loaded module whose segments hold `address`, from the loader's list.
fn find(address: usize) -> Option<Module> {
    search(Target::Address(address))
}

/// The loaded module with this load bias.
fn find_by_bias(bias: usize) -> Option<Module> {
    search(Target::Bias(bias))
}

#[derive(Clone, Copy)]
enum Target {
    Address(usize),
    Bias(usize),
}

fn search(target: Target) -> Option<Module> {
    struct Search {
        target: Target,
        found: Option<Module>,
    }
    unsafe extern "C" fn each(info: *mut libc::dl_phdr_info, _size: usize, search: *mut c_void) -> c_int {
        // SAFETY: the loader passes a live record per module, and `search`
        // is the Search below; program headers and notes lie in the
        // module's mapped segments.
        unsafe {
            let search = &mut *search.cast::<Search>();
            let info = &*info;
            let headers = std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum));
            let bias = info.dlpi_addr as usize;
            let inside = match search.target {
                Target::Bias(wanted) => wanted == bias,
                Target::Address(address) => headers.iter().any(|h| {
                    let start = bias.wrapping_add(h.p_vaddr as usize);
                    h.p_type == libc::PT_LOAD && address >= start && address - start < h.p_memsz as usize
                }),
            };
            if !inside {
                return 0;
            }
            let name = if info.dlpi_name.is_null() {
                &[][..]
            } else {
                CStr::from_ptr(info.dlpi_name).to_bytes()
            };
            let mut module = Module {
                bias,
                // The executable is listed with an empty name.
                name: match (name.is_empty(), EXE.get()) {
                    (true, Some(exe)) => *exe,
                    _ => Name::new(name),
                },
                id: [0; 32],
                id_len: 0,
            };
            for header in headers.iter().filter(|h| h.p_type == libc::PT_NOTE) {
                let notes = std::slice::from_raw_parts(bias.wrapping_add(header.p_vaddr as usize) as *const u8, header.p_memsz as usize);
                if let Some(id) = build_id(notes) {
                    module.id_len = id.len().min(module.id.len());
                    module.id[..module.id_len].copy_from_slice(&id[..module.id_len]);
                    break;
                }
            }
            search.found = Some(module);
            1
        }
    }
    let mut search = Search { target, found: None };
    // SAFETY: the callback only reads the records the loader gives it and
    // writes into `search`.
    unsafe { libc::dl_iterate_phdr(Some(each), (&raw mut search).cast()) };
    search.found
}

/// The GNU build ID in a PT_NOTE segment: notes of `namesz descsz type`,
/// then the name and the descriptor, each padded to 4 bytes.
fn build_id(mut notes: &[u8]) -> Option<&[u8]> {
    const NT_GNU_BUILD_ID: u32 = 3;
    let pad = |n: usize| n.checked_add(3).map(|n| n & !3);
    while notes.len() >= 12 {
        let word = |at: usize| u32::from_ne_bytes([notes[at], notes[at + 1], notes[at + 2], notes[at + 3]]) as usize;
        let (name_size, desc_size, kind) = (word(0), word(4), word(8) as u32);
        let name_end = 12usize.checked_add(pad(name_size)?)?;
        let desc_end = name_end.checked_add(pad(desc_size)?)?;
        if desc_end > notes.len() {
            return None;
        }
        if kind == NT_GNU_BUILD_ID && name_size == 4 && &notes[12..16] == b"GNU\0" && desc_size > 0 {
            return Some(&notes[name_end..name_end + desc_size]);
        }
        notes = &notes[desc_end..];
    }
    None
}

/// Another thread's stack, for a frozen window or a GPU stall: the thread
/// is sent [`snapshot::signal`] (tgkill), whose handler unwinds its own
/// stack into the fixed array below and says so; the asking thread waits
/// for it, then writes the modules itself. A thread held in the kernel
/// (a driver's call that does not return) does not run the handler: no
/// stack then. The Legacy Viewer has no equivalent: its watchdog ends a
/// frozen viewer with a crash dump of the main thread (LLWatchdogTimeout,
/// indra/llcommon/llwatchdog.cpp).
mod snapshot {
    use super::{FRAMES, capture};
    use std::ffi::{c_int, c_void};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    /// The request: its number in the high half, the thread asked in the
    /// low half; 0 when none. [`CLAIMED`] is set by the handler that took
    /// it, before it writes [`FRAMES_OUT`]: an answer that comes after its
    /// request gave up finds another value and writes nothing.
    pub(super) static ASKED: AtomicU64 = AtomicU64::new(0);
    pub(super) const CLAIMED: u64 = 1 << 63;
    pub(super) static FRAMES_OUT: [AtomicUsize; FRAMES] = [const { AtomicUsize::new(0) }; FRAMES];
    /// The frame count plus one once written, 0 before.
    pub(super) static WRITTEN: AtomicUsize = AtomicUsize::new(0);
    /// The handler is ours (`install_snapshot`).
    pub(super) static OWNED: AtomicBool = AtomicBool::new(false);
    /// One request at a time (the watchdog and the GPU stall).
    static ONE: Mutex<u64> = Mutex::new(0);
    /// How long a thread has to answer.
    const ANSWER: Duration = Duration::from_millis(500);

    /// A real-time signal nobody else in the process uses: the
    /// standard library and the C library leave the high ones alone.
    pub fn signal() -> c_int {
        libc::SIGRTMAX() - 2
    }

    /// [`on_snapshot`] as `sigaction` holds it.
    pub(super) fn handler() -> libc::sighandler_t {
        on_snapshot as extern "C" fn(c_int, *mut libc::siginfo_t, *mut c_void) as libc::sighandler_t
    }

    /// The thread goes on once the handler returns: its `errno` is kept.
    extern "C" fn on_snapshot(_signal: c_int, _info: *mut libc::siginfo_t, context: *mut c_void) {
        // SAFETY: the calling thread's errno, which a signal handler may
        // read and write (async-signal-safe).
        let errno = unsafe { *libc::__errno_location() };
        answer(context);
        // SAFETY: as above.
        unsafe { *libc::__errno_location() = errno };
    }

    fn answer(context: *mut c_void) {
        let asked = ASKED.load(Ordering::Acquire);
        // SAFETY: gettid has no argument and is async-signal-safe.
        if asked == 0 || asked & CLAIMED != 0 || asked as u32 as i32 != unsafe { libc::gettid() } {
            return;
        }
        let mut frames = [0usize; FRAMES];
        let count = capture(&mut frames);
        if ASKED
            .compare_exchange(asked, asked | CLAIMED, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        // SAFETY: the kernel's ucontext for this SA_SIGINFO handler.
        let (_, _, pc) = unsafe { super::fault(std::ptr::null(), context) };
        // The handler's frames and the signal trampoline come first: the
        // stack starts at the instruction the thread was interrupted on.
        let start = pc.and_then(|pc| frames[..count].iter().position(|&f| f == pc)).unwrap_or(0);
        for (slot, &frame) in FRAMES_OUT.iter().zip(&frames[start..count]) {
            slot.store(frame, Ordering::Relaxed);
        }
        WRITTEN.store(count - start + 1, Ordering::Release);
    }

    /// The thread's frames, if it answered in time.
    pub fn take(tid: i32) -> Option<Vec<usize>> {
        if !OWNED.load(Ordering::Acquire) || tid <= 0 {
            return None;
        }
        let mut number = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // A library loaded since the start (a driver) may have taken the
        // signal: then sending it would run their handler, not ours.
        // SAFETY: reads the action into a zeroed struct we own.
        let ours = unsafe {
            let mut current: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal(), std::ptr::null(), &mut current) == 0 && current.sa_sigaction == handler()
        };
        if !ours {
            return None;
        }
        *number = (*number + 1) & 0x7FFF_FFFF;
        let asked = (*number << 32) | u64::from(tid as u32);
        WRITTEN.store(0, Ordering::Relaxed);
        ASKED.store(asked, Ordering::Release);
        // SAFETY: a thread of this process, sent a signal whose handler
        // was installed at start.
        let sent = unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, signal()) } == 0;
        if !sent {
            ASKED.store(0, Ordering::Release);
            return None;
        }
        let deadline = Instant::now() + ANSWER;
        let mut count;
        loop {
            count = WRITTEN.load(Ordering::Acquire);
            if count != 0 {
                break;
            }
            if Instant::now() >= deadline {
                // Withdrawn unless its handler has just claimed it, in
                // which case the frames are a few stores away.
                if ASKED.compare_exchange(asked, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                    return None;
                }
                while count == 0 {
                    std::hint::spin_loop();
                    count = WRITTEN.load(Ordering::Acquire);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        ASKED.store(0, Ordering::Release);
        let frames: Vec<usize> = FRAMES_OUT[..count.saturating_sub(1)]
            .iter()
            .map(|f| f.load(Ordering::Relaxed))
            .collect();
        (!frames.is_empty()).then_some(frames)
    }
}

/// Installs the handler that answers [`Thread::write_stack`]; left alone
/// when the signal already has one.
fn install_snapshot() -> anyhow::Result<()> {
    let signal = snapshot::signal();
    // SAFETY: plain sigaction calls on zeroed structs we own; the handler
    // only touches static atomics and async-signal-safe calls.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        anyhow::ensure!(
            libc::sigaction(signal, std::ptr::null(), &mut old) == 0,
            "cannot read signal {signal}"
        );
        // Ours already (a second install), or another's: then no stacks.
        if old.sa_sigaction != libc::SIG_DFL {
            return Ok(());
        }
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = snapshot::handler();
        // No SA_ONSTACK: a snapshot is no stack overflow, and the unwinder
        // it runs has little room on the standard library's 8 KB alternate
        // stack once the kernel's signal frame is on it (about 3.5 KB with
        // AVX-512): the likely cause of the SIGSEGV that ended the test
        // binary now and then on the CI's Linux runners, whose processors
        // differ. The thread's own stack has room to spare.
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        anyhow::ensure!(
            libc::sigaction(signal, &action, std::ptr::null_mut()) == 0,
            "cannot handle signal {signal}"
        );
    }
    snapshot::OWNED.store(true, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// A thread of this process, by its kernel id.
pub struct Thread(i32);

impl Thread {
    pub fn current() -> Option<Thread> {
        // SAFETY: no argument.
        Some(Thread(unsafe { libc::gettid() }))
    }

    pub fn open(id: u32) -> Option<Thread> {
        i32::try_from(id).ok().map(Thread)
    }

    /// Its stack as module + offset; false when it did not answer.
    pub fn write_stack(&self, out: &mut impl Write) -> bool {
        match snapshot::take(self.0) {
            Some(frames) => {
                write_modules(out, &frames, None);
                true
            }
            None => false,
        }
    }
}

/// This process's threads with their names (`aurora-render`…), from
/// `/proc/self/task/<id>/comm` (15 bytes at most).
pub fn named_threads() -> Vec<(u32, String)> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    tasks
        .flatten()
        .filter_map(|task| {
            let id = task.file_name().to_str()?.parse().ok()?;
            let name = std::fs::read_to_string(task.path().join("comm")).ok()?;
            let name = name.trim_end_matches('\n');
            (!name.is_empty()).then(|| (id, name.to_owned()))
        })
        .collect()
}

/// A fault no Rust code can cause: a read of a page mapped without access.
pub fn demo_exception() -> ! {
    // SAFETY: an anonymous mapping of one page with no access; the read of
    // it raises SIGSEGV, which ends this offline test process.
    unsafe {
        let page = libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if page != libc::MAP_FAILED {
            std::ptr::read_volatile(page.cast::<u8>());
        }
    }
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(name: &[u8], kind: u32, desc: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(name.len() as u32).to_ne_bytes());
        out.extend_from_slice(&(desc.len() as u32).to_ne_bytes());
        out.extend_from_slice(&kind.to_ne_bytes());
        out.extend_from_slice(name);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend_from_slice(desc);
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    #[test]
    fn the_build_id_is_found_among_other_notes_and_bad_notes_end_the_search() {
        let id: Vec<u8> = (1..=20).collect();
        let mut notes = note(b"GNU\0", 1, &[0; 16]);
        notes.extend(note(b"stapsdt\0", 3, &[7; 5]));
        notes.extend(note(b"GNU\0", 3, &id));
        assert_eq!(build_id(&notes), Some(&id[..]));
        assert_eq!(build_id(&note(b"GNU\0", 1, &id)), None);
        // A size beyond the segment, then one that would wrap.
        let mut short = note(b"GNU\0", 3, &id);
        short.truncate(20);
        assert_eq!(build_id(&short), None);
        let mut huge = note(b"GNU\0", 3, &id);
        huge[4..8].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert_eq!(build_id(&huge), None);
        assert_eq!(build_id(&[]), None);
    }

    #[test]
    fn the_debug_id_is_the_build_id_read_as_a_guid_as_breakpad_files_it() {
        let id: Vec<u8> = (1..=20).collect();
        let mut out = Vec::new();
        write_identity(&mut out, &id);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            " id=0403020106050807090A0B0C0D0E0F100 code=0102030405060708090a0b0c0d0e0f1011121314"
        );
        // A short build ID is padded to the GUID's 16 bytes.
        let mut out = Vec::new();
        write_identity(&mut out, &[0xAB; 8]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            " id=ABABABABABABABAB00000000000000000 code=abababababababab"
        );
    }

    #[test]
    fn module_names_keep_only_the_file_name_in_the_report_s_alphabet() {
        assert_eq!(Name::new(b"/usr/lib/libvulkan_radeon.so").as_str(), "libvulkan_radeon.so");
        assert_eq!(Name::new(b"/home/Private Name/my viewer").as_str(), "my_viewer");
        assert_eq!(Name::new(b"").as_str(), "module");
        assert_eq!(Name::new(&[b'a'; 100]).as_str().len(), 64);
    }

    #[test]
    fn stacks_are_written_as_module_offsets_with_build_ids() {
        let _ = EXE.set(Name::new(b"aurora_viewer-test"));
        let mut out = Vec::new();
        write_stack(&mut out);
        let text = String::from_utf8(out).unwrap();
        let frames: Vec<_> = text.lines().filter(|line| line.contains("+0x")).collect();
        assert!(frames.len() > 3, "{text}");
        for frame in &frames {
            let offset = frame.rsplit_once("+0x").unwrap().1;
            assert!(u64::from_str_radix(offset, 16).unwrap() < 1 << 32, "{frame}");
        }
        let modules: Vec<_> = text.split_once("Modules:\n").unwrap().1.lines().collect();
        // The test binary itself (listed by the loader without a name) and
        // the C library, each with its build ID.
        let own = modules
            .iter()
            .find(|line| line.starts_with("aurora_viewer-test "))
            .expect("own module");
        assert!(own.contains(" id=") && own.contains(" code="), "{own}");
        assert!(modules.iter().any(|line| line.starts_with("libc.so")), "{text}");
    }

    #[test]
    fn the_fault_location_and_unknown_frames_are_written() {
        // Before the first lookup: a test beside this one that names the
        // binary between two of them would give this stack two names.
        let _ = EXE.set(Name::new(b"aurora_viewer-test"));
        let here = stacks_are_written_as_module_offsets_with_build_ids as *const () as usize;
        let mut out = Vec::new();
        write_modules(&mut out, &[here, 8], Some(here));
        let text = String::from_utf8(out).unwrap();
        let mut lines = text.lines();
        let fault = lines.next().unwrap();
        assert!(fault.starts_with("Fault: ") && fault.contains("+0x"), "{text}");
        assert_eq!(lines.next(), Some("Native stack (modules):"));
        assert_eq!(lines.next(), Some(&*format!("00: {}", &fault["Fault: ".len()..])));
        assert_eq!(lines.next(), Some("01: ?"));
        assert_eq!(text.split_once("Modules:\n").unwrap().1.lines().count(), 1, "{text}");
    }

    #[test]
    fn a_blocked_thread_s_stack_is_read_from_another_thread() {
        install_snapshot().unwrap();
        let _ = EXE.set(Name::new(b"aurora_viewer-test"));
        let (ids, id) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let blocked = std::thread::Builder::new()
            .name("aurora-test-blk".into())
            .spawn(move || {
                // SAFETY: no argument.
                ids.send(unsafe { libc::gettid() }).unwrap();
                let _ = wait.recv();
            })
            .unwrap();
        let id = id.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut out = Vec::new();
        assert!(Thread(id).write_stack(&mut out));
        assert!(named_threads().contains(&(id as u32, "aurora-test-blk".into())));
        // The thread goes on after it: its wait was only interrupted.
        release.send(()).unwrap();
        blocked.join().unwrap();
        let text = String::from_utf8(out).unwrap();
        let frames: Vec<_> = text.lines().filter(|line| line.contains("+0x")).collect();
        // From the wait in the C library down to the thread's start, through
        // this test binary's own code, without the handler's frames.
        assert!(frames.len() > 4, "{text}");
        assert!(frames[0].contains("libc.so"), "{text}");
        assert!(frames.iter().any(|f| f.contains("aurora_viewer-test")), "{text}");
        // A thread that does not exist answers nothing.
        assert!(!Thread(i32::MAX).write_stack(&mut Vec::new()));
    }

    #[test]
    fn a_thread_with_the_smallest_alternate_stack_still_answers() {
        install_snapshot().unwrap();
        let _ = EXE.set(Name::new(b"aurora_viewer-test"));
        let (ids, id) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let blocked = std::thread::Builder::new()
            .name("aurora-test-alt".into())
            .spawn(move || {
                // The smallest alternate stack the kernel takes, above a
                // guard page: a handler run on it would fault in the guard.
                // SAFETY: plain queries and a private anonymous mapping we
                // own, given back after the thread's old stack is restored.
                unsafe {
                    let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
                    let least = (libc::getauxval(libc::AT_MINSIGSTKSZ) as usize).max(libc::MINSIGSTKSZ);
                    let size = least.div_ceil(page) * page;
                    let base = libc::mmap(
                        std::ptr::null_mut(),
                        page + size,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                        -1,
                        0,
                    );
                    assert_ne!(base, libc::MAP_FAILED);
                    assert_eq!(libc::mprotect(base, page, libc::PROT_NONE), 0);
                    let small = libc::stack_t {
                        ss_sp: base.cast::<u8>().add(page).cast(),
                        ss_flags: 0,
                        ss_size: size,
                    };
                    let mut old: libc::stack_t = std::mem::zeroed();
                    assert_eq!(libc::sigaltstack(&small, &mut old), 0);
                    ids.send(libc::gettid()).unwrap();
                    let _ = wait.recv();
                    assert_eq!(libc::sigaltstack(&old, std::ptr::null_mut()), 0);
                    libc::munmap(base, page + size);
                }
            })
            .unwrap();
        let id = id.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut out = Vec::new();
        assert!(Thread(id).write_stack(&mut out));
        release.send(()).unwrap();
        blocked.join().unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.lines().filter(|line| line.contains("+0x")).count() > 4, "{text}");
    }

    /// A page that was mapped and no longer is.
    fn unmapped_page() -> usize {
        // SAFETY: a private anonymous page of our own, given back at once.
        unsafe {
            let page = libc::mmap(
                std::ptr::null_mut(),
                4096,
                libc::PROT_READ,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            assert_ne!(page, libc::MAP_FAILED);
            assert_eq!(libc::munmap(page, 4096), 0);
            page as usize
        }
    }

    #[test]
    fn an_unmapped_address_is_told_from_a_mapped_one() {
        let here = [7u8; PROBE];
        assert!(!unmapped(here.as_ptr() as usize));
        assert!(!unmapped(an_unmapped_address_is_told_from_a_mapped_one as *const () as usize));
        // The second page of the address space, which no mapping may take
        // (vm.mmap_min_addr): a page given back could be another test's by now.
        assert!(unmapped(4096));
        let mut word = [0; 8];
        assert!(read(here.as_ptr() as usize, &mut word));
        assert_eq!(word, [7; 8]);
    }

    #[test]
    fn an_instruction_at_the_end_of_a_mapping_is_mapped() {
        // SAFETY: two private anonymous pages of our own, the second closed
        // to reads and kept, where a hole could be another test's by now.
        let (pages, page) = unsafe {
            let page = usize::try_from(libc::sysconf(libc::_SC_PAGESIZE)).unwrap();
            let pages = libc::mmap(
                std::ptr::null_mut(),
                2 * page,
                libc::PROT_READ,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            assert_ne!(pages, libc::MAP_FAILED);
            assert_eq!(libc::mprotect(pages.byte_add(page), page, libc::PROT_NONE), 0);
            (pages, page)
        };
        let last = pages as usize + page - PROBE / 2;
        // An earlier call of this thread left EFAULT in errno.
        assert!(unmapped(4096));
        assert_eq!(read_some(last, &mut [0; PROBE]), (PROBE / 2) as isize);
        assert!(!unmapped(last));
        assert!(!read(last, &mut [0; PROBE]));
        assert!(unmapped(last + PROBE / 2));
        // SAFETY: the two pages mapped above.
        assert_eq!(unsafe { libc::munmap(pages, 2 * page) }, 0);
    }

    /// The fatal signals belong to the whole process, and these tests end
    /// it with one: each runs again, alone, in a test process of its own,
    /// which gets the session folder in this variable.
    const ALONE: &str = "AURORA_TEST_CRASH_ALONE";

    /// Runs the test `name` of this module alone, to its end by a signal;
    /// the signal, what the process printed and its `native.txt`.
    fn crash_alone(name: &str) -> (Option<c_int>, String, String) {
        use std::os::unix::process::ExitStatusExt;
        let dir = std::env::temp_dir().join(format!("aurora-crash-linux-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        // the name libtest gives the test: its path without the crate
        let path = format!("{}::{name}", module_path!());
        let test = path.split_once("::").map_or(&*path, |(_, rest)| rest);
        let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([test, "--exact", "--test-threads=1", "--nocapture"])
            .env(ALONE, &dir)
            .output()
            .expect("the test binary starts");
        let printed = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        let native = std::fs::read_to_string(dir.join("native.txt")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        (run.status.signal(), printed, native)
    }

    /// The crash handler on a folder of its own, in a process that leaves
    /// no core file: the crash is the test.
    fn install_alone(dir: &std::ffi::OsStr) {
        // SAFETY: a plain flag of this process.
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
        install(Path::new(dir)).unwrap();
    }

    /// A call to `address`, where nothing is mapped, written without the
    /// unwinder: the address, in no module, then the test that called it.
    fn assert_written_without_the_unwinder(test: &str, address: impl FnOnce() -> usize) {
        let Some(dir) = std::env::var_os(ALONE) else {
            let (signal, printed, native) = crash_alone(test);
            assert_eq!(signal, Some(libc::SIGSEGV), "{printed}");
            let mut lines = native.lines();
            assert_eq!(lines.next(), Some("Native signal 11 (SIGSEGV)"), "{native}");
            assert!(native.contains("\nNot unwound: "), "{native}");
            let frames = native.split_once("Native stack (modules):\n").expect("the stack by module").1;
            let mut frames = frames.lines();
            assert_eq!(frames.next(), Some("00: ?"), "{native}");
            assert!(
                frames
                    .next()
                    .is_some_and(|f| f.starts_with("01: aurora_viewer") && f.contains("+0x")),
                "{native}"
            );
            assert_eq!(frames.next(), Some("Modules:"), "{native}");
            return;
        };
        install_alone(&dir);
        // SAFETY: `address` gives an unmapped page or 0, where no code is.
        unsafe { crate::crash::call_nowhere(address()) };
    }

    #[test]
    fn a_jump_where_nothing_is_mapped_is_written_without_the_unwinder() {
        assert_written_without_the_unwinder("a_jump_where_nothing_is_mapped_is_written_without_the_unwinder", unmapped_page);
    }

    #[test]
    fn a_call_through_a_null_pointer_is_written_without_the_unwinder() {
        assert_written_without_the_unwinder("a_call_through_a_null_pointer_is_written_without_the_unwinder", || 0);
    }

    /// The `Stack walk:` lines of a `native.txt`.
    fn walk_lines(native: &str) -> Vec<&str> {
        native.lines().filter(|line| line.starts_with("Stack walk: ")).collect()
    }

    /// The report's `Stack walk` row for a `native.txt`.
    fn published(native: &str) -> Option<&'static str> {
        crate::crash::summary::published_walk(native)
    }

    /// A fault where nothing is mapped is not unwound past its caller,
    /// and its report says the walk stopped there on purpose.
    #[test]
    fn a_stack_not_unwound_says_it_stopped_early() {
        const TEST: &str = "a_stack_not_unwound_says_it_stopped_early";
        let Some(dir) = std::env::var_os(ALONE) else {
            let (signal, printed, native) = crash_alone(TEST);
            assert_eq!(signal, Some(libc::SIGSEGV), "{printed}");
            assert_eq!(walk_lines(&native), [WALK_STARTED, WalkEnd::NotUnwound.line()], "{native}");
            assert!(native.contains("\nStack walk: started\nNative stack (addresses):\n"), "{native}");
            assert!(native.ends_with("\nStack walk: stopped early (not unwound)\n"), "{native}");
            assert_eq!(published(&native), Some("stopped early: not unwound past the caller"));
            // The same file, had the handler stopped before its end line.
            let cut = &native[..native.rfind("Stack walk: stopped").unwrap()];
            assert_eq!(published(cut), Some("cut short: the crash handler stopped while writing it"));
            return;
        };
        install_alone(&dir);
        // SAFETY: nothing is mapped at 0.
        unsafe { crate::crash::call_nowhere(0) };
    }

    /// An abort is unwound to the thread's start: its report says the
    /// walk began, then finished.
    #[test]
    fn an_unwound_stack_says_it_finished() {
        const TEST: &str = "an_unwound_stack_says_it_finished";
        let Some(dir) = std::env::var_os(ALONE) else {
            let (signal, printed, native) = crash_alone(TEST);
            assert_eq!(signal, Some(libc::SIGABRT), "{printed}");
            assert_eq!(walk_lines(&native), [WALK_STARTED, WalkEnd::Finished.line()], "{native}");
            assert!(native.ends_with("\nStack walk: finished\n"), "{native}");
            assert_eq!(published(&native), Some("finished"));
            let cut = &native[..native.rfind("Stack walk: finished").unwrap()];
            assert_eq!(published(cut), Some("cut short: the crash handler stopped while writing it"));
            return;
        };
        install_alone(&dir);
        std::process::abort();
    }

    #[test]
    fn a_panic_s_stack_says_its_walk_began_and_ended() {
        let mut out = Vec::new();
        write_stack(&mut out);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("Stack walk: started\nNative stack (modules):\n"), "{text}");
        assert!(text.ends_with("\nStack walk: finished\n"), "{text}");
        assert_eq!(text.matches("Stack walk: ").count(), 2, "{text}");
    }

    #[test]
    fn a_full_capture_may_have_frames_left() {
        assert_eq!(captured_end(0), WalkEnd::Finished);
        assert_eq!(captured_end(FRAMES - 2), WalkEnd::Finished);
        assert_eq!(captured_end(FRAMES - 1), WalkEnd::Limit);
    }

    #[test]
    fn a_signal_given_another_handler_comes_back_and_an_abort_is_written() {
        extern "C" fn quiet(_signal: c_int) {}
        let Some(dir) = std::env::var_os(ALONE) else {
            let (signal, printed, native) = crash_alone("a_signal_given_another_handler_comes_back_and_an_abort_is_written");
            assert_eq!(signal, Some(libc::SIGABRT), "{printed}");
            assert_eq!(native.lines().next(), Some("Native signal 6 (SIGABRT)"), "{native}");
            assert!(native.contains("\nNative stack (modules):\n00: aurora_viewer"), "{native}");
            return;
        };
        install_alone(&dir);
        assert!(take_back(false).is_empty() && take_back(true).is_empty());
        let take = || {
            // SAFETY: a handler that does nothing, as the driver's.
            unsafe { libc::signal(libc::SIGABRT, quiet as extern "C" fn(c_int) as libc::sighandler_t) };
        };
        // A handler that stays is taken back at the second look, with the
        // module it is in (this test binary).
        take();
        assert!(take_back(true).is_empty());
        let taken = take_back(true);
        assert!(
            matches!(&taken[..], [(libc::SIGABRT, holder)] if holder.starts_with("aurora_viewer")),
            "{taken:?}"
        );
        assert!(take_back(true).is_empty());
        // One that was put back in between is left alone.
        take();
        assert!(take_back(true).is_empty());
        // SAFETY: plain sigaction calls on structs we own.
        unsafe { libc::sigaction(libc::SIGABRT, &ours(), std::ptr::null_mut()) };
        assert!(take_back(true).is_empty());
        take();
        assert!(take_back(true).is_empty());
        // At exit, at once; a signal left to its default action too.
        assert_eq!(take_back(false).len(), 1);
        // SAFETY: as above.
        unsafe { libc::signal(libc::SIGFPE, libc::SIG_DFL) };
        assert_eq!(take_back(false), [(libc::SIGFPE, "the default action".to_owned())]);
        take();
        reclaim();
        std::process::abort();
    }

    #[test]
    fn signal_names_are_the_fatal_ones() {
        for signal in SIGNALS {
            assert!(signal_name(signal).is_some());
        }
        assert_eq!(signal_name(libc::SIGTERM), None);
    }
}
