//! Refinement passes in lanes of 16 bits, a block a lane.
//!
//! Nothing becomes significant during such a pass: its samples and their contexts are known before the first decision. So a lane gets its
//! whole list beforehand, two bits a decision (`list`), and a step is arithmetic alone, the same for all the lanes (`step`). They go on by
//! rows of 32 decisions, and a block comes or goes between two rows.
//!
//! What a lane cannot do with the others is done for it one decision after the other (`Coder::decide`), eight at a time: those that take
//! too many bits of the stream, and those that come to a late carry.
//!
//! Once all the samples of a block are significant, refinement is all that is left of it: its other passes are empty, and all its lists are
//! the same, in the third context from end to end. It then has as many of them as the rows hold in one go, and enters and leaves once. In
//! December 2026, half of the refinement passes of the textures decoded at 1/32 of their size were such ones, a tenth at 1/8, and 4 % at
//! full size.

mod list;
mod step;
#[cfg(test)]
mod tests;

use super::coder::{Coder, Source};
use super::in_flight::{InFlight, TILES, Words};
use super::registers::{Kind, MOST, Register, get, inlined, set};
use super::schedule::Slots;
use super::segment::TAIL;
use crate::single::lanes::tables::{HALVES, TURN, TWO_TO, number_of, state_word_of};
use crate::single::tables::{next_states, state_word};
use list::List;
use std::collections::VecDeque;
use step::{Lines, gone, half_of, step};

/// Rows that are kept, used round and round: twice those of the longest list.
const ROWS: usize = 256;
/// Bytes of its stream that a lane has at hand. All windows together are what a place of 16 bits can tell.
const WINDOW: usize = 256;
const _: () = assert!(8 * WINDOW * MOST == 1 << 16);
/// The most that a row takes of them, 15 bits a decision; the bytes that may be read from the last place; and what a window has past those
/// that its list takes as a rule, for it not to move on just before the end.
const ROW: usize = 32 * 15 / 8;
const READ: usize = 8;
const RESERVE: usize = ROW + READ + 36;

/// The states of the three contexts when a block begins (table D.7), by their numbers here.
pub fn first_states() -> [u8; 3] {
    [number_of(state_word(0, 0)); 3]
}

/// The refinement passes of the blocks in flight. Those that are not over when `run` comes back stay in their lanes.
pub struct Refiner<K: Kind> {
    /// The blocks that no lane has taken yet, by number.
    pub waiting: VecDeque<u16>,
    lanes: Box<Refining<K>>,
}

#[repr(C, align(64))]
struct Refining<K: Kind> {
    now: Lines<K::Lanes>,
    /// Places in the windows: the last one of the stream, or of its window; the one past which the window must move on; that of the next
    /// late carry.
    end: [K::Lanes; 2],
    far: [K::Lanes; 2],
    late: [K::Lanes; 2],
    /// The contexts of the decisions of each row, by their two bits, and what they gave: a word a lane, at [`in_row`].
    low: [[K::Lanes; 4]; ROWS],
    high: [[K::Lanes; 4]; ROWS],
    ones: [[K::Lanes; 4]; ROWS],
    /// The lanes whose list ends just before each row.
    ends: [u32; ROWS],
    /// The next row, the lanes at work, and what each is doing.
    row: usize,
    busy: u32,
    of: [Occupant; MOST],
    windows: [[u8; WINDOW]; MOST],
    /// The lists of the block that comes or goes: what tells the contexts, the decisions.
    lists: [List; 3],
    work: Words,
}

#[derive(Clone, Copy, Default)]
struct Occupant {
    number: u16,
    /// The first row of its list, the rows and the decisions of a pass, and how many passes there are.
    row: usize,
    rows: usize,
    count: usize,
    passes: usize,
    /// They refine all the samples of the block.
    whole: bool,
    /// The bit of its stream that its window begins with.
    start: u32,
}

/// Where a lane is in a row, once `turn` has put its four bytes back together.
const fn in_row(lanes: usize, lane: usize) -> usize {
    let (side, i) = (lane / 16, lane % 16);
    (i / 4) * (lanes / 4) + 4 * side + i % 4
}
/// The place of the first bit of a window.
fn first_of(lane: usize) -> u32 {
    (8 * WINDOW * lane) as u32
}

impl<K: Kind> Refiner<K> {
    /// So few blocks go faster one after the other: a row costs the same however many lanes are at work.
    const ALONE: usize = K::LANES / 8;
    /// Fewer lanes than that at work, and more blocks are waited for.
    const ENOUGH: usize = K::LANES * 3 / 4;

    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn new() -> Refiner<K> {
        // SAFETY: asked of the caller.
        let (zero, whole) = unsafe { (<K::Lanes>::zero(), <K::Lanes>::all_16(0x8000)) };
        Refiner {
            waiting: VecDeque::new(),
            lanes: Box::new(Refining {
                now: Lines {
                    interval: [whole; 2],
                    distance: [zero; 2],
                    place: [zero; 2],
                    states: [zero; 3],
                },
                end: [zero; 2],
                far: [zero; 2],
                late: [zero; 2],
                low: [[zero; 4]; ROWS],
                high: [[zero; 4]; ROWS],
                ones: [[zero; 4]; ROWS],
                ends: [0; ROWS],
                row: 0,
                busy: 0,
                of: Default::default(),
                windows: [[0; WINDOW]; MOST],
                lists: [list::EMPTY; 3],
                work: [0; TILES],
            }),
        }
    }

    pub fn push(&mut self, number: u16) {
        self.waiting.push_back(number)
    }

    /// Blocks whose refinement pass is not over.
    pub fn len(&self) -> usize {
        self.waiting.len() + self.lanes.busy.count_ones() as usize
    }

    /// Refines: until the last block is over, or else until so few are left that the lanes had better wait for more. Gives those that are
    /// over: their next pass is the one after.
    #[inline(never)]
    pub fn run(&mut self, blocks: &mut Slots, last: bool) -> Vec<u16> {
        let work = inlined(
            #[inline(always)]
            move || self.run_here(blocks, last),
        );
        // SAFETY: the lanes have the registers of a `K`.
        unsafe { K::with(work) }
    }

    #[inline(always)]
    fn run_here(&mut self, blocks: &mut Slots, last: bool) -> Vec<u16> {
        let Refiner { waiting, lanes } = self;
        let mut back = Vec::with_capacity(K::LANES);
        loop {
            let mut over = std::mem::take(&mut lanes.ends[lanes.row]);
            lanes.busy &= !over;
            while over != 0 {
                back.push(lanes.leave(over.trailing_zeros() as usize, blocks));
                over &= over - 1;
            }
            while lanes.busy.count_ones() < K::LANES as u32 {
                let Some(number) = waiting.pop_front() else { break };
                if !lanes.enter(number, blocks, last) {
                    blocks[number].refined(false);
                    back.push(number);
                }
            }
            let busy = lanes.busy.count_ones() as usize;
            if last && busy <= Self::ALONE {
                while lanes.busy != 0 {
                    back.push(lanes.end_alone(lanes.busy.trailing_zeros() as usize, blocks));
                }
            }
            if lanes.busy == 0 || !last && busy < Self::ENOUGH {
                break;
            }
            lanes.move_windows(blocks);
            lanes.go(blocks);
        }
        back
    }
}

impl<K: Kind> Refining<K> {
    /// A block takes a lane. False if its pass has no decision. (A block that has several passes would keep the last ones waiting: one is
    /// enough then.)
    #[inline(always)]
    fn enter(&mut self, number: u16, blocks: &mut Slots, last: bool) -> bool {
        let block = &mut blocks[number];
        let [first, near, _] = &mut self.lists;
        // SAFETY: the lanes have the registers of a `K`.
        let count = unsafe { list::lay_out::<K>(block, first, near, &mut self.work) };
        if count == 0 {
            block.magnitude[block.next / 3] = [0; TILES];
            return false;
        }
        let lane = self.busy.trailing_ones() as usize;
        let rows = count.div_ceil(32);
        // the decisions of a row: all, but in the last one
        let there = |row: usize| if row + 1 < rows { !0 } else { !0 >> (32 * rows - count) };
        for i in 0..rows {
            // the contexts: 1, 2 with a neighbour, 3 when it is not the first time
            let (first, near) = (self.lists[0][i], self.lists[1][i]);
            self.set_contexts(self.row + i, lane, [!(first & near), !first | near].map(|bits| bits & there(i)));
        }
        let block = &mut blocks[number];
        let whole = count == usize::from(block.size.0) * usize::from(block.size.1);
        let mut passes = 1;
        if whole && !last {
            // (all rows but one: the end of the list is not its beginning; from the second pass on, every sample has been refined before)
            passes = (block.end - block.next).div_ceil(3).min((ROWS - 1) / rows);
            for i in rows..rows * passes {
                self.set_contexts(self.row + i, lane, [there(i % rows); 2]);
            }
        }
        self.ends[(self.row + rows * passes) % ROWS] |= 1 << lane;
        self.busy |= 1 << lane;
        self.of[lane] = Occupant {
            number,
            row: self.row,
            rows,
            count,
            passes,
            whole,
            start: 0,
        };
        self.now.set_coder(lane, block.coder.interval, block.coder.distance);
        for (states, state) in self.now.states.iter_mut().zip(block.refining) {
            set_byte(states, lane, state);
        }
        self.move_window(lane, block, block.coder.taken);
        true
    }

    /// The contexts of the 32 decisions of a lane in a row, by their two bits.
    fn set_contexts(&mut self, row: usize, lane: usize, [low, high]: [u32; 2]) {
        assert!(lane < K::LANES);
        // SAFETY: just checked.
        unsafe {
            set(&mut self.low[row % ROWS], in_row(K::LANES, lane), low);
            set(&mut self.high[row % ROWS], in_row(K::LANES, lane), high);
        }
    }

    /// The window of a lane begins with the byte of bit `taken` of its stream, or with the zeros behind it.
    fn move_window(&mut self, lane: usize, block: &InFlight, taken: u32) {
        let stream = &block.source.stream;
        let first = ((taken >> 3) as usize).min(stream.bits.len() - TAIL);
        let rest = &stream.bits[first..];
        // the rest of the list takes a bit a decision and an eighth more, as a rule
        let of = &mut self.of[lane];
        let decisions = (of.count * of.passes).saturating_sub(32 * ((self.row + ROWS - of.row) % ROWS));
        let wanted = decisions * 9 / 64 + RESERVE;
        let count = rest.len().min(wanted).min(WINDOW);
        // SAFETY: the lanes have registers.
        unsafe { copy::<K::Words>(&rest[..count], &mut self.windows[lane]) }
        of.start = 8 * first as u32;
        let place = |byte: usize| (first_of(lane) + 8 * byte as u32) as u16;
        let next = place(0) + (taken.min(stream.len() as u32) - of.start) as u16;
        let far = if count == rest.len() { u16::MAX } else { place(count - READ - ROW) };
        set_half(&mut self.end, lane, place(count - READ));
        set_half(&mut self.far, lane, far);
        set_half(&mut self.now.place, lane, next);
        self.find_carry(lane, block);
    }

    /// Where the next late carry of a lane is.
    fn find_carry(&mut self, lane: usize, block: &InFlight) {
        let from_start = block.source.late() - u64::from(self.of[lane].start);
        let place = from_start.saturating_add(first_of(lane).into());
        set_half(&mut self.late, lane, place.min(u16::MAX.into()) as u16);
    }

    /// The arithmetic decoder of a lane.
    fn coder(&self, lines: &Lines<K::Lanes>, lane: usize) -> Coder {
        Coder {
            interval: half(&lines.interval, lane).into(),
            distance: half(&lines.distance, lane).into(),
            taken: self.of[lane].start + u32::from(half(&lines.place, lane)) - first_of(lane),
        }
    }

    /// The windows that a row might come to the end of move on.
    #[inline(always)]
    fn move_windows(&mut self, blocks: &Slots) {
        let (place, far) = (self.now.place, self.far);
        let within = |h: usize| place[h].max_16(far[h]).is_16(far[h]);
        let mut due = !within(0).pack_16(within(1)).tops_8() & self.busy;
        while due != 0 {
            let lane = due.trailing_zeros() as usize;
            due &= due - 1;
            let taken = self.coder(&self.now, lane).taken;
            self.move_window(lane, &blocks[self.of[lane].number], taken);
        }
    }

    /// A lane is at the end of its list: its block gets what the lane knew of it.
    #[inline(always)]
    fn leave(&mut self, lane: usize, blocks: &mut Slots) -> u16 {
        let of = self.of[lane];
        let block = &mut blocks[of.number];
        block.coder = self.coder(&self.now, lane);
        block.refining = self.now.states.map(|states| byte(&states, lane));
        self.put_back(lane, block);
        of.number
    }

    /// The decisions of a lane, all of them taken, go to the planes of its block, which is then past its passes.
    fn put_back(&mut self, lane: usize, block: &mut InFlight) {
        assert!(lane < K::LANES);
        let of = self.of[lane];
        for pass in 0..of.passes {
            for (i, ones) in self.lists[2][..of.rows].iter_mut().enumerate() {
                // SAFETY: just checked.
                *ones = unsafe { get(&self.ones[(of.row + of.rows * pass + i) % ROWS], in_row(K::LANES, lane)) };
            }
            // SAFETY: the lanes have the registers of a `K`.
            unsafe { list::put_back::<K>(block, &self.lists[2]) }
            block.refined(of.whole);
        }
    }

    /// The same for a lane that still has a part of its list to do.
    #[inline(never)]
    fn end_alone(&mut self, lane: usize, blocks: &mut Slots) -> u16 {
        assert!(lane < K::LANES);
        let of = self.of[lane];
        let block = &mut blocks[of.number];
        block.coder = self.coder(&self.now, lane);
        let mut states = self.now.states.map(|states| state_word_of(byte(&states, lane)));
        let rows = of.rows * of.passes;
        for i in (self.row + ROWS - of.row) % ROWS..rows {
            let (row, at) = ((of.row + i) % ROWS, in_row(K::LANES, lane));
            // SAFETY: just checked.
            unsafe {
                let contexts = [get(&self.low[row], at), get(&self.high[row], at)];
                self.set_contexts(row, lane, [0; 2]);
                let ones = one_by_one(&mut block.coder, &mut block.source, &mut states, contexts);
                set(&mut self.ones[row], at, ones);
            }
        }
        block.refining = states.map(number_of);
        self.put_back(lane, block);
        self.ends[(of.row + rows) % ROWS] &= !(1 << lane);
        self.busy &= !(1 << lane);
        of.number
    }

    /// The 32 decisions of a row, in every lane.
    #[inline(always)]
    fn go(&mut self, blocks: &mut Slots) {
        // SAFETY: the lanes have registers.
        let zero = unsafe { <K::Lanes>::zero() };
        let row = self.row;
        let (low, high) = (cut(self.low[row]), cut(self.high[row]));
        // (past the end of a list, the rows are those of no decision)
        (self.low[row], self.high[row]) = ([zero; 4], [zero; 4]);
        let end = self.end;
        let mut now = self.now;
        let mut ones = [zero; 4];
        for (eight, ones) in ones.iter_mut().enumerate() {
            let (before, contexts) = (now, [low[eight], high[eight]]);
            let mut ahead = self.ahead(now.place);
            for bit in 0..8 {
                // SAFETY: the same.
                step(&mut now, &mut ahead, contexts, unsafe { <K::Lanes>::all_8(1 << bit) }, ones);
            }
            let mut follows = [zero; 2];
            for h in 0..2 {
                let (gone, lost) = gone(ahead[h]);
                now.place[h] = now.place[h].add_16(gone).min_16(end[h]);
                let in_time = now.place[h].max_16(self.late[h]).is_16(self.late[h]);
                follows[h] = in_time.without(lost);
            }
            let lost = !follows[0].pack_16(follows[1]).tops_8() & !0 >> (32 - K::LANES);
            // (a lane without a list takes no bit: it is never lost)
            if lost != 0 {
                (now, *ones) = self.take_again(&before, now, contexts, *ones, lost, blocks);
            }
        }
        self.now = now;
        self.ones[row] = paste(ones);
        self.row = (row + 1) % ROWS;
    }

    /// The next 15 bits of the stream of each lane, and a mark behind them.
    #[inline(always)]
    fn ahead(&self, place: [K::Lanes; 2]) -> [K::Lanes; 2] {
        // SAFETY: the lanes have registers.
        let (halves, powers) = unsafe { (<K::Lanes>::sides(&HALVES.0), <K::Lanes>::sides(&TWO_TO.0)) };
        let of = inlined(
            #[inline(always)]
            |place: K::Lanes| {
                // SAFETY: a place is in the byte of `end` at most, 8 bytes before the end of the window of its lane; and the lanes have
                // registers.
                unsafe {
                    let [a, b] = place.down_16::<3>().words_at(self.windows.as_ptr().cast());
                    let (a, b) = (a.look_up(halves), b.look_up(halves));
                    // 2 to the number of the bits of the first byte that are past. (The high byte of an index is a power of nothing.)
                    let past = place & <K::Lanes>::all_16(7) | <K::Lanes>::all_16(0x8000);
                    let power = powers.look_up(past);
                    a.zip_low_64(b).mul_16(power) | a.zip_high_64(b).mul_top_16(power) | <K::Lanes>::all_16(1)
                }
            },
        );
        [of(place[0]), of(place[1])]
    }

    /// Eight decisions again, one by one, for the lanes that got lost.
    #[cold]
    #[inline(never)]
    fn take_again(
        &mut self,
        before: &Lines<K::Lanes>,
        mut now: Lines<K::Lanes>,
        contexts: [K::Lanes; 2],
        mut ones: K::Lanes,
        mut lost: u32,
        blocks: &mut Slots,
    ) -> (Lines<K::Lanes>, K::Lanes) {
        while lost != 0 {
            let lane = lost.trailing_zeros() as usize;
            lost &= lost - 1;
            let block = &mut blocks[self.of[lane].number];
            let mut coder = self.coder(before, lane);
            let mut states = before.states.map(|states| state_word_of(byte(&states, lane)));
            let contexts = contexts.map(|contexts| byte(&contexts, lane).into());
            set_byte(
                &mut ones,
                lane,
                one_by_one(&mut coder, &mut block.source, &mut states, contexts) as u8,
            );
            now.set_coder(lane, coder.interval, coder.distance);
            let place = coder.taken - self.of[lane].start + first_of(lane);
            let end = half(&self.end, lane);
            set_half(&mut now.place, lane, place.min(end.into()) as u16);
            for (states, state) in now.states.iter_mut().zip(states) {
                set_byte(states, lane, number_of(state));
            }
            self.find_carry(lane, block);
        }
        (now, ones)
    }
}

/// The half of a lane in two registers, and its byte in one.
fn half<R: Register>(registers: &[R; 2], lane: usize) -> u16 {
    assert!(lane < R::BYTES);
    // SAFETY: just checked.
    unsafe { get(registers, half_of(R::BYTES, lane)) }
}
fn set_half<R: Register>(registers: &mut [R; 2], lane: usize, half: u16) {
    assert!(lane < R::BYTES);
    // SAFETY: just checked.
    unsafe { set(registers, half_of(R::BYTES, lane), half) }
}
fn byte<R: Register>(register: &R, lane: usize) -> u8 {
    assert!(lane < R::BYTES);
    // SAFETY: just checked.
    unsafe { get(std::array::from_ref(register), lane) }
}
fn set_byte<R: Register>(register: &mut R, lane: usize, byte: u8) {
    assert!(lane < R::BYTES);
    // SAFETY: just checked.
    unsafe { set(std::array::from_mut(register), lane, byte) }
}

impl<R: Register> Lines<R> {
    fn set_coder(&mut self, lane: usize, interval: u32, distance: u32) {
        set_half(&mut self.interval, lane, interval as u16);
        set_half(&mut self.distance, lane, distance as u16);
    }
}

/// Up to 32 decisions of one block, in the contexts that the bits of `low` and `high` tell; none from the first that has neither on. The
/// states are words of `single::tables`.
fn one_by_one(coder: &mut Coder, source: &mut Source, states: &mut [u64; 3], [low, high]: [u32; 2]) -> u32 {
    static NEXT: [[u64; 256]; 2] = next_states();
    let mut ones = 0;
    for i in 0..(low | high).trailing_ones() {
        let state = &mut states[((low >> i & 1) + 2 * (high >> i & 1)) as usize - 1];
        let (unlikely, learns) = coder.decide((*state >> 48) as u32, source);
        ones |= (*state as u32 & 1 ^ u32::from(unlikely)) << i;
        if learns {
            *state = NEXT[usize::from(unlikely)][usize::from(*state as u8)];
        }
    }
    ones
}

/// Copies the bytes that a window begins with, sixteen at least: whole registers, then the last ones, once more in part.
///
/// # Safety
/// The processor has the instructions of these registers.
#[inline(always)]
unsafe fn copy<W: Register>(from: &[u8], to: &mut [u8; WINDOW]) {
    const { assert!(W::BYTES == 16) }
    assert!((16..=WINDOW).contains(&from.len()));
    let last = from.len() - 16;
    let mut at = 0;
    loop {
        // SAFETY: asked of the caller; `at` is 16 bytes at least before the end of both. (Hidden: the compiler makes a call of a loop that
        // copies and does nothing else, and the call takes longer than so few bytes.)
        unsafe { W::read(from.as_ptr().add(at)).hidden().write(to.as_mut_ptr().add(at)) }
        if at == last {
            return;
        }
        at = (at + 16).min(last);
    }
}

/// Byte 0 of the word of each lane, then byte 1...
#[inline(always)]
fn cut<R: Register>(row: [R; 4]) -> [R; 4] {
    // SAFETY: a row has registers.
    let bytes = unsafe { R::sides(&TURN.0) };
    let [a, b, c, d] = row;
    turn([a.look_up(bytes), b.look_up(bytes), c.look_up(bytes), d.look_up(bytes)])
}
/// And back.
#[inline(always)]
fn paste<R: Register>(bytes: [R; 4]) -> [R; 4] {
    // SAFETY: a row has registers.
    let turned = unsafe { R::sides(&TURN.0) };
    let [a, b, c, d] = turn(bytes);
    [a.look_up(turned), b.look_up(turned), c.look_up(turned), d.look_up(turned)]
}
/// Rows and columns of 4 x 4 words exchanged, on each side of the registers.
#[inline(always)]
fn turn<R: Register>(rows: [R; 4]) -> [R; 4] {
    let (a, b) = (rows[0].zip_low_32(rows[1]), rows[2].zip_low_32(rows[3]));
    let (c, d) = (rows[0].zip_high_32(rows[1]), rows[2].zip_high_32(rows[3]));
    [a.zip_low_64(b), a.zip_high_64(b), c.zip_low_64(d), c.zip_high_64(d)]
}
