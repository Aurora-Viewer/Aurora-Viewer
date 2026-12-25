//! The arithmetic decoder of one block out of the registers: between two passes, and on the rare occasions when a lane cannot follow the
//! others.

use super::registers::Kind;
use super::segment;
use crate::single::stream::Stream;

/// The interval A, 8000 to FFFF, and the DISTANCE from the code C to its top, `A - 1 - C`. With the distance, a decision of the decoder is
/// a comparison and a subtraction, and the bits that come in are those of [`Stream`] as they are.
#[derive(Clone, Copy)]
pub struct Coder {
    pub interval: u32,
    pub distance: u32,
    /// Bits of the stream that are in them.
    pub taken: u32,
}

/// Where a decoder takes its bits.
#[derive(Default)]
pub struct Source {
    pub stream: Stream,
    /// Late carries that the decoder has met.
    pub carries: usize,
    /// One of them took the code out of the interval, which no encoder does: what comes next depends on how the registers of the standard
    /// overflow. The lanes go on with anything, and `single` will decode the block again.
    pub broken: bool,
}

impl Source {
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn read<K: Kind>(&mut self, segment: &[u8]) {
        // SAFETY: asked of the caller.
        unsafe { segment::read::<K>(&mut self.stream, segment) }
        (self.carries, self.broken) = (0, false);
    }

    /// The bits of the stream from `place` on, the first one at the top: 57 of them are right.
    pub fn bits(&self, place: u32) -> u64 {
        let place = u64::from(place).min(self.stream.len());
        let from = &self.stream.bits[(place >> 3) as usize..];
        u64::from_be_bytes(*from.first_chunk().expect("a stream has 8 bytes after its last place")) << (place & 7)
    }

    /// The bits that come before the next late carry. None is taken past them until one more is wanted: that is when the decoder of the
    /// standard adds the carry.
    pub fn late(&self) -> u64 {
        self.stream.late[self.carries]
    }
}

impl Coder {
    pub const NONE: Coder = Coder {
        interval: 0x8000,
        distance: 0,
        taken: 0,
    };

    /// Before the first decision of a stream.
    pub fn new(source: &mut Source) -> Coder {
        // C begins with a zero of ours, then come the first 15 bits: as if they were wanted
        let mut coder = Coder {
            interval: 1,
            distance: 0,
            taken: 0,
        };
        coder.shift(15, source);
        coder
    }

    /// The interval doubles `count` times, 15 at most, and as many bits come into the code.
    pub fn shift(&mut self, count: u32, source: &mut Source) {
        self.interval <<= count;
        self.distance <<= count;
        self.take(count, source);
    }

    /// The last `count` bits of the distance, zeros so far, come from the stream; 1 to 15.
    pub fn take(&mut self, count: u32, source: &mut Source) {
        self.distance |= (source.bits(self.taken) >> (64 - count)) as u32;
        self.taken += count;
        while u64::from(self.taken) > source.late() {
            // the carry weighs as much as the last bit that came before it
            let carry = 1 << (u64::from(self.taken) - source.late());
            source.broken |= self.distance < carry;
            self.distance = self.distance.saturating_sub(carry);
            source.carries += 1;
        }
    }

    /// A decision whose less likely symbol has the probability `qe`: whether it is that one, and whether its context learns from it, which
    /// it does when, and only when, the interval is shifted.
    pub fn decide(&mut self, qe: u32, source: &mut Source) -> (bool, bool) {
        let upper = self.interval - qe;
        // the lower part is `qe` wide, and the code is there when its distance goes past the upper one
        let in_lower = self.distance >= upper;
        // the less likely symbol has the smaller part
        let unlikely = in_lower == (upper >= qe);
        if in_lower {
            (self.interval, self.distance) = (qe, self.distance - upper);
        } else {
            self.interval = upper;
        }
        let count = self.interval.leading_zeros() - 16;
        if count > 0 {
            self.shift(count, source);
        }
        (unlikely, count > 0)
    }
}
