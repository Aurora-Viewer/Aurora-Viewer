//! The bit window: where the decoder reads its input.
//!
//! DEFLATE packs bits from the low end of each byte, so an unaligned little-endian load at the byte of the current bit, shifted
//! by the bit's place in it, gives at least 57 valid bits. There is no bit buffer to keep: the only state is the bit position.
//!
//! Near the end of the input such a load would read past the slice. Instead of a careful loop for the last symbols, the rest of
//! the input is copied once into a buffer followed by zeros and decoding goes on in it with the same code: reading "past the end"
//! gives zeros, and the position tells afterwards whether bits that do not exist were used. A small section is copied whole at the
//! start (it costs less than leaving the loop once more), so it never changes window.

/// Inputs of at most this many bytes are decoded from the padded copy from the start.
const WHOLE: usize = 1024;
/// Zeros after the copy. A pass of the symbol loop that starts at or before the last real bit reads less than this past it.
const PAD: usize = 64;
/// How far before the end of the slice a pass may start: the bytes a pass can use, plus one 8-byte load.
pub(super) const PASS: usize = 40;

/// The buffer of the padded copy, kept by the inflater between streams.
pub(super) struct Tail([u8; WHOLE + PAD]);

impl Tail {
    pub fn new() -> Self {
        Self([0; WHOLE + PAD])
    }
}

/// A position in the input, and the memory its bits are read from.
pub(super) struct Window<'a> {
    input: &'a [u8],
    tail: &'a mut Tail,
    /// The bytes read now are those of `tail`, no longer those of `input`.
    in_tail: bool,
    /// Index in `input` of the first byte of the window.
    origin: usize,
    /// Current bit, from the window's first byte.
    pub pos: usize,
    /// Invariant: while `pos <= stop`, the `PASS` bytes from the byte of `pos` are readable at `base()`.
    pub stop: usize,
}

impl<'a> Window<'a> {
    /// A window at byte `at` of the input.
    pub fn new(input: &'a [u8], at: usize, tail: &'a mut Tail) -> Self {
        let mut w = Window {
            input,
            tail,
            in_tail: false,
            origin: 0,
            pos: 0,
            stop: 0,
        };
        w.seek(at);
        w
    }

    /// Moves to a byte of the input (at most its length).
    pub fn seek(&mut self, at: usize) {
        let at = at.min(self.input.len());
        if self.input.len() - at <= WHOLE {
            self.enter_tail(at);
        } else {
            (self.in_tail, self.origin) = (false, 0);
            self.pos = at * 8;
            self.stop = (self.input.len() - PASS) * 8;
        }
    }

    /// Moves to a bit of the input.
    pub fn jump(&mut self, bit: usize) {
        self.seek(bit >> 3);
        self.pos += bit & 7;
    }

    /// The current bit, from the start of the input.
    pub fn bit(&self) -> usize {
        self.origin * 8 + self.pos
    }

    fn enter_tail(&mut self, at: usize) {
        // `at` is within the last `WHOLE` bytes in every call; `min` keeps the copy in bounds whatever happens.
        let rest = &self.input[at..];
        let n = rest.len().min(WHOLE);
        self.tail.0[..n].copy_from_slice(&rest[..n]);
        self.tail.0[n..n + PAD].fill(0);
        (self.in_tail, self.origin) = (true, at);
        self.pos = 0;
        self.stop = n * 8;
    }

    /// Called when `pos` has passed `stop`: goes on in the padded copy. `false`: the input ended before `pos`.
    pub fn advance(&mut self) -> bool {
        if self.in_tail {
            return self.pos <= self.stop;
        }
        let (byte, bit) = (self.pos >> 3, self.pos & 7);
        if byte > self.input.len() {
            return false;
        }
        self.enter_tail(byte);
        self.pos = bit;
        self.pos <= self.stop
    }

    /// At least 57 bits from the current position; zeros after the end of the input.
    #[inline(always)]
    pub fn peek(&mut self) -> u64 {
        if self.pos > self.stop && !self.advance() {
            return 0;
        }
        // SAFETY: `pos <= stop`, so at least `PASS >= 8` bytes are readable from this byte (invariant of `stop`).
        unsafe { load(self.base(), self.pos) }
    }

    /// Whether more bits were used than the input holds.
    pub fn overrun(&self) -> bool {
        (self.origin * 8 + self.pos) > self.input.len() * 8
    }

    /// The input byte the current bit is in, or the next one if it is not the first bit of a byte.
    pub fn byte(&self) -> usize {
        self.origin + self.pos.div_ceil(8)
    }

    /// Input bytes from the current one.
    pub fn left(&self) -> usize {
        self.input.len().saturating_sub(self.origin + self.pos / 8)
    }

    /// Maximum distance in this zlib stream. The caller has validated CMF.
    pub fn history(&self) -> usize {
        256 << (self.input[0] >> 4)
    }

    pub fn input(&self) -> &'a [u8] {
        self.input
    }

    /// Where the bits are read from, until the window moves.
    pub fn base(&self) -> *const u8 {
        if self.in_tail { self.tail.0.as_ptr() } else { self.input.as_ptr() }
    }
}

/// At least 57 bits from bit `pos` of the memory at `base`.
///
/// # Safety
/// The 8 bytes from byte `pos / 8` must be readable.
#[inline(always)]
pub(super) unsafe fn load(base: *const u8, pos: usize) -> u64 {
    // SAFETY: the caller's promise.
    u64::from_le(unsafe { base.add(pos >> 3).cast::<u64>().read_unaligned() }) >> (pos & 7)
}

/// 8 bytes from `at`, zeros past the end.
#[inline(always)]
pub(super) fn word(data: &[u8], at: usize) -> u64 {
    match data.get(at..).and_then(|d| d.first_chunk()) {
        Some(b) => u64::from_le_bytes(*b),
        None => last_word(data, at),
    }
}
#[cold]
fn last_word(data: &[u8], at: usize) -> u64 {
    let mut b = [0; 8];
    if let Some(rest) = data.get(at..) {
        let n = rest.len().min(8);
        b[..n].copy_from_slice(&rest[..n]);
    }
    u64::from_le_bytes(b)
}

/// Has the value worked out here, not where the compiler would rather have it. The chain from symbol to symbol competes with the rest of
/// the step for the shift units, and a core serves the oldest instruction first: the chain has to come first in the code (measured: 11
/// cycles a symbol without this, 8.5 with it).
#[inline(always)]
pub(super) fn early(x: u64) -> u64 {
    crate::hidden::in_place(x)
}
