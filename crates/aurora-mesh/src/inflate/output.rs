//! The output: raw writes into a `Vec`'s spare room. Every copy is wide and may spill past the end of what it produces, so there is always
//! some room after the limit.

/// Room after the output position to start a pass of the single chain: its steps, and a slow one (258 bytes and the copies' overshoot).
pub(super) const ROOM: usize = 512;

pub(super) struct Output<'a> {
    v: &'a mut Vec<u8>,
    /// Bytes produced: they are written, the `Vec`'s own length lags behind. Never more than the capacity less `ROOM` when a decoder
    /// starts.
    pub len: usize,
    /// More bytes than this are refused.
    pub max: usize,
}

impl<'a> Output<'a> {
    /// An empty output with room for `guess` bytes.
    pub fn new(v: &'a mut Vec<u8>, max: usize, guess: usize) -> Self {
        v.clear();
        v.reserve(guess.min(max).saturating_add(2 * ROOM));
        Output { v, len: 0, max }
    }

    /// Makes room for `extra` more bytes, and `ROOM`.
    #[inline(always)]
    pub fn room(&mut self, extra: usize) {
        if self.v.capacity() - self.len < extra + ROOM {
            self.reserve(extra)
        }
    }

    #[cold]
    fn reserve(&mut self, extra: usize) {
        self.publish();
        self.v.reserve(extra + 2 * ROOM);
    }

    /// Doubles the room.
    pub fn grow(&mut self) {
        self.reserve(self.len.max(4096));
    }

    /// The length up to which a pass may start: `ROOM` bytes are writable after it.
    pub fn limit(&self) -> usize {
        (self.v.capacity() - ROOM).min(self.max)
    }

    fn publish(&mut self) {
        // SAFETY: every byte below `len` has been written by the decoders, which stay within the capacity.
        unsafe { self.v.set_len(self.len) }
    }

    pub fn finish(mut self) {
        self.publish();
    }

    /// Start of the output. Valid until it grows.
    #[inline(always)]
    pub fn start(&mut self) -> *mut u8 {
        self.v.as_mut_ptr()
    }

    pub fn stored(&mut self, b: &[u8]) {
        self.room(b.len());
        // SAFETY: `room` made place for `b` after `len`.
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.v.as_mut_ptr().add(self.len), b.len()) };
        self.len += b.len();
    }
}
