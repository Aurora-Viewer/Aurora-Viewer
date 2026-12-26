//! The registers of the lanes, as they are in memory between two steps, and what the scalar code around the steps does in one lane.

use super::coder::Coder;
use super::in_flight::InFlight;
use super::look::Look;
use super::registers::{Kind, MOST, Register, get, set};
use super::tables::{CLASSES, COLUMN, CONTEXTS};
use super::visit::Paths;
use super::way::Way;

/// Lanes past those of a unit, that serve nobody (`Paths::nobody`): a round always changes the same number of tiles, and these have theirs
/// changed when too few of the others are done. A quarter as many as the others.
pub const fn spare(lanes: usize) -> usize {
    lanes / 4
}
/// For the arrays that have an entry for those too.
pub const MOST_WITH_SPARE: usize = MOST + spare(MOST);

/// Half of the largest interval: from there on, nothing is to be shifted.
pub const HALF: u32 = 1 << 30;
/// Bits of the fraction of a code when it has just been filled.
const FRACTION: u32 = 14;

/// Four registers of words hold a lane each word, in order: a quarter of the lanes in each, a group. The two registers of pairs of a group
/// have its lanes where `zip` takes them from the one of its words ([`pair_of`]); and a register of bytes has all lanes, where packing the
/// four groups puts them ([`byte_of`]).
#[repr(C, align(64))]
pub struct Unit<K: Kind> {
    /// The tile of each lane as `Strings` have it: the samples that are significant and those that are negative, the ones around it
    /// included.
    pub significant: [K::Lanes; 10],
    pub negative: [K::Lanes; 10],
    /// The tile as a word: what is left to decide. In a significance pass, what it has visited, and what is not for it: the samples that
    /// were significant when the lane came to the tile, and those that the block does not have.
    pub todo: [K::Lanes; 6],
    pub visited: [K::Lanes; 6],
    pub barred: [K::Lanes; 6],
    /// The code, as its distances to the bottom and to the top of the interval, whose sum is the interval. They have 16 whole bits, then
    /// those of the fraction that are known, then a 1 in the place of the next one: half of what is unknown, so that the sum is exact.
    pub below: [K::Lanes; 6],
    pub above: [K::Lanes; 6],
    /// The bits of the stream of each lane that come next, the first one at the top: 57 of them are right. They were read from `place` on,
    /// and `taken` of them, a byte a lane, have gone to the code since.
    pub ahead: [K::Lanes; 8],
    place: [K::Lanes; 4],
    pub taken: K::Lanes,
    /// The last place of the stream; and the bit that a late carry comes with, past which no lane takes a bit before it is wanted. How far
    /// that is from `place`, a byte a lane, 127 for all that is further.
    end: [K::Lanes; 4],
    late: [K::Lanes; 4],
    limit: K::Lanes,
    /// The states of a context, a byte a lane, in a register for each context (`step`).
    pub states: [K::Lanes; CONTEXTS],
    /// Bits shifted since the last filling, and one more.
    pub used: K::Lanes,
    /// Significance: the next sample of `todo` is significant and waits for its sign. As words, and as bytes.
    pub sign_due: [K::Lanes; 4],
    pub sign_due_bytes: K::Lanes,
    /// Clean-up: what the next decision is about (`step::SAMPLE` and those after it).
    pub phase: K::Lanes,
    /// The band of each lane, as the tables of the contexts ask for it.
    pub class: [K::Lanes; 2],
    /// The lanes that have a block.
    pub live: u32,
    /// The group whose bits are read next.
    turn: usize,
    /// The number of the block of each lane, and its stream.
    pub numbers: [u16; MOST],
    stream: [*const u8; MOST],
    pub paths: Paths,
}

/// Where a lane is among pairs of words, in a unit that has so many: the sides one after the other in each group.
pub const fn pair_of(lanes: usize, lane: usize) -> usize {
    let (group, in_group) = (lane / (lanes / 4), lane % (lanes / 4));
    let (side, i) = (in_group / 4, in_group % 4);
    (2 * group + i / 2) * (lanes / 8) + 2 * side + i % 2
}
/// Where it is among bytes.
pub const fn byte_of(lanes: usize, lane: usize) -> usize {
    let (group, in_group) = (lane / (lanes / 4), lane % (lanes / 4));
    16 * (in_group / 4) + 4 * group + in_group % 4
}
/// That for all the lanes, to be looked up: from the sum, the compiler makes an address of its own for each register (2 % of the time at
/// 1/8 of the size, December 2026).
const fn bytes_of_lanes(lanes: usize) -> [u8; MOST] {
    let (mut all, mut lane) = ([0; MOST], 0);
    while lane < lanes {
        all[lane] = byte_of(lanes, lane) as u8;
        lane += 1;
    }
    all
}

impl<K: Kind> Unit<K> {
    /// Lanes without blocks.
    ///
    /// # Safety
    /// This processor is a `K`.
    pub unsafe fn new() -> Unit<K> {
        // SAFETY: asked of the caller.
        let zero = unsafe { <K::Lanes>::zero() };
        let mut unit = Unit {
            significant: [zero; 10],
            negative: [zero; 10],
            todo: [zero; 6],
            visited: [zero; 6],
            barred: [zero; 6],
            below: [zero; 6],
            above: [zero; 6],
            ahead: [zero; 8],
            place: [zero; 4],
            taken: zero,
            end: [zero; 4],
            late: [zero; 4],
            limit: zero,
            states: [zero; CONTEXTS],
            used: zero,
            sign_due: [zero; 4],
            sign_due_bytes: zero,
            phase: zero,
            class: [zero; 2],
            live: 0,
            turn: 0,
            numbers: [0; MOST],
            stream: [std::ptr::null(); MOST],
            paths: Paths::new(),
        };
        for lane in 0..K::LANES {
            unit.empty(lane);
        }
        unit
    }

    /// The word of a lane in some registers.
    fn word(&self, registers: &[K::Lanes; 4], lane: usize) -> u32 {
        assert!(lane < K::LANES);
        // SAFETY: just checked.
        unsafe { get(registers, lane) }
    }

    /// Lane `lane` has no block: nothing to decide, a code that never leaves its place, and zeros to read.
    pub fn empty(&mut self, lane: usize) {
        static NOTHING: [u8; 8] = [0; 8];
        assert!(lane < K::LANES);
        self.stream[lane] = NOTHING.as_ptr();
        // SAFETY: just checked.
        unsafe {
            set(&mut self.todo, lane, 0u32);
            set(&mut self.sign_due, lane, 0u32);
            set(&mut self.end, lane, 0u32);
            set(&mut self.late, lane, i32::MAX as u32);
            self.look_ahead(lane, 0);
            set(&mut self.below, lane, HALF / 2 + 1);
            set(&mut self.above, lane, HALF / 2 - 1);
        }
        set_byte::<K>(&mut self.sign_due_bytes, lane, 0);
        set_byte::<K>(&mut self.phase, lane, 0);
        set_byte::<K>(&mut self.used, lane, 1);
        self.live &= !(1 << lane);
    }

    /// `block`, whose number is `number`, takes a lane that is free: all but its first tile.
    pub fn enter(&mut self, lane: usize, number: u16, block: &InFlight) {
        assert!(lane < K::LANES);
        self.live |= 1 << lane;
        self.numbers[lane] = number;
        for (register, state) in self.states.iter_mut().zip(block.states) {
            set_byte::<K>(register, lane, state);
        }
        for (register, class) in self.class.iter_mut().zip(&CLASSES) {
            set_byte::<K>(register, lane, class[usize::from(block.band)]);
        }
        self.stream[lane] = block.source.stream.bits.as_ptr();
        // SAFETY: just checked.
        unsafe { set(&mut self.end, lane, block.source.stream.len() as u32) }
        self.set_coder(lane, block);
    }

    /// The block of a lane has all that the lane knew of it, but for its tile; the lane is free.
    pub fn leave_block(&mut self, lane: usize, block: &mut InFlight) {
        block.coder = self.coder(lane);
        for (state, register) in block.states.iter_mut().zip(&self.states) {
            *state = byte::<K>(register, lane);
        }
        self.empty(lane);
    }

    /// The arithmetic decoder of a lane that has used [`FRACTION`] bits at most.
    fn coder(&self, lane: usize) -> Coder {
        assert!(lane < K::LANES);
        // SAFETY: just checked.
        let (below, above): (u32, u32) = unsafe { (get(&self.below, lane), get(&self.above, lane)) };
        let gone = u32::from(byte::<K>(&self.used, lane)) - 1;
        debug_assert!(gone <= FRACTION);
        Coder {
            interval: (below + above) >> 15,
            distance: above >> 15,
            taken: self.next_place(lane) + gone - FRACTION,
        }
    }

    /// The decoder of `block` goes into its lane, with a whole fraction, or with the bits that come before the next late carry.
    fn set_coder(&mut self, lane: usize, block: &InFlight) {
        assert!(lane < K::LANES);
        let Coder { interval, distance, taken } = block.coder;
        let late = block.source.late();
        let known = (late - u64::from(taken)).min(FRACTION.into()) as u32;
        let unknown = FRACTION - known;
        let fraction = (block.source.bits(taken) >> (63 - FRACTION)) as u32;
        let above = distance << 15 | fraction & !0 << unknown << 1 | 1 << unknown;
        // SAFETY: just checked.
        unsafe {
            set(&mut self.above, lane, above);
            set(&mut self.below, lane, (interval << 15) - above);
            // (a carry that never comes is past any place)
            set(&mut self.late, lane, late.min(i32::MAX as u64) as u32);
            self.look_ahead(lane, (taken + known).min(get(&self.end, lane)));
        }
        set_byte::<K>(&mut self.used, lane, 1 + unknown as u8);
    }

    /// A lane reads what it has ahead from `place` on, which is not past its next late carry.
    ///
    /// # Safety
    /// That lane exists, and `place` is in its stream.
    unsafe fn look_ahead(&mut self, lane: usize, place: u32) {
        // SAFETY: asked of the caller.
        unsafe {
            set(&mut self.place, lane, place);
            set(&mut self.ahead, pair_of(K::LANES, lane), bits_at(self.stream[lane], place));
            let late: u32 = get(&self.late, lane);
            set_byte::<K>(&mut self.limit, lane, (late - place).min(127) as u8);
        }
        set_byte::<K>(&mut self.taken, lane, 0);
    }

    /// The place of the next bit of a lane.
    fn next_place(&self, lane: usize) -> u32 {
        (self.word(&self.place, lane) + u32::from(byte::<K>(&self.taken, lane))).min(self.word(&self.end, lane))
    }

    /// The state of the empty columns of a lane, or any other for the lanes that serve nobody. `place` is that of the lane among bytes.
    ///
    /// # Safety
    /// It is below 64.
    #[inline(always)]
    pub unsafe fn column_state(&self, place: usize) -> u8 {
        // SAFETY: asked of the caller: four registers at least come from there on.
        unsafe { self.states.as_ptr().add(COLUMN).cast::<u8>().add(place).read() }
    }

    /// The lanes with a block that have nothing left to decide in their tile.
    #[inline(always)]
    pub fn idle(&self) -> u32 {
        // SAFETY: the unit has registers.
        let zero = unsafe { <K::Lanes>::zero() };
        let [a, b, c, d, ..] = self.todo;
        let none = bytes_of([a.is_32(zero), b.is_32(zero), c.is_32(zero), d.is_32(zero)]);
        none.tops_of_lanes() & self.live
    }

    /// Whether some lane may lack bits for its next decision: it has shifted more of them than its fraction had.
    #[inline(always)]
    pub fn short(&self, look: &Look<K>) -> bool {
        self.used.meets(look.byte::<240>())
    }

    /// The fractions of all lanes are whole again. None is [`Unit::short`].
    ///
    /// The bits come from what the lanes have ahead. Four fillings take 56 of them at most, and it is read again for one group of lanes at
    /// each filling: so a filling looks up a quarter as many places in memory as there are lanes.
    ///
    /// # Safety
    /// The streams of the blocks are where they were when the lanes got them.
    #[inline(always)]
    pub unsafe fn fill(&mut self, look: &Look<K>) {
        let more = <K::Way>::next_bits(self, look);
        for g in 0..4 {
            self.above[g] = self.above[g].add_32(more[g]);
            self.below[g] = self.below[g].sub_32(more[g]);
        }
        let one = look.byte::<1>();
        self.taken = self.taken.add_8(self.used.sub_8(one));
        self.used = one;
        // SAFETY: asked of the caller.
        unsafe {
            if !self.taken.is_above_8(self.limit).is_zero() {
                self.wait_for_carries();
            }
            self.read_ahead(look);
        }
    }

    /// The lanes of the group whose turn it is have 57 bits ahead again.
    ///
    /// # Safety
    /// That of [`Unit::fill`].
    #[inline(always)]
    unsafe fn read_ahead(&mut self, look: &Look<K>) {
        let g = self.turn % 4;
        self.turn += 1;
        let own = look.group[g];
        let place = self.place[g].add_32(self.taken.look_up(look.of_group[0][g])).min_32(self.end[g]);
        self.place[g] = place;
        self.taken = self.taken.without(own);
        // (where the bytes of all four groups are)
        let limit = self.late[g].sub_32(place);
        let limit = limit.pack_32(limit);
        self.limit = self.limit.without(own) | limit.pack_16(limit) & own;
        for lane in g * (K::LANES / 4)..(g + 1) * (K::LANES / 4) {
            // SAFETY: The lanes of the group exist, their streams are asked of the caller, and no place goes past the end of one.
            unsafe {
                let place = get(&self.place, lane);
                set(
                    &mut self.ahead,
                    pair_of(K::LANES, lane),
                    bits_at(*self.stream.get_unchecked(lane), place),
                );
            }
        }
    }

    /// Takes back from the fractions the bits that come after a late carry: the lane will be [`Unit::short`] as soon as it wants them.
    ///
    /// # Safety
    /// That of [`Unit::fill`].
    #[cold]
    #[inline(never)]
    unsafe fn wait_for_carries(&mut self) {
        for lane in 0..K::LANES {
            let (taken, limit) = (byte::<K>(&self.taken, lane), byte::<K>(&self.limit, lane));
            if taken > limit {
                // (no more than the fraction has: before the filling, no bit in it came after the carry)
                let back = u32::from(taken - limit);
                // SAFETY: that lane exists; the place of its carry is one of its stream.
                unsafe {
                    let (below, above): (u32, u32) = (get(&self.below, lane), get(&self.above, lane));
                    let less = above & !0 << back << 1 | 1 << back;
                    set(&mut self.above, lane, less);
                    set(&mut self.below, lane, below + above - less);
                    self.look_ahead(lane, get(&self.late, lane));
                }
                set_byte::<K>(&mut self.used, lane, 1 + back as u8);
            }
        }
    }

    /// Fills the lanes that are short, one by one: they want bits that `fill` cannot give, or that a late carry comes with. A round in a
    /// hundred has one.
    ///
    /// # Safety
    /// The blocks of the lanes are where they were when they got them, and nobody else holds them.
    #[cold]
    #[inline(never)]
    pub unsafe fn fill_short_ones(&mut self) {
        for lane in 0..K::LANES {
            let gone = u32::from(byte::<K>(&self.used, lane)) - 1;
            if gone > FRACTION {
                // SAFETY: that lane exists. It has shifted bits: it has a block; the rest is asked of the caller.
                unsafe {
                    let block = &mut *self.paths.block[lane];
                    let (below, above): (u32, u32) = (get(&self.below, lane), get(&self.above, lane));
                    let wanted = gone - FRACTION;
                    block.coder = Coder {
                        interval: (below + above) >> 15,
                        distance: (above - (1 << gone)) >> 15,
                        taken: self.next_place(lane),
                    };
                    block.coder.take(wanted, &mut block.source);
                    self.set_coder(lane, block);
                }
            }
        }
    }
}

/// The byte of a lane.
#[inline(always)]
fn byte<K: Kind>(register: &K::Lanes, lane: usize) -> u8 {
    assert!(lane < K::LANES);
    // SAFETY: just checked: a register has as many bytes as there are lanes.
    unsafe { get(std::array::from_ref(register), const { &bytes_of_lanes(K::LANES) }[lane].into()) }
}
#[inline(always)]
fn set_byte<K: Kind>(register: &mut K::Lanes, lane: usize, byte: u8) {
    assert!(lane < K::LANES);
    // SAFETY: the same.
    unsafe {
        set(
            std::array::from_mut(register),
            const { &bytes_of_lanes(K::LANES) }[lane].into(),
            byte,
        )
    }
}

/// The bits of a stream from a place on, the first one at the top: 57 of them.
///
/// # Safety
/// The place is in the stream: eight bytes at least may be read from there.
#[inline(always)]
unsafe fn bits_at(stream: *const u8, place: u32) -> u64 {
    // SAFETY: asked of the caller.
    let eight = unsafe { stream.add((place >> 3) as usize).cast::<u64>().read_unaligned() };
    u64::from_be(eight) << (place & 7)
}

/// The lanes of a mask, one after the other.
pub fn lanes_of(mut mask: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let lane = (mask != 0).then(|| mask.trailing_zeros() as usize);
        mask &= mask.wrapping_sub(1);
        lane
    })
}

/// The bytes of all lanes as words.
#[inline(always)]
pub fn words_of<K: Kind>(look: &Look<K>, bytes: K::Lanes) -> [K::Lanes; 4] {
    let [a, b, c, d] = look.of_group[0];
    [bytes.look_up(a), bytes.look_up(b), bytes.look_up(c), bytes.look_up(d)]
}
/// The same for bytes that are masks: the words are masks too.
#[inline(always)]
pub fn masks_of<K: Kind>(look: &Look<K>, bytes: K::Lanes) -> [K::Lanes; 4] {
    let [a, b, c, d] = look.of_group[1];
    [bytes.look_up(a), bytes.look_up(b), bytes.look_up(c), bytes.look_up(d)]
}
/// And back; signed words, of which those too large for a byte become the largest one.
#[inline(always)]
pub fn bytes_of<R: Register>([a, b, c, d]: [R; 4]) -> R {
    a.pack_32(b).pack_16(c.pack_32(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_is_where_zipping_and_packing_put_it() {
        for lanes in [16, MOST] {
            // A register by sides of 16 bytes, one of the four of its group
            let words: Vec<usize> = (0..lanes).collect();
            let sides = lanes / 16;
            for (group, words) in words.chunks(lanes / 4).enumerate() {
                for (i, lane) in words.iter().enumerate() {
                    let (side, i) = (i / 4, i % 4);
                    // `zip_low_32` with zeros gives the pairs of the first two words of each side, `zip_high_32` the others
                    assert_eq!(pair_of(lanes, *lane), 2 * sides * (2 * group + i / 2) + 2 * side + i % 2);
                    // packing keeps the sides, and puts there the four words of each group
                    assert_eq!(byte_of(lanes, *lane), 16 * side + 4 * group + i);
                }
            }
            for place in [pair_of, byte_of] {
                let mut all: Vec<usize> = (0..lanes).map(|lane| place(lanes, lane)).collect();
                all.sort_unstable();
                assert_eq!(all, words);
            }
        }
    }
}
