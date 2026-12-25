//! Windows: every handle is opened for overlapped calls, which carry their
//! place, so that any number of threads read through one, and a thread can leave
//! a read to a disk that does not answer.

use super::Way;
use crate::pages::Pages;
use std::cell::{Cell, UnsafeCell};
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_DELETE: u32 = 4;
const ERROR_SHARING_VIOLATION: i32 = 32;
const WAIT_TIMEOUT: i32 = 258;
const ERROR_IO_INCOMPLETE: i32 = 996;
const ERROR_IO_PENDING: i32 = 997;
const INFINITE: u32 = u32::MAX;

/// Calls under way at once, at most.
const CALLS: usize = 4;
/// Bytes asked of each; 0: it was not started.
type Asked = [u32; CALLS];

/// `OVERLAPPED`, in which the system writes until the call is over.
#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: *mut c_void,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(security: *const c_void, manual: i32, set: i32, name: *const u16) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn ReadFile(file: *mut c_void, to: *mut u8, len: u32, done: *mut u32, call: *mut Overlapped) -> i32;
    fn WriteFile(file: *mut c_void, from: *const u8, len: u32, done: *mut u32, call: *mut Overlapped) -> i32;
    fn GetOverlappedResultEx(file: *mut c_void, call: *mut Overlapped, done: *mut u32, ms: u32, alert: i32) -> i32;
}

pub fn open(mut options: OpenOptions, path: &Path, way: Way, direct: bool) -> io::Result<File> {
    options.custom_flags(FILE_FLAG_OVERLAPPED | if direct { FILE_FLAG_NO_BUFFERING } else { 0 });
    if matches!(way, Way::Alone | Way::New) {
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }
    options.open(path).map_err(|e| match e.raw_os_error() {
        Some(ERROR_SHARING_VIOLATION) => io::ErrorKind::ResourceBusy.into(),
        _ => e,
    })
}

/// What the calls of a thread need, from their start until they are over: the
/// system writes in it all the while. The thread keeps it from one read to the
/// next, since making the events would cost as much as asking for a small one.
///
/// In an `Rc`, which nobody clones, and not in a `Box`: that would promise the
/// compiler that nobody else has this memory.
struct Calls {
    each: [UnsafeCell<Overlapped>; CALLS],
    /// They say that a call is over.
    events: [*mut c_void; CALLS],
}

thread_local! {
    static KEPT: Cell<Option<Rc<Calls>>> = const { Cell::new(None) };
}

impl Calls {
    fn new(events: [*mut c_void; CALLS]) -> Rc<Calls> {
        let each = events.map(|event| {
            UnsafeCell::new(Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                event,
            })
        });
        Rc::new(Calls { each, events })
    }

    /// Those of this thread, which have to be kept again once they are over.
    fn mine() -> Rc<Calls> {
        KEPT.take().unwrap_or_else(|| {
            // SAFETY: neither a name nor a security descriptor is given to read.
            Calls::new(std::array::from_fn(|_| unsafe { CreateEventW(null(), 1, 0, null()) }))
        })
    }

    /// For the next read or write of this thread; unless the system had no event to
    /// give, which may be over by then.
    fn keep(self: Rc<Calls>) {
        KEPT.set(Some(self).filter(|calls| calls.events.iter().all(|event| !event.is_null())));
    }

    /// Starts one call a piece with `start` (handle, place in the buffer, length),
    /// up to the first that is refused. All that were started before are over.
    fn start(
        &self,
        file: &File,
        at: u64,
        len: usize,
        pieces: usize,
        mut start: impl FnMut(*mut c_void, usize, u32, *mut Overlapped) -> i32,
    ) -> (Asked, io::Result<()>) {
        let mut asked = [0; CALLS];
        // pages for the direct calls, and no more than a call can take
        let size = len.div_ceil(pieces.clamp(1, CALLS)).next_multiple_of(64 << 10);
        if size > 1 << 30 {
            return (asked, Err(io::ErrorKind::InvalidInput.into()));
        }
        for (i, call) in self.each.iter().enumerate() {
            let left = len.saturating_sub(i * size).min(size) as u32;
            if left == 0 {
                break;
            }
            if self.events[i].is_null() {
                return (asked, Err(io::ErrorKind::OutOfMemory.into()));
            }
            let place = at + (i * size) as u64;
            // SAFETY: the last call that had it is over: it is this thread's alone.
            unsafe {
                (*call.get()).offset = place as u32;
                (*call.get()).offset_high = (place >> 32) as u32;
            }
            if start(file.as_raw_handle(), i * size, left, call.get()) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING) {
                    return (asked, Err(e));
                }
            }
            asked[i] = left;
        }
        (asked, Ok(()))
    }

    /// Waits until they are over, and wants each whole. None: one at least is
    /// still under way at the time `until`.
    fn end(&self, file: &File, asked: &Asked, until: Option<Instant>) -> Option<io::Result<()>> {
        let mut result = Ok(());
        for (call, &asked) in self.each.iter().zip(asked).filter(|(_, asked)| **asked > 0) {
            let left = |until: Instant| until.saturating_duration_since(Instant::now()).as_millis();
            let ms = until.map_or(INFINITE, |until| left(until).min((INFINITE - 1).into()) as u32);
            let mut done = 0;
            // SAFETY: the call was started on this handle, and has not moved since.
            if unsafe { GetOverlappedResultEx(file.as_raw_handle(), call.get(), &mut done, ms, 0) } == 0 {
                let e = io::Error::last_os_error();
                if until.is_some() && matches!(e.raw_os_error(), Some(WAIT_TIMEOUT | ERROR_IO_INCOMPLETE)) {
                    return None;
                }
                result = result.and(Err(e));
            } else if done != asked {
                result = result.and(Err(io::ErrorKind::UnexpectedEof.into()));
            }
        }
        Some(result)
    }

    /// Starts them, and waits for all: whatever failed, no memory is given back
    /// while the system may still use it.
    fn all(
        file: &File,
        at: u64,
        len: usize,
        pieces: usize,
        start: impl FnMut(*mut c_void, usize, u32, *mut Overlapped) -> i32,
    ) -> io::Result<()> {
        let calls = Calls::mine();
        let (asked, started) = calls.start(file, at, len, pieces, start);
        let ended = calls.end(file, &asked, None).expect("it waits without a limit");
        calls.keep();
        started.and(ended)
    }
}

impl Drop for Calls {
    fn drop(&mut self) {
        for event in self.events {
            // SAFETY: made by `mine` (closing a null one only fails), and used by
            // calls that are over: a thread keeps none under way, nor does
            // `Adrift` let any go before.
            unsafe { CloseHandle(event) };
        }
    }
}

pub fn read(file: &File, at: u64, out: &mut [u8], pieces: usize) -> io::Result<()> {
    let to = out.as_mut_ptr();
    Calls::all(file, at, out.len(), pieces, |handle, from, n, call| {
        // SAFETY: `start` keeps every piece within `out`, and `all` waits for each
        // before it comes back: `out`, borrowed alone, outlives them.
        unsafe { ReadFile(handle, to.add(from), n, null_mut(), call) }
    })
}

pub fn write(file: &File, at: u64, data: &[u8]) -> io::Result<()> {
    let bytes = data.as_ptr();
    Calls::all(file, at, data.len(), 1, |handle, from, n, call| {
        // SAFETY: as in `read`, and `data` is only read.
        unsafe { WriteFile(handle, bytes.add(from), n, null_mut(), call) }
    })
}

/// (The start of a call does not wait for the disk, not even when the data go
/// through the system's cache and are not there yet: it takes 12 to 30
/// microseconds of the 110 to 700 that a read takes, on a 990 PRO, December
/// 2026. In a folder that NTFS compresses or encrypts it is the whole read, and
/// no thread can leave it.)
pub fn read_within(
    file: &Arc<File>,
    at: u64,
    mut pages: Pages,
    len: usize,
    pieces: usize,
    time: Duration,
) -> Result<Pages, Option<Adrift>> {
    let to = pages[..len].as_mut_ptr();
    let calls = Calls::mine();
    let (asked, started) = calls.start(file, at, len, pieces, |handle, from, n, call| {
        // SAFETY: `start` keeps every piece within these `len` bytes, which nobody
        // looks at nor gives back before they are all over: `pages` goes with them
        // into `Adrift` otherwise.
        unsafe { ReadFile(handle, to.add(from), n, null_mut(), call) }
    });
    // (from now on: a thread that had no processor until here has not waited for
    // the disk)
    let until = Instant::now() + time;
    let Some(ended) = calls.end(file, &asked, Some(until)) else {
        let file = file.clone();
        return Err(Some(Adrift(Some(Left {
            file,
            calls,
            asked,
            _pages: pages,
        }))));
    };
    calls.keep();
    started.and(ended).map(|()| pages).map_err(|_| None)
}

/// A read that was given up. The system may write in its memory at any time
/// until it is over: it stays here as long.
pub struct Adrift(Option<Left>);

struct Left {
    file: Arc<File>,
    calls: Rc<Calls>,
    asked: Asked,
    _pages: Pages,
}

// SAFETY: this is the only `Rc` of these calls, which no thread uses any more; and
// events and files belong to the program, not to a thread.
unsafe impl Send for Left {}

impl Adrift {
    pub fn is_over(&self) -> bool {
        let over = |left: &Left| left.calls.end(&left.file, &left.asked, Some(Instant::now())).is_some();
        self.0.as_ref().is_none_or(over)
    }
}

impl Drop for Adrift {
    fn drop(&mut self) {
        if !self.is_over() {
            // (the program ends, or as good: the system has it for as long as it wants)
            std::mem::forget(self.0.take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::{Disk, Way};
    use crate::tests::Folder;

    /// The system had no event to give, once: the thread asks for others.
    #[test]
    fn a_thread_that_had_no_events_reads_again() {
        let folder = Folder::new("events");
        let path = folder.path().join("file");
        std::fs::write(&path, [7; 100]).unwrap();
        let disk = Disk::open(&path, Way::Write, false).unwrap();
        for way in 0..3 {
            KEPT.set(Some(Calls::new([null_mut(); CALLS])));
            let mut read = [0; 100];
            let works = [(); 2].map(|_| match way {
                0 => disk.read(0, &mut read, 1).is_ok(),
                1 => disk.write(0, &[7; 100]).is_ok(),
                _ => disk.read_within(0, Pages::new(100), 100, 1, crate::tests::LONG).is_ok(),
            });
            assert_eq!(works, [false, true], "{way}");
        }
    }
}
