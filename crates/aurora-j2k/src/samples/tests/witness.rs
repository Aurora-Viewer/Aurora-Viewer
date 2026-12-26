//! The format as it is described, one sample and one bit at a time: what every way must give.

use super::super::layout::{Layout, Members, first_bytes, row, row_mut, rows, rows_mut, start_of};
use super::super::tables::{CODES, ESCAPE, FIRST_FOLLOWS, LONGEST, PLACE, SHAPES, SYMBOLS, USUAL, meaning};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use crate::block::{Cell, SIDE};

/// The number of a magnitude, of which the zeros at its end are gone.
fn number(form: u8, magnitude: u16) -> u16 {
    match form {
        HALF_BITS => magnitude >> 1,
        FIRST_PASS => ((magnitude >> 1) + 1) >> 1,
        _ => magnitude,
    }
}

/// The other way.
pub fn magnitude(form: u8, number: u16) -> u16 {
    match (form, number) {
        (_, 0) => 0,
        (HALF_BITS, _) => 2 * number + 1,
        (FIRST_PASS, 1) => 3,
        (FIRST_PASS, _) => 4 * number - 2,
        _ => number,
    }
}

/// The samples of a tile, row after row.
fn samples(cell: &Cell, tile: usize) -> [i16; 64] {
    let rows = rows(cell, start_of(tile));
    std::array::from_fn(|i| row(rows, i / 8)[i % 8])
}

/// The samples of a half of a tile, in the order of their signs.
fn half(half: usize) -> impl Iterator<Item = usize> {
    [0, 1, 4, 5]
        .into_iter()
        .flat_map(move |row| (0..8).map(move |x| (half * 2 + row) * 8 + x))
}

/// Of the bits of a number that are with its group: those in its low byte, which are first, and those over it. Up to 8 bits they are all
/// together.
fn parts(kept: u32) -> (u32, u32) {
    if kept > 8 { (8, kept - 8) } else { (0, kept) }
}

/// A tile cut into groups of one shape.
#[derive(Clone, Copy, Default)]
struct Groups {
    widest: u32,
    span: u32,
    widths: [u32; 8],
    /// The highest bit of each number of the group.
    top_planes: [u8; 8],
}

impl Groups {
    fn of(numbers: &[u16; 64], shape: usize) -> Groups {
        let mut groups = Groups::default();
        for (g, places) in PLACE[shape].as_chunks::<8>().0.iter().enumerate() {
            let own = places.map(|place| numbers[usize::from(place)]);
            let width = 16 - own.iter().fold(0, |all, number| all | number).leading_zeros();
            groups.widths[g] = width;
            if width > 0 {
                let top = |(k, number): (usize, &u16)| ((number >> (width - 1) & 1) as u8) << k;
                groups.top_planes[g] = own.iter().enumerate().map(top).sum();
            }
        }
        let (mut narrowest, mut widest) = (16, 0);
        for width in groups.widths {
            (narrowest, widest) = (width.min(narrowest), width.max(widest));
        }
        groups.widest = widest;
        groups.span = (32 - (widest - narrowest).leading_zeros()).max(1);
        groups
    }

    /// Which one of the usual top planes a group has. (None of them is 0, that of a group of zeros.)
    fn usual(&self, shape: usize, g: usize) -> Option<usize> {
        USUAL[shape].iter().position(|plane| *plane == self.top_planes[g])
    }

    /// The bits of the tile, without those of the code of its largest width: they are not worth a look.
    fn cost(&self, shape: usize) -> u32 {
        let group = |g: usize| match self.widths[g] {
            0 => 0,
            width => 1 + 8 * width - 4 * u32::from(self.usual(shape, g).is_some()),
        };
        8 * self.span + (0..8).map(group).sum::<u32>()
    }
}

/// `count` bits of `bytes` from bit `from` on, 32 at most. Zeros after the end.
fn get(bytes: &[u8], from: usize, count: u32) -> u32 {
    let byte = |i: usize| u64::from(bytes.get(from / 8 + i).copied().unwrap_or(0));
    let five = (0..5).fold(0, |bits, i| bits | byte(i) << (8 * i));
    (five >> (from % 8) & ((1 << count) - 1)) as u32
}

/// The other way, where there are zeros.
fn put(bytes: &mut [u8], from: usize, count: u32, bits: u32) {
    for i in 0..count as usize {
        bytes[(from + i) / 8] |= ((bits >> i & 1) as u8) << ((from + i) % 8);
    }
}

/// See [`super::super::write()`].
pub fn write(cell: &Cell, map: u64, out: &mut Vec<u8>) -> bool {
    let magnitudes = |tile: usize| samples(cell, tile).map(i16::unsigned_abs);
    let all = || Members(map).flat_map(magnitudes);
    let any = all().fold(0, |any, magnitude| any | magnitude);
    if any >> 15 != 0 {
        return false;
    }
    // (0 for a block of zeros)
    let low = any.trailing_zeros() % 16;
    let is_right = |form: u8| all().all(|exact| magnitude(form, number(form, exact >> low)) == exact >> low);
    let form = [HALF_BITS, FIRST_PASS].into_iter().find(|form| is_right(*form)).unwrap_or(AS_IS);
    let numbers = |tile: usize| magnitudes(tile).map(|magnitude| number(form, magnitude >> low));

    let mut tiles = [(0, Groups::default()); TILES];
    let mut lists = [0u64; SHAPES];
    for (i, tile) in Members(map).enumerate() {
        let numbers = numbers(tile);
        let shapes: [Groups; SHAPES] = std::array::from_fn(|shape| Groups::of(&numbers, shape));
        // (the first one of the shortest ones)
        let shape = (0..SHAPES).min_by_key(|shape| shapes[*shape].cost(*shape)).unwrap_or(0);
        tiles[i] = (tile, shapes[shape]);
        lists[shape] |= 1 << i;
    }
    let count = map.count_ones();
    let start = out.len();
    out.extend([0; 2]);
    out.extend(map.to_le_bytes());
    out.extend(&Layout::shapes(&lists, count)[..count.div_ceil(4) as usize]);

    // The tiles of a shape after those of the one before. Up: the codes and the differences. Down from the end: the top planes. Each with
    // its bits, 32 at most.
    let by_shape = || (0..SHAPES).flat_map(|shape| Members(lists[shape]).map(move |i| (shape, i)));
    let side_by_side =
        |bits: u32, fields: &mut dyn Iterator<Item = u32>| fields.fold((0, 0), |(count, all), field| (count + bits, all | field << count));
    let (mut up, mut down) = (vec![], vec![]);
    let mut before = FIRST_FOLLOWS;
    for (shape, i) in by_shape() {
        let groups = &tiles[i].1;
        let code = u32::from(CODES[before][(4 * groups.widest + groups.span - 1) as usize]);
        up.push((code >> 12, code & 0xFFF));
        up.extend(groups.widths.map(|width| (groups.span, groups.widest - width)));
        let filled = || (0..8).filter(|g| groups.widths[*g] > 0);
        let usual = |g: usize| groups.usual(shape, g);
        down.push(side_by_side(1, &mut filled().map(|g| usual(g).is_some().into())));
        down.push(side_by_side(4, &mut filled().filter_map(usual).map(|plane| plane as u32)));
        before = groups.widest as usize;
    }
    let heads = out.len();
    let bits = up.iter().chain(&down).map(|(count, _)| count).sum::<u32>();
    out.resize(heads + bits.div_ceil(8) as usize, 0);
    let mut from = 8 * heads;
    for (count, bits) in up {
        put(out, from, count, bits);
        from += count as usize;
    }
    let mut to = 8 * out.len();
    for (count, bits) in down {
        to -= count as usize;
        put(out, to, count, bits);
    }
    let first = first_bytes(form, low, out.len() - heads);
    out[start..start + 2].copy_from_slice(&first);

    // The numbers, and the signs by halves of tiles: they are for the end, the first half last.
    let mut signs = Vec::with_capacity(SIDE * SIDE);
    let mut halves = vec![];
    for (shape, i) in by_shape() {
        let (tile, groups) = &tiles[i];
        let (numbers, samples) = (numbers(*tile), samples(cell, *tile));
        for (g, places) in PLACE[shape].as_chunks::<8>().0.iter().enumerate() {
            let kept = groups.widths[g] - u32::from(groups.usual(shape, g).is_some());
            let (low, over) = parts(kept);
            let group = places.iter().enumerate().fold(0u128, |group, (k, place)| {
                let (number, k) = (u128::from(numbers[usize::from(*place)]), k as u32);
                group | (number & ((1 << low) - 1)) << (8 * k) | (number >> low & ((1 << over) - 1)) << (8 * low + k * over)
            });
            out.extend(&group.to_le_bytes()[..kept as usize]);
        }
        for h in 0..2 {
            let from = signs.len();
            let filled = half(h).filter(|i| numbers[*i] != 0);
            signs.extend(filled.map(|i| samples[i] < 0));
            halves.push(from..signs.len());
        }
    }
    let end = out.len() + signs.len().div_ceil(8);
    out.resize(end, 0);
    let mut to = 8 * end;
    for half in halves {
        to -= half.len();
        for (i, minus) in signs[half].iter().enumerate() {
            put(out, to + i, 1, u32::from(*minus));
        }
    }
    true
}

/// See [`super::super::Reader::read`]. None: a width or a number is too large, or the block does not end where it should.
pub fn read(layout: &Layout, bytes: &[u8], cell: &mut Cell) -> Option<()> {
    let mut starts = [0; TILES];
    for (i, tile) in Members(layout.map).enumerate() {
        starts[i] = start_of(tile);
    }
    // where the reader is: in the heads, from both ends, in the groups, and in the signs; in bits, but for the groups
    let (mut up, mut down, mut before) = (8 * layout.heads, 8 * layout.groups, FIRST_FOLLOWS);
    let (mut group, mut sign) = (layout.groups, 8 * layout.end);
    for (shape, list) in layout.lists.iter().enumerate() {
        for tile in Members(*list) {
            let mut code = SYMBOLS[before][get(bytes, up, LONGEST as u32) as usize];
            up += usize::from(code % 8);
            if code & ESCAPE != 0 {
                code = meaning(get(bytes, up, 6) as usize);
                up += 6;
            }
            let (widest, span) = (u32::from(code >> LONGEST & 15), u32::from(code >> 3 & 7));
            before = widest as usize;
            let mut widths = [0; 8];
            for width in &mut widths {
                *width = widest.checked_sub(get(bytes, up, span)).filter(|width| *width <= layout.widest)?;
                up += span as usize;
            }
            // so many bits for each group of those that have some
            let mut take = |some: [bool; 8], bits: u32| {
                down = down.checked_sub(some.iter().filter(|some| **some).count() * bits as usize)?;
                let mut at = down;
                Some(some.map(|some| {
                    let taken = if some { get(bytes, at, bits) } else { 0 };
                    at += if some { bits as usize } else { 0 };
                    taken
                }))
            };
            let usual = take(widths.map(|width| width > 0), 1)?.map(|flag| flag == 1);
            let planes = take(usual, 4)?;

            let mut numbers = [0; 64];
            for (g, places) in PLACE[shape].as_chunks::<8>().0.iter().enumerate() {
                let kept = widths[g] - u32::from(usual[g]);
                let own = bytes.get(group..group + kept as usize)?;
                group += own.len();
                let mut bits = [0; 16];
                bits[..own.len()].copy_from_slice(own);
                let bits = u128::from_le_bytes(bits);
                let (low, over) = parts(kept);
                let top_plane = if usual[g] { USUAL[shape][planes[g] as usize] } else { 0 };
                for (k, place) in places.iter().enumerate() {
                    let top = u16::from(top_plane >> k & 1) << (widths[g].max(1) - 1);
                    let low_bits = (bits >> (8 * k)) as u16 & ((1 << low) - 1);
                    let over_bits = (bits >> (8 * low + k as u32 * over)) as u16 & ((1 << over) - 1);
                    numbers[usize::from(*place)] = low_bits | over_bits << low | top;
                }
            }
            if numbers.iter().any(|number| *number > layout.largest) {
                return None;
            }
            let mut samples = numbers.map(|number| (magnitude(layout.form, number) << layout.low) as i16);
            for h in 0..2 {
                let filled = || half(h).filter(|i| numbers[*i] != 0);
                sign = sign.checked_sub(filled().count())?;
                for (nth, i) in filled().enumerate() {
                    if get(bytes, sign + nth, 1) == 1 {
                        samples[i] = -samples[i];
                    }
                }
            }
            let rows = rows_mut(cell, starts[tile]);
            for (number, samples) in samples.as_chunks().0.iter().enumerate() {
                *row_mut(rows, number) = *samples;
            }
        }
    }
    (up <= down && down - up < 8 && group == sign / 8).then_some(())
}
