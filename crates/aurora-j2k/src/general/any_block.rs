//! One code-block of any style, any shape (4096 samples at most) and any number of bit-planes: what a [`crate::block::Job`] cannot say.
//!
//! Such blocks are rare, but a file may have nothing else: they are decoded as fast as the others can be, one after the other. The samples
//! are in tiles of 8 columns by 4 rows, each notion of the standard a bit in a word of 64 (`tile`, `samples`). The passes (`passes`) take
//! one decision at a time from an arithmetic decoder that never moves its registers (`coder`), or as many as there are when these are raw
//! bits (`raw`); the magnitudes are put together at the end, from the bits of all the planes (`magnitudes`).
//!
//! # What a style changes
//! - The passes that skip the arithmetic coder have files of their own.
//! - A segment that ends early, and contexts that start afresh, are between two passes: nothing in them knows.
//! - A stripe that does not see the one below has an empty border there.
//! - The symbols at the end of a clean-up are four decisions more. When they are wrong, the planes before are kept, and those only: that is
//!   what the planes tell by themselves, so that nothing has to be put aside.
//!
//! # What made-up files cost
//! A block may have 290 planes in a few bytes. Its late planes are those of [`calm`], where the decisions that say nothing are taken by the
//! hundred. And once they have used [`OVERDRAFT`] bits more than it has, a purse for the whole picture pays for them
//! ([`BlockDecoder::late`]): the block ends when that is empty. The other way round, a hundred megabytes may be there for a single pass:
//! [`most_bytes`] of them are looked at.

#[cfg(target_arch = "x86_64")]
mod bmi2;
mod calm;
mod coder;
#[cfg(target_arch = "x86_64")]
mod laid_out;
mod level;
mod magnitudes;
mod narrow;
mod passes;
mod raw;
mod samples;
mod standard;
mod stream;
mod tables;
#[cfg(test)]
mod tests;
mod tile;

use super::purse::Purse;
use crate::codestream::BlockStyle;
use coder::{Desk, Portable, Registers};
use level::Functions;
use magnitudes::Depth;
use raw::Raw;
use samples::Samples;
use standard::Standard;
use std::ops::Range;
use tables::States;

/// What a block is.
#[derive(Clone, Copy, Debug)]
pub struct BlockShape {
    pub width: usize,
    pub height: usize,
    /// Its band: 0 the lowest one, 1 high across, 2 high down, 3 both.
    pub band: u8,
    pub style: BlockStyle,
    /// Its bit-planes, those that a region of interest adds included.
    pub planes: u32,
    /// How many of the lowest ones are below the region of interest; 0: there is none.
    pub region_shift: u32,
    /// Bit-planes of its band, without a region of interest.
    pub band_planes: u32,
}

impl BlockShape {
    /// Bits of the longest sample that it may have, in halves of a quantiser step, its sign left out.
    pub fn bits(&self) -> u32 {
        self.depth().bits()
    }

    fn depth(&self) -> Depth {
        Depth {
            planes: self.planes,
            region_shift: self.region_shift,
            band_planes: self.band_planes,
            told: 0,
            is_uneven: false,
        }
    }
}

/// How the passes of the codeword segments ended against their bytes. An encoder leaves next to nothing after the last decision, and leaves
/// next to nothing out. COUNTED in December 2026: on 19 769 segments of the grid's textures, one byte unread at most, and two made up but
/// for 42 of them, never more than five; on 282 860 segments of made-up files, of every style, two made up at most, and one unread, or
/// three where the last passes were left out.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SegmentEnds {
    pub segments: u32,
    /// Those with more than one byte unread, or more than two made up.
    pub doubtful: u32,
    /// Those with more than three, or more than five.
    pub wrong: u32,
    /// What the others prove, in bits: bytes and passes that do not belong together would end as well once in 2^`proof` times.
    pub proof: u32,
}

/// What a segment of `length` bytes proves when it ends well.
fn proof(length: usize) -> u32 {
    (length / 4).max(1).ilog2()
}

/// More bytes than so many passes, one after the other, can read of a block of `samples`.
///
/// In a plane, a sample has a decision of its own, or a part of the six that a clean-up may need for four of them; and once in the block,
/// its sign. A decision takes 17 bits in three at most, beyond what the contexts give at the start (the tests prove it from the table of
/// their states), and there are 15 bits in two bytes when one of them is an FF. That is 1.14 bytes a sample and a plane, and 0.76 for the
/// sign.
pub fn most_bytes(samples: usize, passes: u32) -> usize {
    let planes = planes_of(passes) as usize;
    // (each pass may start with new contexts, and end with the four decisions of its symbols)
    samples * (5 * planes + 4) / 4 + 128 * passes as usize
}

/// Decodes one block at a time. The memory serves for the next one.
pub struct BlockDecoder {
    functions: Functions,
    samples: Samples,
    desk: Desk,
    raw: Raw,
    /// The bytes of a segment whose pieces are in several packets.
    joined: Vec<u8>,
    depth: Depth,
    /// Whether to find out how the segments end: `ends` and `unread` then grow with each block, which is left at the first segment that is
    /// over long before its passes are. What these find is noise, that takes twenty times as long as what an encoder writes.
    is_judge: bool,
    /// Bits that the segments of the block have used past their ends, but for [`FREE`] each.
    overdrawn: u64,
    /// Samples that may still be passed by in the late planes of blocks whose bytes are far too few for them, each pass counted by itself.
    /// No encoder writes such blocks, but they mean something, and a few of them are decoded to the end.
    pub late: Purse,
    /// Passes that were decoded: all of them, unless the block turned out to be unsound.
    pub passes: u32,
    pub ends: SegmentEnds,
    /// Bytes that the last segment left unread.
    pub unread: usize,
}

impl Default for BlockDecoder {
    fn default() -> Self {
        BlockDecoder {
            functions: Functions::best(),
            samples: Samples::default(),
            desk: Desk::default(),
            raw: Raw::default(),
            joined: vec![],
            depth: Depth::default(),
            is_judge: false,
            overdrawn: 0,
            late: Purse::with(0),
            passes: 0,
            ends: SegmentEnds::default(),
            unread: 0,
        }
    }
}

/// The first pass of the first plane that is looked at with `calm`.
const FIRST_DEEP: u32 = 3 * calm::DEEP - 2;
/// Bits that the late planes of a block may use past the ends of its segments before [`BlockDecoder::late`] pays for them. Between that and
/// what `calm` does, no block takes much longer than its bytes and 16 planes pay for.
const OVERDRAFT: u64 = 1024;
/// Those that any segment may use without a word: encoders leave a few bytes out where they know what a decoder reads instead.
const FREE: u64 = 64;

/// Bytes of the lists that a pass may be laid out in: 256 tiles at most, and 1025 decisions. They double, and what was in them is copied.
const LAID_OUT: usize = 3 * (256 * 16 + 1025 * 4);

/// How the passes of a block went.
enum Outcome {
    Done,
    /// A symbol at the end of a plane is not what an encoder writes, or there are more passes than planes.
    Unsound,
    /// There are too few bytes for its late planes, and nothing else pays for them: see [`OVERDRAFT`]. For a judge: for any of its passes.
    Overdrawn,
    /// The registers of the standard overflow in one of its segments: only [`Standard`] knows what comes then.
    Broken,
}

impl BlockDecoder {
    /// One that finds out how the segments of its blocks end, for `ends` and `unread`.
    pub fn judge() -> BlockDecoder {
        BlockDecoder {
            is_judge: true,
            ..BlockDecoder::default()
        }
    }

    /// Bytes that a decoder holds for a block of that `shape`, at most: for its samples, for its bytes when they are in several pieces that
    /// have to be put together, and for a segment. Each of these lists is still there for the next block, as large as it is. `length`: the
    /// bytes of the block.
    pub fn memory(shape: &BlockShape, passes: u32, length: usize, is_in_pieces: bool) -> [usize; 3] {
        let (width, height) = (shape.width, shape.height);
        // (those below the last plane are not decoded)
        let passes = passes.min(passes_of(shape.planes));
        // (that list doubles, and what was in it is copied)
        let together = if is_in_pieces { 3 * length } else { 0 };
        // a segment as a number, raw or not, and the places of its carries: eight bytes for two
        let segment = 6 * length.min(most_bytes(width * height, passes)) + 128;
        [
            Samples::memory(width, height, planes_of(passes) as usize),
            together,
            segment + LAID_OUT,
        ]
    }

    /// Decodes a block. `pieces`: where each packet put its bytes in `bytes`, and how many passes they are for. False when a symbol at the
    /// end of a plane is not what an encoder writes: the damage is in the three passes before it, and the block stays as it was before
    /// them.
    pub fn decode(&mut self, shape: &BlockShape, bytes: &[u8], pieces: impl Iterator<Item = (Range<usize>, u32)> + Clone) -> bool {
        // out of `self` meanwhile, for the segments borrow them
        let mut joined = std::mem::take(&mut self.joined);
        let ends = self.ends;
        let mut outcome = self.segments(shape, bytes, pieces.clone(), &mut joined, false);
        if let Outcome::Broken = outcome {
            self.ends = ends;
            outcome = self.segments(shape, bytes, pieces, &mut joined, true);
        }
        self.desk.calm.say(&mut self.samples);
        self.joined = joined;
        // (`ends` says it when a judge stops there)
        matches!(outcome, Outcome::Done) || self.is_judge && matches!(outcome, Outcome::Overdrawn)
    }

    /// All the segments of a block, by the arithmetic decoder of the standard when it `is_exact`.
    fn segments(
        &mut self,
        shape: &BlockShape,
        bytes: &[u8],
        pieces: impl Iterator<Item = (Range<usize>, u32)>,
        joined: &mut Vec<u8>,
        is_exact: bool,
    ) -> Outcome {
        self.samples.open(shape.width, shape.height, shape.style.is_causal());
        self.desk.states = States::INITIAL;
        self.desk.calm.forget();
        self.depth = shape.depth();
        let mut pieces = pieces.peekable();
        self.overdrawn = 0;
        self.passes = 0;
        while let Some((place, mut passes)) = pieces.next() {
            // the pieces of a segment, from all the layers, one after the other
            let mut segment = &bytes[place];
            joined.clear();
            while let Some((place, more)) = pieces.next_if(|_| !shape.style.starts_segment(self.passes + passes)) {
                if joined.is_empty() {
                    joined.extend_from_slice(segment);
                }
                joined.extend_from_slice(&bytes[place]);
                passes += more;
            }
            if !joined.is_empty() {
                segment = joined;
            }
            // (those below the last plane are not decoded)
            let most = most_bytes(shape.width * shape.height, passes.min(passes_of(shape.planes)));
            segment = &segment[..segment.len().min(most)];
            let is_raw = shape.style.is_raw(self.passes);
            let passes = self.passes..self.passes + passes;
            let (outcome, used) = if is_raw {
                self.raw_passes(shape, segment, passes)
            } else if is_exact {
                self.exact_passes(shape, segment, passes)
            } else {
                self.arithmetic_passes(shape, segment, passes)
            };
            if self.is_judge && matches!(outcome, Outcome::Done | Outcome::Overdrawn) {
                self.look_at_end(segment, used, is_raw);
            }
            if !matches!(outcome, Outcome::Done) {
                return outcome;
            }
            self.overdrawn += overdraft(segment, used);
        }
        Outcome::Done
    }

    /// Pass `number` is about to begin, after others that have `used` so many bits of its segment: why the block ends before it, if it
    /// does.
    fn ends_before(&mut self, shape: &BlockShape, number: u32, segment: &[u8], used: u64) -> Option<Outcome> {
        if number >= passes_of(shape.planes) {
            return Some(Outcome::Unsound);
        }
        let own = overdraft(segment, used);
        let is_overdrawn = self.is_judge && own > 0 || number >= FIRST_DEEP && self.overdrawn + own > OVERDRAFT;
        let is_paid = !is_overdrawn || self.late.pay((shape.width * shape.height) as u64);
        (!is_paid).then_some(Outcome::Overdrawn)
    }

    /// Room for the planes of all the passes before number `end`, which are about to be made.
    fn begin(&mut self, end: u32) {
        let planes = planes_of(end);
        self.samples.add_planes((planes - self.depth.told) as usize);
        (self.depth.told, self.depth.is_uneven) = (planes, end % 3 == 2);
        self.passes = end;
    }

    /// The passes of a raw segment, and how many of its bits they used.
    fn raw_passes(&mut self, shape: &BlockShape, segment: &[u8], passes: Range<u32>) -> (Outcome, u64) {
        self.raw.open(segment);
        for number in passes {
            if let Some(outcome) = self.ends_before(shape, number, segment, self.raw.used()) {
                return (outcome, self.raw.used());
            }
            self.begin(number + 1);
            let pass = if number % 3 == 1 {
                self.functions.raw_significance
            } else {
                self.functions.raw_refinement
            };
            // SAFETY: `Functions::best` gave what this processor can run.
            unsafe { pass(&mut self.raw, &mut self.samples) }
            self.desk.calm.forget();
        }
        (Outcome::Done, self.raw.used())
    }

    /// The same for an arithmetic-coded segment.
    fn arithmetic_passes(&mut self, shape: &BlockShape, segment: &[u8], passes: Range<u32>) -> (Outcome, u64) {
        let mut registers = self.desk.segment.open(segment);
        // in a narrow block, as many at once as have nothing in between
        let are_together = self.samples.is_narrow() && !shape.style.has_symbols() && !shape.style.resets() && !self.is_judge;
        let mut from = passes.start;
        while from < passes.end {
            let is_deep = from >= FIRST_DEEP;
            let used = self.desk.segment.used(&registers);
            if let Some(outcome) = self.ends_before(shape, from, segment, used) {
                return (outcome, used);
            }
            let to = if are_together && !is_deep {
                passes.end.min(FIRST_DEEP).min(passes_of(shape.planes))
            } else {
                from + 1
            };
            self.begin(to);
            self.run(shape.band, from..to, is_deep, &mut registers);
            let is_sound = !(shape.style.has_symbols() && (to - 1).is_multiple_of(3)) || self.symbols(&mut registers);
            if self.desk.segment.is_broken {
                return (Outcome::Broken, 0);
            }
            if !self.end(shape, is_sound) {
                return (Outcome::Unsound, 0);
            }
            from = to;
        }
        (Outcome::Done, self.desk.segment.used(&registers))
    }

    /// Some passes of a segment: a single one, unless the block is narrow.
    fn run(&mut self, band: u8, passes: Range<u32>, is_deep: bool, registers: &mut Registers) {
        let (desk, samples) = (&mut self.desk, &mut self.samples);
        let number = passes.start;
        if is_deep {
            // SAFETY: `Portable` wants nothing.
            let mut coder = unsafe { coder::Floating::<Portable>::take(registers) };
            if desk.calm.pass_over(&mut coder, &desk.states, samples, number) {
                *registers = coder.leave();
                return;
            }
        }
        let (depth, band) = (usize::from(is_deep), usize::from(band));
        // SAFETY: `Functions::best` gave what this processor can run.
        unsafe {
            if samples.is_narrow() {
                self.functions.narrow[depth][band](registers, desk, samples, (number as usize).div_ceil(3), passes);
            } else {
                let pass = match number % 3 {
                    0 => self.functions.cleanup[depth][band],
                    1 => self.functions.significance[depth][band],
                    _ => self.functions.refinement,
                };
                pass(registers, desk, samples);
            }
        }
        if is_deep {
            desk.calm.made(number);
        }
    }

    /// Whether the symbols at the end of a clean-up are right.
    fn symbols(&mut self, registers: &mut Registers) -> bool {
        // SAFETY: `Portable` wants nothing.
        let mut coder = unsafe { coder::Floating::<Portable>::take(registers) };
        let are_right = passes::symbols(&mut coder, &mut self.desk);
        *registers = coder.leave();
        are_right
    }

    /// The same as the standard writes it.
    #[cold]
    fn exact_passes(&mut self, shape: &BlockShape, segment: &[u8], passes: Range<u32>) -> (Outcome, u64) {
        let mut coder = Standard::open(segment);
        for number in passes {
            if let Some(outcome) = self.ends_before(shape, number, segment, coder.used()) {
                return (outcome, coder.used());
            }
            self.begin(number + 1);
            if !self.desk.calm.pass_over(&mut coder, &self.desk.states, &mut self.samples, number) {
                coder.pass(shape.band, number, &mut self.desk, &mut self.samples);
                self.desk.calm.made(number);
            }
            let is_sound = !(shape.style.has_symbols() && number.is_multiple_of(3)) || passes::symbols(&mut coder, &mut self.desk);
            if !self.end(shape, is_sound) {
                return (Outcome::Unsound, 0);
            }
        }
        (Outcome::Done, coder.used())
    }

    /// An arithmetic-coded pass is over, and what it says at its end `is_sound`, or not: the plane is forgotten then.
    fn end(&mut self, shape: &BlockShape, is_sound: bool) -> bool {
        if !is_sound {
            self.depth.told -= 1;
        }
        if shape.style.resets() {
            self.desk.states = States::INITIAL;
        }
        is_sound
    }

    /// Counts how a segment ends, whose passes have `used` so many bits.
    fn look_at_end(&mut self, segment: &[u8], used: u64, is_raw: bool) {
        let end = SegmentEnd::of(segment, used, is_raw);
        self.unread = end.unread;
        let is_off = |unread: usize, made_up: u64| end.unread > unread || end.made_up > made_up;
        self.ends.segments += 1;
        if is_off(1, 2) {
            self.ends.doubtful += 1;
        } else {
            self.ends.proof += proof(segment.len());
        }
        self.ends.wrong += u32::from(is_off(3, 5));
    }

    /// The samples of the block, in halves of a quantiser step, its rows `stride` apart among the zeros of `out`; in a lossless file, half
    /// a step is no value. Those of a region of interest are back at their place. The numbers have room for them: [`BlockShape::bits`].
    pub fn write_16(&self, is_lossless: bool, stride: usize, out: &mut [i16]) {
        self.write(self.functions.write_16, is_lossless, stride, out);
    }
    pub fn write_32(&self, is_lossless: bool, stride: usize, out: &mut [i32]) {
        self.write(self.functions.write_32, is_lossless, stride, out);
    }
    pub fn write_64(&self, is_lossless: bool, stride: usize, out: &mut [i64]) {
        self.write(self.functions.write_64, is_lossless, stride, out);
    }

    fn write<V: magnitudes::Value>(&self, write: level::Write<V>, is_lossless: bool, stride: usize, out: &mut [V]) {
        debug_assert!((self.depth.bits() as usize) < 8 * V::BYTES);
        // SAFETY: `Functions::best` gave what this processor can run.
        unsafe { write(&self.samples, &self.depth, is_lossless, stride, out) }
    }
}

/// How many passes a block has at most.
fn passes_of(planes: u32) -> u32 {
    (3 * planes).saturating_sub(2)
}

/// And how many planes so many passes go through: the first one is the clean-up of the highest plane.
fn planes_of(passes: u32) -> u32 {
    (passes + 1) / 3 + 1
}

/// How many bits more than those of its `segment`, and [`FREE`] others, the passes have `used`.
fn overdraft(segment: &[u8], used: u64) -> u64 {
    used.saturating_sub(8 * segment.len() as u64 + FREE)
}

/// How the passes of a segment ended against its bytes.
struct SegmentEnd {
    unread: usize,
    /// Bytes that were read behind its end, or behind a marker in it.
    made_up: u64,
}

impl SegmentEnd {
    /// Of a segment whose passes `used` so many bits. (A byte that the arithmetic decoder has begun is not unread, but the last one that it
    /// has is counted: it always is one ahead.)
    fn of(segment: &[u8], used: u64, is_raw: bool) -> SegmentEnd {
        let (mut bits, mut read, mut last) = (0, 0, 0);
        for &byte in segment {
            // (the arithmetic decoder never goes past a marker)
            if bits >= used || last == 0xFF && byte > 0x8F && !is_raw {
                break;
            }
            bits += if last == 0xFF { 7 } else { 8 };
            (read, last) = (read + 1, byte);
        }
        let missing = used.saturating_sub(bits);
        if is_raw {
            // ones, eight to a byte, but for those that come after eight ones
            let first = if last == 0xFF { 7 } else { 8 };
            let made_up = if missing == 0 {
                0
            } else {
                1 + missing.saturating_sub(first).div_ceil(7)
            };
            return SegmentEnd {
                unread: segment.len() - read,
                made_up,
            };
        }
        if missing == 0 {
            return SegmentEnd {
                unread: segment.len() + 1 - read,
                made_up: 0,
            };
        }
        // Behind the last byte it finds one more, FF: that one is not counted. Then it is as before a marker.
        if last == 0xFF {
            SegmentEnd {
                unread: segment.len() + 1 - read,
                made_up: missing.div_ceil(8),
            }
        } else {
            SegmentEnd {
                unread: 0,
                made_up: missing.saturating_sub(8).div_ceil(8),
            }
        }
    }
}
