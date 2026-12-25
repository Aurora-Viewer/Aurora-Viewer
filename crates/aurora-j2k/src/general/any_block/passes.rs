//! The three coding passes of annex D on an arithmetic-coded segment, whatever the arithmetic decoder and the processor.
//!
//! Inside a tile, a sample is told by its distance to the first one, which is at bit [`SAMPLE`]. `IS_DEEP`: in a late plane, see `calm`.

use super::calm::{self, Census};
use super::coder::{Arithmetic, Desk, TABLES};
use super::samples::{Left, Samples, Words};
use super::tables::{AGAIN, ALONE, DECISION, FIRST, RUN, UNIFORM};
use super::tile::{ACROSS, AHEAD, LAST_COLUMN, around, columns, touching};
use std::hint::select_unpredictable;

/// The bit of the first sample of a tile.
pub const SAMPLE: u32 = 7;
const FIRST_SAMPLE: u64 = 1 << SAMPLE;

/// Significance propagation: the samples that have a significant neighbour, those that become significant on the way included.
#[inline(always)]
pub fn significance<A: Arithmetic, const BAND: usize, const IS_DEEP: bool>(coder: &mut A, desk: &mut Desk, samples: &mut Samples) {
    let groups = samples.groups();
    let mut words = samples.words();
    for group in groups {
        let mut tiles = words.near(group);
        while tiles != 0 {
            let tile = tiles.trailing_zeros() as usize;
            tiles &= tiles - 1;
            let i = group.first + tile;
            let before = words.significant[i];
            let (mut significant, mut negative) = (before, words.negative[i]);
            let free = words.valid[i] & !before;
            let near = around(before) & free;
            let (mut left, may_come) = (near >> SAMPLE, free >> SAMPLE);
            // (nothing, when the tile before has told of this one for samples that are significant already, or that the block does not
            // have)
            if left == 0 {
                continue;
            }
            if IS_DEEP && calm::take::<A, false>(coder, desk, &Census::of::<BAND>(before, near, 0)) {
                words.visited[i] = near;
                continue;
            }
            while let Some(at) = first_one::<A, BAND>(coder, desk, significant, &mut left) {
                let (context, flip) = TABLES.windows.sign(significant, negative, at);
                significant |= FIRST_SAMPLE << at;
                left |= AHEAD << at & may_come;
                let sign = coder.decide(desk, context);
                negative |= ((sign ^ flip) & DECISION) << at;
            }
            let new = significant ^ before;
            if IS_DEEP {
                desk.calm.has_new |= new != 0;
            }
            words.visited[i] = near | (new << 1 | new << 5 | new << 6 | new << 7) & free;
            words.plane[i] = new;
            words.put_back(i, significant, negative);
            // a new one in the last column: the next tile, if there is one, has something to do
            tiles |= u32::from(new & LAST_COLUMN != 0) << (tile + 1) & ((1 << group.tiles) - 1);
        }
    }
}

/// Decides the samples of `left`, brought down to bit 0, until one of them becomes significant: its place. None of them does when it gives
/// `None`. Those that it has decided are no longer in `left`.
#[inline(always)]
pub fn first_one<A: Arithmetic, const BAND: usize>(coder: &mut A, desk: &mut Desk, significant: u64, left: &mut u64) -> Option<u32> {
    while *left != 0 {
        let at = left.trailing_zeros();
        *left &= *left - 1;
        let context = TABLES.windows.zero::<BAND>(significant, at);
        if coder.decide(desk, context) & DECISION != 0 {
            return Some(at);
        }
    }
    None
}

/// Magnitude refinement, sample after sample.
#[inline(always)]
pub fn refinement<A: Arithmetic>(coder: &mut A, desk: &mut Desk, samples: &mut Samples) {
    let groups = samples.groups();
    let mut words = samples.words();
    let mut two = [desk.states[AGAIN], desk.states[FIRST]];
    for i in groups.flat_map(|group| group.first..group.first + group.tiles) {
        refine(coder, desk, &mut two, &mut words, i);
    }
    [desk.states[AGAIN], desk.states[FIRST]] = two;
}

/// The refinement of a tile. Nearly all its decisions have the contexts [`AGAIN`] and [`FIRST`], in no foreseeable order: their `two`
/// states stay in registers, and in the tiles that have no other nothing branches on which one is used.
#[inline(always)]
pub fn refine<A: Arithmetic>(coder: &mut A, desk: &mut Desk, two: &mut [u64; 2], words: &mut Words, i: usize) {
    let (significant, mut left) = words.to_refine(i);
    if left == 0 {
        return;
    }
    let [mut again, mut first] = *two;
    let new = left & !words.refined[i];
    let mut ones = 0;
    if new == 0 {
        // all of them likely, and nothing else changes: the late planes of a block whose bytes are at an end
        let units = u64::from(left.count_ones()) * (again >> 48);
        if units <= coder.room() {
            coder.shrink(units);
            words.plane[i] |= if again & 1 == 0 { 0 } else { left };
            return;
        }
    }
    words.refined[i] |= left;
    let alone = new & !touching(significant);
    if alone == 0 {
        while left != 0 {
            let sample = left.isolate_lowest_one();
            left ^= sample;
            let is_new = new & sample != 0;
            let mut state = select_unpredictable(is_new, first, again);
            let decision = coder.step(&mut desk.segment, &mut state);
            again = select_unpredictable(is_new, again, state);
            first = select_unpredictable(is_new, state, first);
            ones |= select_unpredictable(decision & DECISION == 0, 0, sample);
        }
    } else {
        let mut three = [again, first, desk.states[ALONE]];
        while left != 0 {
            let sample = left.isolate_lowest_one();
            left ^= sample;
            let context = usize::from(new & sample != 0) + usize::from(alone & sample != 0);
            let decision = coder.step(&mut desk.segment, &mut three[context]);
            ones |= if decision & DECISION != 0 { sample } else { 0 };
        }
        [again, first, desk.states[ALONE]] = three;
    }
    words.plane[i] |= ones;
    *two = [again, first];
}

/// Clean-up: what the two others have left. The columns that are told as a whole are decoded many at a time, across the tiles: only when
/// one of them turns out not to be empty does the pass come back to it.
#[inline(always)]
pub fn cleanup<A: Arithmetic, const BAND: usize, const IS_DEEP: bool>(coder: &mut A, desk: &mut Desk, samples: &mut Samples) {
    let groups = samples.groups();
    let mut words = samples.words();
    let mut left = Left::default();
    for group in groups {
        let all = words.left(group, &mut left);
        if IS_DEEP {
            let mut census = Census::default();
            for tile in 0..group.tiles {
                let (items, whole) = (left.items[tile], left.whole[tile]);
                census.add(&Census::of::<BAND>(words.significant[group.first + tile], items & !whole, whole));
            }
            if calm::take::<A, true>(coder, desk, &census) {
                continue;
            }
        }
        // tiles still to come
        let mut tiles = all;
        // whole columns passed over and not decoded yet: how many, from which ones of which tile on
        let (mut waiting, mut from_tile, mut from) = (0, 0, 0);
        // the tile under way: its number, what is left of its items and of its whole columns, its samples
        let (mut tile, mut items, mut whole) = (0, 0, 0);
        let (mut significant, mut negative) = (0, 0);
        // the samples to code before its next whole column, brought down to bit 0
        let mut samples = 0u64;
        'group: loop {
            // the place, less `SAMPLE`, of a sample that becomes significant
            let at;
            'found: {
                if samples == 0 {
                    // on to the next samples, over the whole columns on the way
                    loop {
                        if items == 0 {
                            if tiles == 0 {
                                break;
                            }
                            tile = tiles.trailing_zeros() as usize % 8;
                            tiles &= tiles - 1;
                            (items, whole) = (left.items[tile], left.whole[tile]);
                            if items == whole {
                                if waiting == 0 {
                                    (from_tile, from) = (tile, whole);
                                }
                                waiting += u64::from(whole.count_ones());
                                items = 0;
                                continue;
                            }
                            (significant, negative) = words.tile(group.first + tile);
                        }
                        let coded = items & !whole;
                        let before = items & whole & coded.wrapping_sub(1) & !coded;
                        if before != 0 {
                            if waiting == 0 {
                                (from_tile, from) = (tile, items & whole);
                            }
                            waiting += u64::from(before.count_ones());
                            items ^= before;
                            if items == 0 {
                                continue;
                            }
                        }
                        let next = items & whole;
                        samples = items & next.isolate_lowest_one().wrapping_sub(1);
                        items ^= samples;
                        samples >>= SAMPLE;
                        break;
                    }
                    if waiting != 0 {
                        let mut empty = zeros(coder, desk, waiting);
                        if empty < waiting {
                            // back to the column after so many: one of its samples becomes significant
                            waiting = 0;
                            loop {
                                let here = u64::from(from.count_ones());
                                if empty < here {
                                    break;
                                }
                                empty -= here;
                                from_tile += 1;
                                from = left.whole[from_tile];
                            }
                            let column = nth_column(from, empty);
                            tile = from_tile % 8;
                            tiles = all & !((2 << tile) - 1);
                            (significant, negative) = words.tile(group.first + tile);
                            let later = !((column << 6) - 1);
                            (items, whole) = (left.items[tile] & later, left.whole[tile] & later);
                            let high = coder.decide(desk, UNIFORM) >> 6 & 2;
                            let row = high | coder.decide(desk, UNIFORM) >> 7 & 1;
                            at = column.trailing_zeros() + row as u32 - SAMPLE;
                            // the samples below it are coded one by one
                            samples = ((column * 15) >> SAMPLE) & (!1 << at);
                            break 'found;
                        }
                        waiting = 0;
                    }
                    if samples == 0 {
                        break 'group;
                    }
                }
                let Some(one) = first_one::<A, BAND>(coder, desk, significant, &mut samples) else {
                    continue 'group;
                };
                at = one;
            }
            let i = group.first + tile;
            let (context, flip) = TABLES.windows.sign(significant, negative, at);
            let sample = FIRST_SAMPLE << at;
            significant |= sample;
            let sign = coder.decide(desk, context);
            negative |= ((sign ^ flip) & DECISION) << at;
            words.appear(i, sample, significant, negative);
            if IS_DEEP {
                desk.calm.has_new = true;
            }
            // the next column has a neighbour now: if it was to be told as a whole, its samples are coded one by one
            let next = items & whole & (0b1111 << 3 << SAMPLE) << at;
            if next != 0 {
                items ^= next;
                whole ^= next;
                samples |= (next * 15) >> SAMPLE;
                left.whole[tile] ^= next;
                left.items[tile] += next * 14;
            }
            if at >= LAST {
                let next = left.whole[tile + 1] & FIRST_SAMPLE;
                left.whole[tile + 1] ^= next;
                left.items[tile + 1] += next * 14;
            }
        }
    }
}

/// Up to `count` decisions of [`RUN`], 64 at most, as long as they are zeros: the place of the first one, or `count`. Those that change
/// nothing but the interval are taken together, their number being a quotient: a dozen columns or more are often told at once.
#[inline(always)]
pub fn zeros<A: Arithmetic>(coder: &mut A, desk: &mut Desk, count: u64) -> u64 {
    let mut left = count;
    loop {
        let state = desk.states[RUN];
        if state & 1 == 0 {
            let (room, qe) = (coder.room(), state >> 48);
            let free = if left * qe <= room {
                left
            } else {
                (room * u64::from(TABLES.inverses[(state & 127) as usize])) >> 32
            };
            coder.shrink(free * qe);
            left -= free;
            if left == 0 {
                return count;
            }
        }
        left -= 1;
        if coder.decide(desk, RUN) & DECISION != 0 {
            return count - left - 1;
        }
        if left == 0 {
            return count;
        }
    }
}

/// The distance from the first sample of a tile to the first one of its last column.
const LAST: u32 = ACROSS - 6;

/// The column of number `n` in a set of columns, each told by the bit of its first row.
#[inline(always)]
pub fn nth_column(set: u64, n: u64) -> u64 {
    const EACH: u64 = columns(1, 8);
    // in the six bits of each column, how many of the set there are up to it
    let up_to = (set >> 1).wrapping_mul(EACH >> 6) & (EACH * 63);
    // the first one with more than `n`: with 31 - n added, they reach bit 5
    let more = (up_to + EACH * (31 - n)) & (EACH * 32);
    more.isolate_lowest_one() >> 4
}

/// The four decisions at the end of a clean-up, for the styles that have them: whether they are the ones that an encoder writes, 1010.
#[inline(always)]
pub fn symbols<A: Arithmetic>(coder: &mut A, desk: &mut Desk) -> bool {
    (0..4).fold(0, |symbols, _| symbols << 1 | (coder.decide(desk, UNIFORM) & DECISION)) == 0b1010 * DECISION
}
