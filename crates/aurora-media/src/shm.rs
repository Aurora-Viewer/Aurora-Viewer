// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llplugin/llpluginclassmedia.cpp, llplugin/llpluginclassmedia.h,
//   llplugin/llpluginsharedmemory.cpp, llplugin/llpluginsharedmemory.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Shared memory segments for media pixels (LLPluginSharedMemory): the parent
//! creates a named segment, the plugin opens it by name and renders into it.
//! Windows: a CreateFileMapping named "Local\LL_<pid>_<n>". Linux and macOS: a
//! POSIX shm_open object named "/LL<pid>_<16 random hex digits>"
//! (USE_SHM_OPEN_SHARED_MEMORY); the plugin unlinks the name once it has
//! opened it, so a memfd cannot be used: the protocol passes a name, not a
//! descriptor. The name goes to the plugin in the `shm_add` message, so any
//! name works. /dev/shm is shared by every user of the PC: the object is
//! created exclusively (`O_EXCL`) under a name nobody can guess, and checked
//! (owner, mode, size) before it is mapped, so that an object another user
//! made beforehand is never used. macOS limits a name to 31 characters
//! (PSHMNAMLEN), which `segment_name` stays under.

#[cfg(windows)]
use std::sync::atomic::{AtomicU32, Ordering};

#[cfg(windows)]
static SEGMENT_NUMBER: AtomicU32 = AtomicU32::new(0);

/// Names tried before giving up when the chosen one already exists.
#[cfg(any(unix, test))]
const MAX_NAME_ATTEMPTS: u32 = 8;

/// The name of a segment: the process id and 64 random bits. At most
/// 3 + 10 + 1 + 16 = 30 characters, under the 31 of macOS.
#[cfg(any(unix, test))]
fn segment_name(pid: u32, random: [u8; 8]) -> String {
    format!("/LL{pid}_{:016x}", u64::from_le_bytes(random))
}

/// What one try at creating an object gave.
#[cfg(any(unix, test))]
enum Attempt<T> {
    Created(T),
    /// The name is taken (`EEXIST`): somebody else's object, left alone.
    Exists,
    Failed,
}

/// Creates the object under a fresh name, again with another name while the
/// chosen one exists, at most `MAX_NAME_ATTEMPTS` times.
#[cfg(any(unix, test))]
fn create_exclusive<T>(
    mut random_name: impl FnMut() -> Option<String>,
    mut attempt: impl FnMut(&str) -> Attempt<T>,
) -> Option<(String, T)> {
    for _ in 0..MAX_NAME_ATTEMPTS {
        let name = random_name()?;
        match attempt(&name) {
            Attempt::Created(created) => return Some((name, created)),
            Attempt::Exists => {}
            Attempt::Failed => return None,
        }
    }
    log::warn!("media: no free shared memory name after {MAX_NAME_ATTEMPTS} tries");
    None
}

/// Whether the object just created (`O_EXCL`, mode 0600, not yet truncated)
/// is what we made: a regular object (or one with no type bits, which some
/// systems report for POSIX shared memory), owned by our effective user, with
/// exactly the mode asked for and empty. Anything else is somebody else's.
#[cfg(any(unix, test))]
fn fresh_object_is_ours(st_mode: u32, owner: u32, euid: u32, size: u64) -> bool {
    const S_IFMT: u32 = 0o170_000;
    const S_IFREG: u32 = 0o100_000;
    let kind = st_mode & S_IFMT;
    (kind == S_IFREG || kind == 0) && st_mode & 0o7777 == 0o600 && owner == euid && size == 0
}

pub struct SharedMemory {
    name: String,
    size: usize,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    // closed after the unmapping, when the segment drops
    _file: std::fs::File,
    addr: *mut u8,
}

// the mapping is only accessed through &self / &mut self
unsafe impl Send for SharedMemory {}

impl SharedMemory {
    #[cfg(windows)]
    pub fn create(size: usize) -> Option<SharedMemory> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Memory::{CreateFileMappingA, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE};
        let name = format!(
            "Local\\LL_{}_{}",
            std::process::id(),
            SEGMENT_NUMBER.fetch_add(1, Ordering::Relaxed)
        );
        let cname = std::ffi::CString::new(name.clone()).ok()?;
        unsafe {
            let handle = CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                size as u32,
                cname.as_ptr() as *const u8,
            );
            if handle.is_null() {
                log::warn!("media: CreateFileMapping failed ({})", std::io::Error::last_os_error());
                return None;
            }
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                log::warn!("media: MapViewOfFile failed ({})", std::io::Error::last_os_error());
                CloseHandle(handle);
                return None;
            }
            let addr = view.Value as *mut u8;
            // cleared to avoid random visual fuzz (LLPluginClassMedia::idle)
            std::ptr::write_bytes(addr, 0, size);
            Some(SharedMemory { name, size, handle, addr })
        }
    }

    #[cfg(unix)]
    pub fn create(size: usize) -> Option<SharedMemory> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::fs::MetadataExt;
        let (name, (cname, file)) = create_exclusive(
            || {
                let mut random = [0u8; 8];
                if let Err(e) = getrandom::fill(&mut random) {
                    log::warn!("media: no random bytes for a shared memory name ({e})");
                    return None;
                }
                Some(segment_name(std::process::id(), random))
            },
            |name| {
                let Ok(cname) = std::ffi::CString::new(name) else {
                    return Attempt::Failed;
                };
                // SAFETY: cname is a valid C string; the result is checked.
                // O_EXCL: never opens an object that already exists.
                let raw = unsafe { libc::shm_open(cname.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600) };
                if raw == -1 {
                    let err = std::io::Error::last_os_error();
                    if err.raw_os_error() == Some(libc::EEXIST) {
                        return Attempt::Exists;
                    }
                    log::warn!("media: shm_open failed ({err})");
                    return Attempt::Failed;
                }
                // SAFETY: shm_open returned a new descriptor that nothing else owns.
                let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) });
                Attempt::Created((cname, file))
            },
        )?;
        fn fail(what: &str, detail: &dyn std::fmt::Display, name: &std::ffi::CStr) -> Option<SharedMemory> {
            log::warn!("media: {what} failed ({detail})");
            // SAFETY: a valid C string; the name is ours (created with O_EXCL)
            unsafe { libc::shm_unlink(name.as_ptr()) };
            None
        }
        // the object must be the one we just made, before anything is mapped
        let meta = match file.metadata() {
            Ok(meta) => meta,
            Err(e) => return fail("fstat", &e, &cname),
        };
        // SAFETY: geteuid has no precondition and cannot fail
        let euid = unsafe { libc::geteuid() };
        if !fresh_object_is_ours(meta.mode(), meta.uid(), euid, meta.size()) {
            return fail(
                "shared memory ownership check",
                &format_args!("mode {:o}, owner {}, size {}", meta.mode(), meta.uid(), meta.size()),
                &cname,
            );
        }
        let Ok(len) = u64::try_from(size) else {
            return fail("shared memory size", &size, &cname);
        };
        if let Err(e) = file.set_len(len) {
            return fail("ftruncate", &e, &cname);
        }
        // SAFETY: the mapping covers `size` bytes of an object truncated to
        // that size, and is only released in Drop.
        let addr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if addr == libc::MAP_FAILED {
            return fail("mmap", &std::io::Error::last_os_error(), &cname);
        }
        // a new object reads as zeros already: no clearing needed
        Some(SharedMemory {
            name,
            size,
            _file: file,
            addr: addr as *mut u8,
        })
    }

    #[cfg(not(any(windows, unix)))]
    pub fn create(_size: usize) -> Option<SharedMemory> {
        None
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: mapped for `size` bytes for the lifetime of self; the plugin
        // writes concurrently (torn frames are accepted, as in LL)
        unsafe { std::slice::from_raw_parts(self.addr, self.size) }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.addr as *mut _,
            });
            CloseHandle(self.handle);
        }
        // SAFETY: addr / size are the mapping made in `create`; the name is
        // usually unlinked by the plugin already (an error is then expected).
        // The descriptor closes with `_file`.
        #[cfg(unix)]
        unsafe {
            libc::munmap(self.addr as *mut libc::c_void, self.size);
            if let Ok(cname) = std::ffi::CString::new(self.name.clone()) {
                libc::shm_unlink(cname.as_ptr());
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_shared_by_name_like_the_plugin_opens_it() {
        let seg = SharedMemory::create(4096).expect("segment");
        assert!(seg.name().starts_with(&format!("/LL{}_", std::process::id())));
        // what LLPluginSharedMemory::attach does in the plugin
        let cname = std::ffi::CString::new(seg.name()).expect("name");
        // SAFETY: test-only mapping of the segment just created, 4096 bytes
        unsafe {
            let fd = libc::shm_open(cname.as_ptr(), libc::O_RDWR, 0o600);
            assert!(fd >= 0);
            let other = libc::mmap(
                std::ptr::null_mut(),
                4096,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            );
            assert_ne!(other, libc::MAP_FAILED);
            *(other as *mut u8).add(100) = 42;
            libc::munmap(other, 4096);
            libc::close(fd);
        }
        assert_eq!(seg.bytes()[100], 42);
        assert!(seg.bytes()[..100].iter().all(|&b| b == 0));
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;

    #[test]
    fn the_name_has_the_pid_and_64_random_bits_under_the_macos_limit() {
        let name = segment_name(4242, [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        assert_eq!(name, "/LL4242_efcdab8967452301");
        let longest = segment_name(u32::MAX, [0xff; 8]);
        assert!(longest.len() <= 31, "{longest}");
        assert!(longest.starts_with('/') && !longest[1..].contains('/'));
    }

    #[test]
    fn another_name_is_tried_while_the_chosen_one_exists() {
        let mut next = 0u32;
        let mut tried = Vec::new();
        let made = create_exclusive(
            || {
                next += 1;
                Some(format!("/n{next}"))
            },
            |name| {
                tried.push(name.to_string());
                if tried.len() < 3 { Attempt::Exists } else { Attempt::Created(7) }
            },
        );
        assert_eq!(made, Some(("/n3".to_string(), 7)));
        assert_eq!(tried, ["/n1", "/n2", "/n3"]);
    }

    #[test]
    fn it_gives_up_after_a_bounded_number_of_taken_names() {
        let mut tries = 0u32;
        let made: Option<(String, ())> = create_exclusive(
            || Some("/x".into()),
            |_| {
                tries += 1;
                Attempt::Exists
            },
        );
        assert!(made.is_none());
        assert_eq!(tries, MAX_NAME_ATTEMPTS);
    }

    #[test]
    fn another_failure_or_no_random_bytes_stops_at_once() {
        let mut tries = 0u32;
        let made: Option<(String, ())> = create_exclusive(
            || Some("/x".into()),
            |_| {
                tries += 1;
                Attempt::Failed
            },
        );
        assert!(made.is_none());
        assert_eq!(tries, 1);
        let mut tries = 0u32;
        let made: Option<(String, ())> = create_exclusive(
            || None,
            |_| {
                tries += 1;
                Attempt::Exists
            },
        );
        assert!(made.is_none());
        assert_eq!(tries, 0);
    }

    #[test]
    fn only_a_fresh_empty_object_of_ours_with_mode_0600_is_accepted() {
        const REG: u32 = 0o100_000;
        assert!(fresh_object_is_ours(REG | 0o600, 1000, 1000, 0));
        // some systems report no type bits for POSIX shared memory
        assert!(fresh_object_is_ours(0o600, 1000, 1000, 0));
        // someone else's object
        assert!(!fresh_object_is_ours(REG | 0o600, 1001, 1000, 0));
        // readable or writable by others
        assert!(!fresh_object_is_ours(REG | 0o666, 1000, 1000, 0));
        assert!(!fresh_object_is_ours(REG | 0o640, 1000, 1000, 0));
        assert!(!fresh_object_is_ours(REG | 0o4600, 1000, 1000, 0));
        // read-only for us: the plugin could not write the frames
        assert!(!fresh_object_is_ours(REG | 0o400, 1000, 1000, 0));
        // already has contents
        assert!(!fresh_object_is_ours(REG | 0o600, 1000, 1000, 4096));
        // a directory, a symbolic link, a socket
        assert!(!fresh_object_is_ours(0o040_000 | 0o600, 1000, 1000, 0));
        assert!(!fresh_object_is_ours(0o120_000 | 0o600, 1000, 1000, 0));
        assert!(!fresh_object_is_ours(0o140_000 | 0o600, 1000, 1000, 0));
    }
}
