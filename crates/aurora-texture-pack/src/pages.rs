//! Memory that the disk fills by itself: whole pages, from a page boundary on.

use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::ptr::NonNull;

/// Places, lengths and memory of the calls that go past the system's cache are
/// multiples of this.
pub const PAGE: usize = 4096;

pub struct Pages {
    at: NonNull<u8>,
    size: usize,
}

// SAFETY: plain memory with one owner.
unsafe impl Send for Pages {}
// SAFETY: shared, it can only be read.
unsafe impl Sync for Pages {}

impl Pages {
    /// Zeros: `len` bytes, up to the end of the last page.
    pub fn new(len: usize) -> Pages {
        let size = len.max(1).next_multiple_of(PAGE);
        let layout = Self::layout(size);
        // SAFETY: the size is not zero.
        let at = unsafe { alloc_zeroed(layout) };
        let Some(at) = NonNull::new(at) else { handle_alloc_error(layout) };
        Pages { at, size }
    }

    fn layout(size: usize) -> Layout {
        // (a record is 512 MB at most, `index::LONGEST`)
        Layout::from_size_align(size, PAGE).expect("a size that memory can have")
    }

    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        // SAFETY: allocated by `new`, with this very layout.
        unsafe { dealloc(self.at.as_ptr(), Self::layout(self.size)) }
    }
}

impl std::ops::Deref for Pages {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: `size` bytes, all written once (zeros), borrowed with `self`.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.size) }
    }
}

impl std::ops::DerefMut for Pages {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `deref`, and `self` is borrowed alone.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.size) }
    }
}
