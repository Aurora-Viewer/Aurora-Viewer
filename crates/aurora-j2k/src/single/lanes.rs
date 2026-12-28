//! The refinement passes of up to 16 blocks side by side, a block a lane.
//!
//! A lane gets the decisions of a whole pass beforehand, as `laid_out` lists them: two bits each, that say its context. A step is then
//! arithmetic alone, the same for all the lanes (`step`). A lane that is done gives its place to the next block.
//!
//! What the lanes cannot do, the decoder of one block does for them, 8 decisions at a time: those that take too many bits of the stream at
//! once, and those that come to a late carry. For the latter, a lane never sees a bit that comes after a carry: it runs out of bits there.

mod step;
pub(crate) mod tables;

use super::coder::{Coder, FULL, Registers, Source};
use super::open_block::{Desk, OpenBlock};
use super::passes::{Arithmetic, Floating};
use super::portable::Portable;
use super::tables::{AGAIN, ALONE, Context, DECISION, FIRST, States};
use std::arch::x86_64::*;
use std::collections::VecDeque;
use step::{Lines, Wide};
use tables::{Bytes, number_of, state_word_of};

pub const LANES: usize = 16;
/// So few blocks refine faster one after the other: a step costs the same however many lanes are at work.
const FEW: usize = 4;
/// The lanes stop when so many blocks are done, for these to come back with their next refinement.
const WANTED: usize = 4;

/// Rows of 32 decisions, used round and round: twice those of the longest list.
const ROWS: usize = 256;
/// The contexts of a refinement, in the order of `Lines::states`.
const CONTEXTS: [Context; 3] = [ALONE, FIRST, AGAIN];

#[repr(C, align(64))]
pub struct Lanes {
    now: Lines,
    /// The last place that a lane may have in its stream, and the last one with no late carry in the 15 bits that follow.
    end: [u16; LANES],
    clear: [i16; LANES],
    /// Where the places are counted from.
    base: [[*const u8; LANES / 2]; 2],
    /// The low and the high bit of the context of each decision, 1 to 3 in the order of `CONTEXTS`, 0 past the end of a list; and what the
    /// decisions gave.
    low: [[u32; LANES]; ROWS],
    high: [[u32; LANES]; ROWS],
    ones: [[u32; LANES]; ROWS],
    /// The row that comes next, and the lanes whose list ends just before each row.
    row: usize,
    ends: [u32; ROWS],
    /// The lanes at work, and who is there.
    busy: u32,
    occupants: [Occupant; LANES],
}

#[derive(Clone, Copy)]
struct Occupant {
    block: usize,
    /// The first row of its list, and its decisions.
    row: usize,
    count: usize,
    /// The place in its stream that its places are counted from, that of its next late carry, and the last one.
    origin: u64,
    late: u64,
    end: u64,
}

/// What a lane without a block reads.
static NOTHING: [u8; 8] = [0; 8];

/// The second step of a refinement (see `laid_out`), for one block.
pub type Decode = unsafe fn(&mut Desk, &mut OpenBlock);

impl Lanes {
    pub fn new() -> Box<Lanes> {
        let nobody = Occupant {
            block: 0,
            row: 0,
            count: 0,
            origin: 0,
            late: 0,
            end: 0,
        };
        let mut lanes = Box::new(Lanes {
            now: Lines {
                interval: [0; LANES],
                distance: [0; LANES],
                place: [0; LANES],
                states: [[0; LANES]; 3],
            },
            end: [0; LANES],
            clear: [0; LANES],
            base: [[NOTHING.as_ptr(); LANES / 2]; 2],
            low: [[0; LANES]; ROWS],
            high: [[0; LANES]; ROWS],
            ones: [[0; LANES]; ROWS],
            row: 0,
            ends: [0; ROWS],
            busy: 0,
            occupants: [nobody; LANES],
        });
        for l in 0..LANES {
            lanes.empty(l);
        }
        lanes
    }

    pub fn idle(&self) -> bool {
        self.busy == 0
    }

    /// Lane `l` has no block: it takes decisions of no context, which change nothing.
    fn empty(&mut self, l: usize) {
        (self.now.interval[l], self.now.distance[l], self.now.place[l]) = (0x8000, 0, 0);
        (self.end[l], self.clear[l]) = (0, i16::MAX);
        self.base[l / 8][l % 8] = NOTHING.as_ptr();
    }

    /// Refines the blocks of `waiting`, by their numbers in `blocks`, and those that it still has from the last call, until a few of them
    /// are in `back`. When too few of them are left, `decode` ends what they still have to do.
    ///
    /// # Safety
    /// The processor has SSE4.1 and SSSE3, and what `decode` wants. The refinement of the blocks of `waiting` is laid out; those that the
    /// lanes still have are where they were in `blocks`, and nothing has touched them.
    #[inline(always)]
    unsafe fn refine(
        &mut self,
        desk: &mut Desk,
        blocks: &mut [Box<OpenBlock>],
        waiting: &mut VecDeque<usize>,
        back: &mut Vec<usize>,
        decode: Decode,
    ) {
        loop {
            let mut ended = std::mem::take(&mut self.ends[self.row]);
            self.busy &= !ended;
            while ended != 0 {
                back.push(self.leave(ended.trailing_zeros() as usize, blocks));
                ended &= ended - 1;
            }
            if self.busy.count_ones() as usize + waiting.len() <= FEW {
                while self.busy != 0 {
                    waiting.push_back(self.part(self.busy.trailing_zeros() as usize, blocks));
                }
                for number in waiting.drain(..) {
                    let block = &mut *blocks[number];
                    desk.take(block);
                    // SAFETY: asked of the caller.
                    unsafe { decode(desk, block) }
                    desk.leave(block);
                    back.push(number);
                }
                return;
            }
            while self.busy != (1 << LANES) - 1 {
                let Some(number) = waiting.pop_front() else { break };
                if blocks[number].refinement.count == 0 {
                    back.push(number);
                } else {
                    self.enter(self.busy.trailing_ones() as usize, number, &blocks[number]);
                }
            }
            if back.len() >= WANTED {
                return;
            }
            // SAFETY: asked of the caller.
            unsafe { self.advance(desk, blocks) }
            self.row = (self.row + 1) % ROWS;
        }
    }

    /// Block `number` takes lane `l`.
    fn enter(&mut self, l: usize, number: usize, block: &OpenBlock) {
        let list = &block.refinement;
        let rows = list.count.div_ceil(32);
        for r in 0..rows {
            let k = (self.row + r) % ROWS;
            let decisions = if r + 1 == rows { !0 >> (32 * rows - list.count) } else { !0 };
            (self.low[k][l], self.high[k][l]) = (!list.first.row(r) & decisions, decisions);
        }
        for &k in &list.alone[..list.alones] {
            let (row, bit) = ((self.row + usize::from(k / 32)) % ROWS, 1 << (k % 32));
            self.low[row][l] |= bit;
            self.high[row][l] ^= bit;
        }
        self.ends[(self.row + rows) % ROWS] |= 1 << l;
        self.busy |= 1 << l;
        let Source { late, end, .. } = block.coder.source;
        self.occupants[l] = Occupant {
            block: number,
            row: self.row,
            count: list.count,
            origin: 0,
            late,
            end,
        };
        for (states, context) in self.now.states.iter_mut().zip(CONTEXTS) {
            states[l] = number_of(block.states[context]);
        }
        self.settle(l, &block.coder);
    }

    /// Lane `l` goes on from where the decoder of one block is. That one holds more bits of the stream than the 16 of a lane, which will
    /// take them again.
    fn settle(&mut self, l: usize, coder: &Coder) {
        let Coder {
            registers: Registers { interval, code, scale },
            source,
        } = *coder;
        let occupant = &mut self.occupants[l];
        let more = FULL - scale;
        let taken = (source.taken - more).min(occupant.end);
        (occupant.origin, occupant.late) = (taken & !7, source.late);
        self.base[l / 8][l % 8] = source.bits.wrapping_add((taken >> 3) as usize);
        self.now.place[l] = (taken & 7) as u16;
        self.now.interval[l] = (interval >> more) as u16;
        self.now.distance[l] = (interval.wrapping_add(code) >> more) as u16;
        // (no list goes as far as the most that these two can say; and a carry never comes before the place where the lane is)
        self.end[l] = (occupant.end - occupant.origin).min(i16::MAX as u64) as u16;
        self.clear[l] = ((occupant.late - occupant.origin).min(i16::MAX as u64 + 15) as i32 - 15) as i16;
    }

    /// And the other way round, from the registers of the lanes in `lines`.
    fn coder(&self, l: usize, lines: &Lines, bits: *const u8) -> Coder {
        let Occupant { origin, late, end, .. } = self.occupants[l];
        let (interval, distance) = (u64::from(lines.interval[l]), u64::from(lines.distance[l]));
        Coder {
            registers: Registers {
                interval,
                code: distance.wrapping_sub(interval),
                scale: FULL,
            },
            source: Source {
                taken: origin + u64::from(lines.place[l]),
                late,
                end,
                bits,
            },
        }
    }

    /// The pass of the block of lane `l` is done: the block gets what it gave, and the lane is empty. Which block it was.
    fn leave(&mut self, l: usize, blocks: &mut [Box<OpenBlock>]) -> usize {
        let occupant = self.occupants[l];
        let block = &mut *blocks[occupant.block];
        for r in 0..occupant.count.div_ceil(32) {
            block.refinement.ones.set_row(r, self.ones[(occupant.row + r) % ROWS][l]);
        }
        block.coder = self.coder(l, &self.now, block.coder.source.bits);
        for (states, context) in self.now.states.iter().zip(CONTEXTS) {
            block.states[context] = state_word_of(states[l]);
        }
        self.empty(l);
        occupant.block
    }

    /// The block of lane `l` leaves before the end of its list: `Refinement::done` says where it is.
    fn part(&mut self, l: usize, blocks: &mut [Box<OpenBlock>]) -> usize {
        let occupant = &mut self.occupants[l];
        let (rows, done) = (occupant.count.div_ceil(32), (self.row + ROWS - occupant.row) % ROWS);
        for r in done..rows {
            let k = (occupant.row + r) % ROWS;
            (self.low[k][l], self.high[k][l]) = (0, 0);
        }
        self.ends[(occupant.row + rows) % ROWS] &= !(1 << l);
        self.busy &= !(1 << l);
        occupant.count = 32 * done;
        let number = self.leave(l, blocks);
        let list = &mut blocks[number].refinement;
        list.done = 32 * done;
        // (the decoder of one block adds to a word of 64 bits when it does not begin it)
        list.ones.set_row(done, 0);
        number
    }

    /// 32 decisions of every lane.
    ///
    /// # Safety
    /// That of `refine`.
    #[inline(always)]
    unsafe fn advance(&mut self, desk: &mut Desk, blocks: &mut [Box<OpenBlock>]) {
        let mut lanes = Wide::of(&self.now);
        let row = self.row;
        // SAFETY: the processor has SSE4.1 and SSSE3, which is asked of the caller; every place is at most `end`, eight bytes before the
        // end of the stream of an open block, which nothing touches, or in `NOTHING`.
        unsafe {
            let (low, high) = (step::cut(&self.low[row]), step::cut(&self.high[row]));
            // whoever comes next finds the rows empty past its list
            (self.low[row], self.high[row]) = ([0; LANES], [0; LANES]);
            let mut ones = [_mm_setzero_si128(); 4];
            for eight in 0..4 {
                let before = lanes;
                let contexts = [low[eight], high[eight]];
                let near_carry = step::past(lanes.place, &self.clear);
                let mut ahead = [
                    step::ahead(lanes.place[0], &self.base[0]),
                    step::ahead(lanes.place[1], &self.base[1]),
                ];
                if near_carry != 0 {
                    ahead = self.stop_at_carries(ahead, before, near_carry);
                }
                let mut bit = _mm_set1_epi8(1);
                for _ in 0..8 {
                    step::step(&mut lanes, &mut ahead, contexts, bit, &mut ones[eight]);
                    bit = _mm_add_epi8(bit, bit);
                }
                let lost = step::count(&mut lanes, &ahead, &self.end);
                if lost | near_carry != 0 {
                    (lanes, ones[eight]) = self.repair(desk, blocks, [before, lanes], ahead, contexts, ones[eight], lost, near_carry);
                }
            }
            step::paste(ones, &mut self.ones[row]);
        }
        self.now = lanes.lines();
    }

    /// How many bits, 0 to 14, lane `l` has from `place` to its next late carry, once it is that near.
    fn to_carry(&self, l: usize, place: u16) -> u32 {
        (self.occupants[l].late - self.occupants[l].origin - u64::from(place)) as u32
    }

    /// `ahead` with the marks of the lanes of `near_carry` brought back to where the carry comes.
    #[cold]
    #[inline(never)]
    fn stop_at_carries(&self, ahead: [__m128i; 2], lanes: Wide, mut near_carry: u32) -> [__m128i; 2] {
        let place = lanes.lines().place;
        let mut ahead = ahead.map(words);
        while near_carry != 0 {
            let l = near_carry.trailing_zeros() as usize;
            near_carry &= near_carry - 1;
            let bits = self.to_carry(l, place[l]);
            let word = &mut ahead[l / 8][l % 8];
            *word = *word & !(0xFFFF >> bits) | 0x8000 >> bits;
        }
        ahead.map(register)
    }

    /// The lanes of `lost` take the last 8 decisions again one by one, from the registers that they had before. Those of `near_carry` that
    /// did well are told how many bits they have used, their marks being elsewhere than `step::count` believes.
    #[cold]
    #[inline(never)]
    fn repair(
        &mut self,
        desk: &mut Desk,
        blocks: &mut [Box<OpenBlock>],
        [before, after]: [Wide; 2],
        ahead: [__m128i; 2],
        contexts: [__m128i; 2],
        ones: __m128i,
        lost: u32,
        near_carry: u32,
    ) -> (Wide, __m128i) {
        let (before, after, ahead) = (before.lines(), after.lines(), ahead.map(words));
        let [low, high] = contexts.map(|context| Bytes::of(context).0);
        let mut ones = Bytes::of(ones);
        self.now = after;
        let mut left = lost | near_carry;
        while left != 0 {
            let l = left.trailing_zeros() as usize;
            left &= left - 1;
            if lost >> l & 1 == 0 {
                let used = ahead[l / 8][l % 8].trailing_zeros() - (15 - self.to_carry(l, before.place[l]));
                self.now.place[l] = before.place[l] + used as u16;
                continue;
            }
            let block = &mut *blocks[self.occupants[l].block];
            desk.coder = self.coder(l, &before, block.coder.source.bits);
            // SAFETY: `Portable` has no instruction of its own; the desk has the decoder of the block, from where its lane was.
            let mut coder = unsafe { Floating::<Portable>::take(desk) };
            let mut states = States::INITIAL;
            for (numbers, context) in before.states.iter().zip(CONTEXTS) {
                states[context] = state_word_of(numbers[l]);
            }
            ones.0[l] = 0;
            for k in 0..8 {
                let context = low[l] >> k & 1 | (high[l] >> k & 1) << 1;
                if context > 0 {
                    let decision = coder.step(desk, block, &mut states[CONTEXTS[usize::from(context) - 1]]);
                    ones.0[l] |= u8::from(decision & DECISION != 0) << k;
                }
            }
            for (numbers, context) in self.now.states.iter_mut().zip(CONTEXTS) {
                numbers[l] = number_of(states[context]);
            }
            coder.leave(desk);
            self.settle(l, &desk.coder);
        }
        (Wide::of(&self.now), ones.register())
    }
}

fn words(register: __m128i) -> [u16; 8] {
    // SAFETY: 16 bytes in both, and any of them will do.
    unsafe { std::mem::transmute(register) }
}
fn register(words: [u16; 8]) -> __m128i {
    // SAFETY: the same.
    unsafe { std::mem::transmute(words) }
}

/// `Lanes::refine`, compiled for a kind of processor.
pub type Refine = unsafe fn(&mut Lanes, &mut Desk, &mut [Box<OpenBlock>], &mut VecDeque<usize>, &mut Vec<usize>);

/// The same with SSE4.1, SSSE3 and POPCNT.
///
/// # Safety
/// That of `Lanes::refine`, but for the processor, which has the instructions that this function is compiled with.
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub unsafe fn sse41(
    lanes: &mut Lanes,
    desk: &mut Desk,
    blocks: &mut [Box<OpenBlock>],
    waiting: &mut VecDeque<usize>,
    back: &mut Vec<usize>,
) {
    // SAFETY: asked of the caller.
    unsafe { lanes.refine(desk, blocks, waiting, back, super::sse41::decode) }
}

/// The same with AVX2, BMI1, BMI2, LZCNT and POPCNT: the registers are not wider, the lanes being 16, but no operation spoils what it
/// reads.
///
/// # Safety
/// That of `sse41`.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub unsafe fn avx2(
    lanes: &mut Lanes,
    desk: &mut Desk,
    blocks: &mut [Box<OpenBlock>],
    waiting: &mut VecDeque<usize>,
    back: &mut Vec<usize>,
) {
    // SAFETY: asked of the caller.
    unsafe { lanes.refine(desk, blocks, waiting, back, super::avx2::decode) }
}

#[cfg(test)]
mod tests {
    use crate::states::STATES;

    #[test]
    fn a_list_never_takes_more_bits_than_a_lane_can_count() {
        // the most that the larger part of an interval and the smaller one can take in each state, whatever the interval was
        let takes = STATES.map(|state| {
            let shift = |part: u32| part.leading_zeros() - 16;
            (0x8000..=0xFFFF).fold((0, 0), |(larger, smaller), interval| {
                let (qe, rest) = (u32::from(state.qe), interval - u32::from(state.qe));
                (shift(qe.max(rest)).max(larger), shift(qe.min(rest)).max(smaller))
            })
        });
        // the dearest way through the states, for a list of the greatest length
        let mut most = [0; 46];
        for _ in 0..4096 {
            most = std::array::from_fn(|i| {
                let state = STATES[i];
                most[i]
                    .max(takes[i].0 + most[usize::from(state.next_likely)])
                    .max(takes[i].1 + most[usize::from(state.next_unlikely)])
            });
        }
        // it begins inside a byte, and the lanes read 15 bits ahead
        let most = most.into_iter().max().expect("46 of them");
        assert!(7 + most + 15 < 1 << 15, "{most}");
    }
}
