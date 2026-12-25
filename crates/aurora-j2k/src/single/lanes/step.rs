//! One decision of sixteen arithmetic decoders at once, in registers of 128 bits.
//!
//! The registers of a lane are 16 bits: its interval, and the DISTANCE from the code to the top of the interval. The unlikely symbol takes
//! the lower part, Qe wide, when the distance goes past the upper one; a shift is a multiplication by a power of two, read from the top
//! byte of the new interval. The bits that come next in the stream, `ahead`, are 15 with a mark behind them, taken anew every 8 decisions,
//! which use 8 of them on average. When that is not enough, or when a shift is over 7, `ahead` ends up zero: the lane has got lost, and its
//! 8 decisions are to be taken again.
//!
//! Every function here is compiled into those that call it, for their processor: hence what each asks of its caller, a processor that has
//! SSE4.1 and SSSE3.

use super::LANES;
use super::tables::{HALVES, LIKELY, PLACE, POWER, QE_HIGH, QE_LOW, SPREADS, TURN, TWO_TO, UNLIKELY};
use std::arch::asm;
use std::arch::x86_64::*;

/// What the lanes carry from one decision to the next.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Lines {
    pub interval: [u16; LANES],
    pub distance: [u16; LANES],
    /// The bits taken from the stream, counted from a place that is new for each list: 4096 decisions never take 32768 of them (there is a
    /// test), so that it is positive as a signed number too.
    pub place: [u16; LANES],
    /// The states of the contexts `ALONE`, `FIRST` and `AGAIN`, by their numbers of `tables`, with the more likely symbol in bit 7.
    pub states: [[u8; LANES]; 3],
}

/// The same in registers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Wide {
    interval: [__m128i; 2],
    distance: [__m128i; 2],
    pub place: [__m128i; 2],
    states: [__m128i; 3],
}

impl Wide {
    #[inline(always)]
    pub fn of(lines: &Lines) -> Wide {
        // SAFETY: 144 bytes in both, in the same order, and any of them will do.
        unsafe { std::mem::transmute(*lines) }
    }
    #[inline(always)]
    pub fn lines(self) -> Lines {
        // SAFETY: the same.
        unsafe { std::mem::transmute(self) }
    }
}

/// One decision of each lane, in the context that `low` and `high` have at `bit` of its byte: 1 for `ALONE`, 2 for `FIRST`, 3 for `AGAIN`,
/// and 0 for no decision at all. What it gives comes into `ones` from the top.
///
/// # Safety
/// The processor has SSE4.1 and SSSE3.
#[inline(always)]
pub unsafe fn step(lanes: &mut Wide, ahead: &mut [__m128i; 2], [low, high]: [__m128i; 2], bit: __m128i, ones: &mut __m128i) {
    // SAFETY: operations between registers, that the processor has.
    unsafe {
        let zero = _mm_setzero_si128();
        let all = |byte: u8| _mm_set1_epi8(byte as i8);
        let is_set = |bytes: __m128i| _mm_cmpeq_epi8(_mm_and_si128(bytes, bit), bit);
        let (low, high) = (is_set(low), is_set(high));
        let of_context = [_mm_andnot_si128(high, low), _mm_andnot_si128(low, high), _mm_and_si128(low, high)];
        let alone = _mm_and_si128(lanes.states[0], of_context[0]);
        let first = _mm_and_si128(lanes.states[1], of_context[1]);
        let again = _mm_and_si128(lanes.states[2], of_context[2]);
        let state = _mm_or_si128(_mm_or_si128(alone, first), again);

        // a table answers 0 to an index whose top bit is set: each block of 16 numbers has its own index
        let number = _mm_and_si128(state, all(0x7F));
        let in_block = [
            _mm_add_epi8(number, all(0x70)),
            _mm_sub_epi8(number, all(16)),
            _mm_sub_epi8(number, all(32)),
        ];
        let qe_byte = |tables: &'static [super::tables::Bytes; 3]| {
            let first_two = _mm_xor_si128(
                _mm_shuffle_epi8(tables[0].register(), number),
                _mm_shuffle_epi8(tables[1].register(), in_block[1]),
            );
            _mm_xor_si128(first_two, _mm_shuffle_epi8(tables[2].register(), in_block[2]))
        };
        let (qe_high, qe_low) = (qe_byte(&QE_HIGH), qe_byte(&QE_LOW));
        let qe = [_mm_unpacklo_epi8(qe_low, qe_high), _mm_unpackhi_epi8(qe_low, qe_high)];

        let (mut unlikely, mut interval, mut distance) = (qe, qe, qe);
        for h in 0..2 {
            let upper = _mm_sub_epi16(lanes.interval[h], qe[h]);
            // past the upper part, the difference is the smaller of the two; below it, it has gone round and is larger
            let beyond = _mm_sub_epi16(lanes.distance[h], upper);
            distance[h] = as_it_is(_mm_min_epu16(lanes.distance[h], beyond));
            let in_lower = _mm_cmpeq_epi16(distance[h], beyond);
            interval[h] = _mm_or_si128(_mm_and_si128(in_lower, qe[h]), _mm_andnot_si128(in_lower, upper));
            // the unlikely symbol has the smaller part
            let lower_is_smaller = _mm_cmpeq_epi16(_mm_max_epu16(qe[h], upper), upper);
            unlikely[h] = _mm_cmpeq_epi16(in_lower, lower_is_smaller);
        }
        let unlikely = _mm_packs_epi16(unlikely[0], unlikely[1]);

        // the power of two that brings the interval back above 8000, by its high byte: 128 at most, 0 when it would take more
        let top = _mm_packus_epi16(_mm_srli_epi16::<8>(interval[0]), _mm_srli_epi16::<8>(interval[1]));
        let power = _mm_or_si128(
            _mm_shuffle_epi8(POWER[0].register(), _mm_and_si128(_mm_srli_epi16::<4>(top), all(15))),
            _mm_shuffle_epi8(POWER[1].register(), _mm_adds_epu8(top, all(0x70))),
        );
        let power = [_mm_unpacklo_epi8(power, zero), _mm_unpackhi_epi8(power, zero)];
        for h in 0..2 {
            lanes.interval[h] = _mm_mullo_epi16(interval[h], power[h]);
            lanes.distance[h] = _mm_or_si128(_mm_mullo_epi16(distance[h], power[h]), _mm_mulhi_epu16(ahead[h], power[h]));
            ahead[h] = _mm_mullo_epi16(ahead[h], power[h]);
        }

        // the next state: 1 more, or 2 less, and what the tables add; none when the interval has not been shifted
        let less = _mm_or_si128(
            _mm_shuffle_epi8(UNLIKELY[0].register(), in_block[0]),
            _mm_shuffle_epi8(UNLIKELY[1].register(), in_block[2]),
        );
        let less = _mm_and_si128(_mm_add_epi8(less, all(253)), unlikely);
        let more = _mm_add_epi8(_mm_shuffle_epi8(LIKELY.register(), in_block[2]), all(1));
        let moved = _mm_andnot_si128(_mm_cmpgt_epi8(zero, top), _mm_add_epi8(less, more));
        for c in 0..3 {
            lanes.states[c] = _mm_add_epi8(lanes.states[c], _mm_and_si128(moved, of_context[c]));
        }
        // the average of a byte and of 0 or 255 is a shift that brings a bit in at the top
        *ones = _mm_avg_epu8(as_it_is(*ones), as_it_is(_mm_cmpgt_epi8(zero, _mm_xor_si128(state, unlikely))));
    }
}

/// The same register, whose content the compiler no longer knows: it would replace the operation that follows by several.
///
/// # Safety
/// The processor has SSE.
#[inline(always)]
unsafe fn as_it_is(mut register: __m128i) -> __m128i {
    // SAFETY: no instruction.
    unsafe { asm!("/* {0} */", inout(xmm_reg) register, options(pure, nomem, nostack, preserves_flags)) }
    register
}

/// `ahead` for eight lanes at `place` of the streams that start at `base`. One plain read each: the small cores do them three times faster
/// than a gather.
///
/// # Safety
/// The processor has SSE4.1 and SSSE3; four bytes may be read from the one where each place is.
#[inline(always)]
pub unsafe fn ahead(place: __m128i, base: &[*const u8; 8]) -> __m128i {
    // SAFETY: the reads and the instructions are those that are asked of the caller.
    unsafe {
        let bytes: [u16; 8] = std::mem::transmute(_mm_srli_epi16::<3>(place));
        let four = |l: usize| {
            let read = |l: usize| base[l].add(usize::from(bytes[l])).cast::<i32>().read_unaligned();
            let first = _mm_cvtsi32_si128(read(l));
            let two = _mm_insert_epi32::<1>(first, read(l + 1));
            let three = _mm_insert_epi32::<2>(two, read(l + 2));
            _mm_shuffle_epi8(_mm_insert_epi32::<3>(three, read(l + 3)), HALVES.register())
        };
        let (one, other) = (four(0), four(4));
        // 2 to the number of bits that are past in the first byte (the high byte of an index is a power of nothing)
        let past = _mm_or_si128(_mm_and_si128(place, _mm_set1_epi16(7)), _mm_set1_epi16(i16::MIN));
        let power = _mm_shuffle_epi8(TWO_TO.register(), past);
        let first_16 = _mm_mullo_epi16(_mm_unpacklo_epi64(one, other), power);
        let bits = _mm_or_si128(first_16, _mm_mulhi_epu16(_mm_unpackhi_epi64(one, other), power));
        _mm_or_si128(bits, _mm_set1_epi16(1))
    }
}

/// The lanes whose `ahead` is spent, a bit each; the places of the others move by the bits that they have used, and are never past `end`.
///
/// # Safety
/// The processor has SSE4.1 and SSSE3.
#[inline(always)]
pub unsafe fn count(lanes: &mut Wide, ahead: &[__m128i; 2], end: &[u16; LANES]) -> u32 {
    // SAFETY: operations between registers, that the processor has.
    unsafe {
        let zero = _mm_setzero_si128();
        let end = halves(end);
        for h in 0..2 {
            // the mark is the lowest bit set, as many places from the bottom as bits went
            let mark = _mm_and_si128(ahead[h], _mm_sub_epi16(zero, ahead[h]));
            let place = _mm_srli_epi16::<12>(_mm_mullo_epi16(mark, _mm_set1_epi16(SPREADS as i16)));
            let used = _mm_shuffle_epi8(PLACE.register(), place);
            lanes.place[h] = _mm_min_epu16(_mm_add_epi16(lanes.place[h], used), end[h]);
        }
        _mm_movemask_epi8(_mm_packs_epi16(_mm_cmpeq_epi16(ahead[0], zero), _mm_cmpeq_epi16(ahead[1], zero))) as u32
    }
}

/// The lanes whose place is past `limit`, a bit each.
///
/// # Safety
/// The processor has SSE4.1 and SSSE3.
#[inline(always)]
pub unsafe fn past(place: [__m128i; 2], limit: &[i16; LANES]) -> u32 {
    // SAFETY: operations between registers, that the processor has.
    unsafe {
        let limit = halves(limit);
        _mm_movemask_epi8(_mm_packs_epi16(
            _mm_cmpgt_epi16(place[0], limit[0]),
            _mm_cmpgt_epi16(place[1], limit[1]),
        )) as u32
    }
}

/// Two registers from 16 numbers of 16 bits.
#[inline(always)]
pub fn halves<T: Copy>(numbers: &[T; LANES]) -> [__m128i; 2] {
    const { assert!(size_of::<T>() == 2) }
    // SAFETY: 32 bytes in both, and any of them will do.
    unsafe { numbers.as_ptr().cast::<[__m128i; 2]>().read_unaligned() }
}

/// Byte 0 of the word of each lane, then byte 1...
///
/// # Safety
/// The processor has SSE4.1 and SSSE3.
#[inline(always)]
pub unsafe fn cut(row: &[u32; LANES]) -> [__m128i; 4] {
    // SAFETY: four registers from 64 bytes; the instructions are asked of the caller.
    unsafe {
        let words = row.as_ptr().cast::<__m128i>();
        let four = |g: usize| _mm_shuffle_epi8(_mm_loadu_si128(words.add(g)), TURN.register());
        turn([four(0), four(1), four(2), four(3)])
    }
}

/// And back.
///
/// # Safety
/// The processor has SSE4.1 and SSSE3.
#[inline(always)]
pub unsafe fn paste(bytes: [__m128i; 4], row: &mut [u32; LANES]) {
    // SAFETY: the same, to 64 bytes.
    unsafe {
        let words = row.as_mut_ptr().cast::<__m128i>();
        for (g, four) in turn(bytes).into_iter().enumerate() {
            _mm_storeu_si128(words.add(g), _mm_shuffle_epi8(four, TURN.register()));
        }
    }
}

/// Rows and columns of 4 x 4 words of 32 bits exchanged.
///
/// # Safety
/// The processor has SSE2.
#[inline(always)]
unsafe fn turn(rows: [__m128i; 4]) -> [__m128i; 4] {
    // SAFETY: operations between registers, that the processor has.
    unsafe {
        let (a, b) = (_mm_unpacklo_epi32(rows[0], rows[1]), _mm_unpacklo_epi32(rows[2], rows[3]));
        let (c, d) = (_mm_unpackhi_epi32(rows[0], rows[1]), _mm_unpackhi_epi32(rows[2], rows[3]));
        [
            _mm_unpacklo_epi64(a, b),
            _mm_unpackhi_epi64(a, b),
            _mm_unpacklo_epi64(c, d),
            _mm_unpackhi_epi64(c, d),
        ]
    }
}
