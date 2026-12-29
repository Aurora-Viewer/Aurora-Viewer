//! The partitions of sixteen blocks, all 128 of them or those that win most often.
//!
//! Twice the energy off the axis of a set of points of the plane is `T - |Z|`: T
//! is their energy, Z the sum of their squares as complex numbers, both about
//! their mean. So each texel is brought to the two strongest axes of its block
//! (what the third one holds hardly tells the partitions apart), and a subset
//! costs four additions of 16 bits and some twenty operations, for sixteen blocks
//! at once. The 320 subsets are 242 once the doubles are gone, and those are made
//! of 94 upper halves and 93 lower ones.

use std::mem::MaybeUninit;

use crate::{
    tables::subset,
    texels::{Sums, Texels},
    wide::{LOW_TWICE, Wide},
};

/// Some partitions, `TWO` in two and `THREE` in three, and their subsets, `N` of them, each once. They are gathered under the upper
/// half that they share, so that those halves need no place in memory: all of it has to stay in the nearest cache.
pub(crate) struct Subsets<const N: usize, const UPPER: usize, const LOWER: usize, const TWO: usize, const THREE: usize> {
    /// The texels of the halves, a bit each: a row in each half of the byte.
    upper: [u8; UPPER],
    lower: [u8; LOWER],
    /// Where the subsets of each upper half end.
    end: [u8; UPPER],
    /// Of each subset: its lower half, how many texels it has.
    subsets: [[u8; 2]; N],
    /// The number of each partition, in both halves of the i32; its subsets.
    pub(crate) two: [i32; TWO],
    in_two: [[u8; 2]; TWO],
    three: [i32; THREE],
    in_three: [[u8; 3]; THREE],
}
macro_rules! gathered {
    ($(#[$doc:meta])* $name:ident, $two:expr, $three:expr) => {
        $(#[$doc])*
        pub(crate) static $name: Subsets<
            { gathered::<320, 128, 128, { $two.len() }, { $three.len() }>(&$two, &$three).1[0] },
            { gathered::<320, 128, 128, { $two.len() }, { $three.len() }>(&$two, &$three).1[1] },
            { gathered::<320, 128, 128, { $two.len() }, { $three.len() }>(&$two, &$three).1[2] },
            { $two.len() },
            { $three.len() },
        > = gathered(&$two, &$three).0;
    };
}
gathered!(
    /// All of them.
    ALL,
    EVERY_ONE,
    EVERY_ONE
);
gathered!(
    /// All of those in two.
    IN_TWO,
    EVERY_ONE,
    NONE
);
gathered!(
    /// Those that a block most often gets at the first look, by what 10 000 opaque blocks lose with each: the sixteen of mode 0, and
    /// of the others the best that go with them. The rest hardly ever wins, by next to nothing.
    OPAQUE,
    [
        0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 25, 26, 27, 29, 32, 33, 35, 36, 41, 43, 47, 48, 51,
        55, 56, 60, 61, 62
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 19, 20, 21, 22, 23, 24, 25, 27, 30, 34, 35, 36, 40, 41, 45, 46, 47,
        48, 49, 51, 52, 53, 54, 55, 57, 58, 59, 60, 61, 62
    ]
);
gathered!(
    /// The same for blocks with an alpha, by what 70 000 of them lose. (Mode 7 alone has subsets for them: two.)
    WITH_ALPHA,
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 29, 32, 33, 35, 36, 38, 44, 45,
        47, 56, 58, 60, 62
    ],
    NONE
);
const EVERY_ONE: [u8; 64] = {
    let mut all = [0; 64];
    let mut i = 0;
    while i < 64 {
        all[i] = i as u8;
        i += 1;
    }
    all
};
const NONE: [u8; 0] = [];

/// These partitions with their subsets, and how many subsets, upper halves and lower ones there are.
const fn gathered<const N: usize, const UPPER: usize, const LOWER: usize, const TWO: usize, const THREE: usize>(
    two: &[u8; TWO],
    three: &[u8; THREE],
) -> (Subsets<N, UPPER, LOWER, TWO, THREE>, [usize; 3]) {
    /// Where `x` is in the first `len` of the list, added at their end if it is not.
    const fn find<const M: usize>(list: &mut [u16; M], len: &mut usize, x: u16) -> usize {
        let mut i = 0;
        while i < *len {
            if list[i] == x {
                return i;
            }
            i += 1;
        }
        list[i] = x;
        *len += 1;
        i
    }
    let mut table = Subsets {
        upper: [0; UPPER],
        lower: [0; LOWER],
        end: [0; UPPER],
        subsets: [[0; 2]; N],
        two: [0; TWO],
        in_two: [[0; 2]; TWO],
        three: [0; THREE],
        in_three: [[0; 3]; THREE],
    };
    // every subset, those of the partitions in two first
    let count = 2 * TWO + 3 * THREE;
    let mut all = [0; 320];
    let mut i = 0;
    while i < count {
        all[i] = if i < 2 * TWO {
            subset(2, two[i / 2] as usize, i % 2)
        } else {
            subset(3, three[(i - 2 * TWO) / 3] as usize, (i - 2 * TWO) % 3)
        };
        i += 1;
    }
    let (mut subsets, mut upper, mut lower) = ([0; N], [0; UPPER], [0; LOWER]);
    let (mut subsets_len, mut upper_len, mut lower_len) = (0, 0, 0);
    let mut i = 0;
    while i < count {
        find(&mut subsets, &mut subsets_len, all[i]);
        find(&mut upper, &mut upper_len, all[i] & 255);
        find(&mut lower, &mut lower_len, all[i] >> 8);
        i += 1;
    }
    // where each subset goes once they are gathered
    let mut places = [0; N];
    let (mut half, mut next) = (0, 0);
    while half < upper_len {
        let mut i = 0;
        while i < subsets_len {
            if subsets[i] & 255 == upper[half] {
                let lower = find(&mut lower, &mut lower_len, subsets[i] >> 8);
                table.subsets[next] = [lower as u8, subsets[i].count_ones() as u8];
                places[i] = next as u8;
                next += 1;
            }
            i += 1;
        }
        table.upper[half] = upper[half] as u8;
        table.end[half] = next as u8;
        half += 1;
    }
    let mut half = 0;
    while half < lower_len {
        table.lower[half] = lower[half] as u8;
        half += 1;
    }
    let mut i = 0;
    while i < count {
        let place = places[find(&mut subsets, &mut subsets_len, all[i])];
        if i < 2 * TWO {
            table.two[i / 2] = two[i / 2] as i32 * 0x1_0001;
            table.in_two[i / 2][i % 2] = place;
        } else {
            let i = i - 2 * TWO;
            table.three[i / 3] = three[i / 3] as i32 * 0x1_0001;
            table.in_three[i / 3][i % 3] = place;
        }
        i += 1;
    }
    (table, [subsets_len, upper_len, lower_len])
}

/// 2^15 over the root of a number of texels.
const ONE_OVER_ROOT: [i16; 17] = [
    0, 32767, 23170, 18919, 16384, 14654, 13377, 12385, 11585, 10923, 10362, 9880, 9459, 9088, 8758, 8461, 8192,
];
/// `|Z|` is the largest of its projections on two directions, 11.25 and 33.75 degrees off the nearest axis or diagonal, both brought
/// to the scale that makes the first cosine 1: the sine of the first, the cosine and the sine of the second, over 2^15. That is up to 2 %
/// too much, `TOO_LONG` on average.
const DIRECTIONS: [i16; 3] = [6518, 27779, 18561];
const TOO_LONG: f32 = 1.0098;
/// The share of the energy along a line that its indices leave, over that of steps that would be even: measured.
const SHARE: f32 = 0.35;
const EIGHT_STEPS: f32 = SHARE / 49.;
const FOUR_STEPS: f32 = SHARE / 9.;
/// The same as it shows in lines through the four channels, whose alpha counts whole and the colours less.
const FOUR_STEPS_WITH_ALPHA: f32 = 0.06;

/// What the partitions promise for eight blocks: in two (mode 1; mode 7 with four channels), in three (mode 2), and in three among
/// the first sixteen (mode 0).
#[derive(Clone, Copy)]
pub(crate) struct Foretold<W> {
    /// The best partition, an i32.
    pub(crate) partition: [W; 3],
    /// The squared error that it leaves.
    pub(crate) error: [W; 3],
    /// What 1 of [`Kept`] is worth in squared error.
    pub(crate) unit: [W; 3],
}

/// Of the same three kinds: what each partition of the table keeps, the more the better, in an i16 for each block, the second eight in
/// the high halves; and the most of these.
pub(crate) struct Kept<W> {
    pub(crate) each: [[W; 64]; 3],
    pub(crate) best: [W; 3],
}

/// Foretells these partitions of twice eight blocks by their first `CHANNELS` channels. `kept` is written when `KEEP`, for those that are
/// looked at. `weights`: what the colours count for beside an alpha, in `sums` as well (`AsShown`).
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn partitions<
    W: Wide,
    const CHANNELS: usize,
    const KEEP: bool,
    const N: usize,
    const UPPER: usize,
    const LOWER: usize,
    const TWO: usize,
    const THREE: usize,
>(
    table: &Subsets<N, UPPER, LOWER, TWO, THREE>,
    texels: [&Texels<W>; 2],
    sums: [&Sums<W>; 2],
    weights: Option<[W; 2]>,
    kept: &mut MaybeUninit<Kept<W>>,
) -> [Foretold<W>; 2] {
    // SAFETY: by contract; what is read has been written: rows and halves before the subsets, subsets before the partitions.
    unsafe {
        let zero = W::all32(0);
        // Half the coordinates x and y of a texel of sixteen blocks on their two axes, then x x - y y and x y of these halves;
        // and the sums of these four over any texels of a row. (The coordinates are about the mean of the block: no set of
        // texels sums to more than half the root of all the energy, which fits.)
        let (places, scales) = on_two_axes::<W, CHANNELS>(texels, sums, weights);
        let mut rows = MaybeUninit::<[[[W; 4]; 16]; 4]>::uninit();
        let rows = rows.as_mut_ptr().cast::<[W; 4]>();
        let mut total = zero;
        let low = W::all32(0xffff);
        let half = W::all16(16384);
        for i in 0..8 {
            for second in 0..2 {
                macro_rules! sixteen {
                    ($axis:expr) => {{
                        let (a, b) = (places[0][i][$axis], places[1][i][$axis]);
                        if second == 0 {
                            a.and(low).or(b.shl32::<16>())
                        } else {
                            a.shr32::<16>().or(b.and_not(low))
                        }
                    }};
                }
                let (x, y) = (sixteen!(0), sixteen!(1));
                let (half_x, half_y) = (x.mul_q15(half), y.mul_q15(half));
                let (xx, yy) = (half_x.mul_q15(half_x), half_y.mul_q15(half_y));
                total = total.add16(xx).add16(yy);
                *rows.add(16 * (i / 2) + (1 << (i % 2 + 2 * second))) = [half_x, half_y, xx.sub16(yy), half_x.mul_q15(y)];
            }
        }
        macro_rules! sum {
            ($a:expr, $b:expr) => {{
                let (a, b) = ($a, $b);
                [a[0].add16(b[0]), a[1].add16(b[1]), a[2].add16(b[2]), a[3].add16(b[3])]
            }};
        }
        for y in 0..4 {
            let row = rows.add(16 * y);
            *row = [zero; 4];
            for set in 3..16usize {
                if !set.is_power_of_two() {
                    *row.add(set) = sum!(*row.add(set & (set - 1)), *row.add(set.isolate_lowest_one()));
                }
            }
        }

        // Of each subset: what its mean holds, and |Z|.
        let mut subsets = MaybeUninit::<[[W; 2]; N]>::uninit();
        let subsets = subsets.as_mut_ptr().cast::<[W; 2]>();
        let [first_sine, second_cosine, second_sine] = [W::all16(DIRECTIONS[0]), W::all16(DIRECTIONS[1]), W::all16(DIRECTIONS[2])];
        let mut lower = MaybeUninit::<[[W; 4]; LOWER]>::uninit();
        let lower = lower.as_mut_ptr().cast::<[W; 4]>();
        for (i, set) in table.lower.iter().enumerate() {
            let (third, fourth) = (usize::from(set & 15), usize::from(set >> 4));
            *lower.add(i) = sum!(*rows.add(32 + third), *rows.add(48 + fourth));
        }
        let mut i = 0;
        for (set, end) in table.upper.iter().zip(&table.end) {
            let (first, second) = (usize::from(set & 15), usize::from(set >> 4));
            let upper = sum!(*rows.add(first), *rows.add(16 + second));
            while i < usize::from(*end) {
                let [half, count] = table.subsets[i];
                let [x, y, real, imaginary] = sum!(upper, *lower.add(usize::from(half)));
                let one_over_root = W::all16(ONE_OVER_ROOT[usize::from(count)]);
                let (x, y) = (x.mul_q15(one_over_root), y.mul_q15(one_over_root));
                let (xx, yy, xy) = (x.mul_q15(x), y.mul_q15(y), x.mul_q15(y));
                let real = real.sub16(xx).add16(yy).abs16();
                let imaginary = imaginary.sub16(xy).sub16(xy).abs16();
                let (long, short) = (real.max16(imaginary), real.min16(imaginary));
                let near_axis = long.add16(short.mul_q15(first_sine));
                let near_diagonal = long.mul_q15(second_cosine).add16(short.mul_q15(second_sine));
                *subsets.add(i) = [xx.add16(yy), near_axis.max16(near_diagonal)];
                i += 1;
            }
        }

        // The partition that keeps the most: what the means hold, and |Z| nearly whole.
        let mut found = [[zero; 2]; 3];
        macro_rules! consider {
            ($kind:expr, $i:expr, $sums:expr, $share:expr, $partition:expr) => {{
                let [means, lengths]: [W; 2] = $sums;
                let of_length = ((1. - $share) / (1. + $share) / TOO_LONG * 32768.) as i16;
                let keeps = means.add16(lengths.mul_q15(W::all16(of_length)));
                if KEEP {
                    (*kept.as_mut_ptr()).each[$kind][$i] = keeps;
                }
                let [best, partition] = found[$kind];
                found[$kind] = [best.max16(keeps), $partition.when(keeps.gt16(best), partition)];
            }};
        }
        let share_in_two = if CHANNELS == 4 { FOUR_STEPS_WITH_ALPHA } else { EIGHT_STEPS };
        for (i, (partition, [a, b])) in table.two.iter().zip(&table.in_two).enumerate() {
            let (a, b) = (*subsets.add(usize::from(*a)), *subsets.add(usize::from(*b)));
            consider!(0, i, [a[0].add16(b[0]), a[1].add16(b[1])], share_in_two, W::all32(*partition));
        }
        for (i, (partition, which)) in table.three.iter().zip(&table.in_three).enumerate() {
            let [a, b, c] = which.map(|subset| subsets.add(usize::from(subset)));
            let (a, b, c) = (*a, *b, *c);
            let sums = [a[0].add16(b[0]).add16(c[0]), a[1].add16(b[1]).add16(c[1])];
            consider!(1, i, sums, FOUR_STEPS, W::all32(*partition));
            if *partition < 16 << 16 {
                consider!(2, i, sums, EIGHT_STEPS, W::all32(*partition));
            }
        }

        let mut foretold = [Foretold {
            partition: [zero; 3],
            error: [zero; 3],
            unit: [zero; 3],
        }; 2];
        for (kind, share) in [share_in_two, FOUR_STEPS, EIGHT_STEPS].into_iter().enumerate() {
            let [best, partition] = found[kind];
            if KEEP {
                (*kept.as_mut_ptr()).best[kind] = best;
            }
            let left = total.sub16(best).max16(zero);
            for (eight, foretold) in foretold.iter_mut().enumerate() {
                let (left, partition) = if eight == 0 {
                    (left.and(low), partition.and(low))
                } else {
                    (left.shr32::<16>(), partition.shr32::<16>())
                };
                let Scale { unit, off_axes } = scales[eight];
                foretold.partition[kind] = partition;
                foretold.unit[kind] = unit.mulf(W::allf((1. + share) / 2.));
                foretold.error[kind] = left.to_float().mulf(foretold.unit[kind]).addf(off_axes);
            }
        }
        foretold
    }
}

/// What 1 of an energy in 16 bits is worth in eight blocks, and the energy that is on neither axis.
#[derive(Clone, Copy)]
struct Scale<W> {
    unit: W,
    off_axes: W,
}

/// Each of twice eight blocks on its two strongest axes, scaled so that its energy fills 16 bits: the coordinates of each texel,
/// laid out as [`Texels`].
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
unsafe fn on_two_axes<W: Wide, const CHANNELS: usize>(
    texels: [&Texels<W>; 2],
    sums: [&Sums<W>; 2],
    weights: Option<[W; 2]>,
) -> ([[[W; 2]; 8]; 2], [Scale<W>; 2]) {
    macro_rules! dot {
        ($a:expr, $b:expr) => {{
            let mut sum = $a[0].mulf($b[0]);
            for c in 1..CHANNELS {
                sum = sum.addf($a[c].mulf($b[c]));
            }
            sum
        }};
    }
    // SAFETY: by contract.
    unsafe {
        let zero = W::all32(0);
        let low_twice = W::in_both_halves(&LOW_TWICE);
        let mut places = [[[zero; 2]; 8]; 2];
        let mut scales = [Scale {
            unit: zero,
            off_axes: zero,
        }; 2];
        for eight in 0..2 {
            let (texels, sums) = (texels[eight], sums[eight]);
            let covariance = &sums.covariance;
            // the row of the channel that has the most
            macro_rules! strongest {
                ($covariance:expr) => {{
                    let (mut best, mut row) = ($covariance[0][0], $covariance[0]);
                    for b in 1..CHANNELS {
                        let more = best.ltf($covariance[b][b]);
                        best = best.maxf($covariance[b][b]);
                        for a in 0..CHANNELS {
                            row[a] = $covariance[b][a].when(more, row[a]);
                        }
                    }
                    row
                }};
            }
            macro_rules! by_covariance {
                ($axis:expr) => {{
                    let axis = $axis;
                    let mut turned = [zero; 4];
                    for a in 0..CHANNELS {
                        turned[a] = dot!(covariance[a], axis);
                    }
                    turned
                }};
            }
            macro_rules! unit {
                ($axis:expr) => {{
                    let axis = $axis;
                    let one_over_length = W::allf(1.).divf(dot!(axis, axis).maxf(W::allf(1e-30)).sqrtf());
                    let mut unit = [zero; 4];
                    for a in 0..CHANNELS {
                        unit[a] = axis[a].mulf(one_over_length);
                    }
                    unit
                }};
            }
            let first = unit!(by_covariance!(by_covariance!(strongest!(covariance))));
            let turned = by_covariance!(first);
            let along_first = dot!(turned, first);
            // the same on what the first axis leaves
            let mut left = [[zero; 4]; 4];
            for a in 0..CHANNELS {
                for b in a..CHANNELS {
                    left[a][b] = covariance[a][b]
                        .subf(turned[a].mulf(first[b]))
                        .subf(first[a].mulf(turned[b]))
                        .addf(along_first.mulf(first[a]).mulf(first[b]));
                    left[b][a] = left[a][b];
                }
            }
            let second = by_covariance!(strongest!(left));
            let along = dot!(second, first);
            let mut square = [zero; 4];
            for a in 0..CHANNELS {
                square[a] = second[a].subf(along.mulf(first[a]));
            }
            let second = unit!(square);
            let energy = along_first.addf(dot!(by_covariance!(second), second));
            let mut trace = covariance[0][0];
            for a in 1..CHANNELS {
                trace = trace.addf(covariance[a][a]);
            }
            // half the scale: 2 at most, for the blocks of little energy
            let size = W::allf(245_000. / 4.).divf(energy.maxf(W::allf(1.))).sqrtf().minf(W::allf(0.99));
            scales[eight] = Scale {
                unit: W::allf(8.).divf(size.mulf(size)),
                off_axes: trace.subf(energy).maxf(W::allf(0.)),
            };
            let size = size.mulf(W::allf(32768.));
            let (mut mean, mut units) = ([zero; 4], [[zero; 4]; 2]);
            for a in 0..CHANNELS {
                mean[a] = sums.mean[a].mulf(W::allf(128.)).rounded().pick(low_twice);
                let size = match weights {
                    Some(weights) if a < 3 => size.mulf(weights[eight]),
                    _ => size,
                };
                units[0][a] = first[a].mulf(size).rounded().pick(low_twice);
                units[1][a] = second[a].mulf(size).rounded().pick(low_twice);
            }
            for i in 0..8 {
                let mut place = [zero; 2];
                for a in 0..CHANNELS {
                    let distance = texels[i][a].shl16::<7>().sub16(mean[a]);
                    place = [
                        place[0].add16(distance.mul_q15(units[0][a])),
                        place[1].add16(distance.mul_q15(units[1][a])),
                    ];
                }
                places[eight][i] = place;
            }
        }
        (places, scales)
    }
}
