//! Writing with NEON: the steps of the AVX2 way, 16 samples at a time.

use super::super::TILES;
use super::super::lanes::ONES;
use super::super::layout::{Members, Rows, first_bytes, row, rows, start_of};
use super::super::lookups::{BITS, BY_HIGH, BY_LOW, COUNTS, TO_FRONT};
use super::super::neon::{ONE_EACH, first_eight, load, load_words, sums_of_eight, sums_of_four, twice};
use super::super::tables::{SHAPES, USUAL};
use super::vectors::Form;
use super::{DownRoom, Groups, Head, Heads, Tile, plain, start_block};
use crate::block::Cell;
use crate::neon::*;
use crate::processor::each;
use std::mem::MaybeUninit;

/// Rows 0 and 1 of a tile, then 2 and 3, 4 and 5, 6 and 7, a byte a sample.
type Bytes = [uint8x16_t; 4];

/// The low bytes of the numbers of a tile, and the high ones, when the block has any.
type Numbers = [Bytes; 2];

/// See [`super::super::write()`].
pub fn write(cell: &Cell, map: u64, out: &mut Vec<u8>) -> bool {
    match form_of(cell, map) {
        Some(form) if form.is_large => write_form::<true>(cell, map, &form, out),
        Some(form) => write_form::<false>(cell, map, &form, out),
        None => return plain::write(cell, map, out),
    }
    true
}

/// `LARGE`: numbers may have more than 8 bits.
#[inline(always)]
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

#[inline(always)]
fn one_row(rows: &Rows, number: usize) -> int16x8_t {
    // SAFETY: the processor has NEON; 16 bytes.
    unsafe { cast(vld1q_u8(row(rows, number).as_ptr().cast())) }
}

/// The bits of the 8 lanes, together.
#[inline(always)]
fn any(lanes: uint8x16_t) -> u16 {
    // SAFETY: the processor has NEON.
    let lanes = first_eight(unsafe { vorrq_u8(lanes, vextq_u8::<8>(lanes, lanes)) });
    let lanes = lanes | lanes >> 32;
    (lanes | lanes >> 16) as u16
}

/// See [`Form::of`].
#[inline(always)]
fn form_of(cell: &Cell, map: u64) -> Option<Form> {
    // SAFETY: the processor has NEON.
    let magnitudes = |rows: &Rows, number: usize| -> uint8x16_t { unsafe { cast(vabsq_s16(one_row(rows, number))) } };
    let zero = twice(0);
    let less_one = load_words(&[u16::MAX; 8]);
    let (mut lowest, mut all, mut least) = (zero, zero, less_one);
    for tile in Members(map) {
        let rows = rows(cell, start_of(tile));
        for number in 0..8 {
            let magnitudes = magnitudes(rows, number);
            // SAFETY: the same.
            unsafe {
                let less = vaddq_u16(cast(magnitudes), less_one);
                lowest = vorrq_u8(lowest, vbicq_u8(magnitudes, cast(less)));
                all = vorrq_u8(all, magnitudes);
                least = vminq_u16(least, less);
            }
        }
    }
    // SAFETY: the same.
    let least = unsafe { vminvq_u16(least) };
    Form::of(any(lowest), any(all), least, |low| {
        let (bit, three) = (load_words(&[1 << low; 8]), load_words(&[3 << low; 8]));
        let mut others = zero;
        for tile in Members(map) {
            let rows = rows(cell, start_of(tile));
            for number in 0..8 {
                let magnitudes = magnitudes(rows, number);
                // SAFETY: the same.
                unsafe {
                    let with_bit = vandq_u8(magnitudes, cast(bit));
                    let are_threes = vceqq_u16(cast(magnitudes), three);
                    others = vorrq_u8(others, vbicq_u8(with_bit, cast(are_threes)));
                }
            }
        }
        any(others) == 0
    })
}

/// For each pair of rows, the group of a shape that each sample is in. Shape 1 comes after the 8 groups of shape 0.
const fn groups_of(shape: usize) -> [[u8; 16]; 4] {
    let mut groups = [[0; 16]; 4];
    let mut i = 0;
    while i < 64 {
        let (row, column) = (i / 8, i % 8);
        groups[i / 16][i % 16] = match shape {
            0 => row / 2 * 2 + column / 4,
            1 => 8 + row / 4 * 4 + column / 2,
            _ => row,
        } as u8;
        i += 1;
    }
    groups
}
const WIDE: [[u8; 16]; 4] = groups_of(0);
const TALL: [[u8; 16]; 4] = groups_of(1);
const ROW: [[u8; 16]; 4] = groups_of(2);

/// The bit of each sample in the top plane of its group: in two rows for the first shape; then for each of 8 columns, in the even rows of a
/// half or of a tile, and in the odd ones.
const WIDE_BITS: [u8; 16] = [1, 2, 4, 8, 1, 2, 4, 8, 16, 32, 64, 128, 16, 32, 64, 128];
const TALL_BITS: [u8; 16] = [
    0x11, 0x22, 0x11, 0x22, 0x11, 0x22, 0x11, 0x22, 0x44, 0x88, 0x44, 0x88, 0x44, 0x88, 0x44, 0x88,
];
const COLUMN_BITS: [u8; 16] = [
    0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
];

/// 8 times the span of a tile, by its largest difference.
const SPANS: [u8; 16] = [8, 8, 16, 16, 24, 24, 24, 24, 32, 32, 32, 32, 32, 32, 32, 32];

/// What a tile is in the shape that is the shortest one for it, and this shape.
#[inline(always)]
fn look_at<const LARGE: bool>(rows: &Rows, form: &Form) -> (Tile<Numbers>, usize) {
    let zero = twice(0);
    let one_each = twice(first_eight(load(&ONE_EACH)));
    // SAFETY: the processor has NEON.
    unsafe {
        let (add, times) = (vdupq_n_s16(form.add), vdupq_n_s16(form.times));
        let bits = vdupq_n_u8(if LARGE { 16 } else { 8 });
        // the numbers, how many of `bits` each does without, and which samples are below zero
        let (mut low, mut high, mut lacks, mut below_zero) = ([zero; 4], [zero; 4], [zero; 4], [zero; 4]);
        for pair in 0..4 {
            let samples = [one_row(rows, 2 * pair), one_row(rows, 2 * pair + 1)];
            let [a, b] = each(samples, |samples| vqrdmulhq_s16(vaddq_s16(vabsq_s16(samples), add), times));
            low[pair] = vuzp1q_u8(cast(a), cast(b));
            lacks[pair] = if LARGE {
                high[pair] = vuzp2q_u8(cast(a), cast(b));
                vuzp1q_u8(cast(vclzq_u16(cast(a))), cast(vclzq_u16(cast(b))))
            } else {
                vclzq_u8(low[pair])
            };
            below_zero[pair] = vcltzq_s8(cast(vuzp2q_u8(cast(samples[0]), cast(samples[1]))));
        }

        // the signs of those that are not zero, together: first those of each row
        let set_of = |pair: usize| vandq_u8(vcltq_u8(lacks[pair], bits), one_each);
        // (those of rows 2, 3, 6 and 7 are the lowest)
        let sets = sums_of_eight([set_of(1), set_of(3), set_of(0), set_of(2)]);
        let set = first_eight(sets);
        let of_row = |place: usize| cast(load_words(&BITS[(set >> (8 * place)) as usize % 256]));
        let signs_of = |pair: usize, place: usize| vandq_u8(below_zero[pair], vuzp1q_u8(of_row(place), of_row(place + 1)));
        let signs = sums_of_eight([signs_of(1, 0), signs_of(3, 2), signs_of(0, 4), signs_of(2, 6)]);
        let (signs, signed) = side_by_side(signs, vcntq_u8(sets));

        // What each group does without in the four shapes: the least of four beside each other, then of two such, beside or below; the same
        // upright.
        let [a, b, c, d] = lacks;
        let fours = vpminq_u8(vpminq_u8(a, b), vpminq_u8(c, d));
        let (upper, lower) = (vminq_u8(a, b), vminq_u8(c, d));
        let columns = vminq_u8(
            cast(vzip1q_u64(cast(upper), cast(lower))),
            cast(vzip2q_u64(cast(upper), cast(lower))),
        );
        let wide = vminq_u8(
            cast(vuzp1q_u16(cast(fours), cast(fours))),
            cast(vuzp2q_u16(cast(fours), cast(fours))),
        );
        let column = vminq_u8(columns, vextq_u8::<8>(columns, columns));
        let least = by_shape(wide, vpminq_u8(fours, columns), column);

        // the top planes: the samples that are as wide as their group, each its bit
        let tops = |pair: usize, shapes: usize, groups: &[u8; 16]| vceqq_u8(lacks[pair], vqtbl1q_u8(least[shapes], load(groups)));
        let wide_tops = |pair: usize| vandq_u8(tops(pair, 0, &WIDE[pair]), load(&WIDE_BITS));
        let wide = sums_of_four([wide_tops(0), wide_tops(1), wide_tops(2), wide_tops(3)]);
        let row_tops = |pair: usize| vandq_u8(tops(pair, 1, &ROW[pair]), one_each);
        let row = sums_of_four([row_tops(0), row_tops(1), row_tops(2), row_tops(3)]);
        // (upright, rows are put on each other: some bits of a byte from one, the others from another one)
        let of_both = |bits: u8, first: uint8x16_t, second: uint8x16_t| vbslq_u8(vdupq_n_u8(bits), first, second);
        let tall_tops = |pair: usize| {
            let both = of_both(0x0F, tops(pair, 0, &TALL[pair]), tops(pair + 1, 0, &TALL[pair]));
            cast(vandq_u8(both, load(&TALL_BITS)))
        };
        let tall = vpaddq_u64(tall_tops(0), tall_tops(2));
        let column_tops = |pair: usize| of_both(0x0F, vceqq_u8(lacks[pair], column), vceqq_u8(lacks[pair + 1], column));
        let column = cast(vandq_u8(of_both(0x55, column_tops(0), column_tops(2)), load(&COLUMN_BITS)));
        let planes = by_shape(
            cast(vpaddq_u16(cast(wide), cast(wide))),
            vpaddq_u8(row, cast(tall)),
            cast(vpaddq_u64(column, column)),
        );

        let widths = each(least, |lacks| vsubq_u8(bits, lacks));
        // for two shapes: which one of the usual planes each top plane is, and what the groups take
        let shapes = |two: usize| {
            let (planes, widths) = (planes[two], widths[two]);
            let by_low = vqtbl1q_u8(load(&BY_LOW[two]), vandq_u8(planes, vdupq_n_u8(15)));
            let which = veorq_u8(by_low, vqtbl1q_u8(load(&BY_HIGH[two]), vshrq_n_u8::<4>(planes)));
            let both = uint8x16x2_t(load(&USUAL[2 * two]), load(&USUAL[2 * two + 1]));
            let back = vqtbl2q_u8(both, vorrq_u8(which, cast(vzip1q_u64(cast(zero), cast(vdupq_n_u8(16))))));
            let filled = vtstq_u8(widths, widths);
            let usual = vandq_u8(vceqq_u8(back, planes), filled);
            // the bits of each group: 1 + 8 * width if it holds something, 4 less for a usual plane
            let cost = vsubq_u8(vshlq_n_u8::<3>(widths), filled);
            let cost = vsubq_u8(cost, vandq_u8(usual, vdupq_n_u8(4)));
            (vorrq_u8(which, vbicq_u8(vdupq_n_u8(0x80), usual)), vpaddlq_u8(cost))
        };
        let ((which_first, cost_first), (which_last, cost_last)) = (shapes(0), shapes(1));
        let cost = vpaddq_u16(cost_first, cost_last);
        let cost = vpaddq_u16(cost, cost);
        // the largest difference of each shape. The largest width is the same in all of them.
        let most = vpmaxq_u8(least[0], least[1]);
        let most = vpmaxq_u8(most, most);
        let fewest = vminvq_u8(least[0]);
        let spans = vqtbl1q_u8(load(&SPANS), vsubq_u8(vpmaxq_u8(most, most), vdupq_n_u8(fewest)));
        let cost = vaddq_u16(cost, cast(vzip1q_u8(spans, zero)));
        // the first one of the shortest ones: its number is below its cost
        let shape = usize::from(vminvq_u16(vsliq_n_u16::<2>(load_words(&[0, 1, 2, 3, 0, 1, 2, 3]), cost))) % SHAPES;
        let tile = Tile {
            numbers: [low, high],
            signs,
            signed,
            widest: (if LARGE { 16 } else { 8 }) - fewest,
            span: (first_eight(spans) >> (8 * shape)) as u8 / 8,
            widths: of_shape(widths, shape),
            planes: of_shape([which_first, which_last], shape),
            kept: [0; 8],
            ends: [0; 8],
        };
        (tile, shape)
    }
}

/// The groups of the shapes, 8 bytes for each: shapes 0 and 1, then 2 and 3. They come as shape 0, twice, shapes 2 and 1, and shape 3.
#[inline(always)]
fn by_shape(wide: uint8x16_t, row_and_tall: uint8x16_t, column: uint8x16_t) -> [uint8x16_t; 2] {
    // SAFETY: the processor has NEON.
    unsafe {
        [
            cast(vzip2q_u64(cast(wide), cast(row_and_tall))),
            cast(vzip1q_u64(cast(row_and_tall), cast(column))),
        ]
    }
}

/// The byte of each group of a shape, out of those of all shapes.
#[inline(always)]
fn of_shape(shapes: [uint8x16_t; 2], shape: usize) -> u64 {
    // SAFETY: as many bytes.
    let shapes = unsafe { std::mem::transmute::<[uint8x16_t; 2], [u64; SHAPES]>(shapes) };
    shapes[shape]
}

/// The bits of the first eight bytes side by side, of each as many as the byte of `counts` says, the lowest ones: the others are 0. And how
/// many they are.
#[inline(always)]
fn side_by_side(bits: uint8x16_t, counts: uint8x16_t) -> (u64, u32) {
    // SAFETY: the processor has NEON.
    unsafe {
        // Two bytes, then two such, then all: the second half goes up by as many bits as the first one has. (Of a count, a shift sees the
        // lowest byte only.)
        let first = vandq_u8(bits, cast(vdupq_n_u16(0xFF)));
        let second = vshlq_u16(vshrq_n_u16::<8>(cast(bits)), cast(counts));
        let (bits, counts) = (vorrq_u8(first, cast(second)), vpaddlq_u8(counts));
        let first = vandq_u8(bits, cast(vdupq_n_u32(0xFFFF)));
        let second = vshlq_u32(vshrq_n_u32::<16>(cast(bits)), cast(counts));
        let (bits, counts) = (vorrq_u8(first, cast(second)), vpaddlq_u16(counts));
        let first = vandq_u8(bits, cast(vdupq_n_u64(0xFFFF_FFFF)));
        let second = vshlq_u64(vshrq_n_u64::<32>(cast(bits)), cast(counts));
        let (bits, counts) = (vorrq_u8(first, cast(second)), vpaddlq_u32(counts));
        (first_eight(bits), first_eight(cast(counts)) as u32)
    }
}

/// What the head of a tile says.
#[inline(always)]
fn head(tile: &Tile<Numbers>) -> Head {
    let (widths, planes, one_each) = (twice(tile.widths), twice(tile.planes), load(&ONE_EACH));
    // SAFETY: the processor has NEON.
    unsafe {
        let filled = usize::from(vaddvq_u8(vandq_u8(vtstq_u8(widths, widths), one_each)));
        let is_usual = vcgezq_s8(cast(planes));
        let usual = usize::from(vaddvq_u8(vandq_u8(is_usual, one_each)));
        // those of a set brought together: the flags, and 4 bits for each usual plane
        let of_filled = vuzp1q_u8(cast(load_words(&BITS[filled])), twice(0));
        let flags = vaddvq_u8(vandq_u8(is_usual, of_filled));
        let which = vqtbl1q_u8(planes, twice(u64::from_le_bytes(TO_FRONT[usual])));
        let which = vorrq_u8(which, cast(vshrq_n_u16::<4>(cast(which))));
        Head {
            less: pack(twice(tile.less()), tile.span),
            flags: flags.into(),
            flagged: COUNTS[filled].into(),
            planes: first_eight(vuzp1q_u8(which, which)) % (1 << 32),
            usual: COUNTS[usual].into(),
            is_usual: !tile.planes >> 7 & ONES,
        }
    }
}

/// The numbers of the tiles of one shape, and their signs.
#[inline(always)]
fn write_shape<'o, 'r, const SHAPE: usize, const LARGE: bool>(
    tiles: &[Tile<Numbers>],
    list: u64,
    mut groups: Groups<'o, 'r>,
) -> Groups<'o, 'r> {
    const { assert!(SHAPE < SHAPES) }
    for i in Members(list) {
        let tile = &tiles[i];
        let low = by_group::<SHAPE>(tile.numbers[0]);
        let high = if LARGE { by_group::<SHAPE>(tile.numbers[1]) } else { low };
        let to = groups.next(tile);
        let mut put = |group: usize| {
            let (kept, start) = tile.group(group);
            // SAFETY: the processor has NEON.
            let of_group = |two: &[uint8x16_t; 4]| unsafe {
                let two = two[group / 2];
                if group.is_multiple_of(2) { two } else { vextq_u8::<8>(two, two) }
            };
            let low = pack(of_group(&low), if LARGE { kept.min(8) } else { kept });
            to[start..start + 8].copy_from_slice(&low.to_le_bytes());
            if LARGE {
                let start = start + usize::from(kept.min(8));
                to[start..start + 8].copy_from_slice(&pack(of_group(&high), kept.max(8) - 8).to_le_bytes());
            }
        };
        put(0);
        put(1);
        put(2);
        put(3);
        put(4);
        put(5);
        put(6);
        put(7);
    }
    groups
}

/// By how many bits, 8 at most, each of 8 numbers has: what brings them side by side. The upper half of two of them, of four, then of all
/// comes down next to the lower one: what goes away is that half, times this.
#[repr(C, align(64))]
struct Pack {
    /// These bits, in a byte.
    keep: [u8; 16],
    two: [u16; 8],
    four: [u32; 4],
    all: [u32; 4],
}

static PACK: [Pack; 16] = {
    let mut pack = [const {
        Pack {
            keep: [0; 16],
            two: [0; 8],
            four: [0; 4],
            all: [0; 4],
        }
    }; 16];
    let mut bits = 0;
    while bits <= 8 {
        pack[bits] = Pack {
            keep: [(0xFF_u16 >> (8 - bits)) as u8; 16],
            two: [(1 << 8) - (1 << bits); 8],
            four: [(1 << 16) - (1 << (2 * bits)); 4],
            all: [((1_u64 << 32) - (1 << (4 * bits))) as u32; 4],
        };
        bits += 1;
    }
    pack
};

/// The lowest `kept` bits, 8 at most, of each of the first eight bytes, side by side.
#[inline(always)]
fn pack(bytes: uint8x16_t, kept: u8) -> u64 {
    let by = &PACK[usize::from(kept % 16)];
    // SAFETY: the processor has NEON; 16 bytes.
    unsafe {
        let words = |words: &[u32; 4]| cast(vld1q_u8(words.as_ptr().cast()));
        let one = cast(vandq_u8(bytes, load(&by.keep)));
        let two = cast(vmlsq_u16(one, vshrq_n_u16::<8>(one), load_words(&by.two)));
        let four = vmlsq_u32(two, vshrq_n_u32::<16>(two), words(&by.four));
        let all = vmlsl_high_u32(cast(four), vzip1q_u32(four, four), words(&by.all));
        first_eight(cast(all))
    }
}

/// The samples of a tile group after group, two of these a register: `tables::PLACE`.
#[inline(always)]
fn by_group<const SHAPE: usize>(rows: Bytes) -> Bytes {
    // SAFETY: the processor has NEON.
    unsafe {
        match SHAPE {
            0 => each(rows, |rows| {
                vqtbl1q_u8(rows, load(&[0, 1, 2, 3, 8, 9, 10, 11, 4, 5, 6, 7, 12, 13, 14, 15]))
            }),
            1 => {
                let [a, b, c, d] = rows;
                let first = load(&[0, 1, 8, 9, 16, 17, 24, 25, 2, 3, 10, 11, 18, 19, 26, 27]);
                let second = load(&[4, 5, 12, 13, 20, 21, 28, 29, 6, 7, 14, 15, 22, 23, 30, 31]);
                let (upper, lower) = (uint8x16x2_t(a, b), uint8x16x2_t(c, d));
                [
                    vqtbl2q_u8(upper, first),
                    vqtbl2q_u8(upper, second),
                    vqtbl2q_u8(lower, first),
                    vqtbl2q_u8(lower, second),
                ]
            }
            2 => rows,
            _ => {
                // rows 0 with 4, 1 with 5, 2 with 6, 3 with 7
                let [a, c, b, d] = rows;
                let (first, second) = (cast(vzip1q_u8(a, b)), cast(vzip2q_u8(a, b)));
                let (third, last) = (cast(vzip1q_u8(c, d)), cast(vzip2q_u8(c, d)));
                let (low, high) = (cast(vzip1q_u16(first, second)), cast(vzip2q_u16(first, second)));
                let (next_low, next_high) = (cast(vzip1q_u16(third, last)), cast(vzip2q_u16(third, last)));
                [
                    cast(vzip1q_u32(low, next_low)),
                    cast(vzip2q_u32(low, next_low)),
                    cast(vzip1q_u32(high, next_high)),
                    cast(vzip2q_u32(high, next_high)),
                ]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::layout::{row_mut, rows_mut};
    use super::super::super::tests::block;
    use super::*;
    use crate::witness::blocks::Dice;

    /// (A block of another form, or of none, would only be written more slowly, or take more room.)
    #[test]
    fn the_form_is_that_of_the_samples_one_by_one() {
        let mut dice = Dice::new(0xF0);
        let mut seen = [0; 4];
        for round in 0..12_000 {
            // blocks of each form and of none; one with a sample or two that are not of its form; one of a single sample
            let kind = round % 6;
            let (mut cell, map, _) = block(&mut dice, [0, 1, 2, 3, 1, 0][kind]);
            if kind > 3 {
                let magnitudes = all_magnitudes(&cell, map).fold(0, |any, magnitude| any | magnitude);
                let other = 5 << (magnitudes.trailing_zeros() % 12);
                let x = dice.below(8);
                if kind == 5 {
                    Members(map).for_each(|tile| (0..8).for_each(|number| row_mut(rows_mut(&mut cell, start_of(tile)), number).fill(0)));
                }
                for _ in 0..if kind == 5 { 1 } else { 1 + dice.below(2) } {
                    let tile = Members(map).nth(dice.below(map.count_ones() as usize)).unwrap_or(0);
                    let sample = if kind == 5 { 1 << dice.below(15) } else { other };
                    row_mut(rows_mut(&mut cell, start_of(tile)), dice.below(8))[x] = sample;
                }
            }
            let any = |of: fn(u16) -> u16| all_magnitudes(&cell, map).fold(0, |any, magnitude| any | of(magnitude));
            let least = all_magnitudes(&cell, map).map(|magnitude| magnitude.wrapping_sub(1)).min();
            let expected = Form::of(any(u16::isolate_lowest_one), any(|m| m), least.unwrap_or(u16::MAX), |low| {
                all_magnitudes(&cell, map).all(|magnitude| magnitude >> low & 1 == 0 || magnitude == 3 << low)
            });
            let all_of = |form: Form| (form.form, form.low, form.add, form.times, form.is_large);
            seen[expected.as_ref().map_or(3, |form| form.form.into())] += 1;
            assert_eq!(form_of(&cell, map).map(all_of), expected.map(all_of), "round {round}");
        }
        assert!(seen.iter().all(|times| *times > 500), "{seen:?}");
    }

    fn all_magnitudes(cell: &Cell, map: u64) -> impl Iterator<Item = u16> {
        let rows = Members(map).flat_map(move |tile| (0..8).map(move |number| row(rows(cell, start_of(tile)), number)));
        rows.flatten().map(|sample| sample.unsigned_abs())
    }
}
