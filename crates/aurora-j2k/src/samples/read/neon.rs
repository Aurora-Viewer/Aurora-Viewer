//! Reading with NEON: the steps of the SSE4.1 way, with a shift of its own for each number where that one has products. A group is a
//! register, and a tile eight of them: its groups, then its rows.

use super::super::lanes::{HIGHEST, ONES};
use super::super::layout::{Layout, Members, row_mut, rows_mut, start_of};
use super::super::lookups::{BITS, COUNTS, RANKS, TOPS};
use super::super::neon::{ONE_EACH, first_eight, load, load_words, sums_of_eight, twice};
use super::super::tables::{LONGEST, SHAPES};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use super::vectors::Tile;
use super::{Heads, PAST, Room};
use crate::block::Cell;
use crate::neon::*;
use crate::processor::each;
use std::mem::swap;

/// The samples of the block in the room, whose start says `layout`. None: a width or a number is too large, or the block does not end where
/// it should.
pub fn read(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    match layout.form {
        HALF_BITS => read_form::<HALF_BITS>(layout, room, cell),
        FIRST_PASS => read_form::<FIRST_PASS>(layout, room, cell),
        _ => read_form::<AS_IS>(layout, room, cell),
    }
}

/// By how many bits of each number a group has with it: how the 8 numbers are taken out of its bytes, one in each 16 bits. Up to 8 bits
/// each they are one after the other; above, their low bytes come first, and this is for what is over 8 bits.
#[repr(C, align(64))]
struct Take {
    /// The two bytes that hold each.
    bytes: [u8; 16],
    /// By how many bits it goes up for its highest one to be bit 15. Bit 0 is clear then.
    up: [i16; 8],
    /// Moved down by one to let its top bit in, by how many it goes up again to its place: less than none.
    down: [i16; 8],
    /// Where its low byte is, if that one is apart.
    low: [u8; 16],
}

/// No byte of a register.
const NONE: u8 = 0x80;

static TAKE: [Take; 16] = {
    let mut take = [const {
        Take {
            bytes: [NONE; 16],
            up: [0; 8],
            down: [0; 8],
            low: [NONE; 16],
        }
    }; 16];
    let mut kept = 0;
    while kept < 16 {
        let (first, bits, place) = if kept > 8 { (8, kept - 8, 8) } else { (0, kept, 0) };
        let mut k = 0;
        while k < 8 {
            let bit = k * bits;
            if bits > 0 {
                take[kept].bytes[2 * k] = (first + bit / 8) as u8;
                take[kept].bytes[2 * k + 1] = (first + bit / 8 + 1) as u8;
                take[kept].up[k] = 16 - (bits + bit % 8) as i16;
            }
            take[kept].down[k] = (bits + place) as i16 - 15;
            if kept > 8 {
                take[kept].low[2 * k] = k as u8;
            }
            k += 1;
        }
        kept += 1;
    }
    take
};

/// Eight shifts.
#[inline(always)]
fn shifts(by: &[i16; 8]) -> int16x8_t {
    // SAFETY: the processor has NEON; 16 bytes.
    unsafe { cast(vld1q_u8(by.as_ptr().cast())) }
}

impl Heads<'_> {
    /// The next tile, by tables. (What is said of its groups is in the first eight bytes of a register.)
    #[inline(always)]
    fn next_neon(&mut self) -> Tile {
        let (up, down) = (self.up, self.down);
        let (next, span) = self.code();
        // SAFETY: the processor has NEON.
        unsafe {
            // the differences come out of their bytes as the numbers of a group do, without a top bit
            let take = &TAKE[span % 16];
            let less = vshlq_u16(cast(vqtbl1q_u8(twice(next), load(&take.bytes))), shifts(&take.up));
            let less = vshlq_u16(less, shifts(&TAKE[(span + 15) % 16].down));
            let widths = vsubq_u8(vdupq_n_u8((self.row >> LONGEST) as u8), vuzp1q_u8(cast(less), cast(less)));
            let one_each = load(&ONE_EACH);
            let filled = usize::from(vaddvq_u8(vandq_u8(vtstq_u8(widths, widths), one_each)));
            // (without what is above `down`)
            let next = self.room.bits(down.wrapping_sub(57)) % (1 << 57);
            let after = 57 - u32::from(COUNTS[filled]);
            let flags = next >> after;
            let after = after - 4 * u32::from(COUNTS[flags as usize % 256]);
            self.down = down.wrapping_sub(57 - after as usize);
            let usual = vtstq_u16(vdupq_n_u16(flags as u16), load_words(&BITS[filled]));
            let usual = vuzp1q_u8(cast(usual), cast(usual));
            let set = usize::from(vaddvq_u8(vandq_u8(usual, one_each)));
            // 8 numbers of 4 bits, and 16
            let planes = twice(next >> after);
            let planes = vandq_u8(vzip1q_u8(planes, vshrq_n_u8::<4>(planes)), vdupq_n_u8(15));
            let planes = vzip1q_u64(cast(vshlq_n_u8::<3>(planes)), cast(vdupq_n_u8(8 * 16)));
            // (more than 15 bits are more than any block has, and what is over is lost)
            let kept = first_eight(vshlq_n_u8::<4>(vaddq_u8(widths, usual)));
            Tile {
                kept,
                ends: (kept >> 4).wrapping_mul(ONES),
                plane: first_eight(vqtbl1q_u8(cast(planes), twice(u64::from_le_bytes(RANKS[set])))),
                widths: first_eight(widths),
                large: ((kept >> 4) + 0x77 * ONES) & HIGHEST,
                up,
                down,
            }
        }
    }
}

/// Where the reader is in a block.
struct Spot<'r> {
    heads: Heads<'r>,
    /// The next tile, whose head is read, and room for the one after it.
    tile: &'r mut Tile,
    after: &'r mut Tile,
    /// The next byte of the groups; the bit after the next signs.
    group: usize,
    sign: usize,
    /// Not zero: there was a tile with more than 8 bits of a number in a group.
    large: u64,
    /// The largest widths and the largest numbers, in each place.
    widest: uint8x16_t,
    largest: uint16x8_t,
}

#[inline(always)]
fn read_form<const FORM: u8>(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    let mut starts = [0u16; TILES];
    for (start, tile) in starts.iter_mut().zip(Members(layout.map)) {
        *start = start_of(tile) as u16;
    }
    let mut heads = Heads::new(layout, room);
    let (mut tile, mut after) = (heads.next_neon(), Tile::default());
    let spot = Spot {
        heads,
        tile: &mut tile,
        after: &mut after,
        group: layout.groups,
        sign: 8 * layout.end,
        large: 0,
        widest: twice(0),
        largest: load_words(&[0; 8]),
    };
    let spot = read_shape::<FORM, 0>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 1>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 2>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 3>(spot, layout, room, cell, &starts)?;
    // no group wider than the block allows, no number above
    // SAFETY: the processor has NEON.
    let (widest, largest) = unsafe { (vmaxvq_u8(spot.widest), vmaxvq_u16(spot.largest)) };
    let fits = u32::from(widest) <= layout.widest && (FORM != FIRST_PASS || largest <= layout.largest);
    (fits && spot.tile.is_the_end() && spot.group == spot.sign / 8).then_some(())
}

/// The numbers of a group of a tile. `LARGE`: a group may have more than 8 bits of each.
#[inline(always)]
fn numbers<const SHAPE: usize, const LARGE: bool>(groups: &[u8; PAST], tile: &Tile, group: usize) -> uint16x8_t {
    let own: &[u8; 16] = groups[tile.start(group).into()..].first_chunk().expect("a start is below 256");
    let take = &TAKE[usize::from(tile.kept(group) / 16)];
    // SAFETY: the table of a shape has 17 lines, and `plane` was 8 times the number of one.
    let top = unsafe { TOPS.0[SHAPE].get_unchecked(usize::from(tile.plane(group) / 8)) };
    let bytes = load(own);
    // SAFETY: the processor has NEON.
    unsafe {
        let numbers = vshlq_u16(cast(vqtbl1q_u8(bytes, load(&take.bytes))), shifts(&take.up));
        let numbers = vshlq_u16(vrhaddq_u16(numbers, load_words(top)), shifts(&take.down));
        if LARGE {
            cast(vqtbx1q_u8(cast(numbers), bytes, load(&take.low)))
        } else {
            numbers
        }
    }
}

/// The tiles of one shape. None: the groups run into the signs.
#[inline(always)]
fn read_shape<'r, const FORM: u8, const SHAPE: usize>(
    mut spot: Spot<'r>,
    layout: &Layout,
    room: &'r Room,
    cell: &mut Cell,
    starts: &[u16; TILES],
) -> Option<Spot<'r>> {
    const { assert!(SHAPE < SHAPES) }
    // the magnitude of the number n is n times this, and more
    let factor = match FORM {
        HALF_BITS => 2,
        FIRST_PASS => 4,
        _ => 1,
    };
    // SAFETY: the processor has NEON.
    let halves = |count: u16| unsafe { vdupq_n_u16(count << layout.low) };
    let (factor, one, two, three) = (halves(factor), halves(1), halves(2), halves(3));
    // SAFETY: the same.
    let both_rows = unsafe { cast(vdupq_n_u64(first_eight(load(&ONE_EACH)))) };
    for i in Members(layout.lists[SHAPE]) {
        *spot.after = spot.heads.next_neon();
        let tile = &*spot.tile;
        // SAFETY: the same.
        spot.widest = unsafe { vmaxq_u8(spot.widest, twice(tile.widths)) };
        spot.large |= tile.large;
        let groups = room.bytes(spot.group);
        let numbers = if spot.large == 0 {
            [
                numbers::<SHAPE, false>(groups, tile, 0),
                numbers::<SHAPE, false>(groups, tile, 1),
                numbers::<SHAPE, false>(groups, tile, 2),
                numbers::<SHAPE, false>(groups, tile, 3),
                numbers::<SHAPE, false>(groups, tile, 4),
                numbers::<SHAPE, false>(groups, tile, 5),
                numbers::<SHAPE, false>(groups, tile, 6),
                numbers::<SHAPE, false>(groups, tile, 7),
            ]
        } else {
            [
                numbers::<SHAPE, true>(groups, tile, 0),
                numbers::<SHAPE, true>(groups, tile, 1),
                numbers::<SHAPE, true>(groups, tile, 2),
                numbers::<SHAPE, true>(groups, tile, 3),
                numbers::<SHAPE, true>(groups, tile, 4),
                numbers::<SHAPE, true>(groups, tile, 5),
                numbers::<SHAPE, true>(groups, tile, 6),
                numbers::<SHAPE, true>(groups, tile, 7),
            ]
        };
        spot.group += usize::from(tile.start(8));
        let numbers = to_rows::<SHAPE>(numbers);
        // SAFETY: the same.
        let filled = each(numbers, |numbers| unsafe { vtstq_u16(numbers, numbers) });
        // SAFETY: the same.
        let set_of = |first: usize, second: usize| unsafe {
            let bytes = vuzp1q_u8(cast(filled[first]), cast(filled[second]));
            vandq_u8(bytes, both_rows)
        };
        // for each row, in the order of the signs: which samples are not zero, and how many
        let sets = sums_of_eight([set_of(0, 1), set_of(4, 5), set_of(2, 3), set_of(6, 7)]);
        // SAFETY: the same.
        let counts = first_eight(unsafe { vcntq_u8(sets) });
        let sets = first_eight(sets);
        let samples = rows_mut(cell, starts[i % TILES].into());
        for (half, rows) in [[0, 1, 4, 5], [2, 3, 6, 7]].into_iter().enumerate() {
            // how many up to each row of this half
            let ends = ((counts >> (32 * half)) as u32).wrapping_mul(ONES as u32);
            spot.sign -= (ends >> 24) as usize;
            let signs = room.bits(spot.sign);
            for (k, row) in rows.into_iter().enumerate() {
                let set = (sets >> (8 * (4 * half + k))) as usize % 256;
                let signs = signs >> ((ends << 8 >> (8 * k)) % 64);
                let (numbers, filled) = (numbers[row], filled[row]);
                // SAFETY: the processor has NEON; 16 bytes are written to a row.
                unsafe {
                    let minus = vtstq_u16(vdupq_n_u16(signs as u16), load_words(&BITS[set]));
                    let only = |halves: uint16x8_t| vandq_u16(filled, halves);
                    let magnitudes = match FORM {
                        HALF_BITS => vmlaq_u16(only(one), numbers, factor),
                        FIRST_PASS => {
                            spot.largest = vmaxq_u16(spot.largest, numbers);
                            // (where n is 1, 2 is not enough)
                            vmaxq_u16(vsubq_u16(vmulq_u16(numbers, factor), only(two)), only(three))
                        }
                        _ => vmulq_u16(numbers, factor),
                    };
                    let samples_of_row = vsubq_u16(cast(veorq_u8(cast(magnitudes), cast(minus))), minus);
                    vst1q_u8(row_mut(samples, row).as_mut_ptr().cast(), cast(samples_of_row));
                }
            }
        }
        if spot.group > spot.sign / 8 {
            return None;
        }
        swap(&mut spot.tile, &mut spot.after);
    }
    Some(spot)
}

/// The numbers of two registers that are together in their halves, then those of the others: 16 bits each, two by two, or four by four.
macro_rules! zipped {
    ($($name:ident $first:ident $second:ident)*) => { $(
        #[inline(always)]
        fn $name(a: uint16x8_t, b: uint16x8_t) -> [uint16x8_t; 2] {
            // SAFETY: the processor has NEON.
            unsafe { [cast($first(cast(a), cast(b))), cast($second(cast(a), cast(b)))] }
        }
    )* };
}
zipped! { one_by_one vzip1q_u16 vzip2q_u16 two_by_two vzip1q_u32 vzip2q_u32 four_by_four vzip1q_u64 vzip2q_u64 }

/// The eight groups of a tile into its rows: `tables::PLACE`.
#[inline(always)]
fn to_rows<const SHAPE: usize>(groups: [uint16x8_t; 8]) -> [uint16x8_t; 8] {
    let [a, b, c, d, e, f, g, h] = groups;
    match SHAPE {
        0 => {
            let ([a, b], [c, d]) = (four_by_four(a, b), four_by_four(c, d));
            let ([e, f], [g, h]) = (four_by_four(e, f), four_by_four(g, h));
            [a, b, c, d, e, f, g, h]
        }
        1 => {
            let four = |a: uint16x8_t, b: uint16x8_t, c: uint16x8_t, d: uint16x8_t| {
                let ([low, last_low], [high, last_high]) = (two_by_two(a, b), two_by_two(c, d));
                (four_by_four(low, high), four_by_four(last_low, last_high))
            };
            let (([a, b], [c, d]), ([e, f], [g, h])) = (four(a, b, c, d), four(e, f, g, h));
            [a, b, c, d, e, f, g, h]
        }
        2 => groups,
        _ => {
            // samples 0 and 1, 2 and 3, 4 and 5, 6 and 7 of four groups
            let four = |a: uint16x8_t, b: uint16x8_t, c: uint16x8_t, d: uint16x8_t| {
                let ([low, last_low], [high, last_high]) = (one_by_one(a, b), one_by_one(c, d));
                (two_by_two(low, high), two_by_two(last_low, last_high))
            };
            let (([a, b], [c, d]), ([e, f], [g, h])) = (four(a, b, c, d), four(e, f, g, h));
            let ([a, e], [b, f]) = (four_by_four(a, e), four_by_four(b, f));
            let ([c, g], [d, h]) = (four_by_four(c, g), four_by_four(d, h));
            [a, b, c, d, e, f, g, h]
        }
    }
}
