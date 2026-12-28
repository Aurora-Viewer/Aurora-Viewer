//! Writing with SSE4.1, for the processors without AVX2 or with a slow PEXT: the steps of the AVX2 way, 16 samples at a time.

use super::super::TILES;
use super::super::lanes::ONES;
use super::super::layout::{Members, Rows, first_bytes, row, rows, start_of};
use super::super::lookups::{BY_HIGH, BY_LOW, PACK, TO_FRONT};
use super::super::tables::{SHAPES, USUAL};
use super::vectors::{Form, LENGTHS, PLACES, SPANS};
use super::{DownRoom, Groups, Head, Heads, Tile, plain, start_block};
use crate::block::Cell;
use crate::processor::each;
use std::arch::x86_64::*;
use std::mem::MaybeUninit;

/// Rows 0 and 1 of a tile, then 4 and 5, 2 and 3, 6 and 7, a byte a sample.
type Bytes = [__m128i; 4];

/// The low bytes of the numbers of a tile, and the high ones, when the block has any.
type Numbers = [Bytes; 2];

/// See [`super::super::write()`].
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
pub fn write(cell: &Cell, map: u64, out: &mut Vec<u8>) -> bool {
    match form_of(cell, map) {
        Some(form) if form.is_large => write_form::<true>(cell, map, &form, out),
        Some(form) => write_form::<false>(cell, map, &form, out),
        None => return plain::write(cell, map, out),
    }
    true
}

/// `LARGE`: numbers may have more than 8 bits.
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn write_form<const LARGE: bool>(cell: &Cell, map: u64, form: &Form, out: &mut Vec<u8>) {
    let mut room = [const { MaybeUninit::uninit() }; TILES];
    let mut lists = [0; SHAPES];
    for (i, (tile, room)) in Members(map).zip(&mut room).enumerate() {
        let (tile, shape) = look_at::<LARGE>(rows(cell, start_of(tile)), form);
        room.write(tile);
        lists[shape] |= 1 << i;
    }
    // SAFETY: so many were just written.
    let tiles: &mut [Tile<Numbers>] = unsafe { room[..map.count_ones() as usize].assume_init_mut() };
    let start = out.len();
    let at_heads = start_block(map, &lists, out);
    let mut room = [0; size_of::<DownRoom>()];
    let mut heads = Heads::new(&mut out[at_heads..], &mut room);
    for list in lists {
        for i in Members(list) {
            let head = head(&tiles[i]);
            heads.put(&mut tiles[i], head);
        }
    }
    let ended = heads.end();
    out[start..start + 2].copy_from_slice(&first_bytes(form.form, form.low, ended.0));
    let groups = Groups::new(at_heads, ended, out, &mut room);
    let groups = write_shape::<0, LARGE>(tiles, lists[0], groups);
    let groups = write_shape::<1, LARGE>(tiles, lists[1], groups);
    let groups = write_shape::<2, LARGE>(tiles, lists[2], groups);
    let Groups { at, signs, .. } = write_shape::<3, LARGE>(tiles, lists[3], groups);
    out.truncate(at_heads + ended.0 + at);
    out.extend_from_slice(signs.bytes());
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn one_row(rows: &Rows, number: usize) -> __m128i {
    // SAFETY: 16 bytes.
    unsafe { _mm_loadu_si128(row(rows, number).as_ptr().cast()) }
}

/// The bits of the 8 lanes, together.
#[inline]
#[target_feature(enable = "sse4.1")]
fn any(lanes: __m128i) -> u16 {
    let lanes = _mm_cvtsi128_si64(_mm_or_si128(lanes, _mm_unpackhi_epi64(lanes, lanes))) as u64;
    let lanes = lanes | lanes >> 32;
    (lanes | lanes >> 16) as u16
}

/// See [`Form::of`].
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn form_of(cell: &Cell, map: u64) -> Option<Form> {
    let zero = _mm_setzero_si128();
    let less_one = _mm_set1_epi16(-1);
    let (mut lowest, mut all, mut least) = (zero, zero, less_one);
    for tile in Members(map) {
        let rows = rows(cell, start_of(tile));
        for number in 0..8 {
            let magnitudes = _mm_abs_epi16(one_row(rows, number));
            lowest = _mm_or_si128(lowest, _mm_and_si128(magnitudes, _mm_sub_epi16(zero, magnitudes)));
            all = _mm_or_si128(all, magnitudes);
            least = _mm_min_epu16(least, _mm_add_epi16(magnitudes, less_one));
        }
    }
    let least = _mm_cvtsi128_si32(_mm_minpos_epu16(least)) as u16;
    Form::of(any(lowest), any(all), least, |low| {
        let (bit, three) = (_mm_set1_epi16(1 << low), _mm_set1_epi16(3 << low));
        let mut others = zero;
        for tile in Members(map) {
            let rows = rows(cell, start_of(tile));
            for number in 0..8 {
                let magnitudes = _mm_abs_epi16(one_row(rows, number));
                let with_bit = _mm_and_si128(magnitudes, bit);
                others = _mm_or_si128(others, _mm_andnot_si128(_mm_cmpeq_epi16(magnitudes, three), with_bit));
            }
        }
        any(others) == 0
    })
}

#[inline]
#[target_feature(enable = "sse4.1")]
fn load(bytes: &[u8; 16]) -> __m128i {
    // SAFETY: 16 bytes.
    unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) }
}

/// The byte of each group of a shape in the lanes of 8 bytes: shapes 0 and 1, then 2 and 3.
#[inline]
#[target_feature(enable = "sse4.1")]
fn of_shape(shapes: [__m128i; 2], shape: usize) -> u64 {
    // SAFETY: as many bytes.
    let shapes = unsafe { std::mem::transmute::<[__m128i; 2], [u64; SHAPES]>(shapes) };
    shapes[shape]
}

/// What a tile is in the shape that is the shortest one for it, and this shape.
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn look_at<const LARGE: bool>(rows: &Rows, form: &Form) -> (Tile<Numbers>, usize) {
    let zero = _mm_setzero_si128();
    let (one, four_bits) = (_mm_set1_epi8(1), _mm_set1_epi8(15));
    let (add, times) = (_mm_set1_epi16(form.add), _mm_set1_epi16(form.times));
    let length = |bytes: __m128i, below: usize| {
        let low = _mm_shuffle_epi8(load(&LENGTHS[below]), _mm_and_si128(bytes, four_bits));
        let high = _mm_and_si128(_mm_srli_epi16::<4>(bytes), four_bits);
        _mm_max_epu8(low, _mm_shuffle_epi8(load(&LENGTHS[below + 1]), high))
    };
    // the numbers, how many bits each has, and the signs of those that are not zero
    let (mut low, mut high, mut lengths) = ([zero; 4], [zero; 4], [zero; 4]);
    let (mut signs, mut signed) = (0, 0);
    // (the signs of rows 2, 3, 6 and 7 are the lowest)
    for (part, first) in [(2, 2), (3, 6), (0, 0), (1, 4)] {
        let samples = [one_row(rows, first), one_row(rows, first + 1)];
        let numbers = each(samples, |samples| {
            _mm_mulhrs_epi16(_mm_add_epi16(_mm_abs_epi16(samples), add), times)
        });
        if LARGE {
            let bytes = each(numbers, |numbers| _mm_and_si128(numbers, _mm_set1_epi16(255)));
            low[part] = _mm_packus_epi16(bytes[0], bytes[1]);
            let bytes = each(numbers, |numbers| _mm_srli_epi16::<8>(numbers));
            high[part] = _mm_packus_epi16(bytes[0], bytes[1]);
            lengths[part] = _mm_max_epu8(length(low[part], 0), length(high[part], 2));
        } else {
            low[part] = _mm_packus_epi16(numbers[0], numbers[1]);
            lengths[part] = length(low[part], 0);
        }
        // those of each row brought together
        let filled = _mm_movemask_epi8(_mm_cmpgt_epi8(lengths[part], zero)) as u32;
        let to_front = |set: u32| i64::from_le_bytes(TO_FRONT[set as usize % 256]);
        let second_row = _mm_set_epi64x((8 * ONES) as i64, 0);
        let to_front = _mm_or_si128(_mm_set_epi64x(to_front(filled >> 8), to_front(filled)), second_row);
        let below_zero = _mm_shuffle_epi8(_mm_packs_epi16(samples[0], samples[1]), to_front);
        let below_zero = _mm_movemask_epi8(below_zero) as u64;
        let of_first = (filled & 255).count_ones();
        signs |= (below_zero & 255 | below_zero >> 8 << of_first) << signed;
        signed += filled.count_ones();
    }

    // For each sample the width of its group, in the four shapes: the largest of four beside each other, then of two such; the same
    // upright, where two registers are enough for the tile.
    let four = each(lengths, |lengths| {
        let two = _mm_max_epu8(lengths, _mm_srli_epi16::<8>(lengths));
        let four = _mm_max_epu8(two, _mm_srli_epi32::<16>(two));
        _mm_shuffle_epi8(four, _mm_setr_epi8(0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12))
    });
    let row = each(four, |four| _mm_max_epu8(four, _mm_shuffle_epi32::<0b10_11_00_01>(four)));
    let wide = each(four, |four| _mm_max_epu8(four, _mm_shuffle_epi32::<0b01_00_11_10>(four)));
    let four = [_mm_max_epu8(lengths[0], lengths[2]), _mm_max_epu8(lengths[1], lengths[3])];
    let four = each(four, |four| _mm_max_epu8(four, _mm_shuffle_epi32::<0b01_00_11_10>(four)));
    let tall = each(four, |four| {
        let beside = _mm_shuffle_epi8(four, _mm_setr_epi8(1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14));
        _mm_max_epu8(four, beside)
    });
    let column = _mm_max_epu8(four[0], four[1]);

    // The top planes: the samples that are as wide as their group, each its bit. Of each half of the tile: four groups of the first shape
    // in four bytes each, four of the third one, then four of the second one in two bytes each.
    let top = |part: usize, widths: __m128i, bits: __m128i| _mm_and_si128(_mm_cmpeq_epi8(lengths[part], widths), bits);
    let two_rows = |first: u64, second: u64| _mm_set_epi64x((second * ONES) as i64, (first * ONES) as i64);
    let planes = |half: usize| {
        let bits = load(&[1, 2, 4, 8, 1, 2, 4, 8, 16, 32, 64, 128, 16, 32, 64, 128]);
        let (first, second) = (top(half, wide[half], bits), top(half + 2, wide[half + 2], bits));
        let planes = _mm_or_si128(_mm_unpacklo_epi64(first, second), _mm_unpackhi_epi64(first, second));
        let wide_planes = _mm_madd_epi16(_mm_maddubs_epi16(planes, one), _mm_set1_epi16(1));
        let bits = _mm_set1_epi64x(0x8040_2010_0804_0201_u64 as i64);
        let (first, second) = (top(half, row[half], bits), top(half + 2, row[half + 2], bits));
        let row_planes = _mm_packus_epi32(_mm_sad_epu8(first, zero), _mm_sad_epu8(second, zero));
        let bits = load(&[1, 2, 1, 2, 1, 2, 1, 2, 4, 8, 4, 8, 4, 8, 4, 8]);
        let first = top(half, tall[half], bits);
        let second = top(half + 2, tall[half], _mm_slli_epi16::<4>(bits));
        let planes = _mm_or_si128(first, second);
        let planes = _mm_or_si128(planes, _mm_shuffle_epi32::<0b01_00_11_10>(planes));
        let tall_planes = _mm_maddubs_epi16(planes, one);
        _mm_packus_epi16(_mm_packus_epi32(wide_planes, row_planes), tall_planes)
    };
    let upper = _mm_or_si128(top(0, column, two_rows(1, 4)), top(1, column, two_rows(2, 8)));
    let lower = _mm_or_si128(top(2, column, two_rows(16, 64)), top(3, column, two_rows(32, 128)));
    let column_planes = _mm_or_si128(upper, lower);
    let column_planes = _mm_or_si128(column_planes, _mm_shuffle_epi32::<0b01_00_11_10>(column_planes));

    // both by shape, 8 groups each: shapes 0 and 1, then 2 and 3
    let by_shape = |first: __m128i, second: __m128i, column: __m128i| {
        let low = _mm_unpacklo_epi32(first, second);
        [
            _mm_unpacklo_epi64(low, _mm_unpackhi_epi32(first, second)),
            _mm_unpackhi_epi64(low, column),
        ]
    };
    let planes = by_shape(planes(0), planes(1), column_planes);
    let widths = |half: usize| {
        let rows = _mm_shuffle_ps::<0b10_00_10_00>(_mm_castsi128_ps(row[half]), _mm_castsi128_ps(row[half + 2]));
        let wide = _mm_unpacklo_epi64(wide[half], wide[half + 2]);
        let wide_and_rows = _mm_blend_epi16::<0b1010_1010>(wide, _mm_castps_si128(rows));
        let to_first = _mm_setr_epi8(0, 4, 8, 12, 2, 6, 10, 14, -1, -1, -1, -1, -1, -1, -1, -1);
        let to_second = _mm_setr_epi8(-1, -1, -1, -1, -1, -1, -1, -1, 0, 2, 4, 6, -1, -1, -1, -1);
        _mm_or_si128(_mm_shuffle_epi8(wide_and_rows, to_first), _mm_shuffle_epi8(tall[half], to_second))
    };
    let widths = by_shape(widths(0), widths(1), column);

    // 15 less the largest width, which is the same in every shape
    let lacks = _mm_xor_si128(column, four_bits);
    let lacks = _mm_minpos_epu16(_mm_min_epu8(lacks, _mm_srli_epi16::<8>(lacks)));
    // for two shapes: which one of the usual planes each top plane is, 8 times their span, and what they take
    let shapes = |pair: usize| {
        let (planes, widths) = (planes[pair], widths[pair]);
        let by_low = _mm_shuffle_epi8(load(&BY_LOW[pair]), _mm_and_si128(planes, four_bits));
        let high_bits = _mm_and_si128(_mm_srli_epi16::<4>(planes), four_bits);
        let which = _mm_xor_si128(by_low, _mm_shuffle_epi8(load(&BY_HIGH[pair]), high_bits));
        let back = _mm_blend_epi16::<0b1111_0000>(
            _mm_shuffle_epi8(load(&USUAL[2 * pair]), which),
            _mm_shuffle_epi8(load(&USUAL[2 * pair + 1]), which),
        );
        let usual = _mm_andnot_si128(_mm_cmpeq_epi8(widths, zero), _mm_cmpeq_epi8(back, planes));
        // the bits of each group: 1 + 8 * width if it holds something, 4 less for a usual plane
        let cost = _mm_add_epi8(_mm_slli_epi16::<3>(widths), _mm_min_epu8(widths, one));
        let cost = _mm_add_epi8(cost, _mm_and_si128(usual, _mm_set1_epi8(-4)));
        let least = _mm_min_epu8(widths, _mm_srli_epi64::<32>(widths));
        let least = _mm_min_epu8(least, _mm_srli_epi64::<16>(least));
        let least = _mm_min_epu8(least, _mm_srli_epi64::<8>(least));
        let spans = _mm_shuffle_epi8(load(&SPANS), _mm_add_epi8(least, _mm_shuffle_epi8(lacks, zero)));
        let spans = _mm_and_si128(spans, _mm_set1_epi64x(255));
        [
            _mm_or_si128(which, _mm_andnot_si128(usual, _mm_set1_epi8(-128))),
            spans,
            _mm_add_epi64(_mm_sad_epu8(cost, zero), spans),
        ]
    };
    let ([which_first, spans_first, cost_first], [which_last, spans_last, cost_last]) = (shapes(0), shapes(1));
    // the first one of the shortest ones
    let cost = _mm_or_si128(_mm_packus_epi32(cost_first, cost_last), _mm_set1_epi32(0xFFFF_0000_u32 as i32));
    let shape = (_mm_cvtsi128_si32(_mm_minpos_epu16(cost)) as usize >> 17) % SHAPES;
    let tile = Tile {
        numbers: [low, high],
        signs,
        signed,
        widest: 15 - _mm_cvtsi128_si32(lacks) as u8,
        span: of_shape([spans_first, spans_last], shape) as u8 / 8,
        widths: of_shape(widths, shape),
        planes: of_shape([which_first, which_last], shape),
        kept: [0; 8],
        ends: [0; 8],
    };
    (tile, shape)
}

/// What the head of a tile says.
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn head(tile: &Tile<Numbers>) -> Head {
    let eight = |bytes: u64| _mm_cvtsi64_si128(bytes as i64);
    // numbers of `span` bits brought side by side: two, then four, then all
    let span = u32::from(tile.span) % 8;
    let less = _mm_maddubs_epi16(_mm_set1_epi16(1 | 256 << span), eight(tile.less()));
    let less = _mm_madd_epi16(less, _mm_set1_epi32(1 | 0x1_0000 << (2 * span)));
    let less = _mm_cvtsi128_si64(less) as u64;
    let less = less & 0xFFFF_FFFF | less >> 32 << (4 * span);
    // those of a set brought together
    let to_front = |bytes: u64, set: i32| _mm_shuffle_epi8(eight(bytes), eight(u64::from_le_bytes(TO_FRONT[set as usize % 256])));
    let filled = _mm_movemask_epi8(_mm_cmpgt_epi8(eight(tile.widths), _mm_setzero_si128()));
    let flags = !_mm_movemask_epi8(to_front(tile.planes, filled)) as u64 & ((1 << filled.count_ones()) - 1);
    let usual = !_mm_movemask_epi8(eight(tile.planes)) & 255;
    let planes = _mm_and_si128(to_front(tile.planes, usual), _mm_set1_epi8(15));
    let planes = _mm_maddubs_epi16(_mm_set1_epi16(1 | 16 << 8), planes);
    Head {
        less,
        flags,
        flagged: filled.count_ones(),
        planes: u64::from(_mm_cvtsi128_si32(_mm_packus_epi16(planes, planes)) as u32),
        usual: usual.count_ones(),
        is_usual: !tile.planes >> 7 & ONES,
    }
}

/// The numbers of the tiles of one shape, and their signs.
#[inline]
#[target_feature(enable = "sse4.1,ssse3,popcnt")]
fn write_shape<'o, 'r, const SHAPE: usize, const LARGE: bool>(
    tiles: &[Tile<Numbers>],
    list: u64,
    mut groups: Groups<'o, 'r>,
) -> Groups<'o, 'r> {
    const { assert!(SHAPE < SHAPES) }
    let place = PLACES[SHAPE];
    let eights = |bytes: Bytes| {
        // SAFETY: as many bytes.
        unsafe { std::mem::transmute::<Bytes, [u64; 8]>(by_group::<SHAPE>(bytes)) }
    };
    for i in Members(list) {
        let tile = &tiles[i];
        let low = eights(tile.numbers[0]);
        let high = if LARGE { eights(tile.numbers[1]) } else { [0; 8] };
        let to = groups.next(tile);
        for group in 0..8 {
            let (kept, start) = tile.group(group);
            to[start..start + 8].copy_from_slice(&pack(low[place[group]], if LARGE { kept.min(8) } else { kept }).to_le_bytes());
            if LARGE {
                let start = start + usize::from(kept.min(8));
                to[start..start + 8].copy_from_slice(&pack(high[place[group]], kept.max(8) - 8).to_le_bytes());
            }
        }
    }
    groups
}

/// The lowest `kept` bits, 8 at most, of each of 8 bytes, side by side.
#[inline]
#[target_feature(enable = "sse4.1,ssse3")]
fn pack(bytes: u64, kept: u8) -> u64 {
    let to = &PACK[usize::from(kept % 16)];
    // SAFETY: 16 bytes.
    let words = |table: &[u16; 8]| unsafe { _mm_loadu_si128(table.as_ptr().cast()) };
    // SAFETY: 16 bytes.
    let pair = |table: &[u64; 2]| unsafe { _mm_loadu_si128(table.as_ptr().cast()) };
    // two, then four, then the second four where they go: by bits, then by bytes
    let numbers = _mm_and_si128(_mm_cvtepu8_epi16(_mm_cvtsi64_si128(bytes as i64)), words(&to.keep));
    let two = _mm_madd_epi16(numbers, words(&to.two));
    let first = _mm_and_si128(two, _mm_set1_epi64x(0xFFFF_FFFF));
    let four = _mm_or_si128(first, _mm_mul_epu32(_mm_srli_epi64::<32>(two), pair(&to.four)));
    let halves = _mm_mul_epu32(four, pair(&to.half));
    _mm_cvtsi128_si64(_mm_or_si128(halves, _mm_shuffle_epi8(halves, load(&to.bytes)))) as u64
}

/// The samples of a tile group after group, in the order of [`PLACES`].
#[inline]
#[target_feature(enable = "sse4.1,ssse3")]
fn by_group<const SHAPE: usize>(rows: Bytes) -> Bytes {
    match SHAPE {
        0 => each(rows, |rows| _mm_shuffle_epi32::<0b11_01_10_00>(rows)),
        1 => {
            let [a, b, c, d] = each(rows, |rows| {
                _mm_shuffle_epi8(rows, _mm_setr_epi8(0, 1, 8, 9, 2, 3, 10, 11, 4, 5, 12, 13, 6, 7, 14, 15))
            });
            [
                _mm_unpacklo_epi32(a, c),
                _mm_unpacklo_epi32(b, d),
                _mm_unpackhi_epi32(a, c),
                _mm_unpackhi_epi32(b, d),
            ]
        }
        2 => rows,
        _ => {
            // rows 0 with 4, 1 with 5, 2 with 6, 3 with 7
            let [a, b, c, d] = rows;
            let (first, second) = (_mm_unpacklo_epi8(a, b), _mm_unpackhi_epi8(a, b));
            let (third, last) = (_mm_unpacklo_epi8(c, d), _mm_unpackhi_epi8(c, d));
            let (low, high) = (_mm_unpacklo_epi16(first, second), _mm_unpackhi_epi16(first, second));
            let (next_low, next_high) = (_mm_unpacklo_epi16(third, last), _mm_unpackhi_epi16(third, last));
            [
                _mm_unpacklo_epi32(low, next_low),
                _mm_unpackhi_epi32(low, next_low),
                _mm_unpacklo_epi32(high, next_high),
                _mm_unpackhi_epi32(high, next_high),
            ]
        }
    }
}
