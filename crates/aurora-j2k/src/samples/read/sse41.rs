//! Reading with SSE4.1, for the processors without AVX2 or with a slow PDEP. A group is a register, and a tile eight of them: its groups,
//! then its rows.

use super::super::lanes::ONES;
use super::super::layout::{Layout, Members, row_mut, rows_mut, start_of};
use super::super::lookups::{RANKS, SIGNS, TAKE, TOPS, Take};
use super::super::tables::{LONGEST, SHAPES};
use super::super::{AS_IS, FIRST_PASS, HALF_BITS, TILES};
use super::vectors::Tile;
use super::{Heads, PAST, Room};
use crate::block::Cell;
use std::arch::x86_64::*;
use std::mem::{offset_of, swap};

/// The samples of the block in the room, whose start says `layout`. None: a width or a number is too large, or the block does not end where
/// it should.
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn read(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    match layout.form {
        HALF_BITS => read_form::<HALF_BITS>(layout, room, cell),
        FIRST_PASS => read_form::<FIRST_PASS>(layout, room, cell),
        _ => read_form::<AS_IS>(layout, room, cell),
    }
}

impl Heads<'_> {
    /// The next tile, by tables.
    #[inline]
    #[target_feature(enable = "sse4.1,ssse3,popcnt")]
    fn next_sse41(&mut self) -> Tile {
        let (up, down) = (self.up, self.down);
        let zero = _mm_setzero_si128();
        // SAFETY: 16 bytes, 16 bytes and 8 bytes.
        let bytes = |table: &[u8; 16]| unsafe { _mm_loadu_si128(table.as_ptr().cast()) };
        // SAFETY: the same.
        let words = |table: &[u16; 8]| unsafe { _mm_loadu_si128(table.as_ptr().cast()) };
        // SAFETY: the same.
        let ranks = |set: usize| unsafe { _mm_loadl_epi64(RANKS[set % 256].as_ptr().cast()) };
        let eight = |vector: __m128i| _mm_cvtsi128_si64(vector) as u64;
        let (next, span) = self.code();
        // the differences come out of their bytes as the numbers of a group do
        let less = _mm_shuffle_epi8(_mm_cvtsi64_si128(next as i64), bytes(&TAKE.bytes[span]));
        let less = _mm_mulhi_epu16(_mm_mullo_epi16(less, words(&TAKE.up[span])), words(&TAKE.down[(span + 7) % 8]));
        let widest = _mm_shuffle_epi8(_mm_cvtsi32_si128((self.row >> LONGEST) as i32), zero);
        let widths = _mm_sub_epi8(widest, _mm_packus_epi16(less, less));
        let filled = _mm_movemask_epi8(_mm_cmpgt_epi8(widths, zero)) as usize & 255;
        let next = self.room.bits(down.wrapping_sub(57));
        let after = 57 - filled.count_ones();
        // 8 flags, and none
        let each = 0x8040_2010_0804_0201_u64 as i64;
        let flags = _mm_shuffle_epi8(_mm_cvtsi32_si128((next >> after) as i32), zero);
        let flags = _mm_cmpeq_epi8(_mm_and_si128(flags, _mm_set_epi64x(0, each)), _mm_set_epi64x(-1, each));
        let usual = _mm_shuffle_epi8(flags, ranks(filled));
        let set = _mm_movemask_epi8(usual) as usize & 255;
        let after = after - 4 * set.count_ones();
        self.down = down.wrapping_sub(57 - after as usize);
        // 8 numbers of 4 bits, and 16
        let planes = _mm_cvtsi32_si128((next >> after) as i32);
        let four_bits = _mm_set1_epi8(15);
        let planes = _mm_unpacklo_epi8(
            _mm_and_si128(planes, four_bits),
            _mm_and_si128(_mm_srli_epi16::<4>(planes), four_bits),
        );
        let planes = _mm_or_si128(_mm_slli_epi16::<3>(planes), _mm_set_epi64x((ONES << 7) as i64, 0));
        let kept = _mm_and_si128(_mm_add_epi8(widths, usual), four_bits);
        let large = _mm_cmpgt_epi8(kept, _mm_set1_epi8(8));
        Tile {
            kept: eight(_mm_slli_epi16::<4>(kept)),
            ends: eight(kept).wrapping_mul(ONES),
            plane: eight(_mm_shuffle_epi8(planes, ranks(set))),
            widths: eight(widths),
            large: _mm_movemask_epi8(large) as u64 & 255,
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
    largest: __m128i,
}

#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn read_form<const FORM: u8>(layout: &Layout, room: &Room, cell: &mut Cell) -> Option<()> {
    let mut starts = [0u16; TILES];
    for (start, tile) in starts.iter_mut().zip(Members(layout.map)) {
        *start = start_of(tile) as u16;
    }
    let mut heads = Heads::new(layout, room);
    let (mut tile, mut after) = (heads.next_sse41(), Tile::default());
    let spot = Spot {
        heads,
        tile: &mut tile,
        after: &mut after,
        group: layout.groups,
        sign: 8 * layout.end,
        large: 0,
        widest: _mm_setzero_si128(),
        largest: _mm_setzero_si128(),
    };
    let spot = read_shape::<FORM, 0>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 1>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 2>(spot, layout, room, cell, &starts)?;
    let spot = read_shape::<FORM, 3>(spot, layout, room, cell, &starts)?;
    // no group wider than the block allows, no number above
    let most = _mm_set1_epi8(layout.widest as i8);
    let mut fits = _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_max_epu8(spot.widest, most), most)) == 0xFFFF;
    if FORM == FIRST_PASS {
        let over = _mm_cmpgt_epi16(spot.largest, _mm_set1_epi16(layout.largest as i16));
        fits &= _mm_movemask_epi8(over) == 0;
    }
    (fits && spot.tile.is_the_end() && spot.group == spot.sign / 8).then_some(())
}

/// The numbers of a group of a tile. `LARGE`: a group may have more than 8 bits of each.
#[inline]
#[target_feature(enable = "sse4.1,ssse3")]
fn numbers<const SHAPE: usize, const LARGE: bool>(groups: &[u8; PAST], tile: &Tile, group: usize) -> __m128i {
    let own: &[u8; 16] = groups[tile.start(group).into()..].first_chunk().expect("a start is below 256");
    // SAFETY: 16 bytes.
    let bytes = unsafe { _mm_loadu_si128(own.as_ptr().cast()) };
    // (the tables from one address, which leaves registers for the rest)
    let kept = usize::from(tile.kept(group));
    // SAFETY: a table of `Take` has 16 lines of 16 bytes, aligned to 16, and `kept` is 16 times the number of one.
    let take = |table: usize| unsafe { _mm_load_si128((&raw const TAKE).cast::<u8>().add(table + kept).cast()) };
    let plane = 2 * usize::from(tile.plane(group));
    // SAFETY: the table of a shape has 17 lines of 16 bytes, aligned to 16, and `plane` was 8 times the number of one.
    let top = unsafe { _mm_load_si128((&raw const TOPS.0[SHAPE]).cast::<u8>().add(plane).cast()) };
    let numbers = _mm_mullo_epi16(_mm_shuffle_epi8(bytes, take(offset_of!(Take, bytes))), take(offset_of!(Take, up)));
    let numbers = _mm_mulhi_epu16(_mm_avg_epu16(numbers, top), take(offset_of!(Take, down)));
    if LARGE {
        let over = _mm_mullo_epi16(numbers, take(offset_of!(Take, over)));
        _mm_or_si128(over, _mm_shuffle_epi8(bytes, take(offset_of!(Take, low))))
    } else {
        numbers
    }
}

/// The tiles of one shape. None: the groups run into the signs.
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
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
    let factor = _mm_set1_epi16(factor << layout.low);
    let halves = |count: i16| _mm_set1_epi16(count << layout.low);
    let (one, two, three) = (halves(1), halves(2), halves(3));
    let zero = _mm_setzero_si128();
    // the low byte in the high one of each 16 bits (hidden: the compiler would make two shuffles of one that it knows)
    let to_high = std::hint::black_box(_mm_set1_epi16(0x0080));
    for i in Members(layout.lists[SHAPE]) {
        *spot.after = spot.heads.next_sse41();
        let tile = &*spot.tile;
        spot.widest = _mm_max_epu8(spot.widest, _mm_cvtsi64_si128(tile.widths as i64));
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
        let samples = rows_mut(cell, starts[i % TILES].into());
        for rows in [[0, 1, 4, 5], [2, 3, 6, 7]] {
            let filled = |first: usize, second: usize| {
                let filled = _mm_packs_epi16(_mm_cmpgt_epi16(numbers[first], zero), _mm_cmpgt_epi16(numbers[second], zero));
                _mm_movemask_epi8(filled) as u32
            };
            let mut set = filled(rows[0], rows[1]) | filled(rows[2], rows[3]) << 16;
            spot.sign -= set.count_ones() as usize;
            let mut signs = room.bits(spot.sign);
            for row in rows {
                let of_row = set as usize % 256;
                set >>= 8;
                // the signs of the row in the high byte, and a bit below that keeps the product from being zero
                let minus = _mm_shuffle_epi8(_mm_cvtsi32_si128(signs as i32), to_high);
                let minus = _mm_or_si128(minus, _mm_set1_epi16(0x80));
                signs >>= of_row.count_ones();
                // SAFETY: 8 bytes.
                let to_top = unsafe { _mm_loadl_epi64(SIGNS[of_row].as_ptr().cast()) };
                // above zero, below zero, or zero, as the sample is
                let sign = _mm_mullo_epi16(minus, _mm_cvtepu8_epi16(to_top));
                let numbers = numbers[row];
                if FORM == FIRST_PASS {
                    spot.largest = _mm_max_epi16(spot.largest, numbers);
                }
                let magnitudes = _mm_mullo_epi16(numbers, factor);
                let magnitudes = match FORM {
                    HALF_BITS => _mm_or_si128(magnitudes, one),
                    // (where n is 1, 2 is not enough)
                    FIRST_PASS => _mm_max_epi16(_mm_sub_epi16(magnitudes, two), three),
                    _ => magnitudes,
                };
                let to = row_mut(samples, row).as_mut_ptr();
                // SAFETY: 16 bytes.
                unsafe { _mm_storeu_si128(to.cast(), _mm_sign_epi16(magnitudes, sign)) };
            }
        }
        if spot.group > spot.sign / 8 {
            return None;
        }
        swap(&mut spot.tile, &mut spot.after);
    }
    Some(spot)
}

/// The eight groups of a tile into its rows: `tables::PLACE`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn to_rows<const SHAPE: usize>(groups: [__m128i; 8]) -> [__m128i; 8] {
    let [a, b, c, d, e, f, g, h] = groups;
    match SHAPE {
        0 => [
            _mm_unpacklo_epi64(a, b),
            _mm_unpackhi_epi64(a, b),
            _mm_unpacklo_epi64(c, d),
            _mm_unpackhi_epi64(c, d),
            _mm_unpacklo_epi64(e, f),
            _mm_unpackhi_epi64(e, f),
            _mm_unpacklo_epi64(g, h),
            _mm_unpackhi_epi64(g, h),
        ],
        1 => {
            let four = |a: __m128i, b: __m128i, c: __m128i, d: __m128i| {
                let (low, high) = (_mm_unpacklo_epi32(a, b), _mm_unpacklo_epi32(c, d));
                let (last_low, last_high) = (_mm_unpackhi_epi32(a, b), _mm_unpackhi_epi32(c, d));
                [
                    _mm_unpacklo_epi64(low, high),
                    _mm_unpackhi_epi64(low, high),
                    _mm_unpacklo_epi64(last_low, last_high),
                    _mm_unpackhi_epi64(last_low, last_high),
                ]
            };
            let ([a, b, c, d], [e, f, g, h]) = (four(a, b, c, d), four(e, f, g, h));
            [a, b, c, d, e, f, g, h]
        }
        2 => groups,
        _ => {
            // samples 0 and 1, 2 and 3, 4 and 5, 6 and 7 of four groups
            let four = |a: __m128i, b: __m128i, c: __m128i, d: __m128i| {
                let (low, high) = (_mm_unpacklo_epi16(a, b), _mm_unpacklo_epi16(c, d));
                let (last_low, last_high) = (_mm_unpackhi_epi16(a, b), _mm_unpackhi_epi16(c, d));
                [
                    _mm_unpacklo_epi32(low, high),
                    _mm_unpackhi_epi32(low, high),
                    _mm_unpacklo_epi32(last_low, last_high),
                    _mm_unpackhi_epi32(last_low, last_high),
                ]
            };
            let ([a, b, c, d], [e, f, g, h]) = (four(a, b, c, d), four(e, f, g, h));
            [
                _mm_unpacklo_epi64(a, e),
                _mm_unpacklo_epi64(b, f),
                _mm_unpacklo_epi64(c, g),
                _mm_unpacklo_epi64(d, h),
                _mm_unpackhi_epi64(a, e),
                _mm_unpackhi_epi64(b, f),
                _mm_unpackhi_epi64(c, g),
                _mm_unpackhi_epi64(d, h),
            ]
        }
    }
}
