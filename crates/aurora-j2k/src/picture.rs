//! What every path of this crate gives, and when it gives nothing: the levels of a picture, what its alpha holds, the limits of the caller,
//! and the reasons why no picture came out.

#[cfg(test)]
mod tests;

use std::cell::Cell;

/// Why no picture came out. A file that is cut or damaged is no error as long as it says something of its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Not a codestream, or one that is too damaged to say anything. The text tells what could not be read.
    Damaged(&'static str),
    /// Something of another part of the standard, which this crate does not decode.
    NotPart1(&'static str),
    /// Past the [`Limits`] of the caller.
    TooLarge,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Damaged(what) => write!(f, "not a JPEG 2000 file, or a damaged one: {what}"),
            Error::NotPart1(what) => write!(f, "a JPEG 2000 file that is not of Part 1: {what}"),
            Error::TooLarge => write!(f, "a picture past the limits"),
        }
    }
}

impl std::error::Error for Error {}

thread_local! {
    static HAS_RUN_SHORT: Cell<bool> = const { Cell::new(false) };
    /// The same, but for the pixels, which are the same however the picture is made.
    static HAS_LACKED_MEMORY: Cell<bool> = const { Cell::new(false) };
}

/// Whether the last picture that this thread was asked for lacked [`Limits::pixels`] or [`Limits::bytes`]. Then what came out may be
/// another picture than with more of them, or no picture where there would be one: a header that asks for too much passes for a damaged
/// one. When it is false, more of them would change nothing.
pub fn was_short() -> bool {
    HAS_RUN_SHORT.get()
}

/// Whether it lacked memory for something else than its pixels.
pub(crate) fn has_lacked_memory() -> bool {
    HAS_LACKED_MEMORY.get()
}

/// Another picture is asked for, which has lacked nothing yet: each path says it first.
pub(crate) fn begin() {
    HAS_RUN_SHORT.set(false);
    HAS_LACKED_MEMORY.set(false);
}

/// There is not enough left of what the [`Limits`] allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Full(());

impl Full {
    /// The only way to say it, for [`was_short`] to know.
    #[cold]
    pub fn now() -> Full {
        HAS_RUN_SHORT.set(true);
        HAS_LACKED_MEMORY.set(true);
        Full(())
    }
}

impl From<Full> for Error {
    fn from(_: Full) -> Error {
        Error::TooLarge
    }
}

/// What a picture may cost. Only what comes out counts, once halved: a file of any size may be asked small enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Its longest side.
    pub side: u64,
    pub pixels: u64,
    /// Bytes that it may hold at a time: its pixels, mips included, and all that it takes to make them. (Besides the pixels, 16 MB are
    /// always allowed. For a file such as those of textures, what its packets say is not counted: some fifty times the length of the
    /// file at worst.)
    pub bytes: u64,
}

/// What is always allowed besides the pixels: enough for a picture that a texture may be.
const REST: usize = 16 << 20;

/// Those of a texture: 16384 is the longest side that every graphics card of today takes.
impl Default for Limits {
    fn default() -> Self {
        Limits {
            side: 16384,
            pixels: 1 << 26,
            bytes: 512 << 20,
        }
    }
}

impl Limits {
    /// Refuses a picture of that size, whose levels take `bytes`.
    pub fn allow(&self, width: u64, height: u64, bytes: u64) -> Result<(), Error> {
        if width > self.side || height > self.side {
            return Err(Error::TooLarge);
        }
        // (no buffer has more than `isize::MAX` bytes, whatever the caller allows)
        let has_room = width.checked_mul(height).is_some_and(|pixels| pixels <= self.pixels);
        if !has_room || bytes > self.bytes.min(isize::MAX as u64) {
            HAS_RUN_SHORT.set(true);
            return Err(Error::TooLarge);
        }
        Ok(())
    }

    /// Bytes that are left for all the rest besides that many bytes of pixels.
    pub fn room(&self, pixels: usize) -> usize {
        let left = usize::try_from(self.bytes).unwrap_or(usize::MAX).saturating_sub(pixels);
        left.max(REST)
    }
}

/// One level of a picture: RGBA8, rows from top to bottom, from byte `start` of the buffer that holds all the levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mip {
    pub width: usize,
    pub height: usize,
    pub start: usize,
}

impl Mip {
    pub fn bytes(&self) -> usize {
        4 * self.width * self.height
    }

    /// A picture of that size, then its mips if they are wanted, down to 1 x 1, one after the other: each side is half of the one before,
    /// rounded down, and never below 1.
    pub fn chain(width: usize, height: usize, mips: bool) -> Vec<Mip> {
        let mut level = Mip { width, height, start: 0 };
        let mut levels = vec![level];
        while mips && level.width.max(level.height) > 1 {
            level = Mip {
                width: (level.width / 2).max(1),
                height: (level.height / 2).max(1),
                start: level.start + level.bytes(),
            };
            levels.push(level);
        }
        levels
    }
}

/// How many texels of a picture have which alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alpha {
    /// Below 250: one can see through.
    pub clear: usize,
    /// From 13 to 242: neither there nor away.
    pub partial: usize,
    pub texels: usize,
    /// All of them are at 255.
    pub full: bool,
}
