//! Writing without any special instruction, four samples at a time in a number of 64 bits: for the processors that have no other way here,
//! and for the blocks that the others do not hold.

use super::super::lanes::{self, COUNTS, EACH, HIGHEST, ONES, filled, side_by_side, together};
use super::super::layout::{Members, Rows, first_bytes, row, rows, start_of};
use super::super::tables::{SHAPES, USUAL};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use super::{DownRoom, Groups, Head, Heads, Tile, start_block};
use crate::block::Cell;

/// What is known of the tiles of a block, and for each shape those that it suits.
type Tiles = [Tile<lanes::Tile>; TILES];
type Lists = [u64; SHAPES];

/// See [`super::super::write()`].
pub fn write(cell: &Cell, map: u64, out: &mut Vec<u8>) -> bool {
    // the lowest bit of all samples is that of their magnitudes
    let any = Members(map).fold(0, |any, tile| {
        let rows = rows(cell, start_of(tile));
        (0..8)
            .map(|number| in_lanes(row(rows, number)))
            .fold(any, |any, [first, second]| any | first | second)
    });
    let any = any | any >> 32;
    // (0 for a block of zeros)
    let low = ((any | any >> 16) as u16).trailing_zeros() % 16;
    let mut tiles: Tiles = std::array::from_fn(|_| Tile::default());
    // the first form that gives every sample back
    let (form, lists) = if let Some(lists) = look::<HALF_BITS>(cell, map, low, &mut tiles) {
        (HALF_BITS, lists)
    } else if let Some(lists) = look::<FIRST_PASS>(cell, map, low, &mut tiles) {
        (FIRST_PASS, lists)
    } else if let Some(lists) = look::<AS_IS>(cell, map, low, &mut tiles) {
        (AS_IS, lists)
    } else {
        return false;
    };
    let start = out.len();
    let at_heads = start_block(map, &lists, out);
    let mut room = [0; size_of::<DownRoom>()];
    let mut heads = Heads::new(&mut out[at_heads..], &mut room);
    let mut large = 0;
    for list in lists {
        for i in Members(list) {
            let head = head(&tiles[i]);
            heads.put(&mut tiles[i], head);
            large |= u64::from_le_bytes(tiles[i].kept) + 0x77 * ONES;
        }
    }
    let ended = heads.end();
    out[start..start + 2].copy_from_slice(&first_bytes(form, low, ended.0));
    let groups = Groups::new(at_heads, ended, out, &mut room);
    let Groups { at, signs, .. } = if large & HIGHEST == 0 {
        write_groups::<false>(&tiles, &lists, groups)
    } else {
        write_groups::<true>(&tiles, &lists, groups)
    };
    out.truncate(at_heads + ended.0 + at);
    out.extend_from_slice(signs.bytes());
    true
}

/// A row, the first sample in the lowest bits.
#[inline(always)]
fn in_lanes(row: &[i16; 8]) -> [u64; 2] {
    let of = |x: usize| {
        u64::from(row[x] as u16)
            | u64::from(row[x + 1] as u16) << 16
            | u64::from(row[x + 2] as u16) << 32
            | u64::from(row[x + 3] as u16) << 48
    };
    [of(0), of(4)]
}

/// Looks at every tile. None: a sample is not what this form gives, or it is -32768.
#[inline(always)]
fn look<const FORM: u8>(cell: &Cell, map: u64, low: u32, tiles: &mut Tiles) -> Option<Lists> {
    let mut lists = [0; SHAPES];
    for (i, (tile, known)) in Members(map).zip(tiles).enumerate() {
        let (tile, shape) = look_at::<FORM>(rows(cell, start_of(tile)), low)?;
        *known = tile;
        lists[shape] |= 1 << i;
    }
    Some(lists)
}

/// For each set of 4, the bits of its ones, together.
static OF_ONES: [[u8; 16]; 16] = {
    let mut table = [[0; 16]; 16];
    let mut i = 0;
    while i < 256 {
        let (mut k, mut count) = (0, 0);
        while k < 4 {
            if (i / 16) >> k & 1 == 1 {
                table[i / 16][i % 16] |= ((i >> k & 1) as u8) << count;
                count += 1;
            }
            k += 1;
        }
        i += 1;
    }
    table
};

/// What a tile is in the shape that is the shortest one for it, and this shape.
#[inline(always)]
fn look_at<const FORM: u8>(samples: &Rows, low: u32) -> Option<(Tile<lanes::Tile>, usize)> {
    let mut wrong = 0;
    let (mut signs, mut signed) = (0, 0);
    let mut numbers = [[0; 2]; 8];
    // (in the order of the signs, from the lowest bit up)
    for number in [2, 3, 6, 7, 0, 1, 4, 5] {
        let samples = in_lanes(row(samples, number));
        let below_zero = samples.map(|samples| samples >> 15 & EACH);
        let mut flags = [0; 2];
        for part in 0..2 {
            let minus = below_zero[part];
            let magnitudes = ((samples[part] ^ (minus << 16).wrapping_sub(minus)).wrapping_add(minus)) >> low;
            let lowest = magnitudes & EACH;
            (numbers[number][part], flags[part]) = match FORM {
                HALF_BITS => {
                    let numbers = (magnitudes ^ lowest) >> 1;
                    // (one that is zero has no half bit, any other has one)
                    wrong |= filled(numbers) ^ lowest;
                    (numbers, lowest)
                }
                FIRST_PASS => {
                    let second = magnitudes >> 1 & EACH;
                    let above = (magnitudes & !(3 * EACH)) >> 2;
                    // 0, 3, or an odd number of halves above 2
                    let is_above = filled(above);
                    wrong |= (is_above ^ lowest ^ second) | (is_above & lowest);
                    (above + second, second)
                }
                _ => {
                    wrong |= magnitudes >> (15 - low) & EACH;
                    (magnitudes, filled(magnitudes))
                }
            };
        }
        let set = side_by_side(flags[0], flags[1]);
        let minus = side_by_side(below_zero[0], below_zero[1]);
        let (first, second) = (OF_ONES[set % 16][minus % 16], OF_ONES[set / 16][minus / 16]);
        let count = u32::from(COUNTS[set % 16]);
        signs |= (u64::from(first) | u64::from(second) << count) << signed;
        signed += count + u32::from(COUNTS[set / 16]);
    }
    if wrong != 0 {
        return None;
    }
    let cuts = [cut::<0>(&numbers), cut::<1>(&numbers), cut::<2>(&numbers), cut::<3>(&numbers)];
    // (the first one of the shortest ones)
    let mut shape = 0;
    for other in 1..SHAPES {
        if cuts[other].cost < cuts[shape].cost {
            shape = other;
        }
    }
    let Cut {
        widest,
        span,
        widths,
        planes,
        ..
    } = cuts[shape];
    let tile = Tile {
        numbers,
        signs,
        signed,
        widest: widest as u8,
        span: span as u8,
        widths,
        planes,
        kept: [0; 8],
        ends: [0; 8],
    };
    Some((tile, shape))
}

/// A tile in one shape.
#[derive(Clone, Copy)]
struct Cut {
    /// Its bits, but for the code.
    cost: u32,
    widest: u32,
    span: u32,
    /// See [`Tile`].
    widths: u64,
    planes: u64,
}

/// Which one of the usual ones of its shape a top plane is, or bit 7.
static WHICH: [[u8; 256]; SHAPES] = {
    let mut which = [[0x80; 256]; SHAPES];
    let mut i = 0;
    while i < 16 * SHAPES {
        which[i / 16][USUAL[i / 16][i % 16] as usize] = (i % 16) as u8;
        i += 1;
    }
    which
};

#[inline(always)]
fn cut<const SHAPE: usize>(numbers: &lanes::Tile) -> Cut {
    let (mut widths, mut planes, mut widest) = (0, 0, 0);
    for [first, second] in lanes::to_groups(numbers, SHAPE).into_iter().rev() {
        let any = first | second;
        let any = any | any >> 32;
        let any = (any | any >> 16) as u16;
        let width = (2 * u32::from(any) + 1).ilog2();
        // (a group of zeros has none whatever the bit)
        let top = width.wrapping_sub(1) % 64;
        let plane = side_by_side(first >> top & EACH, second >> top & EACH);
        widths = widths << 8 | u64::from(width);
        planes = planes << 8 | u64::from(WHICH[SHAPE][plane]);
        widest = width.max(widest);
    }
    // the bits of the largest difference are those of all of them together
    let less = u64::from(widest) * ONES - widths;
    let less = less | less >> 32;
    let less = less | less >> 16;
    let span = (2 * ((less | less >> 8) as u32 % 256) + 1).ilog2().max(1);
    let sum = |bytes: u64| (bytes.wrapping_mul(ONES) >> 56) as u32;
    let groups = sum((widths + 0x7F * ONES) >> 7 & ONES);
    let usual = !planes >> 7 & ONES;
    Cut {
        cost: 8 * span + groups + 4 * sum(2 * widths - usual),
        widest,
        span,
        widths,
        planes,
    }
}

/// What the head of a tile says.
#[inline(always)]
fn head(tile: &Tile<lanes::Tile>) -> Head {
    let is_usual = !tile.planes >> 7 & ONES;
    let (less, filled) = (tile.less(), (tile.widths + 0x7F * ONES) >> 7 & ONES);
    let mut head = Head {
        less: 0,
        flags: 0,
        flagged: 0,
        planes: 0,
        usual: 0,
        is_usual,
    };
    for group in 0..8 {
        let byte = |bytes: u64| bytes >> (8 * group) & 255;
        head.less |= byte(less) << (group * u32::from(tile.span));
        head.flags |= byte(is_usual) << head.flagged;
        head.flagged += byte(filled) as u32;
        head.planes |= ((byte(tile.planes) & 15) * byte(is_usual)) << (4 * head.usual);
        head.usual += byte(is_usual) as u32;
    }
    head
}

/// The numbers of all tiles, and their signs.
fn write_groups<'o, 'r, const LARGE: bool>(tiles: &Tiles, lists: &Lists, mut groups: Groups<'o, 'r>) -> Groups<'o, 'r> {
    write_shape::<0, LARGE>(tiles, lists[0], &mut groups);
    write_shape::<1, LARGE>(tiles, lists[1], &mut groups);
    write_shape::<2, LARGE>(tiles, lists[2], &mut groups);
    write_shape::<3, LARGE>(tiles, lists[3], &mut groups);
    groups
}

/// Those of the tiles of one shape. `LARGE`: a group may have more than 8 bits of each number.
#[inline(always)]
fn write_shape<const SHAPE: usize, const LARGE: bool>(tiles: &Tiles, list: u64, groups: &mut Groups) {
    for i in Members(list) {
        let tile = &tiles[i];
        let numbers = lanes::to_groups(&tile.numbers, SHAPE);
        let to = groups.next(tile);
        for (group, [first, second]) in numbers.into_iter().enumerate() {
            let (kept, start) = tile.group(group);
            let kept = usize::from(kept);
            let low = if LARGE { kept.min(8) } else { kept };
            let bytes = together(first, low) | together(second, low) << (4 * low % 64);
            to[start..start + 8].copy_from_slice(&bytes.to_le_bytes());
            if LARGE {
                let (start, over) = (start + low, kept - low);
                let bytes = together(first >> 8, over) | together(second >> 8, over) << (4 * over);
                to[start..start + 8].copy_from_slice(&bytes.to_le_bytes());
            }
        }
    }
}
