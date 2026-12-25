//! Writing with AVX2, and with PEXT where it is one instruction. Every tile is looked at in all four shapes at once: how wide each group
//! is, which top plane it has, what each shape would take. Then come the heads, then the numbers, shape by shape.

use super::super::TILES;
use super::super::lanes::ONES;
use super::super::layout::{Members, Rows, first_bytes, row, rows, start_of};
use super::super::lookups::{BY_HIGH, BY_LOW};
use super::super::tables::{SHAPES, USUAL};
use super::vectors::{Form, LENGTHS, PLACES, SPANS};
use super::{DownRoom, Groups, Head, Heads, Tile, plain, start_block};
use crate::block::Cell;
use crate::processor::each;
use std::arch::x86_64::*;
use std::mem::MaybeUninit;

/// Rows 0, 1, 4 and 5 of a tile, then rows 2, 3, 6 and 7, a byte a sample.
type Bytes = [__m256i; 2];

/// The low bytes of the numbers of a tile, and the high ones, when the block has any.
type Numbers = [Bytes; 2];

/// See [`super::super::write()`].
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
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
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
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

/// Rows `first` and `first + 4` of a tile.
#[inline]
#[target_feature(enable = "avx2")]
fn two_rows(rows: &Rows, first: usize) -> __m256i {
    let (upper, lower) = (row(rows, first), row(rows, first + 4));
    // SAFETY: 16 bytes each.
    unsafe { _mm256_loadu2_m128i(lower.as_ptr().cast(), upper.as_ptr().cast()) }
}

/// The bits of the 16 lanes, together.
#[inline]
#[target_feature(enable = "avx2")]
fn any(lanes: __m256i) -> u16 {
    let lanes = _mm_or_si128(_mm256_castsi256_si128(lanes), _mm256_extracti128_si256::<1>(lanes));
    let lanes = _mm_cvtsi128_si64(_mm_or_si128(lanes, _mm_unpackhi_epi64(lanes, lanes))) as u64;
    let lanes = lanes | lanes >> 32;
    (lanes | lanes >> 16) as u16
}

/// See [`Form::of`].
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn form_of(cell: &Cell, map: u64) -> Option<Form> {
    let zero = _mm256_setzero_si256();
    let less_one = _mm256_set1_epi16(-1);
    let (mut lowest, mut all, mut least) = (zero, zero, less_one);
    for tile in Members(map) {
        let rows = rows(cell, start_of(tile));
        for first in 0..4 {
            let magnitudes = _mm256_abs_epi16(two_rows(rows, first));
            lowest = _mm256_or_si256(lowest, _mm256_and_si256(magnitudes, _mm256_sub_epi16(zero, magnitudes)));
            all = _mm256_or_si256(all, magnitudes);
            least = _mm256_min_epu16(least, _mm256_add_epi16(magnitudes, less_one));
        }
    }
    let least = _mm_min_epu16(_mm256_castsi256_si128(least), _mm256_extracti128_si256::<1>(least));
    let least = _mm_cvtsi128_si32(_mm_minpos_epu16(least)) as u16;
    Form::of(any(lowest), any(all), least, |low| {
        let (bit, three) = (_mm256_set1_epi16(1 << low), _mm256_set1_epi16(3 << low));
        let mut others = zero;
        for tile in Members(map) {
            let rows = rows(cell, start_of(tile));
            for first in 0..4 {
                let magnitudes = _mm256_abs_epi16(two_rows(rows, first));
                let with_bit = _mm256_and_si256(magnitudes, bit);
                others = _mm256_or_si256(others, _mm256_andnot_si256(_mm256_cmpeq_epi16(magnitudes, three), with_bit));
            }
        }
        any(others) == 0
    })
}

/// The same 16 bytes in both halves.
#[inline]
#[target_feature(enable = "avx2")]
fn twice(half: &[u8; 16]) -> __m256i {
    // SAFETY: 16 bytes.
    _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(half.as_ptr().cast()) })
}

#[inline]
#[target_feature(enable = "avx2")]
fn halves(first: &[u8; 16], second: &[u8; 16]) -> __m256i {
    // SAFETY: 16 bytes each.
    unsafe { _mm256_loadu2_m128i(second.as_ptr().cast(), first.as_ptr().cast()) }
}

/// The byte of each group of a shape in the lanes of 8 bytes: shape 0 first.
#[inline]
#[target_feature(enable = "avx2")]
fn of_shape(shapes: __m256i, shape: usize) -> u64 {
    // SAFETY: as many bytes.
    let shapes = unsafe { std::mem::transmute::<__m256i, [u64; SHAPES]>(shapes) };
    shapes[shape]
}

/// What a tile is in the shape that is the shortest one for it, and this shape.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn look_at<const LARGE: bool>(rows: &Rows, form: &Form) -> (Tile<Numbers>, usize) {
    let zero = _mm256_setzero_si256();
    let (one, four_bits) = (_mm256_set1_epi8(1), _mm256_set1_epi8(15));
    let (add, times) = (_mm256_set1_epi16(form.add), _mm256_set1_epi16(form.times));
    let samples = [two_rows(rows, 0), two_rows(rows, 1), two_rows(rows, 2), two_rows(rows, 3)];
    let numbers = each(samples, |samples| {
        _mm256_mulhrs_epi16(_mm256_add_epi16(_mm256_abs_epi16(samples), add), times)
    });

    // how many bits each number has
    let length = |bytes: __m256i, below: usize| {
        let low = _mm256_shuffle_epi8(twice(&LENGTHS[below]), _mm256_and_si256(bytes, four_bits));
        let high = _mm256_and_si256(_mm256_srli_epi16::<4>(bytes), four_bits);
        _mm256_max_epu8(low, _mm256_shuffle_epi8(twice(&LENGTHS[below + 1]), high))
    };
    let (low, high, lengths);
    if LARGE {
        let [first, second, third, last] = each(numbers, |numbers| _mm256_and_si256(numbers, _mm256_set1_epi16(255)));
        low = [_mm256_packus_epi16(first, second), _mm256_packus_epi16(third, last)];
        let [first, second, third, last] = each(numbers, |numbers| _mm256_srli_epi16::<8>(numbers));
        high = [_mm256_packus_epi16(first, second), _mm256_packus_epi16(third, last)];
        lengths = [
            _mm256_max_epu8(length(low[0], 0), length(high[0], 2)),
            _mm256_max_epu8(length(low[1], 0), length(high[1], 2)),
        ];
    } else {
        let [first, second, third, last] = numbers;
        low = [_mm256_packus_epi16(first, second), _mm256_packus_epi16(third, last)];
        high = [zero; 2];
        lengths = each(low, |low| length(low, 0));
    }

    // the signs of those that are not zero
    let mask = |[first, second]: Bytes| {
        let (first, second) = (_mm256_movemask_epi8(first) as u32, _mm256_movemask_epi8(second) as u32);
        u64::from(first) << 32 | u64::from(second)
    };
    let filled = !mask(each(lengths, |lengths| _mm256_cmpeq_epi8(lengths, zero)));
    let below_zero = mask([
        _mm256_packs_epi16(samples[0], samples[1]),
        _mm256_packs_epi16(samples[2], samples[3]),
    ]);
    let signs = _pext_u64(below_zero, filled);

    // For each sample the width of its group, in the four shapes: the largest of four beside each other, then of two such; the same
    // upright, where one register is enough for both halves of the tile.
    let four = each(lengths, |lengths| {
        let two = _mm256_max_epu8(lengths, _mm256_srli_epi16::<8>(lengths));
        let four = _mm256_max_epu8(two, _mm256_srli_epi32::<16>(two));
        _mm256_shuffle_epi8(four, twice(&[0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12]))
    });
    let row = each(four, |four| _mm256_max_epu8(four, _mm256_shuffle_epi32::<0b10_11_00_01>(four)));
    let wide = each(four, |four| _mm256_max_epu8(four, _mm256_shuffle_epi32::<0b01_00_11_10>(four)));
    let four = _mm256_max_epu8(lengths[0], lengths[1]);
    let four = _mm256_max_epu8(four, _mm256_shuffle_epi32::<0b01_00_11_10>(four));
    let beside = _mm256_shuffle_epi8(four, twice(&[1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14]));
    let tall = _mm256_max_epu8(four, beside);
    let column = _mm256_max_epu8(four, _mm256_permute4x64_epi64::<0b01_00_11_10>(four));

    // The top planes: the samples that are as wide as their group, each its bit. Groups 0 to 3, then 4 to 7, in four bytes each, in two
    // for the second shape, in one for the last one.
    let top = |half: usize, widths: __m256i, bits: __m256i| _mm256_and_si256(_mm256_cmpeq_epi8(lengths[half], widths), bits);
    let bits = twice(&[1, 2, 4, 8, 1, 2, 4, 8, 16, 32, 64, 128, 16, 32, 64, 128]);
    let (first, second) = (top(0, wide[0], bits), top(1, wide[1], bits));
    let planes = _mm256_or_si256(_mm256_unpacklo_epi64(first, second), _mm256_unpackhi_epi64(first, second));
    let wide_planes = _mm256_madd_epi16(_mm256_maddubs_epi16(planes, one), _mm256_set1_epi16(1));
    let first = top(0, tall, twice(&[1, 2, 1, 2, 1, 2, 1, 2, 4, 8, 4, 8, 4, 8, 4, 8]));
    let second = top(
        1,
        tall,
        twice(&[16, 32, 16, 32, 16, 32, 16, 32, 64, 128, 64, 128, 64, 128, 64, 128]),
    );
    let planes = _mm256_or_si256(first, second);
    let planes = _mm256_or_si256(planes, _mm256_shuffle_epi32::<0b01_00_11_10>(planes));
    let tall_planes = _mm256_maddubs_epi16(planes, one);
    let bits = _mm256_set1_epi64x(0x8040_2010_0804_0201_u64 as i64);
    let row_planes = _mm256_packus_epi32(
        _mm256_sad_epu8(top(0, row[0], bits), zero),
        _mm256_sad_epu8(top(1, row[1], bits), zero),
    );
    let of_rows = |[a, b, c, d]: [u64; 4]| _mm256_setr_epi64x((a * ONES) as i64, (b * ONES) as i64, (c * ONES) as i64, (d * ONES) as i64);
    let first = top(0, column, of_rows([1, 4, 2, 8]));
    let second = top(1, column, of_rows([16, 64, 32, 128]));
    let planes = _mm256_or_si256(first, second);
    let planes = _mm256_or_si256(planes, _mm256_shuffle_epi32::<0b01_00_11_10>(planes));
    let column_planes = _mm256_or_si256(planes, _mm256_permute4x64_epi64::<0b01_00_11_10>(planes));

    // both by shape, 8 groups each
    let by_shape = |groups: __m256i, column: __m256i| {
        let groups = _mm256_permutevar8x32_epi32(groups, _mm256_setr_epi32(0, 4, 2, 6, 1, 5, 3, 7));
        _mm256_blend_epi32::<0b1100_0000>(groups, column)
    };
    let planes = _mm256_packus_epi16(_mm256_packus_epi32(wide_planes, row_planes), tall_planes);
    let planes = by_shape(planes, column_planes);
    let rows = _mm256_shuffle_ps::<0b10_00_10_00>(_mm256_castsi256_ps(row[0]), _mm256_castsi256_ps(row[1]));
    let wide_and_rows = _mm256_blend_epi16::<0b1010_1010>(_mm256_unpacklo_epi64(wide[0], wide[1]), _mm256_castps_si256(rows));
    let none = 0x80;
    let to_first = twice(&[0, 4, 8, 12, 2, 6, 10, 14, none, none, none, none, none, none, none, none]);
    let to_second = twice(&[none, none, none, none, none, none, none, none, 0, 2, 4, 6, none, none, none, none]);
    let widths = _mm256_or_si256(_mm256_shuffle_epi8(wide_and_rows, to_first), _mm256_shuffle_epi8(tall, to_second));
    let widths = by_shape(widths, column);

    // which one of the usual planes each top plane is, if it is one of them (in two halves: shapes 0 and 1, then 2 and 3)
    let by_low = _mm256_shuffle_epi8(halves(&BY_LOW[0], &BY_LOW[1]), _mm256_and_si256(planes, four_bits));
    let high_bits = _mm256_and_si256(_mm256_srli_epi16::<4>(planes), four_bits);
    let which = _mm256_xor_si256(by_low, _mm256_shuffle_epi8(halves(&BY_HIGH[0], &BY_HIGH[1]), high_bits));
    let back = _mm256_blend_epi32::<0b1100_1100>(
        _mm256_shuffle_epi8(halves(&USUAL[0], &USUAL[2]), which),
        _mm256_shuffle_epi8(halves(&USUAL[1], &USUAL[3]), which),
    );
    let usual = _mm256_andnot_si256(_mm256_cmpeq_epi8(widths, zero), _mm256_cmpeq_epi8(back, planes));

    // the bits of each group of each shape: 1 + 8 * width if it holds something, 4 less for a usual plane
    let cost = _mm256_add_epi8(_mm256_slli_epi16::<3>(widths), _mm256_min_epu8(widths, one));
    let cost = _mm256_add_epi8(cost, _mm256_and_si256(usual, _mm256_set1_epi8(-4)));
    let least = _mm256_min_epu8(widths, _mm256_srli_epi64::<32>(widths));
    let least = _mm256_min_epu8(least, _mm256_srli_epi64::<16>(least));
    let least = _mm256_min_epu8(least, _mm256_srli_epi64::<8>(least));
    // 15 less the largest width, which is the same in every shape
    let lacks = _mm_xor_si128(_mm256_castsi256_si128(column), _mm256_castsi256_si128(four_bits));
    let lacks = _mm_minpos_epu16(_mm_min_epu8(lacks, _mm_srli_epi16::<8>(lacks)));
    // 8 times the span
    let spans = _mm256_shuffle_epi8(twice(&SPANS), _mm256_add_epi8(least, _mm256_broadcastb_epi8(lacks)));
    let spans = _mm256_and_si256(spans, _mm256_set1_epi64x(255));
    let cost = _mm256_add_epi64(_mm256_sad_epu8(cost, zero), spans);
    // the first one of the shortest ones
    let cost = _mm_packus_epi32(_mm256_castsi256_si128(cost), _mm256_extracti128_si256::<1>(cost));
    let cost = _mm_or_si128(cost, _mm_set1_epi32(0xFFFF_0000_u32 as i32));
    let shape = (_mm_cvtsi128_si32(_mm_minpos_epu16(cost)) as usize >> 17) % SHAPES;
    let which = _mm256_or_si256(which, _mm256_andnot_si256(usual, _mm256_set1_epi8(-128)));
    let tile = Tile {
        numbers: [low, high],
        signs,
        signed: filled.count_ones(),
        widest: 15 - _mm_cvtsi128_si32(lacks) as u8,
        span: of_shape(spans, shape) as u8 / 8,
        widths: of_shape(widths, shape),
        planes: of_shape(which, shape),
        kept: [0; 8],
        ends: [0; 8],
    };
    (tile, shape)
}

/// What the head of a tile says.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn head(tile: &Tile<Numbers>) -> Head {
    let filled = (tile.widths + 0x7F * ONES) & (ONES << 7);
    let usual = !tile.planes & (ONES << 7);
    Head {
        less: _pext_u64(tile.less(), ONES * ((1 << (tile.span % 8)) - 1)),
        flags: _pext_u64(usual, filled),
        flagged: filled.count_ones(),
        planes: _pext_u64(tile.planes, (usual >> 3) - (usual >> 7)),
        usual: usual.count_ones(),
        is_usual: usual >> 7,
    }
}

/// The numbers of the tiles of one shape, and their signs.
#[inline]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn write_shape<'o, 'r, const SHAPE: usize, const LARGE: bool>(
    tiles: &[Tile<Numbers>],
    list: u64,
    mut groups: Groups<'o, 'r>,
) -> Groups<'o, 'r> {
    const { assert!(SHAPE < SHAPES) }
    /// The bits of 8 bytes that numbers of so many bits have: below 8 bits, and above. (15 bits at most; any byte has its place, so that
    /// none has to be checked.)
    static LOW: [u64; 256] = masks(0);
    static HIGH: [u64; 256] = masks(8);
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
            to[start..start + 8].copy_from_slice(&_pext_u64(low[place[group]], LOW[usize::from(kept)]).to_le_bytes());
            if LARGE {
                let start = start + usize::from(kept.min(8));
                to[start..start + 8].copy_from_slice(&_pext_u64(high[place[group]], HIGH[usize::from(kept)]).to_le_bytes());
            }
        }
    }
    groups
}

/// The bits from `first` on, 8 at most, of numbers of 0 to 15 bits: in 8 bytes.
const fn masks(first: usize) -> [u64; 256] {
    let mut masks = [0; 256];
    let mut bits = first + 1;
    while bits < 16 {
        masks[bits] = if bits - first < 8 {
            ONES * ((1 << (bits - first)) - 1)
        } else {
            u64::MAX
        };
        bits += 1;
    }
    masks
}

/// The samples of a tile group after group, in the order of [`PLACES`].
#[inline]
#[target_feature(enable = "avx2")]
fn by_group<const SHAPE: usize>([first, second]: Bytes) -> Bytes {
    match SHAPE {
        0 => each([first, second], |rows| _mm256_shuffle_epi32::<0b11_01_10_00>(rows)),
        1 => {
            let by_two = twice(&[0, 1, 8, 9, 2, 3, 10, 11, 4, 5, 12, 13, 6, 7, 14, 15]);
            let [first, second] = each([first, second], |rows| _mm256_shuffle_epi8(rows, by_two));
            [_mm256_unpacklo_epi32(first, second), _mm256_unpackhi_epi32(first, second)]
        }
        2 => [first, second],
        _ => {
            // rows 0 to 3, 4 to 7; then 0 with 4, 2 with 6, 1 with 5, 3 with 7
            let upper = _mm256_permute2x128_si256::<0x20>(first, second);
            let lower = _mm256_permute2x128_si256::<0x31>(first, second);
            let (low, high) = (_mm256_unpacklo_epi8(upper, lower), _mm256_unpackhi_epi8(upper, lower));
            let by_column = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
            [
                _mm256_permutevar8x32_epi32(_mm256_unpacklo_epi16(low, high), by_column),
                _mm256_permutevar8x32_epi32(_mm256_unpackhi_epi16(low, high), by_column),
            ]
        }
    }
}
