//! One decision of all the arithmetic decoders at once.
//!
//! The registers of a lane are 16 bits: its interval, and the DISTANCE from the code to the top of the interval. The unlikely symbol takes
//! the lower part, Qe wide, when the distance goes past the upper one; a shift is a multiplication by a power of two, read from the top
//! bits of the new interval. The bits that come next in the stream, `ahead`, are 15 with a mark behind them, taken anew every 8 decisions,
//! which use 8 of them on average. When that is not enough, or when a shift is over 7, `ahead` ends up zero: the lane has got lost, and its
//! 8 decisions are to be taken again.
//!
//! The states have the numbers of `single::lanes::tables`.

use crate::lanes::registers::{Register, inlined};
use crate::single::lanes::tables::{Bytes, LIKELY, PLACE, POWER, QE_HIGH, QE_LOW, SPREADS, UNLIKELY};

/// What the lanes carry from one decision to the next. Lane `n` is at `n` among bytes, and at [`half_of`] among halves.
#[derive(Clone, Copy)]
pub struct Lines<R> {
    pub interval: [R; 2],
    pub distance: [R; 2],
    /// Where the next bit of its stream is in the windows of all lanes (`Refining::windows`).
    pub place: [R; 2],
    /// The states of the three contexts, by their numbers, with the more likely symbol in bit 7.
    pub states: [R; 3],
}

/// Where a lane is among the halves that `zip` makes of a register of bytes that has so many lanes.
pub const fn half_of(lanes: usize, lane: usize) -> usize {
    let (side, i) = (lane / 16, lane % 16);
    (i / 8) * (lanes / 2) + 8 * side + i % 8
}

/// One decision of each lane, in the context that `low` and `high` have at `bit` of its byte: 1, 2 or 3 for that of these states, and 0 for
/// no decision at all. What it gives comes into `ones` from the top.
#[inline(always)]
pub fn step<R: Register>(lanes: &mut Lines<R>, ahead: &mut [R; 2], [low, high]: [R; 2], bit: R, ones: &mut R) {
    // SAFETY: the processor has registers. That holds for the three.
    let (zero, all, table) = unsafe { (R::zero(), |byte: u8| R::all_8(byte), |bytes: &'static Bytes| R::sides(&bytes.0)) };
    let (low, high) = ((low & bit).is_8(bit), (high & bit).is_8(bit));
    let of_context = [low.without(high), high.without(low), low & high];
    let [alone, first, again] = of_context;
    let state = lanes.states[0] & alone | lanes.states[1] & first | lanes.states[2] & again;

    // a table answers 0 to an index whose top bit is set: each block of 16 numbers has its own index
    let number = state & all(0x7F);
    let (first, second, third) = (number.add_8(all(0x70)), number.sub_8(all(16)), number.sub_8(all(32)));
    let qe_byte = inlined(
        #[inline(always)]
        |[a, b, c]: &'static [Bytes; 3]| table(a).look_up(number) ^ table(b).look_up(second) ^ table(c).look_up(third),
    );
    let (qe_high, qe_low) = (qe_byte(&QE_HIGH), qe_byte(&QE_LOW));
    let qe = [qe_low.zip_low_8(qe_high), qe_low.zip_high_8(qe_high)];

    let (mut unlikely, mut whole) = ([zero; 2], [zero; 2]);
    for h in 0..2 {
        let upper = lanes.interval[h].sub_16(qe[h]);
        // past the upper part, the difference is the smaller of the two; below it, it has gone round and is larger
        let beyond = lanes.distance[h].sub_16(upper);
        let distance = lanes.distance[h].min_16(beyond).hidden();
        let in_lower = distance.is_16(beyond);
        let interval = in_lower & qe[h] | upper.without(in_lower);
        // the unlikely symbol has the smaller part
        let lower_is_smaller = qe[h].max_16(upper).is_16(upper);
        unlikely[h] = in_lower.is_16(lower_is_smaller);
        whole[h] = interval.down_signed_16::<15>();
        // the power of two that brings it back above 8000: 128 at most, 0 when it would take more. (The second index has its top bit set
        // unless the first four bits are zeros; and both tables answer 0 for the upper bytes)
        let (top, next) = (interval.down_16::<12>(), interval.down_16::<8>());
        let power = table(&POWER[0]).look_up(top) | table(&POWER[1]).look_up(next.add_capped_8(all(0x70)));
        lanes.interval[h] = interval.mul_16(power);
        lanes.distance[h] = distance.mul_16(power) | ahead[h].mul_top_16(power);
        ahead[h] = ahead[h].mul_16(power);
    }
    let (unlikely, whole) = (unlikely[0].pack_16(unlikely[1]), whole[0].pack_16(whole[1]));

    // the next state: 1 more, or 2 less, and what the tables add; none when the interval has not been shifted
    let less = table(&UNLIKELY[0]).look_up(first) | table(&UNLIKELY[1]).look_up(third);
    let less = less.add_8(all(253)) & unlikely;
    let more = table(&LIKELY).look_up(third).add_8(all(1));
    let moved = less.add_8(more).without(whole);
    for (states, of_context) in lanes.states.iter_mut().zip(of_context) {
        *states = states.add_8(moved & of_context);
    }
    // the average of a byte and of 0 or 255 is a shift that brings a bit in at the top
    *ones = ones.hidden().mean_8(zero.is_above_8(state ^ unlikely).hidden());
}

/// How many bits of `ahead` are gone, told by where its mark is, and which lanes have got lost: those that have no mark any more.
#[inline(always)]
pub fn gone<R: Register>(ahead: R) -> (R, R) {
    // SAFETY: the processor has registers.
    let (zero, spreads, place) = unsafe { (R::zero(), R::all_16(SPREADS), R::sides(&PLACE.0)) };
    let mark = ahead & zero.sub_16(ahead);
    (place.look_up(mark.mul_16(spreads).down_16::<12>()), mark.is_16(zero))
}
