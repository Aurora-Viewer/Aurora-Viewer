//! Reading without any special instruction, four samples at a time in a number of 64 bits: for the processors that have no other way here.

use super::super::lanes::{self, COUNTS, EACH, HIGHEST, ONES, apart, filled, side_by_side, sum};
use super::super::layout::{Layout, Members, row_mut, rows_mut, start_of};
use super::super::tables::{LONGEST, SHAPES, USUAL};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use super::{Heads, PAST, Room};
use crate::block::Cell;

/// The samples of the block in the room, whose start says `layout`. None: a width or a number is too large, or the block does not end where
/// it should.
pub fn read(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    match layout.form {
        HALF_BITS => read_form::<HALF_BITS>(layout, room, cell),
        FIRST_PASS => read_form::<FIRST_PASS>(layout, room, cell),
        _ => read_form::<AS_IS>(layout, room, cell),
    }
}

/// What the head of a tile says of its 8 groups, a byte for each.
struct Tile {
    widths: u64,
    /// 1: its top plane is a usual one, and not with the group.
    usual: u64,
    /// Which one, for each of those, 4 bits after the other.
    planes: u64,
}

/// For each set of 4: as many bits as it has ones, each in the byte of its one.
static TO_BYTES: [[u32; 16]; 16] = {
    let mut table = [[0; 16]; 16];
    let mut i = 0;
    while i < 256 {
        let (mut k, mut bits) = (0, i % 16);
        while k < 4 {
            if (i / 16) >> k & 1 == 1 {
                table[i / 16][i % 16] |= (bits as u32 & 1) << (8 * k);
                bits >>= 1;
            }
            k += 1;
        }
        i += 1;
    }
    table
};

/// The same in lanes, all ones for a one.
static TO_LANES: [[u64; 16]; 16] = {
    let mut table = [[0; 16]; 16];
    let mut i = 0;
    while i < 1024 {
        let (set, k) = (i / 64, i % 4);
        let bits = i / 4 % 16;
        table[set][bits] |= ((TO_BYTES[set][bits] >> (8 * k) & 1) as u64 * 0xFFFF) << (16 * k);
        i += 1;
    }
    table
};

/// The usual top planes, a lane for each sample.
static TOPS: [[[u64; 2]; 16]; SHAPES] = {
    let mut tops = [[[0; 2]; 16]; SHAPES];
    let mut i = 0;
    while i < SHAPES * 16 * 8 {
        let (shape, plane, k) = (i / 128, i / 8 % 16, i % 8);
        tops[shape][plane][k / 4] |= (USUAL[shape][plane] as u64 >> k & 1) << (16 * (k % 4));
        i += 1;
    }
    tops
};

/// 8 fields of so many bits, 0 to 7, to the 8 bytes: the masks of the three steps, and of the fields together.
static SPANS: [[u64; 4]; 8] = {
    let mut spans = [[0; 4]; 8];
    let mut bits = 0;
    while bits < 8 {
        spans[bits] = [
            (1 << (8 * bits)) - 1,
            ((1 << (4 * bits)) - 1) * (1 << 32 | 1),
            ((1 << (2 * bits)) - 1) * EACH,
            ((1 << bits) - 1) * ONES,
        ];
        bits += 1;
    }
    spans
};

impl Heads<'_> {
    /// The next tile.
    #[inline(always)]
    fn next_plain(&mut self) -> Tile {
        let (next, span) = self.code();
        let ([all, four, two, one], bits) = (SPANS[span], span as u32 % 8);
        let less = next & all;
        let less = (less | less << (32 - 4 * bits)) & four;
        let less = (less | less << (16 - 2 * bits)) & two;
        let less = (less | less << (8 - bits)) & one;
        // (a group less wide than nothing is more than 200 wide here, the lowest one of them at least, and that is refused in the end)
        let widths = ((self.row >> LONGEST) as u64 * ONES).wrapping_sub(less);
        let filled = widths.wrapping_add(0x7F * ONES) >> 7 & ONES;
        // how many there are up to each group; and the set of them, in 8 bits
        let ranks = filled.wrapping_mul(ONES);
        let set = (filled.wrapping_mul(0x0102_0408_1020_4080) >> 56) as usize;
        // the 57 bits before `down`: 1 for each group whose top plane is a usual one, and below, which one
        let next = self.room.bits(self.down.wrapping_sub(57));
        let after = 57 - (ranks >> 56) as u32;
        let flags = next >> after;
        let (first, second) = (flags as usize % 16, (flags >> (ranks >> 24 & 7)) as usize % 16);
        let usual = u64::from(TO_BYTES[set % 16][first]) | u64::from(TO_BYTES[set / 16][second]) << 32;
        let after = after - 4 * (usual.wrapping_mul(ONES) >> 56) as u32;
        self.down = self.down.wrapping_sub(57 - after as usize);
        Tile {
            widths,
            usual,
            planes: next >> after,
        }
    }
}

/// Where the reader is in a block.
struct Spot<'r> {
    heads: Heads<'r>,
    /// The next byte of the groups; the bit after the next signs.
    group: usize,
    sign: usize,
    /// Bit 7 of a byte: there was a tile with more than 8 bits of a number in a group, or with a group that is too wide.
    large: u64,
    too_wide: u64,
    /// Bit 15 of a lane: there was a number that is too large.
    too_large: u64,
}

#[inline(always)]
fn read_form<const FORM: u8>(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    let mut starts = [0u16; TILES];
    for (start, tile) in starts.iter_mut().zip(Members(layout.map)) {
        *start = start_of(tile) as u16;
    }
    let mut spot = Spot {
        heads: Heads::new(layout, room),
        group: layout.groups,
        sign: 8 * layout.end,
        large: 0,
        too_wide: 0,
        too_large: 0,
    };
    read_shape::<FORM, 0>(&mut spot, layout, room, cell, &starts)?;
    read_shape::<FORM, 1>(&mut spot, layout, room, cell, &starts)?;
    read_shape::<FORM, 2>(&mut spot, layout, room, cell, &starts)?;
    read_shape::<FORM, 3>(&mut spot, layout, room, cell, &starts)?;
    let fits = spot.too_wide & HIGHEST == 0 && spot.too_large & EACH << 15 == 0;
    let (up, down) = (spot.heads.up, spot.heads.down);
    (fits && up <= down && down - up < 8 && spot.group == spot.sign / 8).then_some(())
}

/// The numbers of the groups of a tile, which start at `groups`. `LARGE`: a group may have more than 8 bits of each.
#[inline(always)]
fn numbers<const SHAPE: usize, const LARGE: bool>(groups: &[u8; PAST], tile: &Tile, mut kept: u64, mut starts: u64) -> lanes::Tile {
    let eight = |at: usize| u64::from_le_bytes(*groups[at..].first_chunk().expect("a start is below 256"));
    let (mut usual, mut planes) = (tile.usual, tile.planes);
    let mut numbers = [[0; 2]; 8];
    for numbers in &mut numbers {
        let (bits, start) = (kept as usize % 16, starts as usize % 256);
        let [first, second] = TOPS[SHAPE][planes as usize % 16];
        // (nothing for a group that has its top plane with it)
        let is_usual = 0_u64.wrapping_sub(usual % 2);
        planes >>= 4 * (usual % 2);
        let (first, second) = ((first & is_usual) << bits, (second & is_usual) << bits);
        let low = if LARGE { bits.min(8) } else { bits };
        let bytes = eight(start);
        *numbers = [first | apart(bytes, low), second | apart(bytes >> (4 * low), low)];
        if LARGE {
            let over = bits - low;
            let bytes = eight(start + low);
            numbers[0] |= apart(bytes, over) << 8;
            numbers[1] |= apart(bytes >> (4 * over), over) << 8;
        }
        (kept, starts, usual) = (kept >> 8, starts >> 8, usual >> 8);
    }
    numbers
}

/// The tiles of one shape. None: the groups run into the signs.
#[inline(always)]
fn read_shape<const FORM: u8, const SHAPE: usize>(
    spot: &mut Spot,
    layout: &Layout,
    room: &Room,
    cell: &mut Cell,
    starts: &[u16; TILES],
) -> Option<()> {
    for i in Members(layout.lists[SHAPE]) {
        let tile = spot.heads.next_plain();
        spot.too_wide |= tile.widths | tile.widths.wrapping_add((0x7F - u64::from(layout.widest)) * ONES);
        let kept = tile.widths.wrapping_sub(tile.usual);
        let ends = kept.wrapping_mul(ONES);
        spot.large |= kept.wrapping_add(0x77 * ONES) & HIGHEST;
        let groups = room.bytes(spot.group);
        let numbers = if spot.large == 0 {
            numbers::<SHAPE, false>(groups, &tile, kept, ends << 8)
        } else {
            numbers::<SHAPE, true>(groups, &tile, kept, ends << 8)
        };
        spot.group += (ends >> 56) as usize;
        let numbers = lanes::to_rows(&numbers, SHAPE);
        let samples = rows_mut(cell, starts[i % TILES].into());
        for half in [[0, 1, 4, 5], [2, 3, 6, 7]] {
            let flags = half.map(|row: usize| numbers[row].map(filled));
            let count = flags.iter().flatten().sum::<u64>();
            spot.sign -= sum(count) as usize;
            // the signs of these rows, each for a sample that is not zero
            let mut signs = room.bits(spot.sign);
            for (row, flags) in half.into_iter().zip(flags) {
                let set = side_by_side(flags[0], flags[1]);
                let sets = [set % 16, set / 16];
                let lanes: [u64; 2] = std::array::from_fn(|part| {
                    let (number, flags) = (numbers[row][part], flags[part]);
                    let minus = TO_LANES[sets[part]][signs as usize % 16];
                    signs >>= COUNTS[sets[part]];
                    let magnitude = match FORM {
                        HALF_BITS => number << 1 | flags,
                        FIRST_PASS => {
                            spot.too_large |= number.wrapping_add((0x7FFF - u64::from(layout.largest)) * EACH);
                            // (where n is 1, 2 is not enough)
                            let is_one = flags ^ filled(number & !EACH);
                            (number << 2 | is_one).wrapping_sub(2 * flags)
                        }
                        _ => number,
                    };
                    // (a magnitude that is not zero, less than nothing: no lane has anything for the next one)
                    (magnitude << layout.low ^ minus).wrapping_add(minus & EACH)
                });
                *row_mut(samples, row) = std::array::from_fn(|x| (lanes[x / 4] >> (16 * (x % 4))) as i16);
            }
        }
        if spot.group > spot.sign / 8 {
            return None;
        }
    }
    Some(())
}
