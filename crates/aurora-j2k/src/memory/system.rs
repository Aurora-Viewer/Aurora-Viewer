//! Addresses and pages, as each system gives them: `reserve` gives addresses that nobody may touch yet, `commit` puts pages of zeros there,
//! `decommit` takes them away, `release` ends it all.

pub use here::*;

#[cfg(all(windows, target_pointer_width = "64"))]
mod here {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protection: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, size: usize, kind: u32) -> i32;
    }

    const COMMIT: u32 = 0x1000;
    const RESERVE: u32 = 0x2000;
    const DECOMMIT: u32 = 0x4000;
    const RELEASE: u32 = 0x8000;
    const NO_ACCESS: u32 = 1;
    const READ_WRITE: u32 = 4;

    /// Bytes of a land.
    pub const LAND: usize = 256 << 20;

    pub fn reserve(size: usize) -> Option<usize> {
        // SAFETY: new addresses, wherever the system wants them.
        let at = unsafe { VirtualAlloc(null_mut(), size, RESERVE, NO_ACCESS) };
        (!at.is_null()).then_some(at as usize)
    }

    pub fn commit(at: usize, size: usize) -> bool {
        // SAFETY: addresses that `reserve` gave; pages that are there already stay as they are.
        !unsafe { VirtualAlloc(at as *mut c_void, size, COMMIT, READ_WRITE) }.is_null()
    }

    /// False: they stay, whole.
    ///
    /// # Safety
    /// Pages that `commit` put there, and that nobody uses.
    pub unsafe fn decommit(at: usize, size: usize) -> bool {
        // SAFETY: asked of the caller.
        unsafe { VirtualFree(at as *mut c_void, size, DECOMMIT) != 0 }
    }

    /// # Safety
    /// All that one `reserve` gave, and nobody uses any of it.
    pub unsafe fn release(at: usize, _size: usize) {
        // SAFETY: asked of the caller.
        unsafe { VirtualFree(at as *mut c_void, 0, RELEASE) };
    }
}

#[cfg(any(
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")),
    all(target_os = "macos", target_pointer_width = "64")
))]
mod here {
    use std::ffi::{c_int, c_void};
    use std::ptr::null_mut;

    unsafe extern "C" {
        fn mmap(at: *mut c_void, size: usize, protection: c_int, flags: c_int, file: c_int, from: i64) -> *mut c_void;
        fn mprotect(at: *mut c_void, size: usize, protection: c_int) -> c_int;
        fn munmap(at: *mut c_void, size: usize) -> c_int;
        fn getpagesize() -> c_int;
    }

    /// Bytes of a page: more than a unit on some systems.
    fn page() -> usize {
        // SAFETY: it only gives a number.
        unsafe { getpagesize() as usize }
    }

    const NO_ACCESS: c_int = 0;
    const READ_WRITE: c_int = 3;
    /// Private, anonymous, and not counted before it is there.
    #[cfg(target_os = "linux")]
    const KIND: c_int = 0x02 | 0x20 | 0x4000;
    #[cfg(target_os = "macos")]
    const KIND: c_int = 0x02 | 0x1000 | 0x40;
    /// At these addresses and no others.
    const FIXED: c_int = 0x10;
    /// What `mmap` gives when it cannot.
    const FAILED: usize = usize::MAX;

    /// Bytes of a land.
    pub const LAND: usize = 256 << 20;

    pub fn reserve(size: usize) -> Option<usize> {
        // SAFETY: new addresses, wherever the system wants them.
        let at = unsafe { mmap(null_mut(), size, NO_ACCESS, KIND, -1, 0) } as usize;
        (at != FAILED).then_some(at)
    }

    pub fn commit(at: usize, size: usize) -> bool {
        // (whole pages: what else is in them is there already, or nobody's yet)
        let start = at / page() * page();
        let size = (at + size).next_multiple_of(page()) - start;
        // SAFETY: addresses that `reserve` gave; pages that are there already stay as they are.
        unsafe { mprotect(start as *mut c_void, size, READ_WRITE) == 0 }
    }

    /// False: they stay, whole.
    ///
    /// # Safety
    /// Pages that `commit` put there, and that nobody uses.
    pub unsafe fn decommit(at: usize, size: usize) -> bool {
        // (a part of a page cannot go)
        if !(at | size).is_multiple_of(page()) {
            return false;
        }
        // SAFETY: asked of the caller; new addresses without pages take the place of these.
        unsafe { mmap(at as *mut c_void, size, NO_ACCESS, KIND | FIXED, -1, 0) as usize != FAILED }
    }

    /// # Safety
    /// All that one `reserve` gave, and nobody uses any of it.
    pub unsafe fn release(at: usize, size: usize) {
        // SAFETY: asked of the caller.
        unsafe { munmap(at as *mut c_void, size) };
    }
}

/// Any other system: small lands from the allocator of the program, that come whole and go whole.
#[cfg(not(any(
    all(windows, target_pointer_width = "64"),
    all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")),
    all(target_os = "macos", target_pointer_width = "64")
)))]
mod here {
    use std::alloc::{Layout, alloc_zeroed, dealloc};

    /// Bytes of a land.
    pub const LAND: usize = 4 << 20;

    fn layout(size: usize) -> Option<Layout> {
        Layout::from_size_align(size, super::super::UNIT)
            .ok()
            .filter(|layout| layout.size() > 0)
    }

    pub fn reserve(size: usize) -> Option<usize> {
        // SAFETY: the size is not zero.
        let at = unsafe { alloc_zeroed(layout(size)?) };
        (!at.is_null()).then_some(at as usize)
    }

    pub fn commit(_at: usize, _size: usize) -> bool {
        true
    }

    /// False: they stay, whole.
    ///
    /// # Safety
    /// Nothing is asked: nothing is done.
    pub unsafe fn decommit(_at: usize, _size: usize) -> bool {
        false
    }

    /// # Safety
    /// All that one `reserve` gave, and nobody uses any of it.
    pub unsafe fn release(at: usize, size: usize) {
        if let Some(layout) = layout(size) {
            // SAFETY: asked of the caller; the layout is that of `reserve`.
            unsafe { dealloc(at as *mut u8, layout) }
        }
    }
}
