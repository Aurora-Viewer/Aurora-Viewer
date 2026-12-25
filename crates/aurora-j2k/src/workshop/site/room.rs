//! The memory of a picture, or of its BC7 blocks.
//!
//! It is taken when the first piece that writes there is made: a texture waits for its blocks for milliseconds, and what serves again soon
//! is still in the caches. All pieces write through the one address, each in its own rows.

use crate::memory::Field;
use std::sync::OnceLock;

/// Memory up to this size stays where it is for the next texture. (What is larger goes round among all of them.)
pub const SMALL: usize = 32 << 10;

#[derive(Default)]
pub struct Room(OnceLock<Buffer>);

struct Buffer {
    at: *mut u8,
    size: usize,
    memory: Memory,
}

/// Whose memory it is.
#[expect(dead_code, reason = "it is there to be dropped: the buffer has its address")]
enum Memory {
    Ours(Field),
    /// What the general decoder has made.
    Theirs(Vec<u8>),
}

// SAFETY: memory of its own, which goes with it. Who may touch which part of it is up to those who write through the address.
unsafe impl Send for Buffer {}
// SAFETY: as above.
unsafe impl Sync for Buffer {}

impl Room {
    /// One that is full already.
    pub fn of(mut bytes: Vec<u8>) -> Room {
        Room(OnceLock::from(Buffer {
            at: bytes.as_mut_ptr(),
            size: bytes.len(),
            memory: Memory::Theirs(bytes),
        }))
    }

    /// Where the bytes are, room for `size` of them: whoever asks first takes the memory, and all ask for as many.
    pub fn start(&self, size: usize) -> *mut u8 {
        let buffer = self.0.get_or_init(|| {
            let field = Field::new(size);
            Buffer {
                at: field.as_ptr(),
                size: field.size(),
                memory: Memory::Ours(field),
            }
        });
        assert!(size <= buffer.size, "all ask for as many bytes");
        buffer.at
    }

    /// The first bytes. `None`: nobody has written any.
    ///
    /// # Safety
    /// So many are written, and nobody writes there any more.
    pub unsafe fn bytes(&self, size: usize) -> Option<&[u8]> {
        let buffer = self.0.get()?;
        assert!(size <= buffer.size, "there is no such picture");
        // SAFETY: the caller's word, and there is that much of it.
        Some(unsafe { std::slice::from_raw_parts(buffer.at, size) })
    }

    /// The next texture needs that much: what the last one has left goes if it is too small.
    pub fn fit(&mut self, size: usize) {
        if self.0.get().is_some_and(|buffer| buffer.size < size) {
            self.0.take();
        }
    }

    /// The texture is gone: a small one stays for the next one.
    pub fn leave(&mut self) {
        let is_small = |buffer: &Buffer| matches!(buffer.memory, Memory::Ours(_)) && buffer.size <= SMALL;
        if self.0.get().is_some_and(|buffer| !is_small(buffer)) {
            self.0.take();
        }
    }
}
