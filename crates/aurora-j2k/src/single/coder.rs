//! The arithmetic decoder of annex C, in registers of 64 bits.
//!
//! The standard keeps an interval A and the place C of the code in it. A decision cuts the interval in two, Qe at the bottom and the rest
//! above; the part that holds the code is kept, and tells the symbol: the likely one for the larger part.
//!
//! - The code is kept complemented here, `V = !C`. Then `V + Qe` is the complement of `C - Qe`, and negative when the code is above Qe: a
//!   single addition compares and subtracts.
//! - A and V stay where they are in their registers when the interval has halved: it is Qe that is shifted down to their scale, by as many
//!   places S as A has leading zeros. A renormalisation is then one operation, whatever the number of its shifts, and new bits of the
//!   segment come 41 at a time or more.
//! - A context changes state when, and only when, the interval is renormalised: when S has changed.

use super::open_block::OpenBlock;

/// The decoder of a block, between two of its passes.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Coder {
    pub registers: Registers,
    pub source: Source,
}

/// What a decision needs, held in registers for the length of a pass.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Registers {
    /// A: 16 bits, the top one at bit `63 - scale`.
    pub interval: u64,
    /// V, at the same scale, with bits of the segment that are still to be used below: its last one is the last that was taken.
    pub code: u64,
    /// S. At least 8, so that the low byte of a state word falls off when it is shifted; [`FULL`] when the last bit of Qe is at bit 0.
    pub scale: u64,
}

/// Where its bits come from. It stays in memory: one decision in twenty looks at it.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Source {
    /// Bits taken from the segment.
    pub taken: u64,
    /// Bits that come before its next late carry (`Stream::late`).
    pub late: u64,
    /// `Stream::len` and `Stream::bits` of the segment.
    pub end: u64,
    pub bits: *const u8,
}

/// New bits are due when S goes past this.
pub const FULL: u64 = 48;

impl Coder {
    /// Of no block: a decoder that would read zeros for ever.
    pub const NONE: Coder = Coder {
        registers: Registers {
            interval: 1 << 63,
            code: !0,
            scale: 0,
        },
        source: Source {
            taken: 0,
            late: 0,
            end: 0,
            bits: [0; 8].as_ptr(),
        },
    };

    /// Before the first decision of the segment that `block` holds.
    pub fn new(block: &mut OpenBlock) -> Coder {
        let stream = &block.stream;
        let mut source = Source {
            taken: 0,
            late: stream.late[0],
            end: stream.len(),
            bits: stream.bits.as_ptr(),
        };
        // The 16 bits of the interval begin with a zero of ours, then come the first 15 of the segment: as if they were due.
        let mut registers = Registers {
            interval: 1,
            code: !0,
            scale: 63,
        };
        // SAFETY: the stream is that of the block, and has just been read.
        unsafe { registers.refill(&mut source, block) }
        Coder { registers, source }
    }
}

impl Registers {
    /// Takes as many bits of the segment as it needs for S to be 8 again.
    ///
    /// # Safety
    /// S is above [`FULL`]; `source` was made for `block`, and its stream has not changed since.
    #[inline(always)]
    pub unsafe fn refill(&mut self, source: &mut Source, block: &mut OpenBlock) {
        let count = self.scale - 8;
        if source.taken + count > source.late {
            // SAFETY: asked of the caller.
            *self = unsafe { self.refill_over_a_carry(source, block) };
            return;
        }
        // SAFETY: asked of the caller; A is never zero: `count` is 41 to 55.
        unsafe { self.take(count, source) }
    }

    /// Takes `count` more bits, 1 to 55.
    ///
    /// # Safety
    /// `source` is that of a block whose stream has not changed since.
    #[inline(always)]
    unsafe fn take(&mut self, count: u64, source: &mut Source) {
        let at = source.taken.min(source.end);
        // SAFETY: `end` leaves 8 bytes to read in the stream, which the caller vouches for.
        let next = unsafe { source.bits.add((at >> 3) as usize).cast::<u64>().read_unaligned() };
        let next = u64::from_be(next) << (at & 7);
        self.interval <<= count;
        self.code = (self.code << count).wrapping_add(next >> (64 - count));
        self.scale -= count;
        source.taken += count;
    }

    /// The same when a late carry is on the way: nothing is taken past it until all the bits before it are used and one more is wanted.
    /// That is when the decoder of the standard reads the byte that holds it, and adds it to C.
    ///
    /// By value both ways: a pointer to the registers, even on a way that is hardly ever taken, would keep them in memory all along a pass.
    ///
    /// # Safety
    /// That of `refill`.
    #[cold]
    #[inline(never)]
    unsafe fn refill_over_a_carry(mut self, source: &mut Source, block: &mut OpenBlock) -> Registers {
        while self.scale > FULL {
            let count = (self.scale - 8).min(source.late - source.taken);
            if count > 0 {
                // SAFETY: asked of the caller.
                unsafe { self.take(count, source) }
            }
            if self.scale > FULL {
                self.code = self.code.wrapping_sub(1);
                block.carries += 1;
                source.late = block.stream.late[block.carries];
                // No encoder makes the code leave the interval. Where a damaged segment does, what the registers of the standard say next
                // depends on how they overflow: `standard` will decode the block again, and until then any place in the interval will do.
                if (self.code.wrapping_add(self.interval) as i64) < 0 {
                    block.broken = true;
                    self.code = self.interval.wrapping_neg();
                }
            }
        }
        self
    }
}
