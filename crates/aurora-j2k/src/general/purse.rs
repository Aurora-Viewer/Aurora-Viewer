//! What the reading of a file may cost beyond its pixels.
//!
//! A file comes from a stranger, and a hundred bytes of it may announce billions of packets, thousands of tiles of thousands of components,
//! or a change of order for each of them. So every step that no pixel asks for is paid, from ONE purse for the whole picture that is filled
//! once, with what the bytes of the file are worth. A purse for each tile would be worth nothing: a file has as many tiles as it says.

/// Steps that may still be taken, of 1.2 to 3 ns each on a processor of 2021.
pub struct Purse {
    left: u64,
    is_overdrawn: bool,
}

impl Purse {
    /// That of a file of `bytes` bytes. COUNTED in December 2026: the headers and the packets of a sound file never took a quarter of it,
    /// on 30 000 made-up files of every kind (90 steps a byte at most, where thousands of blocks are announced and nearly none has
    /// anything), and those of 695 textures a 60th.
    pub fn for_file(bytes: usize) -> Purse {
        Purse::with(PER_FILE + PER_BYTE * bytes as u64)
    }

    /// That of the late planes of its blocks ([`super::any_block::BlockDecoder::late`]), when `pixels` pixels are asked. A step is a sample
    /// of a pass, 0.8 ns or so. Without a region of interest there is always enough: see [`LATE_PER_PIXEL`].
    pub fn for_late_planes(bytes: usize, pixels: usize) -> Purse {
        Purse::with(PER_FILE + LATE_PER_BYTE * bytes as u64 + LATE_PER_PIXEL * pixels as u64)
    }

    pub fn with(steps: u64) -> Purse {
        Purse {
            left: steps,
            is_overdrawn: false,
        }
    }

    pub fn left(&self) -> u64 {
        self.left
    }

    /// Takes `steps`. False when there were not as many: then nothing is left.
    #[inline(always)]
    pub fn pay(&mut self, steps: u64) -> bool {
        let is_paid = steps <= self.left;
        self.left = self.left.saturating_sub(steps);
        self.is_overdrawn |= !is_paid;
        is_paid
    }

    /// Whether some payment was more than there was.
    pub fn is_overdrawn(&self) -> bool {
        self.is_overdrawn
    }
}

/// A few milliseconds for the smallest file, then half a second for each million of bytes.
const PER_FILE: u64 = 1 << 20;
const PER_BYTE: u64 = 256;
const LATE_PER_BYTE: u64 = 100;
/// The four components that a picture uses, times the three passes of a plane, times the late planes: a band has 37 at most, with an
/// exponent of 31 and 7 guard bits, and the 16 highest ones are not late.
const LATE_PER_PIXEL: u64 = 4 * 3 * (37 - 16);
