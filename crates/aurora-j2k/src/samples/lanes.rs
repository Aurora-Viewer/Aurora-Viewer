//! Four samples in a number of 64 bits, 16 bits each: what the way without special instructions works with. Lane 0 is in the lowest bits.

use super::tables::SHAPES;

/// A one in each byte, and in each lane.
pub const ONES: u64 = 0x0101_0101_0101_0101;
pub const EACH: u64 = 0x0001_0001_0001_0001;

/// The highest bit of each byte.
pub const HIGHEST: u64 = ONES << 7;

/// The numbers of a tile: its 8 rows, or its 8 groups of some shape, the first four numbers of each, then the others.
pub type Tile = [[u64; 2]; 8];

/// The ones of 4 bits.
pub const COUNTS: [u8; 16] = [0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4];

/// 1 in each lane that is not zero, where none has more than 15 bits, or is more than 2^15.
#[inline(always)]
pub fn filled(lanes: u64) -> u64 {
    lanes.wrapping_add(0x7FFF * EACH) >> 15 & EACH
}

/// The sum of the lanes, which fits in one.
#[inline(always)]
pub fn sum(lanes: u64) -> u32 {
    (lanes.wrapping_mul(EACH) >> 48) as u32
}

/// Lanes of one bit, `first` and `second`, to 8 bits side by side: those of `first` in the lowest ones.
#[inline(always)]
pub fn side_by_side(first: u64, second: u64) -> usize {
    // (each bit goes to its place once, and no two of the others meet: nothing is carried)
    const TO_PLACE: u64 = 1 << 48 | 1 << 33 | 1 << 18 | 1 << 3;
    ((first | second << 4).wrapping_mul(TO_PLACE) >> 48) as usize % 256
}

/// Masks for fields of so many bits: one in each lane, two in each half of 32 bits, four in the low half.
struct Fields {
    one: u64,
    two: u64,
    four: u64,
}

/// For fields of 0 to 8 bits. (16 of them: a number below 16 needs no check.)
static FIELDS: [Fields; 16] = {
    let mut fields = [const { Fields { one: 0, two: 0, four: 0 } }; 16];
    let mut bits = 0;
    while bits <= 8 {
        fields[bits].one = ((1 << bits) - 1) * EACH;
        fields[bits].two = ((1 << (2 * bits)) - 1) * (1 << 32 | 1);
        fields[bits].four = (1 << (4 * bits)) - 1;
        bits += 1;
    }
    fields
};

/// Four fields of `bits` bits, 8 at most, side by side from bit 0 on, to the four lanes. What is above them does not count.
#[inline(always)]
pub fn apart(fields: u64, bits: usize) -> u64 {
    let masks = &FIELDS[bits % 16];
    let two = fields & masks.four;
    let two = (two | two << (32 - 2 * bits as u32 % 32)) & masks.two;
    (two | two << (16 - bits as u32 % 16)) & masks.one
}

/// The other way: the lowest `bits` bits of each lane, side by side.
#[inline(always)]
pub fn together(lanes: u64, bits: usize) -> u64 {
    let masks = &FIELDS[bits % 16];
    let one = lanes & masks.one;
    let two = (one | one >> (16 - bits as u32 % 16)) & masks.two;
    (two | two >> (32 - 2 * bits as u32 % 32)) & masks.four
}

const LOW_HALF: u64 = 0xFFFF_FFFF;
const EVEN: u64 = 0xFFFF * (1 << 32 | 1);

/// Lanes 0 and 1 of both, then lanes 2 and 3 of both.
#[inline(always)]
fn halves(first: u64, second: u64) -> [u64; 2] {
    [first & LOW_HALF | second << 32, first >> 32 | second & !LOW_HALF]
}

/// The even lanes of both, then the odd ones: `second` in the odd places.
#[inline(always)]
fn pairs(first: u64, second: u64) -> [u64; 2] {
    [first & EVEN | (second & EVEN) << 16, first >> 16 & EVEN | second & !EVEN]
}

/// The columns of four rows of four: columns 0 to 3.
#[inline(always)]
fn turned([a, b, c, d]: [u64; 4]) -> [u64; 4] {
    let ([a, b], [c, d]) = (pairs(a, b), pairs(c, d));
    let ([first, third], [second, last]) = (halves(a, c), halves(b, d));
    [first, second, third, last]
}

/// The groups of a shape, from the rows: `tables::PLACE`.
#[inline(always)]
pub fn to_groups(rows: &Tile, shape: usize) -> Tile {
    const { assert!(SHAPES == 4) }
    let mut groups = *rows;
    match shape {
        0 => in_pairs(&mut groups),
        1 => {
            for (four, half) in [(0, 0), (0, 1), (4, 0), (4, 1)] {
                let [a, b, c, d] = std::array::from_fn(|row| rows[four + row][half]);
                let ([first, second], [third, last]) = (halves(a, b), halves(c, d));
                groups[four + 2 * half] = [first, third];
                groups[four + 2 * half + 1] = [second, last];
            }
        }
        2 => {}
        _ => {
            for (half, part) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let columns = turned(ROWS[part].map(|row| rows[row][half]));
                for (column, numbers) in columns.into_iter().enumerate() {
                    groups[4 * half + column][part] = numbers;
                }
            }
        }
    }
    groups
}

/// The other way.
#[inline(always)]
pub fn to_rows(groups: &Tile, shape: usize) -> Tile {
    let mut rows = *groups;
    match shape {
        0 => in_pairs(&mut rows),
        1 => {
            for (four, half) in [(0, 0), (0, 1), (4, 0), (4, 1)] {
                let ([first, third], [second, last]) = (groups[four + 2 * half], groups[four + 2 * half + 1]);
                let ([a, b], [c, d]) = (halves(first, second), halves(third, last));
                for (row, numbers) in [a, b, c, d].into_iter().enumerate() {
                    rows[four + row][half] = numbers;
                }
            }
        }
        2 => {}
        _ => {
            for (half, part) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let numbers = turned(std::array::from_fn(|column| groups[4 * half + column][part]));
                for (row, numbers) in ROWS[part].into_iter().zip(numbers) {
                    rows[row][half] = numbers;
                }
            }
        }
    }
    rows
}

/// The rows of the first four numbers of a column, and of the others.
const ROWS: [[usize; 4]; 2] = [[0, 4, 1, 5], [2, 6, 3, 7]];

/// The halves of two rows, for the groups of 4 x 2, or back.
#[inline(always)]
fn in_pairs(rows: &mut Tile) {
    for pair in [0, 2, 4, 6] {
        let ([a, b], [c, d]) = (rows[pair], rows[pair + 1]);
        (rows[pair], rows[pair + 1]) = ([a, c], [b, d]);
    }
}
