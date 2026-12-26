//! The visit of the tiles of a block by a pass, in a lane: which tile comes next, and the words that leave the registers of the lane and
//! enter them.
//!
//! What a pass finds is known from its start for the whole block, but for what it changes itself on its way: a sample that it makes
//! significant concerns only the tile on the right and the three below. So the tiles to visit are a map, made once a pass (`survey`) and
//! brought up to date in passing, and the end of a row of tiles is nothing special: nothing branches on it.
//!
//! A lane that has nothing left to decide in its tile, and waits for no sign, is to leave it and to choose the next one
//! ([`Unit::leave_tile`]), then to get that one ([`Unit::arrive`]), at once or some instructions later.

use super::in_flight::{ABOVE, BELOW, InFlight, LINE, TILES, Words};
use super::registers::{Kind, Register, get, inlined, set};
use super::stripe;
use super::tables::PLAIN_COLUMNS;
use super::unit::{HALF, MOST_WITH_SPARE, Unit, byte_of, pair_of, spare};
use crate::single::tile::columns;
use std::hint::cold_path;

/// Where the pass of each lane is in its block, field by field: so the number of the lane reaches them all from the register of the unit.
#[repr(C, align(64))]
pub struct Paths {
    maps: [Maps; MOST_WITH_SPARE],
    pub block: [*mut InFlight; MOST_WITH_SPARE],
    /// The tile under way, as the place of its bit in all these maps: its number is the low byte ([`Paths::tile`]), and its stripe is in
    /// the byte that has the bit.
    at: [u32; MOST_WITH_SPARE],
    /// Clean-up: the columns that are told already in the empty tiles before the tile under way, and in it: as many as that modulo 8.
    told: [u32; MOST_WITH_SPARE],
}
/// A map has a byte a stripe and a bit a tile. Eight stripes of it are read and written at once, from that of the tile under way on: hence
/// its bytes below the last stripe, which are zeros.
type Map = [u8; 32];
#[derive(Clone, Copy)]
#[repr(C)]
struct Maps {
    /// The tiles left to visit, the one under way included.
    visit: Map,
    /// The tiles that a new sample beside them sends to `visit`. In a significance pass, those that are not full; in a clean-up, those that
    /// are empty with all their neighbours, whose columns are told a whole run at a time as long as they stay so (`Unit::pass_over`).
    near: Map,
}
/// From a byte of `visit` to that of `near`.
const NEAR: usize = std::mem::offset_of!(Maps, near);
/// From the maps of a lane to those of the next one, in bits.
const ROOM: usize = 8 * size_of::<Maps>();
const _: () = assert!(ROOM.is_multiple_of(256) && TILES <= 256);

/// What a tile change looks up. The rounds have a copy of it beside their units: an entry is then at a distance that is known from a
/// register that they have anyway, where a table of the program has its address made anew each time.
#[repr(C, align(64))]
pub struct Tables {
    /// Where a lane is among pairs of words, and among bytes. (Those that serve nobody look at the byte of lane 0.)
    pair: [u8; MOST_WITH_SPARE],
    byte: [u8; MOST_WITH_SPARE],
    /// The lanes that serve nobody, after those that do.
    pub nobody: u64,
    /// In a string: the samples of the tile, and the rows above and below it. Read from here, these are out of the compiler's sight, which
    /// would take the rotations of [`Unit::arrive`] apart otherwise.
    middle: u64,
    above: u64,
    below: u64,
    /// Where a tile is in the strings.
    place: [u16; TILES],
    /// For the empty columns, by the byte of their state (`tables::PLAIN_COLUMNS`).
    plain_columns: [(u32, u32); 256],
    /// The powers of two, then zero.
    powers: [u64; 65],
    /// What is left of a tile once `n` columns are told, those of the empty tiles before it included: `n` modulo 8 are its own. By the low
    /// byte of `n`, for nothing to be taken off.
    untold: [u32; 256],
    /// The tiles to come that the eleven samples of [`RIM`] touch, as bits of a map after that of their tile: the one on the right, then
    /// the three below. (Beyond an edge of the block these are other tiles, whose turn comes later: they are looked at for nothing.)
    touched: [u16; 1 << 11],
}
impl Tables {
    /// For units of so many lanes.
    pub const fn new(lanes: usize) -> Tables {
        let (mut pair, mut byte, mut lane) = ([0; MOST_WITH_SPARE], [0; MOST_WITH_SPARE], 0);
        while lane < lanes + spare(lanes) {
            pair[lane] = pair_of(lanes, lane) as u8;
            byte[lane] = if lane < lanes { byte_of(lanes, lane) as u8 } else { 0 };
            lane += 1;
        }
        let (mut place, mut tile) = ([0; TILES], 0);
        while tile < TILES {
            place[tile] = (LINE * (tile / 8 + 1) + 6 * (tile % 8)) as u16;
            tile += 1;
        }
        let (mut powers, mut power) = ([0; 65], 0);
        while power < 64 {
            powers[power] = 1 << power;
            power += 1;
        }
        let (mut untold, mut columns) = ([0; 256], 0);
        while columns < 256 {
            untold[columns] = !0 << (4 * (columns % 8));
            columns += 1;
        }
        let (mut touched, mut rim) = ([0; 1 << 11], 0);
        while rim < 1 << 11 {
            // seven columns by their last row, then the last column
            let last_row = rim & 0x47F != 0;
            touched[rim] = ((rim >> 7 != 0) as u16) << 1 | (rim as u16 & 1) << 7 | (last_row as u16) << 8 | ((rim >> 10) as u16) << 9;
            rim += 1;
        }
        Tables {
            pair,
            byte,
            nobody: !0 << lanes,
            middle: MIDDLE,
            above: ABOVE,
            below: BELOW,
            place,
            plain_columns: PLAIN_COLUMNS,
            powers,
            untold,
            touched,
        }
    }

    /// Where a lane is among pairs of words. (With sixteen lanes, all are in their order.)
    ///
    /// # Safety
    /// It is one of the lanes that the tables were made for.
    #[inline(always)]
    unsafe fn pair_of<K: Kind>(&self, lane: usize) -> usize {
        if K::LANES == 16 {
            lane
        } else {
            // SAFETY: asked of the caller.
            usize::from(unsafe { *self.pair.get_unchecked(lane) })
        }
    }
    /// And among bytes.
    ///
    /// # Safety
    /// The same.
    #[inline(always)]
    unsafe fn byte_of<K: Kind>(&self, lane: usize) -> usize {
        if K::LANES == 16 {
            lane
        } else {
            // SAFETY: asked of the caller.
            usize::from(unsafe { *self.byte.get_unchecked(lane) })
        }
    }
}
/// The samples of a tile in its string.
const MIDDLE: u64 = columns(0b01_1110, 8);
/// The samples of a tile that have neighbours in the tiles to come: its last row and its last column.
const RIM: u32 = 0xF888_8888;
/// From the string of the significant samples to that of the negative ones.
const TO_NEGATIVE: usize = std::mem::offset_of!(InFlight, negative) - std::mem::offset_of!(InFlight, significant);

/// Eight bytes, or eight stripes of a map.
///
/// # Safety
/// They are there.
#[inline(always)]
unsafe fn read_8(from: *const u8) -> u64 {
    // SAFETY: asked of the caller.
    unsafe { from.cast::<u64>().read_unaligned() }
}
/// # Safety
/// They are there, and nobody else's.
#[inline(always)]
unsafe fn write_8(to: *mut u8, word: u64) {
    // SAFETY: asked of the caller.
    unsafe { to.cast::<u64>().write_unaligned(word) }
}

/// The word of a tile without its border, from the string: the middle four of every six bits, which are `middle`.
///
/// # Safety
/// This processor is a `K`.
#[inline(always)]
unsafe fn without_border<K: Kind>(tile: u64, middle: u64) -> u32 {
    if K::PEXT {
        // SAFETY: asked of the caller.
        return unsafe { K::together(tile, middle) as u32 };
    }
    // the columns by pairs, a byte in every twelve bits; then by fours
    const EVEN: u64 = 0b1111 | 0b1111 << 12 | 0b1111 << 24 | 0b1111 << 36;
    const PAIRS: u64 = 0xFF | 0xFF << 24;
    let columns = tile >> 7 & EVEN | tile >> 9 & EVEN << 4;
    let fours = columns & PAIRS | columns >> 4 & PAIRS << 8;
    (fours & 0xFFFF | fours >> 8 & 0xFFFF_0000) as u32
}

/// The samples of a tile that touch one of `set` in its string, itself included. Those of the border are not all right: what a rotation
/// brings back on the other side is there. (It is one operation, and a shift that keeps its operand is two.)
#[inline(always)]
fn around(set: u64) -> u64 {
    let column = set | set << 1 | set.rotate_right(1);
    column | column.rotate_left(6) | column.rotate_right(6)
}

impl Paths {
    pub fn new() -> Paths {
        const EMPTY: Maps = Maps {
            visit: [0; 32],
            near: [0; 32],
        };
        Paths {
            maps: [EMPTY; MOST_WITH_SPARE],
            block: [std::ptr::null_mut(); MOST_WITH_SPARE],
            at: [0; MOST_WITH_SPARE],
            told: [0; MOST_WITH_SPARE],
        }
    }

    /// The lanes that serve nobody, those past `lanes`, get a block that serves for nothing else.
    pub fn nobody(&mut self, lanes: usize, block: *mut InFlight) {
        self.block[lanes..].fill(block);
    }

    /// They are at their first tile again, with `changes` others to go to.
    #[inline(always)]
    pub fn rest(&mut self, lanes: usize, changes: usize) {
        for lane in lanes..lanes + spare(lanes) {
            self.at[lane] = (ROOM * lane) as u32;
            self.maps[lane].visit[..8].copy_from_slice(&((2u64 << changes) - 1).to_le_bytes());
        }
    }

    /// The number of the tile under way.
    pub fn tile(&self, lane: usize) -> usize {
        self.at[lane] as u8 as usize
    }

    /// The byte of `visit` that has the bit at `at`: those of `near` are [`NEAR`] further.
    ///
    /// # Safety
    /// It is in the maps.
    #[inline(always)]
    unsafe fn map(&mut self, at: u32) -> *mut u8 {
        // SAFETY: asked of the caller.
        unsafe { (&raw mut self.maps).cast::<u8>().add(at as usize / 8) }
    }

    /// The maps, as a pass finds its block. One of significance is the first on its plane: it has visited nothing.
    ///
    /// # Safety
    /// This processor is a `K`.
    #[inline(always)]
    unsafe fn survey<K: Kind, const CLEANUP: bool>(&mut self, lane: usize, block: &mut InFlight) {
        // SAFETY: asked of the caller.
        let (ones, mut words) = unsafe { (<K::Stripe>::all_32(!0), stripe::Rolling::<K::Stripe>::new(block.stripes)) };
        let read = inlined(
            #[inline(always)]
            |words: &Words, stripe: usize| {
                // SAFETY: the same.
                unsafe { stripe::read::<K::Stripe>(words, stripe) }
            },
        );
        self.at[lane] = (ROOM * lane) as u32;
        let Maps { visit, near } = &mut self.maps[lane];
        (*visit, *near) = ([0; 32], [0; 32]);
        for stripe in 0..block.stripes {
            let missing = read(&block.missing, stripe);
            // (`zeros_32`: the tiles whose word is zero)
            (visit[stripe], near[stripe]) = if CLEANUP {
                // (nothing has changed since the refinement pass; and a tile that is not whole is never passed over)
                let barred = read(&block.words, stripe) | missing;
                let untouched = (read(&block.near, stripe) | barred).zeros_32();
                let done = barred | read(&block.visited, stripe);
                ((!(done ^ ones).zeros_32() & !untouched) as u8, untouched as u8)
            } else {
                stripe::write(&mut block.visited, stripe, missing);
                let beside = words.next(&block.words);
                let free = (beside[1] | missing) ^ ones;
                let around = stripe::neighbours(beside);
                (!(around & free).zeros_32() as u8, !free.zeros_32() as u8)
            };
        }
    }
}

/// A tile of a block, in the string of its significant samples.
///
/// # Safety
/// The block has it.
#[inline(always)]
unsafe fn string_of(tables: &Tables, block: *mut InFlight, tile: usize) -> *mut u8 {
    // SAFETY: asked of the caller.
    unsafe {
        (&raw mut (*block).significant)
            .cast::<u8>()
            .add((*tables.place.get_unchecked(tile)).into())
    }
}

impl<K: Kind> Unit<K> {
    /// The pass of a block begins, in a lane that has just got it ([`Unit::enter`]). False if the pass has nothing to decide there: it is
    /// over.
    ///
    /// # Safety
    /// The lane exists; `block` stays where it is, and nobody else touches it, until the lane is left.
    #[inline(never)]
    pub unsafe fn begin_pass<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize, block: *mut InFlight) -> bool {
        let work = inlined(
            #[inline(always)]
            move || {
                // SAFETY: asked of the caller; the unit has the registers of a `K`. (The maps have tile 0 as any other: there is no tile to
                // leave.)
                unsafe {
                    self.paths.block[lane] = block;
                    self.paths.survey::<K, CLEANUP>(lane, &mut *block);
                    let at = self.paths.at[lane];
                    let map = self.paths.map(at);
                    if self.next_tile::<CLEANUP>(tables, lane, at, read_8(map), read_8(map.add(NEAR))) {
                        self.arrive::<CLEANUP>(tables, lane);
                        return true;
                    }
                    self.look_further::<CLEANUP>(tables, lane)
                }
            },
        );
        // SAFETY: the unit has the registers of a `K`.
        unsafe { K::with(work) }
    }

    /// The tile of a lane goes back to its block, decided as far as it is. Gives the place of its bit in the maps, and the tiles to come
    /// that it touches, as bits after its own.
    ///
    /// # Safety
    /// The lane has a block, or serves nobody; the tables are those of such a unit.
    #[inline(always)]
    pub unsafe fn put_back<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize) -> (u32, u64) {
        // SAFETY: The tile is one of the block, below 128. Its words are inside their arrays; it ends 50 bytes after the start of a string
        // at most.
        unsafe {
            let (at, block) = (*self.paths.at.get_unchecked(lane), *self.paths.block.get_unchecked(lane));
            let tile = usize::from(at as u8);
            let pair = tables.pair_of::<K>(lane);
            let (significant, negative): (u64, u64) = (get(&self.significant, pair), get(&self.negative, pair));
            // (the four bits after the border are of the tile on the right: they come back as they were)
            let here = string_of(tables, block, tile);
            write_8(here, significant);
            write_8(here.add(TO_NEGATIVE), negative);
            let word = without_border::<K>(significant, tables.middle);
            // (field by field: the lane has other pointers into the block)
            *(*block).words.get_unchecked_mut(tile) = word;
            if !CLEANUP {
                *(*block).visited.get_unchecked_mut(tile) = get(&self.visited, lane);
            }
            // All the significant samples touch the tiles beside them, not only the new ones: the others had done so when the pass began.
            // In a significance pass too: a tile that they touch and that has a sample left has two side by side, one of each: it was to be
            // visited from the start.
            let touched = if K::PEXT {
                u64::from(*tables.touched.get_unchecked(K::together(word.into(), RIM.into()) as usize))
            } else {
                let (last_column, last_row) = (u64::from(word >> 28 != 0), u64::from(word & 0x8888_8888 != 0));
                last_column << 1 | u64::from(word >> 3 & 1) << 7 | last_row << 8 | u64::from(word >> 31) << 9
            };
            (at, touched)
        }
    }

    /// A lane has decided its tile: it leaves it, and chooses the next one. False if there is none in the eight stripes from its own on:
    /// [`Unit::look_further`] is for it, before its next step.
    ///
    /// # Safety
    /// That of [`Unit::put_back`].
    #[inline(always)]
    pub unsafe fn leave_tile<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize) -> bool {
        // SAFETY: asked of the caller; the maps have 8 bytes from the stripe of any tile on.
        unsafe {
            let (at, touched) = self.put_back::<CLEANUP>(tables, lane);
            let map = self.paths.map(at);
            let (visit, near) = (read_8(map), read_8(map.add(NEAR)));
            let touched = touched << (at % 8);
            self.next_tile::<CLEANUP>(tables, lane, at, visit & visit.wrapping_sub(1) | touched & near, near & !touched)
        }
    }

    /// The next tile of a lane, from the maps as they are from the stripe of `at` on. False if there is none in eight stripes.
    ///
    /// # Safety
    /// That of [`Unit::leave_tile`]; `at` is in the maps of the lane, below stripe 24.
    #[inline(always)]
    unsafe fn next_tile<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize, at: u32, visit: u64, near: u64) -> bool {
        // SAFETY: asked of the caller: a map has 32 stripes.
        unsafe {
            if CLEANUP {
                return self.next_tile_from(tables, lane, at, visit, near);
            }
            write_8(self.paths.map(at), visit);
            if visit == 0 {
                cold_path();
                return false;
            }
            *self.paths.at.get_unchecked_mut(lane) = (at & !7) + visit.trailing_zeros();
            true
        }
    }

    /// The same for the eight stripes after those that had nothing: the lane arrives there, or its pass is over. It is over nearly always:
    /// once in a thousand visits it is not.
    ///
    /// # Safety
    /// That of [`Unit::leave_tile`]; the lane has no tile, and its path is still at the one it had.
    #[inline(always)]
    pub unsafe fn look_further<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize) -> bool {
        // SAFETY: asked of the caller.
        unsafe {
            let at = *self.paths.at.get_unchecked(lane) + 64;
            let map = self.paths.map(at);
            let goes_on = self.next_tile::<CLEANUP>(tables, lane, at, read_8(map), read_8(map.add(NEAR)));
            if goes_on {
                self.arrive::<CLEANUP>(tables, lane);
            }
            goes_on
        }
    }

    /// Clean-up: tells the first columns of `count` in a row that nothing touches, as many as are sure to be empty, and gives how many. The
    /// lane goes on from there, column after column up to the end of a tile.
    ///
    /// Those are the ones that leave the interval above the code and above its half: then nothing else moves, no bit is asked for, no
    /// state changes, and the answer is always "empty". The one after them, which shifts the interval, could be told here as well, and then
    /// others: it was dearer than to leave it to the lane, for a branch that nothing foretells.
    ///
    /// # Safety
    /// That of [`Unit::leave_tile`].
    #[inline(always)]
    unsafe fn pass_over(&mut self, tables: &Tables, lane: usize, count: u32) -> u32 {
        // SAFETY: asked of the caller; there is a pair for each of the 256 states.
        unsafe {
            let (below, above): (u32, u32) = (get(&self.below, lane), get(&self.above, lane));
            let state = self.column_state(tables.byte_of::<K>(lane));
            let (quotient, qe) = *tables.plain_columns.get_unchecked(usize::from(state));
            let room = below.min(below.wrapping_add(above).wrapping_sub(HALF));
            // (never too many; now and then one less)
            let columns = (((u64::from(room) * u64::from(quotient)) >> 47) as u32).min(count);
            set(&mut self.below, lane, below.wrapping_sub(columns.wrapping_mul(qe)));
            columns
        }
    }

    /// Clean-up: a lane goes to its next tile in the eight stripes from that of `at` on. The empty tiles before the next one to visit: as
    /// many of their columns as are sure to be empty are told here and now. If all are, the lane goes to the tile to visit; if not, to the
    /// one that has the next column. False if all are and there is none to visit.
    ///
    /// Nothing branches on there being none to visit, as long as there are columns to tell: it is so every other round, and nothing
    /// foretells it (without that branch x0.98 to x1.00 on small cores, x0.99 to x1.00 on big ones, measured on 2026-12-23).
    ///
    /// # Safety
    /// That of [`Unit::next_tile`].
    #[inline(always)]
    unsafe fn next_tile_from(&mut self, tables: &Tables, lane: usize, at: u32, visit: u64, near: u64) -> bool {
        // SAFETY: asked of the caller; the maps have 32 stripes, and eight of them have 64 tiles.
        unsafe {
            let way = near & (visit ^ visit.wrapping_sub(1));
            // The empty tiles, then the one to visit: the lane goes to the one after those that are told
            let (columns, tile) = if K::COUNTS {
                let candidates = way | visit.isolate_lowest_one();
                let ones = K::ones(candidates);
                let empty = (ones >> 56) as u32 - u32::from(visit != 0);
                let columns = self.pass_over(tables, lane, 8 * empty);
                (columns, K::nth(candidates, ones, columns / 8))
            } else {
                let columns = self.pass_over(tables, lane, 8 * way.count_ones());
                let candidates = way | visit.isolate_lowest_one();
                let passed = columns / 8;
                let tile = if K::PEXT {
                    K::apart(*tables.powers.get_unchecked(passed as usize), candidates)
                } else {
                    let mut left = candidates;
                    for _ in 0..passed {
                        left &= left - 1;
                    }
                    left.isolate_lowest_one()
                };
                (columns, tile)
            };
            if tile == 0 {
                cold_path();
                return false;
            }
            let map = self.paths.map(at);
            write_8(map.add(NEAR), near & !(tile ^ tile.wrapping_sub(1)));
            write_8(map, visit | tile);
            *self.paths.at.get_unchecked_mut(lane) = (at & !7) + tile.trailing_zeros();
            *self.paths.told.get_unchecked_mut(lane) = columns;
            true
        }
    }

    /// A lane gets the tile that it has gone to, as it is now; in a clean-up, without its first columns, which are told already.
    ///
    /// # Safety
    /// That of [`Unit::leave_tile`].
    #[inline(always)]
    pub unsafe fn arrive<const CLEANUP: bool>(&mut self, tables: &Tables, lane: usize) {
        // SAFETY: asked of the caller: a string comes before that of any stripe, and another one after it.
        unsafe {
            let (at, block) = (*self.paths.at.get_unchecked(lane), *self.paths.block.get_unchecked(lane));
            let tile = usize::from(at as u8);
            let here = string_of(tables, block, tile);
            // (a rotation reads and turns in one operation; what it brings back is not in these rows)
            let with_rows = inlined(
                #[inline(always)]
                |at: *mut u8| {
                    let (above, below) = (read_8(at.sub(LINE)).rotate_right(4), read_8(at.add(LINE)).rotate_left(4));
                    read_8(at) | above & tables.above | below & tables.below
                },
            );
            let (significant, negative) = (with_rows(here), with_rows(here.add(TO_NEGATIVE)));
            // (in a significance pass, the visited ones are then those that the block does not have)
            let visited = *(*block).visited.get_unchecked(tile);
            let barred = *(*block).words.get_unchecked(tile) | visited;
            let todo = if CLEANUP {
                *tables.untold.get_unchecked(usize::from(*self.paths.told.get_unchecked(lane) as u8)) & !barred
            } else {
                without_border::<K>(around(significant), tables.middle) & !barred
            };
            // The next step reads whole registers, and would wait for these small writes to leave for the cache: the round gives them time
            let pair = tables.pair_of::<K>(lane);
            set(&mut self.significant, pair, significant);
            set(&mut self.negative, pair, negative);
            set(&mut self.todo, lane, todo);
            if !CLEANUP {
                set(&mut self.visited, lane, todo | visited);
                set(&mut self.barred, lane, barred);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::registers::plain::Plain;
    #[cfg(target_arch = "x86_64")]
    use crate::lanes::registers::x86::Avx2;

    #[test]
    fn a_tile_loses_its_border_the_same_way_with_and_without_pext() {
        // SAFETY: a plain one is everywhere.
        let slowly = |tile: u64| unsafe { without_border::<Plain<16>>(tile, MIDDLE) };
        for bit in 0..64 {
            let (column, row) = (bit / 6, bit % 6);
            let inside = (1..9).contains(&column) && (1..5).contains(&row);
            let word = if inside { 1 << (4 * (column - 1) + row - 1) } else { 0 };
            assert_eq!(slowly(1 << bit), word);
            #[cfg(target_arch = "x86_64")]
            if Avx2::<true>::is_here() {
                // SAFETY: just checked.
                assert_eq!(unsafe { without_border::<Avx2<true>>(1 << bit, MIDDLE) }, word);
            }
        }
        assert_eq!(slowly(!0), !0);
    }
}
