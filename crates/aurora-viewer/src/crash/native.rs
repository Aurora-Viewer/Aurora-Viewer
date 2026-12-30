// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcommon/llapp.cpp, llcommon/llapp.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Small platform boundary: wait on the actual process, not a reused PID.
//! The native exception hook only writes to a pre-opened file; it does not
//! start processes, take application locks, initialize symbols or use the GPU.

#[cfg(windows)]
mod platform {
    use super::WalkEnd;
    #[cfg(target_arch = "x86_64")]
    use super::{frame_end, step_end};
    use std::ffi::c_void;
    use std::io::Write;
    use std::path::Path;
    use std::sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    };
    #[cfg(target_arch = "x86_64")]
    use windows_sys::Win32::System::{
        Diagnostics::Debug::{
            CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, IMAGE_RUNTIME_FUNCTION_ENTRY, RtlLookupFunctionEntry, RtlVirtualUnwind,
            UNW_FLAG_NHANDLER,
        },
        Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
            PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
        },
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM},
        System::{
            Diagnostics::Debug::{
                AddVectoredExceptionHandler, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_EXECUTE_HANDLER, EXCEPTION_POINTERS,
                IMAGE_DEBUG_DIRECTORY, IMAGE_DEBUG_TYPE_CODEVIEW, IMAGE_DIRECTORY_ENTRY_DEBUG, IMAGE_NT_HEADERS64,
                IMAGE_NT_OPTIONAL_HDR64_MAGIC, RaiseException, RtlCaptureStackBackTrace, RtlPcToFileHeader, SetUnhandledExceptionFilter,
            },
            LibraryLoader::GetModuleHandleW,
            Threading::{
                GetCurrentProcess, GetCurrentThreadId, GetExitCodeProcess, GetProcessTimes, INFINITE, OpenProcess, OpenThread,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
                THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME, WaitForSingleObject,
            },
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, IsHungAppWindow, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
            QS_ALLINPUT, RegisterClassW, TranslateMessage, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
        },
    };

    static TRACE: OnceLock<std::fs::File> = OnceLock::new();
    static WRITING: AtomicBool = AtomicBool::new(false);
    static OOM: OnceLock<std::fs::File> = OnceLock::new();
    const STATUS_STACK_OVERFLOW: i32 = 0xC000_00FDu32 as i32;
    const FRAMES: usize = 64;

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: this wrapper exclusively owns the handle from OpenProcess.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(pid: u32) -> Option<Process> {
        // SAFETY: no borrowed pointers; access is limited to waiting / metadata.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null()).then_some(Process(handle))
    }

    fn started(handle: HANDLE) -> u64 {
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: handle is live; all output pointers refer to local FILETIMEs.
        if unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
            return 0;
        }
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)
    }

    pub fn current_process_started() -> u64 {
        // SAFETY: the pseudo-handle needs no close and is valid in this process.
        started(unsafe { GetCurrentProcess() })
    }

    pub fn is_alive(pid: u32, creation: u64) -> bool {
        let Some(process) = open(pid) else { return false };
        // SAFETY: Process owns a valid handle; this is a nonblocking query.
        started(process.0) == creation && unsafe { WaitForSingleObject(process.0, 0) } != WAIT_OBJECT_0
    }

    pub fn identifies(_creation: u64) -> bool {
        true
    }

    pub fn watch(dir: &Path, record: &super::super::Record) -> anyhow::Result<()> {
        let process = open(record.pid).ok_or_else(|| anyhow::anyhow!("cannot open viewer process"))?;
        if started(process.0) != record.process_started {
            return super::super::show_once(dir);
        }
        std::fs::write(dir.join("watching"), [])?;
        anyhow::ensure!(wait_for_exit(dir, &process), "cannot wait for viewer");
        let mut code = 1;
        // SAFETY: valid process handle and output pointer.
        anyhow::ensure!(unsafe { GetExitCodeProcess(process.0, &mut code) } != 0, "cannot query viewer exit");
        let report = super::super::should_report(dir, code);
        let claim = (report && super::super::killed_by_test_harness(dir, code)).then(|| super::super::claim_quiet_end(dir));
        match claim {
            // An automated test's own end: removed.
            Some(Ok(())) => super::super::remove_quiet_end(dir),
            // Another viewer's recovery claimed it first: its window shows
            // it, files intact. A claim that cannot be written for another
            // reason hands it to nobody: reported as usual, below.
            Some(Err(error)) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            _ if report
                && !super::super::ended_by_update(dir, code, || {
                    aurora_updater::install::ended_by_update(super::super::UPDATE_ROLLBACK_WAIT)
                }) =>
            {
                super::super::preserve(dir, code)?;
                super::super::show_once(dir)?;
            }
            // The viewer has exited and closed its files. This directory is
            // the validated UUID session supplied by our own parent only.
            _ => super::super::gpu_pass_kept::remove_session(dir, &super::super::root()),
        }
        Ok(())
    }

    static ENDING: OnceLock<std::path::PathBuf> = OnceLock::new();

    /// Waits for the viewer while a hidden window hears Windows end the
    /// session: the viewer is then stopped by the system, not crashed, and
    /// the `system-ending` marker keeps that from being reported.
    fn wait_for_exit(dir: &Path, process: &Process) -> bool {
        let _ = ENDING.set(dir.to_owned());
        let class: Vec<u16> = "AuroraCrashWatch\0".encode_utf16().collect();
        // SAFETY: the class name lives until the end of this function, the
        // window procedure only touches static storage, and every message
        // structure is a local the calls fill.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(session_end),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            // A hidden top-level window (not message-only): only those
            // receive the end-of-session broadcast.
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if window.is_null() {
                return WaitForSingleObject(process.0, INFINITE) == WAIT_OBJECT_0;
            }
            loop {
                match MsgWaitForMultipleObjects(1, &process.0, 0, INFINITE, QS_ALLINPUT) {
                    WAIT_OBJECT_0 => return true,
                    r if r == WAIT_OBJECT_0 + 1 => {
                        let mut msg: MSG = std::mem::zeroed();
                        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    _ => return false,
                }
            }
        }
    }

    unsafe extern "system" fn session_end(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => 1,
            // Only a confirmed end: another program may cancel the query.
            WM_ENDSESSION => {
                if wparam != 0
                    && let Some(dir) = ENDING.get()
                {
                    let _ = std::fs::write(dir.join("system-ending"), []);
                }
                0
            }
            // SAFETY: the arguments are the ones Windows gave this procedure.
            _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
    }

    /// The stack of another thread of this process, as module + offsets,
    /// for a window that stopped answering. The thread is suspended only
    /// while its registers are read and its frames unwound into a fixed
    /// array: no allocation, lock or log meanwhile (it may hold the heap's
    /// or the logger's). Every frame is checked to stay inside the stack
    /// the thread had when suspended, so a damaged stack ends the walk
    /// instead of faulting here.
    #[cfg(target_arch = "x86_64")]
    pub fn write_thread_stack(out: &mut impl Write, thread: HANDLE) -> bool {
        let mut addresses = [std::ptr::null_mut::<c_void>(); FRAMES];
        let mut count = 0;
        let mut end = WalkEnd::Finished;
        // SAFETY: the thread is a live thread of this process whose handle
        // has the suspend and context rights; it is resumed on every path
        // below, and its stack does not change while it is suspended.
        unsafe {
            if SuspendThread(thread) == u32::MAX {
                return false;
            }
            let mut context = Aligned(std::mem::zeroed());
            context.0.ContextFlags = CONTEXT_FULL_AMD64;
            if GetThreadContext(thread, &mut context.0) != 0 {
                let mut walk = Walk::new(&mut context.0, false);
                for (slot, address) in addresses.iter_mut().zip(walk.by_ref()) {
                    *slot = address;
                    count += 1;
                }
                end = walk.end();
            }
            ResumeThread(thread);
        }
        if count == 0 {
            return false;
        }
        write_modules(out, &addresses[..count], None);
        let _ = writeln!(out, "{}", end.line());
        true
    }

    /// A `CONTEXT` where `GetThreadContext` and `RtlVirtualUnwind` want it.
    #[cfg(target_arch = "x86_64")]
    #[repr(C, align(16))]
    struct Aligned(CONTEXT);

    /// A walk down the stack the registers of `context` stand on, one
    /// frame per `next`, from its instruction on. Every frame is checked
    /// to stay inside the committed, readable stack region `context`
    /// started in, so a damaged stack ends the walk instead of faulting
    /// here. An address with no unwind table (a leaf function) is left
    /// through the return address on top of the stack. A frame is unwound
    /// only when the next one is asked for: what the walk has given can be
    /// written before anything more is read.
    ///
    /// `from_fault`: the first address is a fault where no code ran (0 for
    /// a call through a null pointer). It is left through the top of the
    /// stack, never through an unwind table, which a stale one could
    /// name. Its caller must be a return address: code of a module, just
    /// after a call instruction; anything else on top (data, a stale
    /// value: the fault was not reached by a call) ends the walk there.
    /// So does the first later address in no module: what is read from
    /// there on is no caller, and an unwind table read against it could
    /// fault here.
    #[cfg(target_arch = "x86_64")]
    struct Walk<'a> {
        context: &'a mut CONTEXT,
        bottom: u64,
        top: u64,
        count: usize,
        from_fault: bool,
        /// Why the walk ended, once it has.
        end: Option<WalkEnd>,
    }

    #[cfg(target_arch = "x86_64")]
    impl<'a> Walk<'a> {
        /// # Safety
        /// `context` holds the registers of a thread of this process whose
        /// stack stays mapped and unchanged during the walk: suspended, or
        /// the current thread, its own frames below `context`'s.
        unsafe fn new(context: &'a mut CONTEXT, from_fault: bool) -> Self {
            // SAFETY: VirtualQuery only fills the struct it is given.
            let mut region: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: as above; any address may be asked about.
            let found = unsafe { VirtualQuery(context.Rsp as *const c_void, &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
            let (bottom, top) = if found && region.State == MEM_COMMIT && region.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 {
                (
                    region.BaseAddress as u64,
                    (region.BaseAddress as u64).saturating_add(region.RegionSize as u64),
                )
            } else {
                (0, 0)
            };
            Walk {
                context,
                bottom,
                top,
                count: 0,
                from_fault,
                end: None,
            }
        }

        /// How the walk ended, once it gave its frames into an array:
        /// still going means the array is full.
        fn end(&self) -> WalkEnd {
            self.end.unwrap_or(WalkEnd::Limit)
        }

        /// Leaves the frame last given for its caller's, or says why the
        /// walk ends there.
        fn step(&mut self) -> Option<WalkEnd> {
            let rsp = self.context.Rsp;
            // SAFETY: the contract of `new`: the stack is mapped and
            // unchanged. Its top is read only where `next` checked it lies
            // inside the stack region when it gave the frame; a frame
            // register the unwind will read is unwound from only once
            // `frame_bases_inside` checked it lies there too; and the unwind
            // calls read the loaded images' unwind tables and code.
            unsafe {
                let mut base = 0u64;
                let entry = if self.from_fault && self.count == 1 {
                    std::ptr::null_mut()
                } else {
                    RtlLookupFunctionEntry(self.context.Rip, &mut base, std::ptr::null_mut())
                };
                if entry.is_null() {
                    // A leaf function, or the fault: the return address is on top.
                    self.context.Rip = std::ptr::read_unaligned(self.context.Rsp as *const u64);
                    self.context.Rsp += 8;
                } else {
                    if !self.frame_bases_inside(base, entry) {
                        return Some(WalkEnd::FrameCheck);
                    }
                    let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        base,
                        self.context.Rip,
                        entry,
                        self.context,
                        &mut data,
                        &mut frame,
                        std::ptr::null_mut(),
                    );
                }
            }
            step_end(rsp, self.context.Rsp)
        }

        /// Whether every frame base the unwind of `entry` can start from
        /// lies inside the stack region. A function that sets a frame
        /// register (`UWOP_SET_FPREG`) is unwound from that register, not
        /// from `Rsp`, which is all `next` checked: `RtlVirtualUnwind`
        /// reads there. Each `UNWIND_INFO` of the entry's chain is looked
        /// at, since the register can be set in the prolog of the function
        /// a chained entry continues. Only the registers the unwind reads
        /// from `Rip` are checked: inside the function's own prolog, its
        /// register only once the instruction that sets it ran
        /// (`sets_the_frame_register`); in the tail of an epilog, none
        /// (`in_an_epilog_tail`). There the register can still hold the
        /// caller's value: a thread sampled anywhere, or a function that
        /// calls `__chkstk` in its prolog.
        ///
        /// # Safety
        /// `entry` is what `RtlLookupFunctionEntry` returned for `Rip` in
        /// the image at `base`: its unwind data and its code lie in that
        /// image.
        unsafe fn frame_bases_inside(&self, base: u64, entry: *const IMAGE_RUNTIME_FUNCTION_ENTRY) -> bool {
            const UNW_FLAG_CHAININFO: u8 = 0x4;
            // SAFETY: the contract above.
            let (begin, end, unwind) = unsafe { ((*entry).BeginAddress, (*entry).EndAddress, (*entry).Anonymous.UnwindData) };
            let rip = self.context.Rip;
            let Some(offset) = rip.checked_sub(base + u64::from(begin)) else {
                return true;
            };
            let mut info = base + u64::from(unwind);
            // SAFETY: the entry's `UNWIND_INFO`, in the image, as
            // `RtlVirtualUnwind` reads it: version and flags, prolog size,
            // code count, frame register and offset, then the codes.
            let [_, prolog, count, _] = unsafe { std::ptr::read_unaligned(info as *const [u8; 4]) };
            let in_prolog = offset < u64::from(prolog);
            if !in_prolog && count > 0 {
                let length = usize::try_from((base + u64::from(end)).saturating_sub(rip)).unwrap_or(0);
                // SAFETY: the function's code from `Rip` to its end, in the
                // image, which `RtlVirtualUnwind` reads for an epilog too.
                if super::in_an_epilog_tail(unsafe { std::slice::from_raw_parts(rip as *const u8, length) }, offset) {
                    return true;
                }
            }
            // SAFETY: as above; the codes follow the four header bytes.
            let mut read = !in_prolog
                || super::sets_the_frame_register(
                    unsafe { std::slice::from_raw_parts((info + 4) as *const u8, 2 * usize::from(count)) },
                    offset,
                );
            // A chain longer than this is no compiler's: stop reading it.
            for _ in 0..32 {
                // SAFETY: an `UNWIND_INFO` of the image, as above.
                let [flags, _, codes, frame] = unsafe { std::ptr::read_unaligned(info as *const [u8; 4]) };
                if read
                    && let Some(at) = frame_base(frame, &*self.context)
                    && !(at >= self.bottom && at.checked_add(8).is_some_and(|end| end <= self.top))
                {
                    return false;
                }
                // The codes of the entries a chain continues are all undone.
                read = true;
                if (flags >> 3) & UNW_FLAG_CHAININFO == 0 {
                    return true;
                }
                let chained = info + chained_entry_offset(codes);
                // SAFETY: a chained `UNWIND_INFO` ends with the entry it
                // continues, in the same image.
                info = base + u64::from(unsafe { (*(chained as *const IMAGE_RUNTIME_FUNCTION_ENTRY)).Anonymous.UnwindData });
            }
            false
        }
    }

    #[cfg(target_arch = "x86_64")]
    impl Iterator for Walk<'_> {
        type Item = *mut c_void;

        fn next(&mut self) -> Option<*mut c_void> {
            if self.end.is_some() {
                return None;
            }
            if self.count > 0
                && let Some(end) = self.step()
            {
                self.end = Some(end);
                return None;
            }
            let (rip, rsp) = (self.context.Rip, self.context.Rsp);
            let address = rip as *mut c_void;
            let inside = rsp >= self.bottom && rsp.checked_add(8).is_some_and(|end| end <= self.top);
            let frame = match (self.from_fault, self.count) {
                (true, 0) => true,
                (true, 1) => returns_from_call(address),
                (true, _) => module_base(address) != 0,
                (false, _) => rip != 0,
            };
            if let Some(end) = frame_end(self.from_fault, self.count, rip, frame, inside) {
                self.end = Some(end);
                return None;
            }
            self.count += 1;
            Some(address)
        }
    }

    /// Where the chained entry of an `UNWIND_INFO` with `codes` unwind codes
    /// starts, from its first byte: after the four header bytes and the
    /// two-byte codes, padded to an even count. Counted in `u64`, since 255
    /// codes round up to 256.
    #[cfg(target_arch = "x86_64")]
    fn chained_entry_offset(codes: u8) -> u64 {
        4 + 2 * u64::from(codes).next_multiple_of(2)
    }

    /// The frame base an `UNWIND_INFO` whose fourth byte is `frame` unwinds
    /// from: its frame register (the low four bits, 0 for none), less 16
    /// times its frame offset (the high four).
    #[cfg(target_arch = "x86_64")]
    fn frame_base(frame: u8, context: &CONTEXT) -> Option<u64> {
        let register = match frame & 0x0f {
            0 => return None,
            1 => context.Rcx,
            2 => context.Rdx,
            3 => context.Rbx,
            4 => context.Rsp,
            5 => context.Rbp,
            6 => context.Rsi,
            7 => context.Rdi,
            8 => context.R8,
            9 => context.R9,
            10 => context.R10,
            11 => context.R11,
            12 => context.R12,
            13 => context.R13,
            14 => context.R14,
            _ => context.R15,
        };
        Some(register.wrapping_sub(16 * u64::from(frame >> 4)))
    }

    /// Whether `address` can be where a call returns: readable code of a
    /// loaded module, whose seven bytes before end with a call instruction.
    #[cfg(target_arch = "x86_64")]
    fn returns_from_call(address: *mut c_void) -> bool {
        let readable_code = |at: usize| {
            // SAFETY: VirtualQuery only fills the struct it is given.
            let mut region: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: as above; any address may be asked about.
            let found = unsafe { VirtualQuery(at as *const c_void, &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
            let readable = PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
            found && region.State == MEM_COMMIT && region.Protect & readable != 0 && region.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
        };
        let module = module_base(address);
        let Some(start) = (address as usize).checked_sub(7) else {
            return false;
        };
        module != 0
            && module_base(start as *mut c_void) == module
            && readable_code(start)
            && readable_code(address as usize - 1)
            // SAFETY: the seven bytes are readable code of one loaded
            // module, checked above at both ends.
            && super::ends_a_call(unsafe { std::ptr::read_unaligned(start as *const [u8; 7]) })
    }

    /// This process's threads with their names (`aurora-render`…), for
    /// the freeze report; a thread without a name is skipped.
    pub fn named_threads() -> Vec<(u32, String)> {
        use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, LocalFree};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetThreadDescription, THREAD_QUERY_LIMITED_INFORMATION};
        let mut out = Vec::new();
        // SAFETY: every handle opened here is closed before returning, the
        // entry is sized as the snapshot calls expect, and the description
        // the system allocates is read to its zero then freed with LocalFree.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
                return out;
            }
            let own = GetCurrentProcessId();
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == own {
                    let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, entry.th32ThreadID);
                    if !handle.is_null() {
                        let mut text = std::ptr::null_mut();
                        if GetThreadDescription(handle, &mut text) >= 0 && !text.is_null() {
                            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                            let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
                            LocalFree(text.cast());
                            if !name.is_empty() {
                                out.push((entry.th32ThreadID, name));
                            }
                        }
                        CloseHandle(handle);
                    }
                }
                more = Thread32Next(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        out
    }

    /// A handle to a thread with the rights the freeze report needs.
    pub struct Thread(HANDLE);
    impl Drop for Thread {
        fn drop(&mut self) {
            // SAFETY: this wrapper exclusively owns the handle.
            unsafe { CloseHandle(self.0) };
        }
    }
    // SAFETY: a thread handle is a kernel object reference, usable from any thread.
    unsafe impl Send for Thread {}

    impl Thread {
        pub fn current() -> Option<Thread> {
            // SAFETY: no argument, no state changed.
            Self::open(unsafe { GetCurrentThreadId() })
        }

        pub fn open(id: u32) -> Option<Thread> {
            // SAFETY: no borrowed pointers; the rights asked are those of
            // `write_thread_stack`.
            let handle = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, id) };
            (!handle.is_null()).then_some(Thread(handle))
        }

        pub fn write_stack(&self, out: &mut impl Write) -> bool {
            #[cfg(target_arch = "x86_64")]
            return write_thread_stack(out, self.0);
            #[cfg(not(target_arch = "x86_64"))]
            {
                let _ = out;
                false
            }
        }
    }

    /// Whether Windows considers the window hung: no message taken from its
    /// queue for 5 seconds, the test behind "Not responding".
    pub fn window_hung(window: usize) -> bool {
        // SAFETY: a stale handle only makes the call answer false.
        unsafe { IsHungAppWindow(window as HWND) != 0 }
    }

    /// When Windows last started (Unix seconds), from its uptime.
    pub fn boot_unix() -> Option<u64> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        // SAFETY: no argument.
        let up = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000;
        now.checked_sub(up)
    }

    pub fn install(dir: &Path) -> anyhow::Result<()> {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("native.txt"))?;
        let _ = TRACE.set(file);
        let oom = super::open_oom(dir)?;
        let _ = OOM.set(oom);
        // SAFETY: both callbacks have the ABI Windows expects and only touch
        // static storage that lives until the process ends.
        unsafe {
            SetUnhandledExceptionFilter(Some(exception));
            // First in line: by the time the unhandled filter would run, the
            // standard library's own handler has used part of the little
            // stack the overflowed thread has left.
            AddVectoredExceptionHandler(1, Some(overflow));
        }
        Ok(())
    }

    /// A stack overflow is written as soon as it is raised, on the stack
    /// Windows keeps for it (the standard library asks 20 KB per thread,
    /// `SetThreadStackGuarantee`), then left to end the process as before.
    unsafe extern "system" fn overflow(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows supplies live records for the callback's duration.
        let code = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()).map(|r| r.ExceptionCode) };
        if code == Some(STATUS_STACK_OVERFLOW) {
            // SAFETY: the same live pointers, handed on unchanged.
            unsafe { write_exception(info) };
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    unsafe extern "system" fn exception(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the pointers Windows gave this filter, handed on unchanged.
        unsafe { write_exception(info) };
        EXCEPTION_EXECUTE_HANDLER
    }

    /// The exception's code, fault and stack into `native.txt`, once.
    ///
    /// # Safety
    /// `info` is null or the live record Windows passes an exception handler.
    unsafe fn write_exception(info: *const EXCEPTION_POINTERS) {
        if !WRITING.swap(true, Ordering::Relaxed) && !info.is_null() {
            // SAFETY: Windows supplies live exception/context records for the
            // duration of the callback. Check the nested pointer before use.
            let record = unsafe { (*info).ExceptionRecord };
            if let Some(mut file) = TRACE.get()
                && !record.is_null()
            {
                // SAFETY: checked above; formatting only writes to a File and
                // uses fixed stack storage, with no application/logger locks.
                let record = unsafe { &*record };
                // The line that says the walk began goes first: should
                // this filter stop before the end line, the report tells.
                let _ = writeln!(
                    file,
                    "Native exception 0x{:08X}\nFault address: {:p}\n{}\nNative stack (addresses):",
                    record.ExceptionCode as u32,
                    record.ExceptionAddress,
                    super::WALK_STARTED
                );
                let mut addresses = [std::ptr::null_mut(); FRAMES];
                let fault = record.ExceptionAddress;
                // The frames already written, raw and by module, before
                // the walk read on: the fault and its caller, or none.
                let mut early = 0;
                // SAFETY: the records Windows gave this filter, checked above.
                let (count, end) = unsafe {
                    exception_stack(info, fault, &mut addresses, &mut |frames| {
                        write_stack_part(file, frames, 0, Some(fault));
                        early = frames.len();
                    })
                };
                if early == 0 || count > early {
                    write_stack_part(file, &addresses[..count], early, (early == 0).then_some(fault));
                }
                let _ = writeln!(file, "{}", end.line());
                let _ = file.sync_all();
            }
        }
    }

    /// The frames of `frames` from `from` on into the crash file, raw
    /// addresses first, then by module, as the summary reads them, then
    /// put on disk. The module headers are read once the raw addresses are
    /// on disk: a fault while reading them only loses the module names.
    fn write_stack_part(mut file: &std::fs::File, frames: &[*mut c_void], from: usize, fault: Option<*mut c_void>) {
        for (index, address) in frames.iter().enumerate().skip(from) {
            let _ = writeln!(file, "{index:02}: {:p}", *address);
        }
        let _ = file.sync_all();
        write_modules_from(&mut file, frames, from, fault);
        let _ = file.sync_all();
    }

    /// The stack of an exception, from the code that raised it on. Mostly
    /// as `RtlCaptureStackBackTrace` walks it from this filter: its own
    /// frames, Windows' dispatch, then the fault and its callers (the
    /// report drops what is above the fault). A fault where no code can run
    /// (a call through a stale or null pointer, into a library since
    /// unloaded)
    /// stops that walk at the fault, which has no unwind table: the stack
    /// would show this filter alone. It is then unwound from the registers
    /// Windows saved at the fault: the address, then its caller, from the
    /// return address the call left on top of the stack (no instruction
    /// ran there), and on down through the caller's callers, as the Linux
    /// handler names the caller (crash/linux.rs, `caller`). The fault and
    /// its caller go to `written` before the walk reads further: an unwind
    /// table read against a damaged stack can fault here, which then loses
    /// only the frames below. Returns how many frames are in `addresses`,
    /// and how the walk ended.
    ///
    /// # Safety
    /// `info` is the live, non-null record Windows passes an exception
    /// handler for an exception raised on this thread, at `fault`.
    unsafe fn exception_stack(
        info: *const EXCEPTION_POINTERS,
        fault: *mut c_void,
        addresses: &mut [*mut c_void; FRAMES],
        written: &mut dyn FnMut(&[*mut c_void]),
    ) -> (usize, WalkEnd) {
        #[cfg(target_arch = "x86_64")]
        if module_base(fault) == 0 && !runnable(fault) {
            // SAFETY: the contract of this function; the context record is
            // checked for null, and the faulting frames lie above this
            // filter's on the same stack, unchanged while it runs.
            let walked = unsafe {
                (*info)
                    .ContextRecord
                    .as_ref()
                    .map(|context| unwind_from_fault(context, addresses, written))
            };
            if let Some(walked @ (1.., _)) = walked {
                return walked;
            }
        }
        let _ = (info, fault, written);
        // SAFETY: addresses has room for all 64 frames; hash is optional.
        let count =
            usize::from(unsafe { RtlCaptureStackBackTrace(0, addresses.len() as u32, addresses.as_mut_ptr(), std::ptr::null_mut()) });
        (count, system_walk_end(&addresses[..count]))
    }

    /// `exception_stack`'s walk from the fault, apart so that its copy of
    /// the registers (1.2 KB) is not on the stack of every exception: a
    /// stack overflow is written on the little Windows keeps for it. The
    /// walk ends before the first frame after the fault that is in no
    /// module either. When the first after it is no return address, the
    /// fault was not reached by a call (a jump, a return to a damaged
    /// address): with the fault alone to show, 0 is returned and the stack
    /// is walked from this filter, as before, which the triage tells apart
    /// by version. A jump made where nothing was pushed since a call (a
    /// tail call) leaves that call's return address on top: the function
    /// that made that call is then named as the caller, as on Linux.
    /// With a caller, the fault and the caller go to `written` before the
    /// caller is unwound. Returns the frame count and how the walk ended.
    ///
    /// # Safety
    /// As `Walk::new`, for the thread whose registers `context` holds.
    #[cfg(target_arch = "x86_64")]
    #[inline(never)]
    unsafe fn unwind_from_fault(
        context: &CONTEXT,
        addresses: &mut [*mut c_void; FRAMES],
        written: &mut dyn FnMut(&[*mut c_void]),
    ) -> (usize, WalkEnd) {
        let mut copy = Aligned(*context);
        // SAFETY: the contract of this function.
        let mut walk = unsafe { Walk::new(&mut copy.0, true) };
        let mut count = 0;
        for address in walk.by_ref().take(2) {
            addresses[count] = address;
            count += 1;
        }
        if count < 2 {
            return (0, walk.end());
        }
        written(&addresses[..2]);
        for (slot, address) in addresses[2..].iter_mut().zip(walk.by_ref()) {
            *slot = address;
            count += 1;
        }
        (count, walk.end())
    }

    /// Whether code can run at `address`: committed memory that may be
    /// executed. Code outside every module that did run (a hook's
    /// trampoline, generated code) has moved the stack since its call, so
    /// its top is no return address; the stack is then walked from this
    /// filter, as for any fault.
    #[cfg(target_arch = "x86_64")]
    fn runnable(address: *mut c_void) -> bool {
        // SAFETY: VirtualQuery only fills the struct it is given.
        let mut region: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: as above; any address may be asked about.
        let found = unsafe { VirtualQuery(address, &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
        let executable = PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
        found && region.State == MEM_COMMIT && region.Protect & executable != 0 && region.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
    }

    /// From the allocator, when an allocation fails: its size and the
    /// failing thread's stack, before the standard library aborts the
    /// process (a fast fail no handler sees). No allocation here: the file
    /// was opened at start and the stack goes through fixed arrays. An
    /// allocation that fails without ending the process (`try_reserve`)
    /// writes it too; the report only uses it for a fast fail (summary.rs).
    pub fn out_of_memory(size: usize, waited_ms: u32) {
        if let Some(mut file) = OOM.get() {
            let counts = crate::allocator::refused::counts();
            super::keep_oom_short(file);
            super::write_oom_head(&mut file, size, waited_ms, counts);
            write_stack(&mut file);
            let _ = file.sync_all();
        }
    }

    /// The current thread's stack as module + offset, for a Rust panic.
    pub fn write_stack(out: &mut impl Write) {
        let mut addresses = [std::ptr::null_mut(); FRAMES];
        // SAFETY: addresses has room for all 64 frames; hash is optional.
        let count =
            usize::from(unsafe { RtlCaptureStackBackTrace(1, addresses.len() as u32, addresses.as_mut_ptr(), std::ptr::null_mut()) });
        // Begun before the frames: a process ended while writing them
        // leaves a stack cut short, not one from a build without the lines.
        let _ = writeln!(out, "{}", super::WALK_STARTED);
        write_modules(out, &addresses[..count], None);
        let _ = writeln!(out, "{}", system_walk_end(&addresses[..count]).line());
    }

    /// How a walk of `RtlCaptureStackBackTrace` that gave `frames` ended.
    fn system_walk_end(frames: &[*mut c_void]) -> WalkEnd {
        super::captured_end(frames.len(), FRAMES, frames.last().is_none_or(|&last| module_base(last) != 0))
    }

    /// Raw addresses change with ASLR at every launch: only module + offset,
    /// with each module's PDB identity, can be symbolized once the process
    /// is gone. No allocation, no loader lock, no symbol engine: this runs
    /// inside the exception filter.
    pub(super) fn write_modules(out: &mut impl Write, frames: &[*mut c_void], fault: Option<*mut c_void>) {
        write_modules_from(out, frames, 0, fault);
    }

    /// As `write_modules`, for the frames of `frames` from `from` on, whose
    /// first `from` are already written with their modules: numbered on
    /// from there, each module listed once across both. The crash summary
    /// reads the two sections as one stack.
    fn write_modules_from(out: &mut impl Write, frames: &[*mut c_void], from: usize, fault: Option<*mut c_void>) {
        let mut bases = [0usize; FRAMES + 1];
        let mut known = 0;
        // Lists `base` once; returns how many are listed.
        let mut seen = |base: usize| {
            if base != 0 && !bases[..known].contains(&base) && known < bases.len() {
                bases[known] = base;
                known += 1;
            }
            known
        };
        let mut listed = 0;
        for &address in frames.iter().take(from) {
            listed = seen(module_base(address));
        }
        if let Some(fault) = fault {
            let _ = write!(out, "Fault: ");
            seen(write_location(out, fault));
        }
        let _ = writeln!(out, "Native stack (modules):");
        for (index, &address) in frames.iter().enumerate().skip(from) {
            let _ = write!(out, "{index:02}: ");
            seen(write_location(out, address));
        }
        let _ = writeln!(out, "Modules:");
        for &base in &bases[listed..known] {
            // SAFETY: base came from RtlPcToFileHeader for a frame of this
            // process; a module on the stack is not unloaded under it.
            let Some(module) = (unsafe { Module::read(base) }) else { continue };
            let _ = write!(out, "{}", module.name());
            if let Some(guid) = module.guid {
                let data1 = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
                let data2 = u16::from_le_bytes([guid[4], guid[5]]);
                let data3 = u16::from_le_bytes([guid[6], guid[7]]);
                let _ = write!(out, " id={data1:08X}{data2:04X}{data3:04X}");
                for byte in &guid[8..] {
                    let _ = write!(out, "{byte:02X}");
                }
                let _ = write!(out, "{:X}", module.age);
            }
            // Code id, as symbol servers key the binary itself.
            let _ = writeln!(out, " code={:08X}{:x}", module.stamp, module.size);
        }
    }

    /// Writes `name+0xoffset` (or `?` outside any module) and a line end;
    /// returns the module base, 0 when unknown.
    fn write_location(out: &mut impl Write, address: *mut c_void) -> usize {
        let base = module_base(address);
        // SAFETY: a non-null base is the start of an image mapped here.
        match (base != 0).then(|| unsafe { Module::read(base) }).flatten() {
            Some(module) => {
                let _ = writeln!(out, "{}+0x{:x}", module.name(), address as usize - base);
                base
            }
            None => {
                let _ = writeln!(out, "?");
                0
            }
        }
    }

    /// The base of the module `address` lies in, 0 in none.
    fn module_base(address: *mut c_void) -> usize {
        let mut base = std::ptr::null_mut();
        // SAFETY: a lookup in the loader's inverted function table, the one
        // exception dispatch itself has just used to reach this filter.
        unsafe { RtlPcToFileHeader(address, &mut base) };
        base as usize
    }

    struct Module {
        size: u32,
        stamp: u32,
        // CodeView (RSDS) signature and age: the key of the module's PDB and
        // of the symbol files made from it.
        guid: Option<[u8; 16]>,
        age: u32,
        name: [u8; 64],
        len: usize,
    }

    impl Module {
        fn name(&self) -> &str {
            match std::str::from_utf8(&self.name[..self.len]) {
                Ok(name) if !name.is_empty() => name,
                _ => "module",
            }
        }

        /// Reads the PE headers and the CodeView record where the loader
        /// mapped them, without opening the file.
        ///
        /// # Safety
        /// `base` is the start of an image mapped in this process: its first
        /// page and every range inside SizeOfImage that the headers name are
        /// readable.
        unsafe fn read(base: usize) -> Option<Module> {
            const PAGE: usize = 4096;
            let at = |offset: usize| (base + offset) as *const u8;
            // SAFETY: the headers' first page is readable (see above).
            let nt = unsafe {
                if std::ptr::read_unaligned(at(0).cast::<u16>()) != 0x5A4D {
                    return None;
                }
                std::ptr::read_unaligned(at(0x3C).cast::<u32>()) as usize
            };
            if nt + size_of::<IMAGE_NT_HEADERS64>() > PAGE {
                return None;
            }
            // SAFETY: bounded to the first page just above.
            let headers = unsafe { std::ptr::read_unaligned(at(nt).cast::<IMAGE_NT_HEADERS64>()) };
            let optional = headers.OptionalHeader;
            if headers.Signature != 0x4550 || optional.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC {
                return None;
            }
            let size = optional.SizeOfImage as usize;
            let mut module = Module {
                size: optional.SizeOfImage,
                stamp: headers.FileHeader.TimeDateStamp,
                guid: None,
                age: 0,
                name: [0; 64],
                len: 0,
            };
            let index = IMAGE_DIRECTORY_ENTRY_DEBUG as usize;
            if optional.NumberOfRvaAndSizes as usize <= index {
                return Some(module);
            }
            let directory = optional.DataDirectory[index];
            let (start, length) = (directory.VirtualAddress as usize, directory.Size as usize);
            if start == 0 || start + length > size {
                return Some(module);
            }
            let entry = size_of::<IMAGE_DEBUG_DIRECTORY>();
            for i in 0..(length / entry).min(16) {
                // SAFETY: inside the debug directory, itself inside the image.
                let debug = unsafe { std::ptr::read_unaligned(at(start + i * entry).cast::<IMAGE_DEBUG_DIRECTORY>()) };
                let (data, length) = (debug.AddressOfRawData as usize, debug.SizeOfData as usize);
                if debug.Type != IMAGE_DEBUG_TYPE_CODEVIEW || data == 0 || length < 24 || data + length > size {
                    continue;
                }
                // SAFETY: the CodeView record lies inside the image (checked).
                let record = unsafe { std::slice::from_raw_parts(at(data), length) };
                if &record[..4] != b"RSDS" {
                    continue;
                }
                module.guid = record[4..20].try_into().ok();
                module.age = u32::from_le_bytes([record[20], record[21], record[22], record[23]]);
                let path = &record[24..];
                let path = &path[..path.iter().position(|&b| b == 0).unwrap_or(path.len())];
                // Only the file name: a local build's PDB path names the
                // developer's folders.
                let file = &path[path.iter().rposition(|&b| b == b'\\' || b == b'/').map_or(0, |i| i + 1)..];
                let stem = match file.len().checked_sub(4) {
                    Some(dot) if file[dot..].eq_ignore_ascii_case(b".pdb") => &file[..dot],
                    _ => file,
                };
                for &byte in stem.iter().take(module.name.len()) {
                    let allowed = byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.');
                    module.name[module.len] = if allowed { byte } else { b'_' };
                    module.len += 1;
                }
                break;
            }
            Some(module)
        }
    }

    pub fn demo_exception() -> ! {
        // SAFETY: an intentional, noncontinuable SEH exception in the offline
        // test process; no invalid Rust pointer / undefined behavior involved.
        unsafe { RaiseException(0xE0424155, 1, 0, std::ptr::null()) };
        std::process::abort()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn modules(text: &str) -> Vec<&str> {
            text.split_once("Modules:\n")
                .map(|(_, list)| list.lines().collect())
                .unwrap_or_default()
        }

        #[cfg(target_arch = "x86_64")]
        #[test]
        fn the_frame_base_is_the_frame_register_less_its_offset() {
            // SAFETY: CONTEXT is plain data; all zeros is a valid value.
            let mut context: CONTEXT = unsafe { std::mem::zeroed() };
            context.Rbp = 0x1000;
            context.R13 = 0x2000;
            assert_eq!(frame_base(0x00, &context), None);
            assert_eq!(frame_base(0x05, &context), Some(0x1000));
            assert_eq!(frame_base(0x25, &context), Some(0x1000 - 0x20));
            assert_eq!(frame_base(0xFD, &context), Some(0x2000 - 0xF0));
        }

        #[cfg(target_arch = "x86_64")]
        #[test]
        fn the_chained_entry_follows_the_codes_padded_to_an_even_count() {
            assert_eq!(chained_entry_offset(0), 4);
            assert_eq!(chained_entry_offset(1), 8);
            assert_eq!(chained_entry_offset(2), 8);
            assert_eq!(chained_entry_offset(255), 4 + 2 * 256);
        }

        #[test]
        fn stacks_are_written_as_module_offsets_with_symbol_identities() {
            let mut out = Vec::new();
            write_stack(&mut out);
            let text = String::from_utf8(out).unwrap();
            let frames: Vec<_> = text.lines().filter(|line| line.contains("+0x")).collect();
            assert!(frames.len() > 3, "{text}");
            // Offsets inside their module, never absolute addresses: those
            // differ at every launch.
            for frame in &frames {
                let offset = frame.rsplit_once("+0x").unwrap().1;
                assert!(u64::from_str_radix(offset, 16).unwrap() < 1 << 32, "{frame}");
            }
            let modules = modules(&text);
            assert!(modules.iter().any(|line| line.starts_with("ntdll ")), "{text}");
            // This test binary has a PDB: GUID (32 hex digits) and age.
            let own = modules.iter().find(|line| line.starts_with("aurora_viewer")).expect("own module");
            let id = own.split(' ').find_map(|part| part.strip_prefix("id=")).expect("debug id");
            assert!(id.len() >= 33 && id.chars().all(|c| c.is_ascii_hexdigit()), "{own}");
            assert!(own.contains(" code="), "{own}");
        }

        #[test]
        fn the_fault_location_and_unknown_frames_are_written() {
            let here = stacks_are_written_as_module_offsets_with_symbol_identities as *mut c_void;
            let mut out = Vec::new();
            write_modules(&mut out, &[here, std::ptr::null_mut()], Some(here));
            let text = String::from_utf8(out).unwrap();
            let mut lines = text.lines();
            let fault = lines.next().unwrap();
            assert!(fault.starts_with("Fault: aurora_viewer") && fault.contains("+0x"), "{text}");
            assert_eq!(lines.next(), Some("Native stack (modules):"));
            assert_eq!(lines.next(), Some(&*format!("00: {}", &fault["Fault: ".len()..])));
            assert_eq!(lines.next(), Some("01: ?"));
            assert_eq!(modules(&text).len(), 1, "{text}");
        }

        /// The exception filter belongs to the whole process, and the tests
        /// below end it: each runs again, alone, in a test process of its
        /// own, which gets the session folder in this variable.
        const ALONE: &str = "AURORA_TEST_CRASH_ALONE";

        /// Runs `test` of this module again, alone, in a test process of
        /// its own whose crash handler writes into a new session folder:
        /// its exit code, what it printed, and its `native.txt`.
        #[cfg(target_arch = "x86_64")]
        fn crash_alone(test: &str) -> (Option<u32>, String, String) {
            let dir = std::env::temp_dir().join(format!("aurora-crash-windows-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            // the name libtest gives the test: its path without the crate
            let path = format!("{}::{test}", module_path!());
            let test = path.split_once("::").map_or(&*path, |(_, rest)| rest);
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([test, "--exact", "--test-threads=1", "--nocapture"])
                .env(ALONE, &dir)
                .output()
                .expect("the test binary starts");
            let native = std::fs::read_to_string(dir.join("native.txt")).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&dir);
            let printed = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
            (run.status.code().map(|code| code as u32), printed, native)
        }

        /// The stack by module of a `native.txt`, across every section of
        /// it (the fault and its caller are written apart, before the rest).
        #[cfg(target_arch = "x86_64")]
        fn stack_by_module(native: &str) -> Vec<&str> {
            let mut frames = Vec::new();
            let mut inside = false;
            for line in native.lines() {
                match line {
                    "Native stack (modules):" => inside = true,
                    "Modules:" => inside = false,
                    _ if inside => frames.push(line),
                    _ => {}
                }
            }
            frames
        }

        /// The raw addresses of a `native.txt`, across every part of it.
        #[cfg(target_arch = "x86_64")]
        fn raw_addresses(native: &str) -> Vec<&str> {
            native
                .lines()
                .filter(|line| {
                    line.split_once(": ")
                        .is_some_and(|(index, rest)| index.len() == 2 && rest.starts_with("0x"))
                })
                .collect()
        }

        /// A call to `address`, where no code is, written as an access
        /// violation in no module whose stack is the address, then the
        /// test that called it and its callers: not this filter nor
        /// Windows' dispatch.
        #[cfg(target_arch = "x86_64")]
        fn assert_written_with_its_caller(test: &str, address: usize) {
            if let Some(dir) = std::env::var_os(ALONE) {
                install(Path::new(&dir)).unwrap();
                // SAFETY: the callers pass 0 and 0x1000, in the first 64 KB
                // of the address space, which are never mapped.
                unsafe { crate::crash::call_nowhere(address) };
            }
            let (code, printed, native) = crash_alone(test);
            assert_eq!(code, Some(0xC000_0005), "{printed}");
            assert!(native.starts_with("Native exception 0xC0000005\n"), "{native}");
            assert!(native.contains("\nFault: ?\n"), "{native}");
            let frames = stack_by_module(&native);
            assert_eq!(frames.first(), Some(&"00: ?"), "{native}");
            assert!(
                frames
                    .get(1)
                    .is_some_and(|f| f.starts_with("01: aurora_viewer") && f.contains("+0x")),
                "{native}"
            );
            // On down through libtest to the thread's start.
            assert!(frames.len() > 4, "{native}");
            // The fault and its caller are written, raw and by module,
            // before the frames below: each frame once, numbered in order.
            let first = native.split_once("Modules:\n").expect("the first module list").0;
            assert_eq!(stack_by_module(first).len(), 2, "{native}");
            let addresses = raw_addresses(&native);
            assert_eq!(addresses.len(), frames.len(), "{native}");
            for (index, (raw, frame)) in addresses.iter().zip(&frames).enumerate() {
                assert!(raw.starts_with(&format!("{index:02}: 0x")), "{native}");
                assert!(frame.starts_with(&format!("{index:02}: ")), "{native}");
            }
            // Each module once, across the two lists.
            let mut modules = Vec::new();
            let mut inside = false;
            for line in native.lines() {
                if line == "Modules:" {
                    inside = true;
                } else if line.contains(": ") || line.ends_with(':') {
                    inside = false;
                } else if inside {
                    modules.push(line);
                }
            }
            assert!(modules.iter().any(|line| line.starts_with("aurora_viewer")), "{native}");
            let listed = modules.len();
            modules.sort_unstable();
            modules.dedup();
            assert_eq!(modules.len(), listed, "{native}");
        }

        // The first 64 KB of the address space are never mapped.
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn a_jump_into_no_module_is_written_with_its_caller() {
            assert_written_with_its_caller("a_jump_into_no_module_is_written_with_its_caller", 0x1000);
        }

        #[test]
        #[cfg(target_arch = "x86_64")]
        fn a_call_through_a_null_pointer_is_written_with_its_caller() {
            assert_written_with_its_caller("a_call_through_a_null_pointer_is_written_with_its_caller", 0);
        }

        /// A jump where no code is, not a call: the top of the stack is no
        /// return address (here 16, in no module), so the walk from the
        /// fault gives up and the stack is walked from the filter as
        /// before, never published as the fault alone. On registers made
        /// here: a real jump of that kind loops Wine's exception dispatch.
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn a_fault_not_reached_by_a_call_is_left_to_the_filter_s_walk() {
            let stack = std::hint::black_box([16u64, 0, 0, 0]);
            // SAFETY: a plain register record, all zero but the two set.
            let mut context: CONTEXT = unsafe { std::mem::zeroed() };
            context.Rip = 0x1000;
            context.Rsp = stack.as_ptr() as u64;
            let mut addresses = [std::ptr::null_mut(); FRAMES];
            // SAFETY: the stack is this thread's own, unchanged meanwhile.
            assert_eq!(
                unsafe { unwind_from_fault(&context, &mut addresses, &mut |_| panic!("written")) },
                (0, super::super::WalkEnd::NoCaller)
            );
            assert_eq!(addresses[0], 0x1000 as *mut c_void);
            std::hint::black_box(stack);
        }

        /// As above, with an address of this module on top that no call
        /// left there (data, a stale pointer): no caller either.
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn data_of_a_module_on_top_is_no_caller() {
            static DATA: [u64; 2] = [1, 2];
            let data = std::hint::black_box(DATA.as_ptr()) as u64;
            assert_ne!(module_base(data as *mut c_void), 0);
            let stack = std::hint::black_box([data, 0, 0, 0]);
            // SAFETY: a plain register record, all zero but the two set.
            let mut context: CONTEXT = unsafe { std::mem::zeroed() };
            context.Rip = 0x1000;
            context.Rsp = stack.as_ptr() as u64;
            let mut addresses = [std::ptr::null_mut(); FRAMES];
            // SAFETY: the stack is this thread's own, unchanged meanwhile.
            assert_eq!(
                unsafe { unwind_from_fault(&context, &mut addresses, &mut |_| panic!("written")) },
                (0, super::super::WalkEnd::NoCaller)
            );
            std::hint::black_box(stack);
        }

        /// The walk from a fault says it began before the stack, and how
        /// it ended after it: down to the thread's start, here.
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn a_crash_s_stack_walk_is_written_as_begun_then_finished() {
            const TEST: &str = "a_crash_s_stack_walk_is_written_as_begun_then_finished";
            if let Some(dir) = std::env::var_os(ALONE) {
                install(Path::new(&dir)).unwrap();
                // SAFETY: the first 64 KB of the address space are never mapped.
                unsafe { crate::crash::call_nowhere(0) };
            }
            let (code, printed, native) = crash_alone(TEST);
            assert_eq!(code, Some(0xC000_0005), "{printed}");
            let walk: Vec<_> = native.lines().filter(|line| line.starts_with("Stack walk: ")).collect();
            assert_eq!(walk, [super::super::WALK_STARTED, WalkEnd::Finished.line()], "{native}");
            assert!(native.contains("\nStack walk: started\nNative stack (addresses):\n"), "{native}");
            assert!(native.ends_with("\nStack walk: finished\n"), "{native}");
            assert_eq!(crate::crash::summary::published_walk(&native), Some("finished"));
            // The same file, had the filter stopped before its end line.
            let cut = &native[..native.rfind("Stack walk: finished").unwrap()];
            assert_eq!(
                crate::crash::summary::published_walk(cut),
                Some("cut short: the crash handler stopped while writing it")
            );
        }

        /// A panic's stack, from Windows' own walk, says it began, then how it ended:
        /// a test thread is less than 64 frames deep.
        #[test]
        fn a_panic_s_stack_says_its_walk_began_and_ended() {
            let mut out = Vec::new();
            write_stack(&mut out);
            let text = String::from_utf8(out).unwrap();
            assert!(text.starts_with("Stack walk: started\nNative stack (modules):\n"), "{text}");
            assert!(text.ends_with("\nStack walk: finished\n"), "{text}");
            assert_eq!(text.matches("Stack walk: ").count(), 2, "{text}");
        }

        /// A thread's sample ends with the line that says its walk went
        /// down to the thread's start.
        #[test]
        #[cfg(target_arch = "x86_64")]
        fn a_blocked_thread_s_walk_is_written_as_finished() {
            let (ids, id) = std::sync::mpsc::channel();
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let blocked = std::thread::spawn(move || {
                // SAFETY: no argument.
                ids.send(unsafe { GetCurrentThreadId() }).unwrap();
                let _ = wait.recv();
            });
            let id = id.recv().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            let thread = Thread::open(id).expect("thread handle");
            let mut out = Vec::new();
            assert!(thread.write_stack(&mut out));
            release.send(()).unwrap();
            blocked.join().unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.ends_with("\nStack walk: finished\n"), "{text}");
            assert_eq!(text.matches("Stack walk: ").count(), 1, "{text}");
        }

        #[test]
        fn a_blocked_thread_s_stack_is_read_from_another_thread() {
            let (ids, id) = std::sync::mpsc::channel();
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let blocked = std::thread::Builder::new()
                .name("aurora-crash-test-blocked".into())
                .spawn(move || {
                    // SAFETY: no argument.
                    ids.send(unsafe { GetCurrentThreadId() }).unwrap();
                    let _ = wait.recv();
                })
                .unwrap();
            let id = id.recv().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            let thread = Thread::open(id).expect("thread handle");
            let mut out = Vec::new();
            assert!(thread.write_stack(&mut out));
            assert!(named_threads().contains(&(id, "aurora-crash-test-blocked".into())));
            release.send(()).unwrap();
            blocked.join().unwrap();
            let text = String::from_utf8(out).unwrap();
            let frames: Vec<_> = text.lines().filter(|line| line.contains("+0x")).collect();
            // From the wait in the system down to the thread's start, through
            // this test binary's own code.
            assert!(frames.len() > 4, "{text}");
            assert!(frames.iter().any(|f| f.contains("aurora_viewer")), "{text}");
            assert!(modules(&text).iter().any(|line| line.starts_with("ntdll ")), "{text}");
        }
    }
}

#[cfg(target_os = "linux")]
mod identity {
    fn read(pid: u32) -> Option<super::Stat> {
        super::parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
    }

    /// The start time in clock ticks since boot: with the PID, it names this
    /// process and not a later one given the same number.
    pub fn current_process_started() -> u64 {
        read(std::process::id()).map_or(0, |stat| stat.started)
    }

    /// No watcher waits on the viewer here (it would outlive a closed
    /// terminal or a killed session badly): the next launch asks the kernel.
    /// A session written without a start time (older builds) is alive while
    /// its PID is, so another instance is never taken for a crash.
    pub fn is_alive(pid: u32, creation: u64) -> bool {
        read(pid).is_some_and(|stat| !stat.zombie && (creation == 0 || stat.started == creation))
    }

    /// Without a start time, a dead PID may have been a crash, a kill, or a
    /// viewer still running under a reused PID: never offered as a crash.
    pub fn identifies(creation: u64) -> bool {
        creation != 0
    }
}

#[cfg(target_os = "linux")]
pub use identity::*;

#[cfg(not(any(windows, target_os = "linux")))]
mod identity {
    pub fn current_process_started() -> u64 {
        0
    }
    pub fn is_alive(_pid: u32, _creation: u64) -> bool {
        // No process identity is read on this system yet. Do not
        // misidentify another live instance as crashed.
        true
    }
    pub fn identifies(_creation: u64) -> bool {
        false
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub use identity::*;

/// The fields of `/proc/<pid>/stat` that identify a process.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, PartialEq)]
struct Stat {
    zombie: bool,
    started: u64,
}

/// `pid (comm) state ppid … starttime …` (proc_pid_stat(5)): the name may
/// hold spaces and parentheses, so the fields are counted after its last
/// `)`. `state` is field 3, `starttime` field 22.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_stat(text: &str) -> Option<Stat> {
    let mut fields = text.get(text.rfind(')')? + 1..)?.split_ascii_whitespace();
    let state = fields.next()?;
    let started = fields.nth(18)?.parse().ok()?;
    Some(Stat {
        zombie: matches!(state, "Z" | "X" | "x"),
        started,
    })
}

/// The desktop ending the session (log out, shutdown) stops programs with
/// SIGTERM, a closed terminal with SIGHUP, Ctrl+C with SIGINT: the viewer
/// did not crash. The signal leaves the session's `system-ending` marker,
/// as Windows' watcher does when the system ends, then ends the process
/// exactly as before. The Legacy Viewer quits on these signals
/// (LLApp::setQuitting from default_unix_signal_handler,
/// indra/llcommon/llapp.cpp).
#[cfg(target_os = "linux")]
mod ending {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::Path;
    use std::sync::OnceLock;

    static MARKER: OnceLock<CString> = OnceLock::new();

    pub fn install(dir: &Path) -> anyhow::Result<()> {
        // Built here: the handler may not allocate.
        let _ = MARKER.set(CString::new(dir.join("system-ending").into_os_string().into_vec())?);
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            // SAFETY: plain sigaction calls on zeroed structs we own; the
            // handler only uses async-signal-safe calls.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                anyhow::ensure!(
                    libc::sigaction(signal, std::ptr::null(), &mut old) == 0,
                    "cannot read signal {signal}"
                );
                // A signal the parent ignores (nohup) stays ignored.
                if old.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
                action.sa_flags = libc::SA_RESETHAND;
                libc::sigemptyset(&mut action.sa_mask);
                anyhow::ensure!(
                    libc::sigaction(signal, &action, std::ptr::null_mut()) == 0,
                    "cannot handle signal {signal}"
                );
            }
        }
        Ok(())
    }

    extern "C" fn on_signal(signal: libc::c_int) {
        if let Some(path) = MARKER.get() {
            // SAFETY: open and close are async-signal-safe; the path is a
            // C string that lives as long as the process.
            unsafe {
                let file = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_CLOEXEC, 0o600);
                if file >= 0 {
                    libc::close(file);
                }
            }
        }
        // SA_RESETHAND gave the signal its default action back: it now
        // ends the process as it would have without this handler.
        // SAFETY: raise is async-signal-safe.
        unsafe {
            libc::raise(signal);
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    pub use super::super::linux::{Thread, demo_exception, named_threads, out_of_memory, reclaim, reclaim_lasting, write_stack};
    use std::path::Path;
    pub fn install(dir: &Path) -> anyhow::Result<()> {
        super::ending::install(dir)?;
        super::super::linux::install(dir)
    }
    pub fn boot_unix() -> Option<u64> {
        None
    }
    pub fn watch(_dir: &Path, _record: &super::super::Record) -> anyhow::Result<()> {
        anyhow::bail!("automatic crash monitoring currently requires Windows")
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use std::path::Path;
    pub fn install(dir: &Path) -> anyhow::Result<()> {
        let _ = dir;
        Ok(())
    }
    pub fn write_stack(_out: &mut impl std::io::Write) {}
    pub fn out_of_memory(_size: usize, _waited_ms: u32) {}
    pub fn boot_unix() -> Option<u64> {
        None
    }
    pub fn watch(_dir: &Path, _record: &super::super::Record) -> anyhow::Result<()> {
        anyhow::bail!("automatic crash monitoring currently requires Windows")
    }
    pub fn demo_exception() -> ! {
        std::process::abort()
    }
}

pub use platform::*;

/// `oom.txt` begins again past this size: the report reads none of a file
/// over `super::MAX_TRACE`, and shows the last refusal only. A refusal takes
/// a few KB.
#[cfg(any(windows, target_os = "linux", test))]
const OOM_KEPT: u64 = super::MAX_TRACE / 2;

/// Not to append: Windows refuses to empty a file opened so
/// ([`keep_oom_short`]). One thread writes at a time (`super::out_of_memory`).
#[cfg(any(windows, target_os = "linux", test))]
pub(super) fn open_oom(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dir.join("oom.txt"))
}

/// Before a refusal is written: requests refused then handled, one after
/// another, would have the report lose them all. Allocates nothing.
#[cfg(any(windows, target_os = "linux", test))]
pub(super) fn keep_oom_short(mut file: &std::fs::File) {
    use std::io::Seek as _;
    if file.stream_position().is_ok_and(|at| at > OOM_KEPT) && file.set_len(0).is_ok() {
        let _ = file.rewind();
    }
}

/// The first lines of `oom.txt`, before the stack, in a single write: another
/// refused thread that aborts meanwhile does not leave half a line, which
/// says nothing to the report. Allocates nothing.
#[cfg(any(windows, target_os = "linux", test))]
pub(super) fn write_oom_head(out: &mut impl std::io::Write, size: usize, waited_ms: u32, refused: impl std::fmt::Display) {
    use std::io::Write as _;
    let mut line = [0u8; 256];
    let mut rest = &mut line[..];
    let _ = writeln!(rest, "Out of memory: {size} bytes\nWaited: {waited_ms} ms, refused {refused}");
    let left = rest.len();
    let _ = out.write_all(&line[..line.len() - left]);
}

#[cfg(test)]
mod oom_head_tests {
    #[test]
    fn many_refusals_leave_a_file_the_report_reads_with_the_last_one() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("aurora-crash-oom-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut file = &super::open_oom(&dir).unwrap();
        for refusal in 0..200 {
            super::keep_oom_short(file);
            super::write_oom_head(&mut file, refusal, 0, "1/0/0");
            file.write_all(&[b'x'; 4096]).unwrap();
        }
        let text = super::super::read_limited(&dir.join("oom.txt"), super::super::MAX_TRACE).unwrap();
        assert!(text.starts_with("Out of memory: ") && text.contains("Out of memory: 199 bytes\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_first_lines_are_one_write() {
        struct Writes(Vec<Vec<u8>>);
        impl std::io::Write for Writes {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.push(bytes.to_vec());
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Writes(Vec::new());
        super::write_oom_head(&mut out, usize::MAX, u32::MAX, format_args!("{0}/{0}/{0}", u64::MAX));
        let max = u64::MAX;
        assert_eq!(
            out.0,
            [format!(
                "Out of memory: {} bytes\nWaited: {} ms, refused {max}/{max}/{max}\n",
                usize::MAX,
                u32::MAX
            )
            .into_bytes()]
        );
    }
}

/// Whether `bytes`, the seven bytes before a return address, end with an
/// x86-64 call: `call rel32` (E8) or an indirect call (FF /2) in any of
/// its lengths, a REX prefix before it or not. Data or a stale value left
/// on the stack seldom has one before it.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn ends_a_call(bytes: [u8; 7]) -> bool {
    bytes[2] == 0xE8
        || (2..=7).any(|length| {
            let at = 7 - length;
            let modrm = bytes[at + 1];
            let sib_base = bytes.get(at + 2).map(|sib| sib & 7);
            // The instruction's length from its ModRM byte (and SIB).
            let full = match (modrm >> 6, modrm & 7) {
                (3, _) => 2,
                (0, 5) => 6,
                (0, 4) if sib_base == Some(5) => 7,
                (0, 4) | (1, 0..=3 | 5..=7) => 3,
                (0, _) => 2,
                (1, 4) => 4,
                (2, 4) => 7,
                _ => 6,
            };
            bytes[at] == 0xFF && modrm & 0x38 == 0x10 && full == length
        })
}

/// Whether the x64 unwind of a function, from `offset` bytes into its
/// prolog, already undoes the instruction that set its frame register:
/// whether `codes`, the unwind codes of its `UNWIND_INFO` (two bytes each,
/// last instruction first), hold a `UWOP_SET_FPREG` whose code offset (the
/// end of that instruction) is at or before `offset`. Only such codes are
/// applied inside a prolog. Before it, the register can still hold the
/// caller's value, which the unwind does not use. The slot count of each
/// code is the unwinder's.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn sets_the_frame_register(codes: &[u8], offset: u64) -> bool {
    let mut slots = codes.as_chunks::<2>().0.iter();
    while let Some(&[at, op]) = slots.next() {
        let more = match (op & 0x0f, op >> 4) {
            (3, _) => return u64::from(at) <= offset,
            (1, 0) | (4 | 6 | 8, _) => 1,
            (1, _) | (5 | 9, _) => 2,
            _ => 0,
        };
        if more > 0 {
            slots.nth(more - 1);
        }
    }
    false
}

/// Whether `code`, a function's bytes from the address a frame stands at
/// to its end, `before` bytes into it, is the tail of an x64 epilog: an
/// `add rsp`, then pops, then a return or a jump out of the function, or
/// any later part of that. The unwind then runs that tail from `rsp`,
/// which reads no frame register. An epilog that starts with
/// `lea rsp, [register + offset]` reads its frame register there, so it
/// is no tail. The instructions are those the unwinder takes for an
/// epilog.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn in_an_epilog_tail(code: &[u8], before: u64) -> bool {
    let byte = |at: usize| code.get(at).copied();
    let mut at = 0;
    if let (Some(rex @ 0x48..=0x4F), Some(opcode)) = (byte(0), byte(1)) {
        match opcode {
            0x81 | 0x83 if rex == 0x48 && byte(2) == Some(0xC4) => at = if opcode == 0x81 { 7 } else { 4 },
            0x81 | 0x83 | 0x8D => return false,
            _ => {}
        }
    }
    loop {
        let rex = byte(at).filter(|prefix| prefix & 0xF0 == 0x40);
        if rex.is_some() {
            at += 1;
        }
        let Some(opcode) = byte(at) else {
            return false;
        };
        // A jump ends the epilog only when it leaves the function.
        let here = at;
        let leaves = |length: usize, distance: i64| {
            let to = i64::try_from(here + length).unwrap_or(i64::MAX).saturating_add(distance);
            to < -i64::try_from(before).unwrap_or(i64::MAX) || to >= i64::try_from(code.len()).unwrap_or(i64::MAX)
        };
        return match opcode {
            0x58..=0x5F => {
                at += 1;
                continue;
            }
            0xC2 | 0xC3 => true,
            0xF3 => rex.is_none() && byte(at + 1) == Some(0xC3),
            0xE9 => code
                .get(at + 1..at + 5)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                .is_some_and(|bytes| leaves(5, i64::from(i32::from_le_bytes(bytes)))),
            0xEB => byte(at + 1).is_some_and(|distance| leaves(2, i64::from(distance as i8))),
            0xFF => match (rex, byte(at + 1)) {
                (Some(prefix), _) if prefix != 0x48 => false,
                (_, Some(0x25)) => true,
                (Some(_), Some(modrm)) => (modrm >> 3) & 7 == 4,
                _ => false,
            },
            _ => false,
        };
    }
}

/// Written before a stack the crash handler writes in parts, the first
/// put on disk before the walk reads on: with no end line after it
/// ([`WalkEnd::line`]), the handler stopped while writing the stack, which
/// then holds only what came before. A file without either line comes from
/// a build that did not write them.
pub(super) const WALK_STARTED: &str = "Stack walk: started";

/// How a stack walk ended, written on the line after the stack, so that a
/// stack that ends early is never read as a whole one (summary.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WalkEnd {
    /// Down to the thread's first frame, whose return address is 0, or as
    /// far as the system's own walk went.
    Finished,
    /// The frames filled the fixed array: those below are not written.
    Limit,
    /// The next frame is unwound from a frame register that points
    /// outside the stack.
    FrameCheck,
    /// Unwinding did not move the stack up.
    Stuck,
    /// The next frame lies outside the stack.
    LeftStack,
    /// The next frame lies in no module, which has no unwind table to go
    /// on from: a caller below the fault's, or the frame where the
    /// system's own walk stopped.
    NoModule,
    /// The top of the stack at the fault holds no return address.
    NoCaller,
    /// A fault where nothing is mapped, not unwound past its caller
    /// (crash/linux.rs).
    NotUnwound,
}

impl WalkEnd {
    pub(super) const ALL: [WalkEnd; 8] = [
        WalkEnd::Finished,
        WalkEnd::Limit,
        WalkEnd::FrameCheck,
        WalkEnd::Stuck,
        WalkEnd::LeftStack,
        WalkEnd::NoModule,
        WalkEnd::NoCaller,
        WalkEnd::NotUnwound,
    ];

    /// The line written after the stack.
    pub(super) fn line(self) -> &'static str {
        match self {
            WalkEnd::Finished => "Stack walk: finished",
            WalkEnd::Limit => "Stack walk: stopped early (frame limit)",
            WalkEnd::FrameCheck => "Stack walk: stopped early (frame base outside the stack)",
            WalkEnd::Stuck => "Stack walk: stopped early (stack did not move)",
            WalkEnd::LeftStack => "Stack walk: stopped early (frame outside the stack)",
            WalkEnd::NoModule => "Stack walk: stopped early (frame in no module)",
            WalkEnd::NoCaller => "Stack walk: stopped early (no return address)",
            WalkEnd::NotUnwound => "Stack walk: stopped early (not unwound)",
        }
    }

    /// The end a line of [`WalkEnd::line`] names.
    pub(super) fn from_line(line: &str) -> Option<WalkEnd> {
        WalkEnd::ALL.into_iter().find(|end| end.line() == line)
    }
}

/// The end of a walk the system made into an array of `capacity` frames
/// (`RtlCaptureStackBackTrace`, `_Unwind_Backtrace`), which gave `count`,
/// the last one in a module or not: a full array may have frames left
/// below it, and a walk that ends in no module stopped there for want of
/// an unwind table (a fault there, #4397), where a whole thread's stack
/// ends in the system's thread start.
#[cfg(any(windows, target_os = "linux", test))]
pub(super) fn captured_end(count: usize, capacity: usize, last_in_module: bool) -> WalkEnd {
    if count >= capacity {
        WalkEnd::Limit
    } else if count > 0 && !last_in_module {
        WalkEnd::NoModule
    } else {
        WalkEnd::Finished
    }
}

/// Why the walk from registers stops at the frame it reached, at `rip`
/// with the stack at `inside` or not, or `None` to give it. `frame`: the
/// address is one to give for the `count` given before it (the fault, a
/// return address, an address in a module; any address but 0 for a
/// sample). A return address of 0 is the end of every thread's stack.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn frame_end(from_fault: bool, count: usize, rip: u64, frame: bool, inside: bool) -> Option<WalkEnd> {
    match (frame, from_fault, count) {
        (true, ..) => (!inside).then_some(WalkEnd::LeftStack),
        (false, true, 1) => Some(WalkEnd::NoCaller),
        (false, ..) if rip == 0 => Some(WalkEnd::Finished),
        (false, ..) => Some(WalkEnd::NoModule),
    }
}

/// Whether unwinding a frame, which moved the stack from `before` to
/// `after`, ends the walk: a caller's frame lies above its callee's.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn step_end(before: u64, after: u64) -> Option<WalkEnd> {
    (after <= before).then_some(WalkEnd::Stuck)
}

#[cfg(test)]
mod tests {
    use super::{Stat, parse_stat};

    #[test]
    fn the_start_time_is_read_after_the_last_parenthesis_of_the_name() {
        let tail = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654 20 21";
        assert_eq!(
            parse_stat(&format!("4242 (aurora-viewer) {tail}")),
            Some(Stat {
                zombie: false,
                started: 987654
            })
        );
        // A process may name itself with spaces and parentheses.
        assert_eq!(parse_stat(&format!("4242 (a) b (c) {tail}")).map(|stat| stat.started), Some(987654));
        assert!(parse_stat(&format!("4242 (x) Z{}", &tail[1..])).is_some_and(|stat| stat.zombie));
        assert_eq!(parse_stat("4242 (aurora-viewer) S 1 2"), None);
        assert_eq!(parse_stat(""), None);
    }

    #[test]
    fn a_prolog_reads_its_frame_register_once_the_instruction_setting_it_ran() {
        use super::sets_the_frame_register;
        // A test build's function: push rbp (ends at 0x01), mov eax and
        // call __chkstk (0x0B), sub rsp, rax (0x0E), lea rbp, [rsp+0x80]
        // (0x16), then two movaps of xmm7 and xmm6 (0x1D, 0x24). Its codes,
        // last first: SAVE_XMM128 xmm6, SAVE_XMM128 xmm7, SET_FPREG,
        // ALLOC_LARGE (OpInfo 0), PUSH_NONVOL rbp, as its UNWIND_INFO holds them.
        let codes = [
            0x24, 0x68, 0x82, 0x01, 0x1D, 0x78, 0x83, 0x01, 0x16, 0x03, 0x0E, 0x01, 0x08, 0x03, 0x01, 0x50,
        ];
        // The return address of the __chkstk call: rbp is the caller's.
        assert!(!sets_the_frame_register(&codes, 0x0B));
        assert!(!sets_the_frame_register(&codes, 0x15));
        assert!(sets_the_frame_register(&codes, 0x16));
        assert!(sets_the_frame_register(&codes, 0x1D));
        // ALLOC_LARGE with OpInfo 1 takes three slots, SAVE_NONVOL_FAR
        // three: a size or an offset that reads as a SET_FPREG is no code.
        let large = [0x10, 0x11, 0x05, 0x03, 0x00, 0x00, 0x0C, 0x03];
        assert!(!sets_the_frame_register(&large, 0x08));
        assert!(sets_the_frame_register(&large, 0x0C));
        assert!(!sets_the_frame_register(&[0x08, 0x35, 0x05, 0x03, 0x00, 0x00], 0x20));
        assert!(!sets_the_frame_register(&[], 0x20));
    }

    #[test]
    fn an_epilog_tail_is_told_from_the_body_and_from_an_epilog_on_its_frame_register() {
        use super::in_an_epilog_tail;
        // The same function's epilog: add rsp, 0x1840; pop rbp; ret.
        let epilog = [0x48, 0x81, 0xC4, 0x40, 0x18, 0x00, 0x00, 0x5D, 0xC3];
        assert!(in_an_epilog_tail(&epilog, 0x1FA));
        assert!(in_an_epilog_tail(&epilog[7..], 0x201));
        assert!(in_an_epilog_tail(&epilog[8..], 0x202));
        // Before it, the body: movaps xmm7, [rbp+0x17b0].
        assert!(!in_an_epilog_tail(
            &[0x0F, 0x28, 0xBD, 0xB0, 0x17, 0x00, 0x00, 0x48, 0x81, 0xC4],
            0x1F3
        ));
        // lea rsp, [rbp+0x10] reads rbp: no tail. Past it, the pops are.
        let framed = [0x48, 0x8D, 0x65, 0x10, 0x41, 0x5E, 0x5D, 0xC3];
        assert!(!in_an_epilog_tail(&framed, 0x40));
        assert!(in_an_epilog_tail(&framed[4..], 0x44));
        // add rsp, 8; ret 8 and rep ret.
        assert!(in_an_epilog_tail(&[0x48, 0x83, 0xC4, 0x08, 0xC2, 0x08, 0x00], 0x40));
        assert!(in_an_epilog_tail(&[0x5B, 0xF3, 0xC3], 0x40));
        // A jump ends one only when it leaves the function.
        assert!(in_an_epilog_tail(&[0x5B, 0xE9, 0x00, 0x10, 0x00, 0x00, 0x90], 0x40));
        assert!(!in_an_epilog_tail(&[0x5B, 0xE9, 0x01, 0x00, 0x00, 0x00, 0x90, 0x90], 0x40));
        assert!(!in_an_epilog_tail(&[0x5B, 0xEB, 0xC0, 0x90], 0x40));
        assert!(in_an_epilog_tail(&[0x5B, 0xEB, 0xBC, 0x90], 0x40));
        assert!(in_an_epilog_tail(&[0x5B, 0xFF, 0x25, 0, 0, 0, 0], 0x40));
        assert!(in_an_epilog_tail(&[0x48, 0xFF, 0xE0], 0x40));
        assert!(!in_an_epilog_tail(&[0xFF, 0xE0], 0x40));
        // add with another register, or with REX.B, is no epilog.
        assert!(!in_an_epilog_tail(&[0x48, 0x81, 0xC3, 0x40, 0x18, 0x00, 0x00, 0xC3], 0x40));
        assert!(!in_an_epilog_tail(&[0x49, 0x83, 0xC4, 0x08, 0xC3], 0x40));
        // Cut short at the function's end.
        assert!(!in_an_epilog_tail(&[0x48, 0x81, 0xC4, 0x40], 0x40));
        assert!(!in_an_epilog_tail(&[], 0x40));
    }

    #[test]
    fn a_return_address_is_told_from_data_by_the_call_before_it() {
        use super::ends_a_call;
        // call rel32; call rax; call r8; call [rip+disp32]; call [rax+8];
        // call [rsp+8]; call [rax*8+disp32]
        assert!(ends_a_call([0x90, 0x90, 0xE8, 1, 2, 3, 4]));
        assert!(ends_a_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0xD0]));
        assert!(ends_a_call([0x90, 0x90, 0x90, 0x90, 0x41, 0xFF, 0xD0]));
        assert!(ends_a_call([0x90, 0xFF, 0x15, 1, 2, 3, 4]));
        assert!(ends_a_call([0x90, 0x90, 0x90, 0x90, 0xFF, 0x50, 0x08]));
        assert!(ends_a_call([0x90, 0x90, 0x90, 0xFF, 0x54, 0x24, 0x08]));
        assert!(ends_a_call([0xFF, 0x14, 0xC5, 1, 2, 3, 4]));
        // Data, padding, a move, a jump through a register, and the bytes
        // of `call [rip+disp32]` cut short.
        assert!(!ends_a_call([0x10, 0, 0, 0, 0, 0, 0]));
        assert!(!ends_a_call([0xCC; 7]));
        assert!(!ends_a_call([0x90, 0x90, 0x90, 0x90, 0x48, 0x89, 0xC8]));
        assert!(!ends_a_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0xE0]));
        assert!(!ends_a_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0x15]));
    }

    #[test]
    fn each_end_of_a_walk_is_read_back_from_its_line() {
        use super::{WALK_STARTED, WalkEnd};
        for end in WalkEnd::ALL {
            assert!(end.line().starts_with("Stack walk: "), "{end:?}");
            assert_eq!(WalkEnd::from_line(end.line()), Some(end));
        }
        let mut lines: Vec<_> = WalkEnd::ALL.iter().map(|end| end.line()).collect();
        lines.push(WALK_STARTED);
        let count = lines.len();
        lines.sort_unstable();
        lines.dedup();
        assert_eq!(lines.len(), count);
        assert_eq!(WalkEnd::from_line(WALK_STARTED), None);
        assert_eq!(WalkEnd::from_line("Stack walk: finished "), None);
        assert_eq!(WalkEnd::from_line("Stack walk: stopped early (something else)"), None);
    }

    #[test]
    fn a_walk_into_a_full_array_may_have_frames_left() {
        use super::{WalkEnd, captured_end};
        assert_eq!(captured_end(0, 64, true), WalkEnd::Finished);
        assert_eq!(captured_end(63, 64, true), WalkEnd::Finished);
        assert_eq!(captured_end(64, 64, true), WalkEnd::Limit);
    }

    #[test]
    fn a_walk_the_system_ended_in_no_module_stopped_there() {
        use super::{WalkEnd, captured_end};
        // The filter's frames, Windows' dispatch, then the fault: nothing
        // under it was read.
        assert_eq!(captured_end(9, 64, false), WalkEnd::NoModule);
        assert_eq!(captured_end(1, 64, false), WalkEnd::NoModule);
        // A full array says so first: frames are left either way.
        assert_eq!(captured_end(64, 64, false), WalkEnd::Limit);
        assert_eq!(captured_end(0, 64, false), WalkEnd::Finished);
    }

    #[test]
    fn a_return_address_of_0_ends_a_walk_as_finished_and_nothing_else_does() {
        use super::{WalkEnd, frame_end};
        // A sample: any address but 0 is given while its stack is inside.
        assert_eq!(frame_end(false, 0, 0x1000, true, true), None);
        assert_eq!(frame_end(false, 5, 0x1000, true, false), Some(WalkEnd::LeftStack));
        assert_eq!(frame_end(false, 5, 0, false, true), Some(WalkEnd::Finished));
        assert_eq!(frame_end(false, 5, 0, false, false), Some(WalkEnd::Finished));
        // The fault, 0 for a call through a null pointer, is always given
        // while the stack is inside.
        assert_eq!(frame_end(true, 0, 0, true, true), None);
        assert_eq!(frame_end(true, 0, 0x1000, true, false), Some(WalkEnd::LeftStack));
        // Its caller must be a return address, 0 included.
        assert_eq!(frame_end(true, 1, 0x7ff6_0000_1000, true, true), None);
        assert_eq!(frame_end(true, 1, 0x7ff6_0000_1000, false, true), Some(WalkEnd::NoCaller));
        assert_eq!(frame_end(true, 1, 0, false, true), Some(WalkEnd::NoCaller));
        // Below it: an address in no module stops the walk, 0 ends it.
        assert_eq!(frame_end(true, 2, 0x7ff6_0000_1000, true, true), None);
        assert_eq!(frame_end(true, 2, 0x1000, false, true), Some(WalkEnd::NoModule));
        assert_eq!(frame_end(true, 9, 0, false, true), Some(WalkEnd::Finished));
    }

    #[test]
    fn a_step_that_does_not_move_the_stack_up_stops_the_walk() {
        use super::{WalkEnd, step_end};
        assert_eq!(step_end(0x1000, 0x1008), None);
        assert_eq!(step_end(0x1000, 0x1000), Some(WalkEnd::Stuck));
        assert_eq!(step_end(0x1000, 0x0ff8), Some(WalkEnd::Stuck));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_is_alive_and_a_reused_pid_is_not() {
        let started = super::current_process_started();
        assert_ne!(started, 0);
        assert!(super::is_alive(std::process::id(), started));
        assert!(!super::is_alive(std::process::id(), started + 1));
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!super::is_alive(pid, 0));
    }
}
