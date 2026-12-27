//! Where the bytes of the blocks are.
//!
//! What a packet brings to a block is a CONTRIBUTION: where its bytes start, how many passes they are for, and the length of each of its
//! codeword segments; in numbers of as few bytes as they need, for a file says a segment in three bits. Those of a block are linked in a
//! ring: the last one knows the first one, which is all that a reader needs, and a block has only one place to keep.

use super::states::NONE;
use crate::codestream::BlockStyle;
use crate::general::memory::{Full, copy_lists, grow, held, pay};
use std::ops::Range;

/// The bits of a place that say where it is in its chunk, and the bytes of a chunk.
const CHUNK_BITS: u32 = 18;
const CHUNK: usize = 1 << CHUNK_BITS;
/// Bytes of the longest contribution, and a few more: 164 passes that are a segment each, whose lengths have 31 bits at most.
const LONGEST: usize = 1024;
/// Those of a length that is written as a number, at most: its 31 bits, seven a byte.
pub const LONGEST_LENGTH: usize = 5;
/// The first bytes of a contribution: the place of the next one of the same block; after its last one, that of its first one.
const LINK: usize = 4;

/// The contributions of all the packets, in their order. The place of one is a number that only grows. After the link come the number of
/// the packet, where the bytes start in the body of that packet, the passes, in one byte, and the lengths. They are in chunks of memory
/// that never move, but for the first one.
#[derive(Default)]
pub struct Contributions {
    chunks: Vec<Vec<u8>>,
    current: usize,
}

/// Writes a number, seven bits a byte, the lowest ones first: all its bytes but the last one have their highest bit.
#[inline(always)]
pub fn write_number(bytes: &mut Vec<u8>, mut number: u64) {
    while number > 127 {
        bytes.push(number as u8 | 128);
        number >>= 7;
    }
    bytes.push(number as u8);
}

/// Takes one from the start of `bytes`.
#[inline(always)]
pub fn take_number(bytes: &mut &[u8]) -> usize {
    let (mut number, mut shift) = (0, 0);
    while let Some((&byte, rest)) = bytes.split_first() {
        *bytes = rest;
        number |= usize::from(byte & 127) << shift;
        if byte < 128 {
            break;
        }
        shift += 7;
    }
    number
}

/// Where a place is in its chunk.
#[inline(always)]
fn in_chunk(place: u32) -> usize {
    place as usize & (CHUNK - 1)
}

/// One of them, as it is read.
struct Contribution<'a> {
    packet: usize,
    /// Where its bytes start in the body of that packet.
    at: usize,
    passes: u32,
    lengths: &'a [u8],
}

impl Contributions {
    pub fn clear(&mut self) {
        self.chunks.iter_mut().for_each(Vec::clear);
        self.current = 0;
    }

    pub fn copy_from(&mut self, other: &Contributions) {
        copy_lists(&mut self.chunks, &other.chunks);
        self.current = other.current;
    }

    pub fn held(&self) -> usize {
        held(&self.chunks) + self.chunks.iter().map(held).sum::<usize>()
    }

    /// After all those that there are, and before those that come.
    #[inline(always)]
    pub fn end(&self) -> u32 {
        (self.current as u32) << CHUNK_BITS | self.chunks.get(self.current).map_or(0, Vec::len) as u32
    }

    /// Room for one more: in the chunk under way, which grows up to its full size, or in the next one.
    #[cold]
    fn make_room(&mut self, free: &mut usize) -> Result<(), Full> {
        if self.current == self.chunks.len() {
            // (no more places)
            if self.current >> (32 - CHUNK_BITS) > 0 {
                return Err(Full::now());
            }
            grow(&mut self.chunks, free)?;
            // most tiles have few: only the first chunk starts small
            let bytes = if self.current == 0 { 4 * LONGEST } else { CHUNK };
            pay(free, bytes)?;
            self.chunks.push(Vec::with_capacity(bytes));
            return Ok(());
        }
        let chunk = &mut self.chunks[self.current];
        if chunk.len() + LONGEST > CHUNK {
            self.current += 1;
            return Ok(());
        }
        let bytes = (2 * chunk.capacity()).clamp(chunk.len() + LONGEST, CHUNK);
        // (what is there is copied: for a moment it is there twice)
        if bytes > *free {
            return Err(Full::now());
        }
        pay(free, bytes - chunk.capacity())?;
        chunk.reserve_exact(bytes - chunk.len());
        Ok(())
    }

    /// Begins one, whose lengths come next, and gives its place.
    #[inline(always)]
    pub fn begin(&mut self, packet: u32, at: usize, passes: u32, free: &mut usize) -> Result<u32, Full> {
        let is_full = |chunk: &Vec<u8>| chunk.capacity() - chunk.len() < LONGEST;
        while self.chunks.get(self.current).is_none_or(is_full) {
            self.make_room(free)?;
        }
        let place = self.end();
        let chunk = &mut self.chunks[self.current];
        chunk.extend_from_slice(&[0; LINK]);
        write_number(chunk, packet.into());
        write_number(chunk, at as u64);
        chunk.push(passes as u8);
        Ok(place)
    }

    /// The length of the next segment of the one that was begun.
    #[inline(always)]
    pub fn add_length(&mut self, length: u32) {
        write_number(&mut self.chunks[self.current], length.into());
    }

    /// Puts the one at `place` after the `last` one of its block.
    #[inline(always)]
    pub fn link(&mut self, place: u32, last: &mut u32) {
        let first = if *last == NONE { place } else { self.next(*last) };
        self.set_next(place, first);
        if *last != NONE {
            self.set_next(*last, place);
        }
        *last = place;
    }

    /// The bytes of its chunk from `place` on.
    #[inline(always)]
    fn from(&self, place: u32) -> &[u8] {
        &self.chunks[(place >> CHUNK_BITS) as usize][in_chunk(place)..]
    }

    #[inline(always)]
    fn next(&self, place: u32) -> u32 {
        self.from(place).first_chunk().map_or(NONE, |bytes| u32::from_le_bytes(*bytes))
    }

    #[inline(always)]
    fn set_next(&mut self, place: u32, next: u32) {
        self.chunks[(place >> CHUNK_BITS) as usize][in_chunk(place)..][..LINK].copy_from_slice(&next.to_le_bytes());
    }

    #[inline(always)]
    fn read(&self, place: u32) -> Contribution<'_> {
        let mut rest = &self.from(place)[LINK..];
        let (packet, at) = (take_number(&mut rest), take_number(&mut rest));
        let (passes, lengths) = rest.split_first().map_or((0, rest), |(&passes, lengths)| (passes, lengths));
        Contribution {
            packet,
            at,
            passes: passes.into(),
            lengths,
        }
    }

    /// Looks at the segments of the last contribution of a block of that style, which has `passes` passes with it: `is_whole` is told where
    /// each segment starts in its packet, its length and its passes. The first one that is not whole takes with it all those that follow:
    /// they are left out, and this says so.
    pub fn check(&mut self, place: u32, style: BlockStyle, passes: u32, mut is_whole: impl FnMut(usize, usize, u32) -> bool) -> bool {
        let Contribution {
            mut at,
            passes: count,
            mut lengths,
            ..
        } = self.read(place);
        let mut left = count;
        while left > 0 {
            let some = left.min(style.passes_left(passes - left));
            let length = take_number(&mut lengths);
            if !is_whole(at, length, some) {
                break;
            }
            at += length;
            left -= some;
        }
        if left > 0 {
            // its passes are the byte after two numbers
            let bytes = self.from(place);
            let mut rest = &bytes[LINK..];
            take_number(&mut rest);
            take_number(&mut rest);
            let passes_at = in_chunk(place) + bytes.len() - rest.len();
            self.chunks[(place >> CHUNK_BITS) as usize][passes_at] = (count - left) as u8;
        }
        left > 0
    }
}

/// What is there of a codeword segment that goes past the end of the bytes, and its passes. Its block is the one with that last
/// contribution.
#[derive(Clone, Copy)]
pub struct CutPiece {
    pub last: u32,
    pub at: usize,
    pub length: usize,
    pub passes: u32,
}

/// The pieces of the bytes of a block, in their order: where they are, and how many passes they are for.
#[derive(Clone)]
pub struct Pieces<'a> {
    contributions: &'a Contributions,
    bodies: Bodies<'a>,
    style: BlockStyle,
    /// The next contribution, and the last one of the block.
    next: u32,
    last: u32,
    /// Of the one being read: where the next piece starts, the passes left, and the lengths.
    at: usize,
    left: u32,
    lengths: &'a [u8],
    /// Passes until there.
    done: u32,
    /// What comes after the last contribution.
    cut_piece: Option<CutPiece>,
}

/// Where the bodies of the packets are.
#[derive(Clone, Copy)]
pub struct Bodies<'a> {
    /// The start of each, and the end of them all.
    pub starts: &'a [usize],
    pub end: usize,
    /// The contributions from that place on do not count.
    pub good: u32,
}

impl<'a> Pieces<'a> {
    /// Those of the block whose last contribution is `last`.
    #[inline(always)]
    pub fn new(contributions: &'a Contributions, bodies: Bodies<'a>, style: BlockStyle, last: u32, cut: Option<&CutPiece>) -> Pieces<'a> {
        Pieces {
            contributions,
            bodies,
            style,
            next: if last == NONE { NONE } else { contributions.next(last) },
            last,
            at: 0,
            left: 0,
            lengths: &[],
            done: 0,
            cut_piece: cut.filter(|cut| cut.last == last).copied(),
        }
    }
}

impl Iterator for Pieces<'_> {
    type Item = (Range<usize>, u32);

    #[inline(always)]
    fn next(&mut self) -> Option<(Range<usize>, u32)> {
        while self.left == 0 {
            if self.next >= self.bodies.good {
                return self.cut_piece.take().map(|cut| (cut.at..cut.at + cut.length, cut.passes));
            }
            let place = self.next;
            let Contribution {
                packet,
                at,
                passes,
                lengths,
            } = self.contributions.read(place);
            (self.at, self.left, self.lengths) = (self.bodies.starts[packet] + at, passes, lengths);
            self.next = if place == self.last { NONE } else { self.contributions.next(place) };
        }
        let passes = self.left.min(self.style.passes_left(self.done));
        let start = self.at;
        self.at += take_number(&mut self.lengths);
        self.left -= passes;
        self.done += passes;
        // (a segment without a byte may come after the last one)
        Some((start.min(self.bodies.end)..self.at.min(self.bodies.end), passes))
    }
}
