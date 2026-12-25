//! What the first look leaves of the blocks whose alpha is the same everywhere, one
//! in five of all in most textures: one line through their texels, in mode 6, in the
//! direction in which they spread the most. 64 of them go side by side.
//!
//! Every step runs over all the groups of eight blocks before the next one starts,
//! and the steps are short. A processor keeps some hundred operations waiting: a
//! chain of more than about thirty cycles (divisions, sums that need the result of
//! the last ones) leaves it idle, unless the same step of the next group is
//! already in sight.
//!
//! What the card shows is seldom computed. The energy that the line leaves aside,
//! which the sums give, bounds the error of every channel of every texel; only the
//! groups where the bound says nothing of some block are looked at exactly.

use std::mem::MaybeUninit;

use crate::{
    bits,
    texels::{BATCH, GROUPS, LANES, extremes},
    wide::{BY_CHANNEL, HIGH_TWICE, INTERLEAVE16, LOW_TWICE, Wide},
};

/// The largest range of the places on an axis, in their own units. The steps of an index in a unit are then above 100, over
/// 2^15, and their rounding does not count.
const REACH: f32 = 4900.;
/// The sum of the three numbers of an axis at most, before they are rounded: 255 times that fits in an i16, even when the
/// inverse that it was made with is a little too large.
const AXIS_SUM: f32 = 112.;
/// Blocks whose strongest channel moves by no more than this, in 64ths of a level, have their endpoints moved along the line.
const NARROW: f32 = 24. * 64.;

/// What brings an axis to whole numbers, of which `size` is the sum of the magnitudes. No texel is further from another than
/// the root of twice the `energy` of the block: that keeps their places within `REACH`. Rough inverses will do (the bits of a
/// float are nearly its logarithm).
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn axis_scale<W: Wide>(energy: W, size: W) -> W {
    // SAFETY: by contract.
    unsafe {
        let one_over_root = W::all32(0x5f37_59df).sub32(energy.shr32::<1>());
        let one_over_size = W::all32(0x7ef0_0000).sub32(size);
        one_over_root
            .mulf(W::allf(REACH / std::f32::consts::SQRT_2))
            .minf(W::allf(AXIS_SUM))
            .mulf(one_over_size)
    }
}

/// What came out of a batch.
pub(crate) struct Found {
    /// Of each group, the blocks that are off by the rule: a bit each.
    pub(crate) off: [u8; GROUPS],
    /// The squared error of those, and not of the others.
    pub(crate) error: [u32; BATCH],
}
impl Found {
    pub(crate) const NOTHING: Found = Found {
        off: [0; GROUPS],
        error: [0; BATCH],
    };
}

/// What the steps leave to one another, for a group.
struct Group<W> {
    /// R, G and B of texels 0 and 2 of a row, then of 1 and 3: `Texels` without the alpha.
    texels: [[W; 3]; 8],
    sums: [W; 3],
    /// Of RR, RG, RB, GG, GB and BB, in this order: sums of the products, then covariance, 16 times it.
    products: [W; 6],
    covariance: [W; 6],
    /// Which channel varies the most: masks.
    strongest: [W; 3],
    /// Four times the mean, as floats; 64 times it, twice, and that of the strongest channel.
    mean: [W; 3],
    mean_64: [W; 3],
    mean_of_strongest: W,
    /// The sum of the variances, 16 times it.
    energy: W,
    /// An upper bound of the energy off the axis: the first over the second.
    left: [W; 2],
    /// The axis as it comes, not scaled; in whole numbers, twice and as floats.
    axis: [W; 3],
    unit: [W; 3],
    unit_twice: [W; 3],
    /// Axis times unit; the strongest channel of the axis; 2^14 over the product of the two.
    axis_by_unit: W,
    axis_of_strongest: W,
    inverse: W,
    /// A quarter of the sum of the places.
    total: W,
    /// How much each channel moves when the strongest moves by 1, over 2^14, twice.
    slope: [W; 3],
    /// From a distance on the axis to 64 times that on the strongest channel; to that on the channel that moves the most,
    /// 2^14 times it.
    to_strongest: W,
    to_largest: W,
    /// The place of each texel on the axis, their least and their most.
    places: [W; 8],
    least: W,
    most: W,
    /// What an index is made of: the first place, twice, and the steps in a unit of place, over 2^15, twice.
    first: W,
    by: W,
    /// Sums of the indices, of their squares, of their products with the places.
    index_sums: [W; 3],
    /// 64 times the distance of both endpoints to the mean on the strongest channel; then their places on the axis.
    reach: [W; 2],
    /// Twice that distance, both in each i32.
    on_strongest: W,
    narrow: W,
    /// The endpoints as they are stored, seven bits, both in each i32; whether they are where the line is, a mask.
    endpoints: [W; 3],
    inside: W,
}

/// The blocks at `blocks`, their rows `stride` bytes apart, in groups of eight, written at `out`. `ALPHA`: `alpha` holds the
/// alpha of each block, which comes out as it is, and by which the colours show; otherwise all of them come out opaque.
///
/// # Safety
///
/// The instructions of `W`; 4 rows of 16 bytes at each of the first `8 * groups` of `blocks`, room for 16 at each of as many of `out`.
#[inline(always)]
pub(crate) unsafe fn fit<W: Wide, const ALPHA: bool>(
    blocks: &[*const u8; BATCH],
    stride: usize,
    alpha: &[u32; BATCH],
    out: &[*mut u8; BATCH],
    groups: usize,
    found: &mut Found,
) {
    let mut room = MaybeUninit::<[Group<W>; GROUPS]>::uninit();
    // SAFETY: by contract; the memory is ours, and a step only reads what an earlier one has written for the same groups.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        macro_rules! each_group {
            ($group:ident, $n:ident, $step:block) => {
                for $n in 0..groups.min(GROUPS) {
                    let $group = room.add($n);
                    $step
                }
            };
        }
        macro_rules! alpha_of {
            ($n:expr) => {
                W::load(alpha.as_ptr().add(LANES * $n).cast())
            };
        }
        let zero = W::all32(0);
        // The low bit of the endpoints is that of the alpha, for the colours as well: they only have one value in two.
        macro_rules! is_odd {
            ($n:expr) => {
                zero.sub32(alpha_of!($n).and(W::all32(1)))
            };
        }
        let ones = W::all16(1);
        let magnitude = W::all32(i32::MAX);
        let low_twice = W::in_both_halves(&LOW_TWICE);
        let interleave = W::in_both_halves(&INTERLEAVE16);

        // Two texels of eight blocks in each register; sums and products, exact.
        let by_channel = W::in_both_halves(&BY_CHANNEL);
        let low = W::all16(255);
        each_group!(g, n, {
            let blocks = &blocks[LANES * n..LANES * (n + 1)];
            let mut sums = [zero; 3];
            for y in 0..4 {
                let row = y * stride;
                macro_rules! row {
                    ($lane:expr) => {
                        W::load_halves(blocks[$lane].add(row), blocks[$lane + 4].add(row)).pick(by_channel)
                    };
                }
                let (a, b, c, d) = (row!(0), row!(1), row!(2), row!(3));
                let (rg, ba) = ([a.zip_low32(b), c.zip_low32(d)], [a.zip_high32(b), c.zip_high32(d)]);
                let channels = [rg[0].zip_low64(rg[1]), rg[0].zip_high64(rg[1]), ba[0].zip_low64(ba[1])];
                for (c, four) in channels.into_iter().enumerate() {
                    let (first, second) = (four.and(low), four.shr16::<8>());
                    (*g).texels[2 * y][c] = first;
                    (*g).texels[2 * y + 1][c] = second;
                    sums[c] = sums[c].add16(first.add16(second));
                }
            }
            (*g).sums = sums;
        });
        each_group!(g, n, {
            let mut products = [zero; 6];
            for i in 0..8 {
                let [red, green, blue] = (*g).texels[i];
                products = [
                    products[0].add32(red.dot16(red)),
                    products[1].add32(red.dot16(green)),
                    products[2].add32(red.dot16(blue)),
                    products[3].add32(green.dot16(green)),
                    products[4].add32(green.dot16(blue)),
                    products[5].add32(blue.dot16(blue)),
                ];
            }
            (*g).products = products;
        });

        // The axis: the column of the strongest channel in the third power of the covariance.
        each_group!(g, n, {
            // where the endpoints are even, everything is moved by half a step of theirs: the same grid for all
            let to_grid = if ALPHA { W::all16(64).and_not(is_odd!(n)) } else { zero };
            for c in 0..3 {
                let sum = (*g).sums[c].dot16(ones);
                (*g).mean[c] = sum.to_float().mulf(W::allf(0.25));
                (*g).mean_64[c] = sum.shl32::<2>().pick(low_twice).add16(to_grid);
            }
            let mean = (*g).mean;
            macro_rules! covariance {
                ($k:expr, $a:expr, $b:expr) => {
                    (*g).products[$k].to_float().subf(mean[$a].mulf(mean[$b]))
                };
            }
            let covariance = [
                covariance!(0, 0, 0),
                covariance!(1, 0, 1),
                covariance!(2, 0, 2),
                covariance!(3, 1, 1),
                covariance!(4, 1, 2),
                covariance!(5, 2, 2),
            ];
            (*g).covariance = covariance;
            let green = covariance[0].ltf(covariance[3]);
            let blue = covariance[0].maxf(covariance[3]).ltf(covariance[5]);
            (*g).strongest = [W::all32(-1).and_not(green.or(blue)), green.and_not(blue), blue];
            (*g).energy = covariance[0].addf(covariance[3]).addf(covariance[5]);
        });
        macro_rules! of_strongest {
            ($strongest:expr, $red:expr, $green:expr, $blue:expr) => {
                $red.and($strongest[0])
                    .or($green.and($strongest[1]))
                    .or($blue.and($strongest[2]))
            };
        }
        macro_rules! dot {
            ($a:expr, $b:expr) => {
                $a[0].mulf($b[0]).addf($a[1].mulf($b[1])).addf($a[2].mulf($b[2]))
            };
        }
        macro_rules! by_covariance {
            ($covariance:expr, $axis:expr) => {
                [
                    dot!([$covariance[0], $covariance[1], $covariance[2]], $axis),
                    dot!([$covariance[1], $covariance[3], $covariance[4]], $axis),
                    dot!([$covariance[2], $covariance[4], $covariance[5]], $axis),
                ]
            };
        }
        each_group!(g, n, {
            let (c, strongest) = ((*g).covariance, (*g).strongest);
            let column = [
                of_strongest!(strongest, c[0], c[1], c[2]),
                of_strongest!(strongest, c[1], c[3], c[4]),
                of_strongest!(strongest, c[2], c[4], c[5]),
            ];
            (*g).axis = by_covariance!(c, column);
            (*g).mean_of_strongest = of_strongest!(strongest, (*g).mean_64[0], (*g).mean_64[1], (*g).mean_64[2]);
        });
        each_group!(g, n, {
            let before = (*g).axis;
            let axis = by_covariance!((*g).covariance, before);
            (*g).axis = axis;
            // what the axis before this last turn leaves: the last one can only be better
            let square = dot!(before, before);
            (*g).left = [(*g).energy.mulf(square).subf(dot!(before, axis)), square];
        });
        each_group!(g, n, {
            let axis = (*g).axis;
            let size = axis[0].and(magnitude).addf(axis[1].and(magnitude)).addf(axis[2].and(magnitude));
            let scale = axis_scale((*g).energy, size);
            for c in 0..3 {
                let unit = axis[c].mulf(scale).rounded();
                (*g).unit_twice[c] = unit.pick(low_twice);
                (*g).unit[c] = unit.to_float();
            }
        });
        each_group!(g, n, {
            let (axis, unit, mean) = ((*g).axis, (*g).unit, (*g).mean);
            (*g).total = dot!(mean, unit);
            let by_unit = dot!(axis, unit);
            let of_strongest = of_strongest!((*g).strongest, axis[0], axis[1], axis[2]);
            ((*g).axis_by_unit, (*g).axis_of_strongest) = (by_unit, of_strongest);
            (*g).inverse = W::allf(16384.).divf(by_unit.mulf(of_strongest));
        });
        each_group!(g, n, {
            let axis = (*g).axis;
            let (over_unit, over_strongest) = ((*g).inverse.mulf((*g).axis_of_strongest), (*g).inverse.mulf((*g).axis_by_unit));
            (*g).to_strongest = (*g).axis_of_strongest.mulf(over_unit).mulf(W::allf(64. / 16384.));
            (*g).to_largest = axis[0]
                .and(magnitude)
                .maxf(axis[1].and(magnitude))
                .maxf(axis[2].and(magnitude))
                .mulf(over_unit);
            for c in 0..3 {
                (*g).slope[c] = axis[c]
                    .mulf(over_strongest)
                    .minf(W::allf(32767.))
                    .maxf(W::allf(-32767.))
                    .rounded()
                    .pick(low_twice);
            }
        });

        each_group!(g, n, {
            let unit = (*g).unit_twice;
            let (mut least, mut most) = (W::all16(i16::MAX), W::all16(i16::MIN));
            for i in 0..8 {
                let [red, green, blue] = (*g).texels[i];
                let place = red.mul16(unit[0]).add16(green.mul16(unit[1])).add16(blue.mul16(unit[2]));
                (*g).places[i] = place;
                least = least.min16(place);
                most = most.max16(place);
            }
            ((*g).least, (*g).most) = extremes(least, most);
        });

        // Sixteen even steps between the extremes, then the line that suits those indices best.
        macro_rules! steps_in {
            ($range:expr) => {
                W::allf(15. * 32768.)
                    .divf($range)
                    .minf(W::allf(32767.))
                    .rounded()
                    .pick(low_twice)
            };
        }
        each_group!(g, n, {
            (*g).by = steps_in!((*g).most.sub32((*g).least).to_float());
            (*g).first = (*g).least.pick(low_twice);
        });
        each_group!(g, n, {
            let (first, by) = ((*g).first, (*g).by);
            let mut sums = [zero; 3];
            for i in 0..8 {
                let distance = (*g).places[i].sub16(first);
                let index = distance.mul_q15(by);
                sums = [
                    sums[0].add16(index),
                    sums[1].add32(index.dot16(index)),
                    sums[2].add32(index.dot16(distance)),
                ];
            }
            (*g).index_sums = sums;
        });
        each_group!(g, n, {
            let sixteen = W::allf(16.);
            let [sum, squares, products] = (*g).index_sums;
            let (sum, squares, products) = (sum.dot16(ones).to_float(), squares.to_float(), products.to_float());
            let distances = (*g).total.mulf(W::allf(4.)).subf((*g).least.to_float().mulf(sixteen));
            let determinant = squares.mulf(sixteen).subf(sum.mulf(sum)).maxf(W::allf(1.));
            let step = products
                .mulf(sixteen)
                .subf(sum.mulf(distances))
                .mulf((*g).to_strongest)
                .divf(determinant);
            let first = step.mulf(sum).mulf(W::allf(-1. / 16.));
            (*g).reach = [first, first.addf(step.mulf(W::allf(15.)))];
        });

        // The endpoints as they are stored: one value in two. In a narrow block each of them goes outwards along the line, to
        // a place where the strongest channel is exact, or one further when the others come out better there.
        each_group!(g, n, {
            let narrow = (*g).reach[1].subf((*g).reach[0]).ltf(W::allf(NARROW));
            let wanted = (*g).reach[0]
                .rounded()
                .pack_i16((*g).reach[1].rounded())
                .pick(interleave)
                .add16_saturating((*g).mean_of_strongest);
            let outwards = wanted.add16(W::pairs16(-61, 60)).and(W::all16(!127)).add16(W::all16(64));
            let wanted = outwards
                .and(narrow)
                .or(wanted.and_not(narrow))
                .max16(W::all16(64))
                .min16(W::all16(255 * 64));
            (*g).on_strongest = wanted.sub16((*g).mean_of_strongest).shl16::<1>();
            (*g).narrow = narrow;
        });
        // How far the channels are from a value that can be stored, squared.
        macro_rules! missed {
            ($wanted:expr) => {{
                let mut missed = zero;
                for c in 0..3 {
                    let distance = $wanted[c].and(W::all16(127)).sub16(W::all16(64));
                    missed = missed.add16(distance.mul16(distance));
                }
                missed
            }};
        }
        macro_rules! inside {
            ($wanted:expr) => {
                $wanted[0].or($wanted[1]).or($wanted[2]).shr16::<14>().eq16(zero)
            };
        }
        each_group!(g, n, {
            let mut wanted = [zero; 3];
            let mut next = [zero; 3];
            let mut step = [zero; 3];
            for c in 0..3 {
                let slope = (*g).slope[c];
                wanted[c] = (*g).mean_64[c].add16_saturating((*g).on_strongest.mul_q15(slope));
                step[c] = W::pairs16(-256, 256).mul_q15(slope);
                next[c] = wanted[c].add16(step[c]);
            }
            let further = missed!(wanted)
                .gt16(missed!(next).add16(W::all16(64)))
                .and(inside!(next))
                .and((*g).narrow);
            for c in 0..3 {
                wanted[c] = wanted[c].add16(step[c].and(further));
                (*g).endpoints[c] = wanted[c].max16(zero).min16(W::all16(16383)).shr16_signed::<7>();
            }
            (*g).inside = inside!(wanted);
        });
        // Their places on the axis, low bit included.
        each_group!(g, n, {
            let unit = (*g).unit_twice;
            let mut places = unit[0].add16(unit[1]).add16(unit[2]);
            if ALPHA {
                places = places.and(is_odd!(n));
            }
            for c in 0..3 {
                places = places.add16((*g).endpoints[c].mul16(unit[c]).shl16::<1>());
            }
            (*g).first = places.pick(low_twice);
            (*g).reach = [places.shl32::<16>().shr32_signed::<16>(), places.shr32_signed::<16>()];
        });
        found.off = [0; GROUPS];
        each_group!(g, n, {
            let (first, last) = ((*g).reach[0].to_float(), (*g).reach[1].to_float());
            let length = last.subf(first);
            (*g).by = steps_in!(length.maxf(W::allf(1.)));
            // Is every channel within 16 levels? A texel is off the line by the root of 15/16 of the energy left at most
            // (taken 5 % too large, for the roundings of the axis); the line is off its place by the rounding of its
            // endpoints, one level a channel; the index, by half a step (the weights are not even: 0.046 of the length) or
            // by what lies beyond the endpoints; the card, by its rounding.
            let index_off = length
                .mulf(W::allf(0.046))
                .maxf(first.subf((*g).least.to_float()))
                .maxf((*g).most.to_float().subf(last));
            let room = W::allf(16. - 0.5 - 1.75).subf(index_off.mulf((*g).to_largest).mulf(W::allf(1. / 16384.)));
            let within = (*g).left[0]
                .mulf(W::allf(1.1025 * 15. / 16.))
                .ltf(room.mulf(room).mulf((*g).left[1]))
                .and(zero.ltf(room));
            found.off[n] = !(within.and((*g).inside.eq32(W::all32(-1))).top_bits() as u8);
        });

        // The indices, and the block.
        let four_bits = W::all16(0x0f0f);
        each_group!(g, n, {
            let (first, by) = ((*g).first, (*g).by);
            macro_rules! two_rows {
                ($a:expr, $b:expr) => {
                    (*g).places[$a]
                        .sub16(first)
                        .mul_q15(by)
                        .pack_u8((*g).places[$b].sub16(first).mul_q15(by))
                        .min_u8(four_bits)
                };
            }
            // rows 0 and 1, rows 2 and 3
            let low_half = two_rows!(0, 2).or(two_rows!(1, 3).shl16::<4>()).pick(interleave);
            let high_half = two_rows!(4, 6).or(two_rows!(5, 7).shl16::<4>()).pick(interleave);
            let (alpha, low_bit) = if ALPHA {
                (alpha_of!(n).pick(low_twice).shr16::<1>(), alpha_of!(n).and(W::all32(1)))
            } else {
                (W::all16(127), W::all32(1))
            };
            let [red, green, blue] = (*g).endpoints;
            let words = bits::line_of_one_low_bit([red, green, blue, alpha], low_bit, [low_half, high_half]);
            bits::store(words, &*out.as_ptr().add(LANES * n).cast());
        });

        // The groups in doubt, as the card shows them: see `fit`.
        let high_twice = W::in_both_halves(&HIGH_TWICE);
        let weight = W::all16(2185);
        each_group!(g, n, {
            if found.off[n] == 0 {
                continue;
            }
            let shown = if ALPHA { alpha_of!(n).pick(low_twice) } else { zero };
            let low_bit = if ALPHA { ones.and(is_odd!(n)) } else { ones };
            let (mut from, mut difference) = ([zero; 3], [zero; 3]);
            for c in 0..3 {
                let endpoints = (*g).endpoints[c].shl16::<1>().add16(low_bit);
                from[c] = endpoints.pick(low_twice);
                difference[c] = endpoints.pick(high_twice).sub16(from[c]).shl16::<6>();
            }
            let (mut off, mut error) = (zero, zero);
            for i in 0..8 {
                let index = (*g).places[i].sub16((*g).first).mul_q15((*g).by).max16(zero).min16(W::all16(15));
                let weight = index.shl16::<6>().mul_q15(weight).shl16::<3>();
                for c in 0..3 {
                    let missed = (*g).texels[i][c].sub16(from[c]).sub16(difference[c].mul_q15(weight));
                    let too_far = if ALPHA {
                        missed.abs16().mul16(shown).sub_u16_saturating(W::all16(16 * 255))
                    } else {
                        missed.abs16().sub_u16_saturating(W::all16(16))
                    };
                    off = off.or(too_far);
                    error = error.add32(missed.dot16(missed));
                }
            }
            found.off[n] = !(off.eq32(zero).top_bits() as u8);
            error.store(found.error.as_mut_ptr().add(LANES * n).cast());
        });
    }
}
