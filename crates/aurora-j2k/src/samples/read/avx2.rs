//! Reading with AVX2, and with PDEP where it is one instruction. A group is half a register, and a tile four registers: rows `r` and
//! `r + 4` in the halves of each.

use super::super::lanes::ONES;
use super::super::layout::{Layout, Members, row_mut, rows_mut, start_of};
use super::super::lookups::{TAKE, TOPS, Take};
use super::super::tables::{LONGEST, SHAPES};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use super::vectors::Tile;
use super::{Heads, PAST, Room};
use crate::block::Cell;
use std::arch::x86_64::*;
use std::mem::{offset_of, swap};

/// The samples of the block in the room, whose start says `layout`. None: a width or a number is too large, or the block does not end where
/// it should.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
pub fn read(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    match layout.form {
        HALF_BITS => read_form::<HALF_BITS>(layout, room, cell),
        FIRST_PASS => read_form::<FIRST_PASS>(layout, room, cell),
        _ => read_form::<AS_IS>(layout, room, cell),
    }
}

impl Heads<'_> {
    /// The next tile, with PDEP.
    #[inline]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn next_avx2(&mut self) -> Tile {
        const SPANS: [u64; 8] = [0, ONES, 3 * ONES, 7 * ONES, 15 * ONES, 0, 0, 0];
        let (up, down) = (self.up, self.down);
        let (next, span) = self.code();
        // (a group less wide than nothing is more than 200 wide here, the lowest one of them at least, and that is refused in the end)
        let widths = ((self.row >> LONGEST) as u64 * ONES).wrapping_sub(_pdep_u64(next, SPANS[span]));
        let filled = widths.wrapping_add(0x7F * ONES) & (ONES << 7);
        // the 57 bits before `down`: 1 for each group whose top plane is a usual one, and below, which one
        let next = self.room.bits(down.wrapping_sub(57));
        let after = 57 - filled.count_ones();
        let usual = _pdep_u64(next >> after, filled) >> 7;
        let after = after - 4 * usual.count_ones();
        self.down = down.wrapping_sub(57 - after as usize);
        let plane = _pdep_u64(next >> after, (usual << 4).wrapping_sub(usual)) << 3 | ((usual << 7) ^ (ONES << 7));
        let kept = widths.wrapping_sub(usual) & (15 * ONES);
        Tile {
            kept: kept << 4,
            ends: kept.wrapping_mul(ONES),
            plane,
            widths,
            large: (kept + 0x77 * ONES) & (ONES << 7),
            up,
            down,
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
    widest: __m128i,
    largest: __m256i,
}

#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn read_form<const FORM: u8>(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    let mut starts = [0u16; TILES];
    for (start, tile) in starts.iter_mut().zip(Members(layout.map)) {
        *start = start_of(tile) as u16;
    }
    let mut heads = Heads::new(layout, room);
    let (mut tile, mut after) = (heads.next_avx2(), Tile::default());
    let spot = Spot {
        heads,
        tile: &mut tile,
        after: &mut after,
        group: layout.groups,
        sign: 8 * layout.end,
        large: 0,
        widest: _mm_setzero_si128(),
        largest: _mm256_setzero_si256(),
    };
    let spot = read_shape::<FORM, 0>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 1>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 2>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 3>(spot, layout, room, cell, &starts)?;
    // no group wider than the block allows, no number above
    let most = _mm_set1_epi8(layout.widest as i8);
    let mut fits = _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(spot.widest, most), most)) == 0xFFFF;
    if FORM == FIRST_PASS {
        let over = _mm256_cmpgt_epi16(spot.largest, _mm256_set1_epi16(layout.largest as i16));
        fits &= _mm256_testz_si256(over, over) == 1;
    }
    (fits && spot.tile.is_the_end() && spot.group == spot.sign / 8).then_some(())
}

/// The numbers of groups `group` and `group + 4` of a tile, in the halves of a register. `LARGE`: a group may have more than 8 bits of
/// each.
#[inline]
#[target_feature(enable = "avx2")]
fn pair<const SHAPE: usize, const LARGE: bool>(groups: &[u8; PAST], tile: &Tile, group: usize) -> __m256i {
    let bytes = |group: usize| {
        let group: &[u8; 16] = groups[tile.start(group).into()..].first_chunk().expect("a start is below 256");
        // SAFETY: 16 bytes.
        unsafe { _mm_loadu_si128(group.as_ptr().cast()) }
    };
    let both = |first: __m128i, second: __m128i| _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(first), second);
    // (the tables from one address, which leaves registers for the rest)
    let (first, second) = (usize::from(tile.kept(group)), usize::from(tile.kept(group + 4)));
    let take = |table: usize| {
        // SAFETY: a table of `Take` has 16 lines of 16 bytes, aligned to 16, and `kept` is 16 times the number of one.
        let line = |kept: usize| unsafe { _mm_load_si128((&raw const TAKE).cast::<u8>().add(table + kept).cast()) };
        both(line(first), line(second))
    };
    let top = |group: usize| {
        // SAFETY: the table of a shape has 17 lines of 16 bytes, aligned to 16, and `plane` is 8 times the number of one.
        unsafe {
            _mm_load_si128(
                (&raw const TOPS.0[SHAPE])
                    .cast::<u8>()
                    .add(2 * usize::from(tile.plane(group)))
                    .cast(),
            )
        }
    };
    let bytes = both(bytes(group), bytes(group + 4));
    let numbers = _mm256_mullo_epi16(
        _mm256_shuffle_epi8(bytes, take(offset_of!(Take, bytes))),
        take(offset_of!(Take, up)),
    );
    let numbers = _mm256_avg_epu16(numbers, both(top(group), top(group + 4)));
    let numbers = _mm256_mulhi_epu16(numbers, take(offset_of!(Take, down)));
    if LARGE {
        let over = _mm256_mullo_epi16(numbers, take(offset_of!(Take, over)));
        _mm256_or_si256(over, _mm256_shuffle_epi8(bytes, take(offset_of!(Take, low))))
    } else {
        numbers
    }
}

/// The tiles of one shape. None: the groups run into the signs.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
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
    let factor = _mm256_set1_epi16(factor << layout.low);
    let halves = |count: i16| _mm256_set1_epi16(count << layout.low);
    let (one, two, three) = (halves(1), halves(2), halves(3));
    let zero = _mm256_setzero_si256();
    let which_bit = _mm256_set1_epi64x(0x8040_2010_0804_0201_u64 as i64);
    let which_byte = _mm256_setr_epi64x(0, ONES as i64, 2 * ONES as i64, 3 * ONES as i64);
    for i in Members(layout.lists[SHAPE]) {
        *spot.after = spot.heads.next_avx2();
        let tile = &*spot.tile;
        spot.widest = _mm_max_epu8(spot.widest, _mm_cvtsi64_si128(tile.widths as i64));
        spot.large |= tile.large;
        let groups = room.bytes(spot.group);
        let numbers = if spot.large == 0 {
            [
                pair::<SHAPE, false>(groups, tile, 0),
                pair::<SHAPE, false>(groups, tile, 1),
                pair::<SHAPE, false>(groups, tile, 2),
                pair::<SHAPE, false>(groups, tile, 3),
            ]
        } else {
            [
                pair::<SHAPE, true>(groups, tile, 0),
                pair::<SHAPE, true>(groups, tile, 1),
                pair::<SHAPE, true>(groups, tile, 2),
                pair::<SHAPE, true>(groups, tile, 3),
            ]
        };
        spot.group += usize::from(tile.start(8));
        let numbers = to_rows::<SHAPE>(numbers);
        let samples = rows_mut(cell, starts[i % TILES].into());
        for first in [0, 2] {
            let filled = _mm256_packs_epi16(
                _mm256_cmpgt_epi16(numbers[first], zero),
                _mm256_cmpgt_epi16(numbers[first + 1], zero),
            );
            let set = _mm256_movemask_epi8(filled) as u32;
            // the signs of these rows, each in the place of its sample
            spot.sign -= set.count_ones() as usize;
            let signs = _pdep_u32(room.bits(spot.sign) as u32, set);
            // above zero, below zero, or zero, as the sample is
            let minus = _mm256_shuffle_epi8(_mm256_set1_epi32(signs as i32), which_byte);
            let minus = _mm256_cmpeq_epi8(_mm256_and_si256(minus, which_bit), which_bit);
            let signs = [_mm256_unpacklo_epi8(filled, minus), _mm256_unpackhi_epi8(filled, minus)];
            for (row, sign) in signs.into_iter().enumerate() {
                let numbers = numbers[first + row];
                if FORM == FIRST_PASS {
                    spot.largest = _mm256_max_epi16(spot.largest, numbers);
                }
                let magnitudes = _mm256_mullo_epi16(numbers, factor);
                let magnitudes = match FORM {
                    HALF_BITS => _mm256_or_si256(magnitudes, one),
                    // (where n is 1, 2 is not enough)
                    FIRST_PASS => _mm256_max_epi16(_mm256_sub_epi16(magnitudes, two), three),
                    _ => magnitudes,
                };
                let both = _mm256_sign_epi16(magnitudes, sign);
                let upper = row_mut(samples, first + row).as_mut_ptr();
                // SAFETY: 16 bytes.
                unsafe { _mm_storeu_si128(upper.cast(), _mm256_castsi256_si128(both)) };
                let lower = row_mut(samples, first + row + 4).as_mut_ptr();
                // SAFETY: 16 bytes.
                unsafe { _mm_storeu_si128(lower.cast(), _mm256_extracti128_si256::<1>(both)) };
            }
        }
        if spot.group > spot.sign / 8 {
            return None;
        }
        swap(&mut spot.tile, &mut spot.after);
    }
    Some(spot)
}

/// Groups `g` and `g + 4` in a register each time, into rows `r` and `r + 4`: `tables::PLACE`.
#[inline]
#[target_feature(enable = "avx2")]
fn to_rows<const SHAPE: usize>(groups: [__m256i; 4]) -> [__m256i; 4] {
    let [a, b, c, d] = groups;
    match SHAPE {
        0 => [
            _mm256_unpacklo_epi64(a, b),
            _mm256_unpackhi_epi64(a, b),
            _mm256_unpacklo_epi64(c, d),
            _mm256_unpackhi_epi64(c, d),
        ],
        1 => {
            let (low, high) = (_mm256_unpacklo_epi32(a, b), _mm256_unpacklo_epi32(c, d));
            let (last_low, last_high) = (_mm256_unpackhi_epi32(a, b), _mm256_unpackhi_epi32(c, d));
            [
                _mm256_unpacklo_epi64(low, high),
                _mm256_unpackhi_epi64(low, high),
                _mm256_unpacklo_epi64(last_low, last_high),
                _mm256_unpackhi_epi64(last_low, last_high),
            ]
        }
        2 => groups,
        _ => {
            let (low, high) = (_mm256_unpacklo_epi16(a, b), _mm256_unpacklo_epi16(c, d));
            let (last_low, last_high) = (_mm256_unpackhi_epi16(a, b), _mm256_unpackhi_epi16(c, d));
            [
                _mm256_permute4x64_epi64::<0xD8>(_mm256_unpacklo_epi32(low, high)),
                _mm256_permute4x64_epi64::<0xD8>(_mm256_unpackhi_epi32(low, high)),
                _mm256_permute4x64_epi64::<0xD8>(_mm256_unpacklo_epi32(last_low, last_high)),
                _mm256_permute4x64_epi64::<0xD8>(_mm256_unpackhi_epi32(last_low, last_high)),
            ]
        }
    }
}
