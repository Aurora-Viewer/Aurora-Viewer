//! Lines through sets of texels, with the exact error of what a card shows of
//! them: every mode but the common case, which `one_line` does faster. A lane is
//! one line: that of a block, or of a subset of one of its partitions, whatever
//! the lanes beside it are.
//!
//! Each step runs over all the groups of eight lines before the next one starts;
//! `one_line` says why. The way is the same as well: the direction in which the
//! texels vary the most (the axis), their places on it, even steps between the
//! first and the last of these, the line that suits those steps best (least
//! squares), its endpoints as they are stored, and the index nearest to each
//! texel between these.

use std::mem::MaybeUninit;

use crate::{
    line_format::LineFormats,
    texels::{EachTexel, Sums, Texels, extremes},
    wide::{HIGH_TWICE, INTERLEAVE16, LOW_TWICE, Wide},
};

/// Groups that go together at most: the last of the lines of three subsets for 64 blocks can begin a ninth.
pub(crate) const MOST_GROUPS: usize = 9;

/// Eight lines to fit.
#[derive(Clone, Copy)]
pub(crate) struct Job<'a, W> {
    pub(crate) texels: &'a Texels<W>,
    /// Those that each line is for: a mask.
    pub(crate) set: &'a EachTexel<W>,
    pub(crate) sums: &'a Sums<W>,
    pub(crate) format: &'a LineFormats<W>,
    /// How much the colours of each texel count, over 2^15; not looked at unless `SHOWN`.
    pub(crate) shown: &'a EachTexel<W>,
}

/// Eight lines as they are stored.
#[derive(Clone, Copy)]
pub(crate) struct Line<W> {
    /// Of each channel, both endpoints in each i32, with their low bit.
    pub(crate) endpoints: [W; 4],
    /// 0 for the texels that are not of the set.
    pub(crate) indices: EachTexel<W>,
    /// The squared error, over all the channels. When `SHOWN`, 256 times that, the colours as they show.
    pub(crate) error: W,
    /// A mask: a texel is off by the rule.
    pub(crate) off: W,
}

/// What the steps leave to one another, for a group.
struct Group<W, const CHANNELS: usize> {
    /// Which channel varies the most: masks.
    strongest: [W; CHANNELS],
    /// 64 times the mean, twice; that of the strongest channel.
    mean: [W; CHANNELS],
    mean_of_strongest: W,
    /// The sum of the variances.
    energy: W,
    /// The axis as it comes, not scaled; in whole numbers, as floats and twice.
    axis: [W; CHANNELS],
    unit: [W; CHANNELS],
    unit_twice: [W; CHANNELS],
    /// Axis times unit; the strongest channel of the axis; 2^14 over the product of the two.
    axis_by_unit: W,
    axis_of_strongest: W,
    inverse: W,
    /// The sum of the places.
    total: W,
    /// How much each channel moves when the strongest moves by 1, over 2^14, twice.
    slope: [W; CHANNELS],
    /// From a distance on the axis to 64 times that on the strongest channel.
    to_strongest: W,
    /// The place of each texel on the axis, their least and their most.
    places: EachTexel<W>,
    least: W,
    most: W,
    /// What an index is made of: the first place, twice, and the steps in a unit of place, over 2^15, twice.
    first: W,
    by: W,
    /// Sums of the indices, of their squares, of their products with the places.
    index_sums: [W; 3],
    /// 64 times the distance of both endpoints to the mean, on the strongest channel.
    reach: [W; 2],
    /// The endpoints as the card has them, both in each i32.
    shown: [W; 4],
    /// Written with four channels alone.
    held: Held<W>,
}

/// Lines through the first `CHANNELS` channels of the texels, 3 or 4; with four, an alpha of 0 or 255 comes out as it is.
/// `SHOWN`: colours count as much as their alpha shows them. `twice`: a second turn, for half as much time more, with the
/// endpoints that suit the indices found, channel by channel; a line is kept where it did better before.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn fit<W: Wide, const CHANNELS: usize, const SHOWN: bool>(
    jobs: &[Job<W>],
    lines: &mut [MaybeUninit<Line<W>>],
    twice: bool,
) {
    let groups = jobs.len().min(MOST_GROUPS).min(lines.len());
    let mut room = MaybeUninit::<[Group<W, CHANNELS>; MOST_GROUPS]>::uninit();
    // SAFETY: by contract; the memory is ours, and a step only reads what an earlier one has written for the same groups.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W, CHANNELS>>();
        macro_rules! each_group {
            ($group:ident, $n:ident, $step:block) => {
                for $n in 0..groups {
                    let $group = room.add($n);
                    $step
                }
            };
        }
        macro_rules! of_strongest {
            ($group:expr, $values:expr) => {{
                let mut value = $values[0].and((*$group).strongest[0]);
                for c in 1..CHANNELS {
                    value = value.or($values[c].and((*$group).strongest[c]));
                }
                value
            }};
        }
        macro_rules! dot {
            ($a:expr, $b:expr) => {{
                let mut sum = $a[0].mulf($b[0]);
                for c in 1..CHANNELS {
                    sum = sum.addf($a[c].mulf($b[c]));
                }
                sum
            }};
        }
        macro_rules! held {
            ($group:expr) => {
                if CHANNELS == 4 { Some(&(*$group).held) } else { None }
            };
        }
        let zero = W::all32(0);
        let ones = W::all16(1);
        let magnitude = W::all32(i32::MAX);
        let low_twice = W::in_both_halves(&LOW_TWICE);
        let interleave = W::in_both_halves(&INTERLEAVE16);

        if CHANNELS == 4 {
            each_group!(g, n, { (*g).held = held(jobs[n].texels, jobs[n].set) });
        }
        each_group!(g, n, {
            let sums = jobs[n].sums;
            for c in 0..CHANNELS {
                (*g).mean[c] = sums.mean[c].mulf(W::allf(64.)).rounded().pick(low_twice);
            }
            let mut best = sums.covariance[0][0];
            (*g).energy = best;
            (*g).strongest[0] = W::all32(-1);
            for c in 1..CHANNELS {
                let variance = sums.covariance[c][c];
                let variance = if c == 3 { variance.and_not((*g).held.constant) } else { variance };
                let more = best.ltf(variance);
                best = best.maxf(variance);
                (*g).energy = (*g).energy.addf(variance);
                for before in 0..c {
                    (*g).strongest[before] = (*g).strongest[before].and_not(more);
                }
                (*g).strongest[c] = more;
            }
        });

        // The axis: the column of the strongest channel in the square of the covariance.
        each_group!(g, n, {
            let covariance = &jobs[n].sums.covariance;
            let mut column = [zero; 4];
            for c in 0..CHANNELS {
                column[c] = of_strongest!(g, covariance[c]);
            }
            if CHANNELS == 4 {
                column[3] = column[3].and_not((*g).held.constant);
            }
            for c in 0..CHANNELS {
                (*g).axis[c] = dot!(covariance[c], column);
            }
            if CHANNELS == 4 {
                (*g).axis[3] = (*g).axis[3].and_not((*g).held.constant);
            }
            (*g).mean_of_strongest = of_strongest!(g, (*g).mean);
        });
        if CHANNELS == 4 {
            // the alpha grows from the first endpoint to the last: `held` counts on it
            each_group!(g, n, {
                let sign = (*g).axis[3].and(W::all32(i32::MIN));
                for c in 0..4 {
                    (*g).axis[c] = (*g).axis[c].xor(sign);
                }
            });
        }
        // The scale of `one_line`, for the same reasons.
        each_group!(g, n, {
            let mut size = (*g).axis[0].and(magnitude);
            for c in 1..CHANNELS {
                size = size.addf((*g).axis[c].and(magnitude));
            }
            let scale = crate::one_line::axis_scale((*g).energy, size);
            for c in 0..CHANNELS {
                let unit = (*g).axis[c].mulf(scale).rounded();
                (*g).unit_twice[c] = unit.pick(low_twice);
                (*g).unit[c] = unit.to_float();
            }
        });
        // (a set of one colour has no axis: everything about it is 0)
        each_group!(g, n, {
            let sums = jobs[n].sums;
            (*g).total = dot!(sums.mean, (*g).unit).mulf(sums.count);
            let (by_unit, of_strongest) = (dot!((*g).axis, (*g).unit), of_strongest!(g, (*g).axis));
            ((*g).axis_by_unit, (*g).axis_of_strongest) = (by_unit, of_strongest);
            let product = by_unit.mulf(of_strongest);
            let none = product.and(magnitude).ltf(W::allf(1e-30));
            (*g).inverse = W::allf(16384.).divf(product.or(none.and(W::allf(1.)))).and_not(none);
        });
        each_group!(g, n, {
            let (over_unit, over_strongest) = ((*g).inverse.mulf((*g).axis_of_strongest), (*g).inverse.mulf((*g).axis_by_unit));
            (*g).to_strongest = (*g).axis_of_strongest.mulf(over_unit).mulf(W::allf(64. / 16384.));
            for c in 0..CHANNELS {
                (*g).slope[c] = (*g).axis[c]
                    .mulf(over_strongest)
                    .minf(W::allf(32767.))
                    .maxf(W::allf(-32767.))
                    .rounded()
                    .pick(low_twice);
            }
        });

        // The places. Texels that are not of the set stand at its mean, where they count for nothing.
        each_group!(g, n, {
            let Job { texels, set, sums, .. } = jobs[n];
            let mean = (*g).total.mulf(sums.inverse).rounded().pick(low_twice);
            let (mut least, mut most) = (W::all16(i16::MAX), W::all16(i16::MIN));
            for i in 0..8 {
                let mut place = texels[i][0].mul16((*g).unit_twice[0]);
                for c in 1..CHANNELS {
                    place = place.add16(texels[i][c].mul16((*g).unit_twice[c]));
                }
                let place = place.xor(mean).and(set[i]).xor(mean);
                (*g).places[i] = place;
                least = least.min16(place);
                most = most.max16(place);
            }
            ((*g).least, (*g).most) = extremes(least, most);
        });
        // Even steps between the extremes, then the line that suits those indices best.
        each_group!(g, n, {
            let range = (*g).most.sub32((*g).least).to_float().maxf(W::allf(1.));
            (*g).by = steps_in(range, jobs[n].format, low_twice);
            (*g).first = (*g).least.pick(low_twice);
        });
        each_group!(g, n, {
            let Job { texels, set, format, .. } = jobs[n];
            let mut sums = [zero; 3];
            for i in 0..8 {
                let distance = (*g).places[i].sub16((*g).first);
                let index = keep_ends(held!(g), texels[i][3], distance.mul_q15((*g).by), format.last_twice).and(set[i]);
                sums = [
                    sums[0].add16(index),
                    sums[1].add32(index.dot16(index)),
                    sums[2].add32(index.dot16(distance)),
                ];
            }
            (*g).index_sums = sums;
        });
        each_group!(g, n, {
            let Job { sums, format, .. } = jobs[n];
            let [sum, squares, products] = (*g).index_sums;
            let (sum, squares, products) = (sum.dot16(ones).to_float(), squares.to_float(), products.to_float());
            let distances = (*g).total.subf((*g).least.to_float().mulf(sums.count));
            let determinant = squares.mulf(sums.count).subf(sum.mulf(sum)).maxf(W::allf(1.));
            let step = products
                .mulf(sums.count)
                .subf(sum.mulf(distances))
                .mulf((*g).to_strongest)
                .divf(determinant);
            let to_mean = step.mulf(sum).mulf(sums.inverse);
            (*g).reach = [zero.subf(to_mean), step.mulf(format.last).subf(to_mean)];
        });

        // The endpoints as they are stored, and what the card shows.
        each_group!(g, n, {
            let format = jobs[n].format;
            let on_strongest = (*g).reach[0]
                .rounded()
                .pack_i16((*g).reach[1].rounded())
                .pick(interleave)
                .add16_saturating((*g).mean_of_strongest)
                .max16(zero)
                .min16(W::all16(255 * 64))
                .sub16((*g).mean_of_strongest)
                .shl16::<1>();
            // a channel that does not vary, and falls between two endpoints of the format, takes one at each end: it is
            // exact in between
            let below = W::pairs16(-1, 0).and_not(format.no_low_bit);
            let mut wanted = [zero; 4];
            for c in 0..CHANNELS {
                wanted[c] = (*g).mean[c].add16(below).add16_saturating(on_strongest.mul_q15((*g).slope[c]));
            }
            (*g).shown = stored::<W, CHANNELS>(wanted, format, held!(g), &raw mut (*lines[n].as_mut_ptr()).endpoints);
        });
        each_group!(g, n, {
            ((*g).first, (*g).by) = between(&(*g).shown, &(*g).unit_twice, jobs[n].format, low_twice);
        });
        each_group!(g, n, {
            let scale = ((*g).first, (*g).by);
            indices::<W, CHANNELS, SHOWN>(&jobs[n], &(*g).shown, held!(g), &(*g).places, scale, lines[n].as_mut_ptr());
        });
        if !twice {
            return;
        }

        // Once more: the endpoints of each channel that suit the indices found.
        each_group!(g, n, {
            let Job { texels, sums, format, .. } = jobs[n];
            let index = &(*lines[n].as_ptr()).indices;
            let (mut sum, mut squares, mut products) = (zero, zero, [zero; 4]);
            for i in 0..8 {
                sum = sum.add16(index[i]);
                squares = squares.add32(index[i].dot16(index[i]));
                for c in 0..CHANNELS {
                    products[c] = products[c].add32(index[i].dot16(texels[i][c]));
                }
            }
            let (sum, squares) = (sum.dot16(ones).to_float(), squares.to_float());
            let inverse = W::allf(64.).divf(squares.mulf(sums.count).subf(sum.mulf(sum)).maxf(W::allf(1.)));
            let mut wanted = [zero; 4];
            for c in 0..CHANNELS {
                let step = products[c].to_float().subf(sum.mulf(sums.mean[c])).mulf(sums.count).mulf(inverse);
                let first = sums.mean[c].mulf(W::allf(64.)).subf(step.mulf(sum).mulf(sums.inverse));
                let last = first.addf(step.mulf(format.last));
                wanted[c] = first.rounded().pack_i16(last.rounded()).pick(interleave);
            }
            let mut new = MaybeUninit::<Line<W>>::uninit();
            let shown = stored::<W, CHANNELS>(wanted, format, held!(g), &raw mut (*new.as_mut_ptr()).endpoints);
            let scale = between(&shown, &(*g).unit_twice, format, low_twice);
            indices::<W, CHANNELS, SHOWN>(&jobs[n], &shown, held!(g), &(*g).places, scale, new.as_mut_ptr());
            let (old, new) = (lines[n].as_mut_ptr(), new.as_ptr());
            let less = (*old).error.gt32((*new).error).and_not((*old).off.xor((*new).off));
            let better = (*old).off.and_not((*new).off).or(less);
            for c in 0..CHANNELS {
                (*old).endpoints[c] = (*new).endpoints[c].when(better, (*old).endpoints[c]);
            }
            for i in 0..8 {
                (*old).indices[i] = (*new).indices[i].when(better, (*old).indices[i]);
            }
            (*old).error = (*new).error.when(better, (*old).error);
            (*old).off = (*new).off.when(better, (*old).off);
        });
    }
}

/// The steps of the indices in a unit of place, over 2^15, twice: `range` holds the steps from the first to the last.
///
/// # Safety
///
/// The instructions of `W`; so for all that follow.
#[inline(always)]
unsafe fn steps_in<W: Wide>(range: W, format: &LineFormats<W>, low_twice: W) -> W {
    // SAFETY: by contract.
    unsafe { format.steps.divf(range).minf(W::allf(32767.)).rounded().pick(low_twice) }
}

/// Where the endpoints are on the axis `unit`: the first place, twice, and the steps in a unit of place.
#[inline(always)]
unsafe fn between<W: Wide, const CHANNELS: usize>(shown: &[W; 4], unit: &[W; CHANNELS], format: &LineFormats<W>, low_twice: W) -> (W, W) {
    // SAFETY: by contract.
    unsafe {
        let mut places = W::all32(0);
        for c in 0..CHANNELS {
            places = places.add16(shown[c].mul16(unit[c]));
        }
        let (first, last) = (places.shl32::<16>().shr32_signed::<16>(), places.shr32_signed::<16>());
        let range = last.sub32(first).to_float().maxf(W::allf(1.));
        (places.pick(low_twice), steps_in(range, format, low_twice))
    }
}

/// The endpoints nearest to those `wanted` (64 times them, both in each i32), with the low bit that suits the channels best: as
/// the card has them, and at `endpoints` as they are stored, where there has to be room for them. `held`: with four channels.
#[inline(always)]
unsafe fn stored<W: Wide, const CHANNELS: usize>(
    mut wanted: [W; 4],
    format: &LineFormats<W>,
    held: Option<&Held<W>>,
    endpoints: *mut [W; 4],
) -> [W; 4] {
    // SAFETY: by contract.
    unsafe {
        let (zero, most, ones) = (W::all32(0), W::all16(255 * 64), W::all16(1));
        let (half, below) = (W::all16(64), W::all16(127));
        // how far, squared, over the channels, from the nearest endpoint whose low bit is 0, is 1
        let mut far = [zero; 2];
        for c in 0..CHANNELS {
            let mut value = wanted[c].max16(zero).min16(most);
            if c == 3
                && let Some(held) = held
            {
                value = value.max16(held.at_full.and(most)).and_not(held.at_zero);
            }
            // now 64 times an endpoint of the format, 128 times one without its low bit
            wanted[c] = value.mul_q15(format.scale);
            let even = half.sub16(wanted[c].add16(half).and(below));
            let odd = half.sub16(wanted[c].and(below));
            far = [far[0].add16(even.mul16(even)), far[1].add16(odd.mul16(odd))];
        }
        let for_both = far[1].dot16(ones).sub32(far[0].dot16(ones)).shr32_signed::<31>();
        let mut odd = for_both.when(format.one_low_bit, far[0].gt16(far[1]));
        if let Some(held) = held {
            odd = odd.or(held.at_full).and_not(held.at_zero.or(held.under_full));
        }
        let mut shown = [zero; 4];
        for c in 0..CHANNELS {
            let when_even = wanted[c].add16(half).shr16_signed::<7>().min16(format.most);
            let when_odd = wanted[c].shr16_signed::<7>();
            let with_low_bit = when_odd.when(odd, when_even).shl16::<1>().sub16(odd);
            let mut without = wanted[c].add16(W::all16(32)).shr16_signed::<6>();
            if c == 3
                && let Some(held) = held
            {
                let under_most = format.under_most.or(format.under_most.shl32::<16>());
                without = without.min16(under_most).when(held.under_full, without);
            }
            let stored = without.when(format.no_low_bit, with_low_bit);
            (*endpoints)[c] = stored;
            shown[c] = stored.mul16(format.expand).shr16_signed::<6>();
        }
        shown
    }
}

/// The index of each texel between the endpoints that the card has, `scale` being what [`between`] gives, and the error of what
/// the card shows for it: `((64 - w) * a + w * b + 32) >> 6` is `a + mul_q15((b - a) << 6, w << 3)`.
///
/// `line`: room for one, whose endpoints are left as they are. `held`: with four channels.
#[inline(always)]
unsafe fn indices<W: Wide, const CHANNELS: usize, const SHOWN: bool>(
    job: &Job<W>,
    endpoints: &[W; 4],
    held: Option<&Held<W>>,
    places: &EachTexel<W>,
    (first, by): (W, W),
    line: *mut Line<W>,
) {
    // SAFETY: by contract.
    unsafe {
        let Job {
            texels,
            set,
            format,
            shown,
            ..
        } = *job;
        let zero = W::all32(0);
        let (low_twice, high_twice) = (W::in_both_halves(&LOW_TWICE), W::in_both_halves(&HIGH_TWICE));
        let (mut from, mut difference) = ([zero; 4], [zero; 4]);
        for c in 0..CHANNELS {
            from[c] = endpoints[c].pick(low_twice);
            difference[c] = endpoints[c].pick(high_twice).sub16(from[c]).shl16::<6>();
        }
        let (mut error, mut off) = (zero, zero);
        for i in 0..8 {
            let nearest = places[i].sub16(first).mul_q15(by).max16(zero).min16(format.last_twice);
            let index = keep_ends(held, texels[i][3], nearest, format.last_twice).and(set[i]);
            (*line).indices[i] = index;
            let weight = index.shl16::<6>().mul_q15(format.weight).shl16::<3>();
            for c in 0..CHANNELS {
                let missed = texels[i][c].sub16(from[c]).sub16(difference[c].mul_q15(weight)).and(set[i]);
                if SHOWN && c < 3 {
                    off = off.or(missed.abs16().mul16(texels[i][3]).sub_u16_saturating(W::all16(16 * 255)));
                    let missed = missed.shl16::<4>().mul_q15(shown[i]);
                    error = error.add32(missed.dot16(missed));
                    continue;
                }
                off = off.or(missed.add16(W::all16(16)).sub_u16_saturating(W::all16(32)));
                if cfg!(debug_assertions) && c == 3 {
                    let at_end = texels[i][3].eq16(zero).or(texels[i][3].eq16(W::all16(255)));
                    let lost = at_end.and(set[i]).and_not(missed.eq16(zero));
                    assert_eq!(
                        lost.eq32(zero).top_bits(),
                        255,
                        "an alpha of 0 or 255 comes out as it is: `held` sees to it"
                    );
                }
                let missed = if SHOWN { missed.shl16::<4>() } else { missed };
                error = error.add32(missed.dot16(missed));
            }
        }
        (*line).error = error;
        (*line).off = W::all32(-1).and_not(off.eq32(zero));
    }
}

/// What the alphas of eight sets ask of their lines, so that 0 and 255 come out as they are, and nothing else comes out at 255
/// in a set all just under it: masks.
#[derive(Clone, Copy)]
struct Held<W> {
    /// Endpoints whose alpha is 0, is 255; lines whose alpha may not reach 255, which their low bits of 0 see to.
    at_zero: W,
    at_full: W,
    under_full: W,
    /// Texels of alpha 0 take the first index, texels of alpha 255 the last.
    zero_first: W,
    full_last: W,
    /// Lines whose alpha is the same at both ends.
    constant: W,
}

/// Alphas that reach 0 or 255 and differ by less than this are taken for one: the line is left to the colours. (3, 5, 17 and 33
/// were tried: worse, on both sides.)
const NEARLY_CONSTANT: i32 = 9;

#[inline(always)]
unsafe fn held<W: Wide>(texels: &Texels<W>, set: &EachTexel<W>) -> Held<W> {
    // SAFETY: by contract.
    unsafe {
        let (zero, full) = (W::all32(0), W::all16(255));
        let (mut least, mut most) = (full, zero);
        for i in 0..8 {
            least = least.min16(texels[i][3].or(full.and_not(set[i])));
            most = most.max16(texels[i][3].and(set[i]));
        }
        // the least in the low half of each i32, the most in the high one
        let low = W::all32(0xffff);
        let ends = least
            .min16(least.shr32::<16>())
            .and(low)
            .or(most.max16(most.shl32::<16>()).and_not(low));
        let (at_zero, at_full) = (ends.eq16(zero), ends.eq16(full));
        // 250 to 254 all over
        let under_full = ends.gt16(W::pairs16(249, -1)).and_not(ends.gt16(W::pairs16(i16::MAX, 254)));
        let (low_twice, high_twice) = (W::in_both_halves(&LOW_TWICE), W::in_both_halves(&HIGH_TWICE));
        let zero_first = at_zero.pick(low_twice).and_not(at_zero.pick(high_twice));
        let full_last = at_full.pick(high_twice).and_not(at_full.pick(low_twice));
        let range = ends.shr32::<16>().sub32(ends.and(low));
        let constant = W::all32(NEARLY_CONSTANT).gt32(range).and(zero_first.or(full_last));
        Held {
            at_zero: at_zero.or(at_zero.pick(low_twice).and(constant)),
            at_full: at_full.or(at_full.pick(high_twice).and(constant)),
            under_full: under_full.eq32(W::all32(-1)),
            zero_first: zero_first.and_not(constant),
            full_last: full_last.and_not(constant),
            constant,
        }
    }
}

/// `index`, but for the texels whose alpha says which one they have.
#[inline(always)]
unsafe fn keep_ends<W: Wide>(held: Option<&Held<W>>, alpha: W, index: W, last: W) -> W {
    let Some(held) = held else { return index };
    // SAFETY: by contract.
    unsafe {
        let full = alpha.eq16(W::all16(255)).and(held.full_last);
        let zero = alpha.eq16(W::all32(0)).and(held.zero_first);
        index.max16(full.and(last)).and_not(zero)
    }
}
