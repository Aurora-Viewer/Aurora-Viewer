//! One channel stored apart from the three others, as modes 4 and 5 can: eight
//! blocks side by side, each with its own format, and the exact errors.
//!
//! Steps and method are those of `fit`, without an axis: the values are places
//! already.

use std::mem::MaybeUninit;

use crate::{
    fit::MOST_GROUPS,
    line_format::LineFormats,
    texels::{EachTexel, extremes},
    wide::{HIGH_TWICE, LOW_TWICE, Wide},
};

/// Eight channels to store.
#[derive(Clone, Copy)]
pub(crate) struct ChannelJob<'a, W> {
    pub(crate) values: &'a EachTexel<W>,
    pub(crate) format: &'a LineFormats<W>,
    /// When `SHOWN`: how much each value counts, over 2^15, and the alpha of its texel.
    pub(crate) shown: &'a EachTexel<W>,
    pub(crate) alpha: &'a EachTexel<W>,
}

/// Eight channels as they are stored.
#[derive(Clone, Copy)]
pub(crate) struct ChannelLine<W> {
    /// Both in each i32.
    pub(crate) endpoints: W,
    pub(crate) indices: EachTexel<W>,
    /// The squared error; 256 times that when `SHOWN`.
    pub(crate) error: W,
    /// A mask: a value is off by the rule.
    pub(crate) off: W,
}

/// What the steps leave to one another, for a group.
struct Group<W> {
    least: W,
    most: W,
    /// What an index is made of: the first value, twice; the steps in a unit of it, over 2^15, once the distances have been
    /// multiplied by `grown`.
    first: W,
    by: W,
    grown: W,
    /// Sums: of the distances to the least value, of the indices, of their squares, of the products of the two.
    distances: W,
    index_sums: [W; 3],
    /// The endpoints as the card has them.
    shown: W,
    /// Masks: the least alpha is 0, the most is 255, and an endpoint is there, which these get back; all are from 250 to 254.
    from_zero: W,
    to_full: W,
    under_full: W,
}

/// `ALPHA`: the channel is the alpha, whose 0 and 255 come out as they are. `SHOWN`: it is a colour, of blocks that have an
/// alpha, and counts as much as that one shows it.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn fit_channel<W: Wide, const ALPHA: bool, const SHOWN: bool>(
    jobs: &[ChannelJob<W>],
    lines: &mut [MaybeUninit<ChannelLine<W>>],
) {
    let groups = jobs.len().min(MOST_GROUPS).min(lines.len());
    let mut room = MaybeUninit::<[Group<W>; MOST_GROUPS]>::uninit();
    // SAFETY: by contract; the memory is ours, and a step only reads what an earlier one has written for the same groups.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        macro_rules! each_group {
            ($group:ident, $n:ident, $step:block) => {
                for $n in 0..groups {
                    let $group = room.add($n);
                    $step
                }
            };
        }
        let zero = W::all32(0);
        let ones = W::all16(1);
        let (low_twice, high_twice) = (W::in_both_halves(&LOW_TWICE), W::in_both_halves(&HIGH_TWICE));

        each_group!(g, n, {
            let values = jobs[n].values;
            let (mut least, mut most) = (values[0], values[0]);
            for value in &values[1..] {
                least = least.min16(*value);
                most = most.max16(*value);
            }
            ((*g).least, (*g).most) = extremes(least, most);
            if ALPHA {
                (*g).from_zero = (*g).least.eq32(zero);
                (*g).to_full = (*g).most.eq32(W::all32(255));
                (*g).under_full = (*g).least.gt32(W::all32(249)).and_not((*g).to_full);
            }
        });
        // The steps in a unit have to fit in 16 bits: small ranges are made eight times as large first.
        macro_rules! steps_in {
            ($group:expr, $format:expr, $range:expr) => {{
                let range = $range;
                let grown = W::all32(8).when(W::all32(8).gt32(range), W::all32(1));
                (*$group).grown = grown.pick(low_twice);
                (*$group).by = $format
                    .steps
                    .divf(range.to_float().mulf(grown.to_float()).maxf(W::allf(1.)))
                    .minf(W::allf(32767.))
                    .rounded()
                    .pick(low_twice);
            }};
        }
        // Even steps between the extremes, then the line that suits those indices best.
        each_group!(g, n, {
            steps_in!(g, jobs[n].format, (*g).most.sub32((*g).least));
            (*g).first = (*g).least.pick(low_twice);
        });
        each_group!(g, n, {
            let mut distances = zero;
            let mut sums = [zero; 3];
            for value in jobs[n].values {
                let distance = value.sub16((*g).first);
                let index = distance.mul16((*g).grown).mul_q15((*g).by);
                distances = distances.add16(distance);
                sums = [
                    sums[0].add16(index),
                    sums[1].add32(index.dot16(index)),
                    sums[2].add32(index.dot16(distance)),
                ];
            }
            ((*g).distances, (*g).index_sums) = (distances, sums);
        });
        each_group!(g, n, {
            let format = jobs[n].format;
            let [sum, squares, products] = (*g).index_sums;
            let (sum, squares, products) = (sum.dot16(ones).to_float(), squares.to_float(), products.to_float());
            let distances = (*g).distances.dot16(ones).to_float();
            let (sixteen, last) = (W::allf(16.), format.last);
            let mut numerator = products.mulf(sixteen).subf(sum.mulf(distances));
            let mut determinant = squares.mulf(sixteen).subf(sum.mulf(sum));
            // the line through 0, when the least alpha has to stay there; through 255
            let (from_zero, to_full) = if ALPHA {
                ((*g).from_zero.and_not((*g).to_full), (*g).to_full.and_not((*g).from_zero))
            } else {
                (zero, zero)
            };
            if ALPHA {
                numerator = products.when(from_zero, numerator);
                determinant = squares.when(from_zero, determinant);
                // the same from the other end: last - index for the index, range - distance for the distance
                let range = (*g).most.sub32((*g).least).to_float();
                let from_end = sixteen
                    .mulf(last)
                    .mulf(range)
                    .subf(range.mulf(sum))
                    .subf(last.mulf(distances))
                    .addf(products);
                let squares_from_end = sixteen.mulf(last).mulf(last).subf(last.mulf(sum).mulf(W::allf(2.))).addf(squares);
                numerator = from_end.when(to_full, numerator);
                determinant = squares_from_end.when(to_full, determinant);
            }
            let step = numerator.divf(determinant.maxf(W::allf(1.)));
            let mut first = distances.subf(step.mulf(sum)).mulf(W::allf(1. / 16.)).addf((*g).least.to_float());
            let mut end = first.addf(step.mulf(last));
            if ALPHA {
                let full = W::allf(255.);
                end = step.mulf(last).when(from_zero, end);
                first = full.subf(step.mulf(last)).when(to_full, first).and_not((*g).from_zero);
                end = full.when((*g).to_full, end);
            }
            macro_rules! stored {
                ($value:expr) => {{
                    let stored = $value
                        .mulf(format.scale_float)
                        .maxf(W::allf(0.))
                        .minf(format.most_float)
                        .rounded();
                    // the one before the largest at most, where nothing may come out at 255 (these numbers are small: the
                    // high half of the i32 stays 0)
                    if ALPHA {
                        stored.min16(format.under_most).when((*g).under_full, stored)
                    } else {
                        stored
                    }
                }};
            }
            let endpoints = stored!(first).or(stored!(end).shl32::<16>());
            (*lines[n].as_mut_ptr()).endpoints = endpoints;
            (*g).shown = endpoints.mul16(format.expand).shr16_signed::<6>();
        });
        each_group!(g, n, {
            let (first, last) = ((*g).shown.and(W::all32(0xffff)), (*g).shown.shr32::<16>());
            (*g).first = (*g).shown.pick(low_twice);
            // (one value alone may have its endpoints in the other order)
            steps_in!(g, jobs[n].format, last.sub32(first));
        });

        // The index of each value, and the error of what the card shows for it: see `fit`.
        each_group!(g, n, {
            let ChannelJob {
                values,
                format,
                shown,
                alpha,
            } = jobs[n];
            let line = lines[n].as_mut_ptr();
            let from = (*g).shown.pick(low_twice);
            let difference = (*g).shown.pick(high_twice).sub16(from).shl16::<6>();
            let (mut error, mut off) = (zero, zero);
            for i in 0..8 {
                let value = values[i];
                let mut index = value
                    .sub16((*g).first)
                    .mul16((*g).grown)
                    .mul_q15((*g).by)
                    .max16(zero)
                    .min16(format.last_twice);
                if ALPHA {
                    // (where both endpoints show 255, any would do: a texel of 255 has the last one there as well)
                    index = index.max16(value.eq16(W::all16(255)).and(format.last_twice));
                }
                (*line).indices[i] = index;
                let weight = index.shl16::<6>().mul_q15(format.weight).shl16::<3>();
                let missed = value.sub16(from).sub16(difference.mul_q15(weight));
                if SHOWN {
                    off = off.or(missed.abs16().mul16(alpha[i]).sub_u16_saturating(W::all16(16 * 255)));
                    let missed = missed.shl16::<4>().mul_q15(shown[i]);
                    error = error.add32(missed.dot16(missed));
                    continue;
                }
                error = error.add32(missed.dot16(missed));
                off = off.or(missed.add16(W::all16(16)).sub_u16_saturating(W::all16(32)));
                if cfg!(debug_assertions) && ALPHA {
                    let lost = value.eq16(zero).or(value.eq16(W::all16(255))).and_not(missed.eq16(zero));
                    assert_eq!(lost.eq32(zero).top_bits(), 255, "an alpha of 0 or 255 comes out as it is");
                }
            }
            (*line).error = error;
            (*line).off = W::all32(-1).and_not(off.eq32(zero));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        line_format::{LineFormat, MODE_4_NARROW, MODE_4_WIDE, MODE_5},
        tests::pictures::Dice,
        texels::LANES,
        wide::Portable,
    };

    fn lanes<T: Default + Copy, const N: usize>(register: Portable) -> [T; N] {
        let mut lanes = [T::default(); N];
        assert_eq!(size_of_val(&lanes), 32);
        // SAFETY: there is room for 32 bytes.
        unsafe { register.store(lanes.as_mut_ptr().cast()) };
        lanes
    }

    /// What the card shows with each index.
    fn steps([first, last]: [i32; 2], last_index: i32) -> Vec<i32> {
        let weights: &[i32] = if last_index == 3 {
            &[0, 21, 43, 64]
        } else {
            &[0, 9, 18, 27, 37, 46, 55, 64]
        };
        weights
            .iter()
            .map(|weight| (first * (64 - weight) + last * weight + 32) >> 6)
            .collect()
    }

    #[test]
    fn each_value_takes_the_nearest_step_and_the_error_is_what_the_card_shows() {
        let mut dice = Dice(53);
        let formats: [(&LineFormat, u32, i32); 3] = [(&MODE_5[1], 8, 3), (&MODE_4_NARROW[1], 6, 7), (&MODE_4_WIDE[1], 6, 3)];
        for round in 0..1500 {
            let (format, bits, last_index) = formats[round % 3];
            let values: [[i16; LANES]; 16] = {
                let ranges: [u32; LANES] = std::array::from_fn(|lane| if lane < 5 { dice.below(12) } else { dice.below(256) });
                let least = ranges.map(|range| dice.below(256 - range));
                std::array::from_fn(|_| std::array::from_fn(|lane| (least[lane] + dice.below(ranges[lane] + 1)) as i16))
            };
            // (two texels in each i32, two apart in a row)
            let texels: EachTexel<Portable> = std::array::from_fn(|i| {
                let first = i / 2 * 4 + i % 2;
                let both: [[i16; 2]; LANES] = std::array::from_fn(|lane| [values[first][lane], values[first + 2][lane]]);
                // SAFETY: 32 bytes are there.
                unsafe { Portable::load(both.as_ptr().cast()) }
            });
            let mut line = [MaybeUninit::uninit()];
            // SAFETY: plain loops.
            let line = unsafe {
                let job = ChannelJob {
                    values: &texels,
                    format: &LineFormats::all(format),
                    shown: &texels,
                    alpha: &texels,
                };
                fit_channel::<Portable, false, false>(&[job], &mut line);
                line[0].assume_init_ref()
            };
            let endpoints: [[i16; 2]; LANES] = lanes::<[i16; 2], LANES>(line.endpoints);
            let (errors, off) = (lanes::<i32, LANES>(line.error), lanes::<i32, LANES>(line.off));
            for lane in 0..LANES {
                let ends = endpoints[lane].map(|end| i32::from(end) << (8 - bits) | i32::from(end) >> (2 * bits - 8));
                let steps = steps(ends, last_index);
                let (mut error, mut is_off) = (0, false);
                for i in 0..8 {
                    let indices = lanes::<[i16; 2], LANES>(line.indices[i])[lane];
                    for (half, index) in indices.into_iter().enumerate() {
                        let value = i32::from(values[i / 2 * 4 + i % 2 + 2 * half][lane]);
                        let missed = value - steps[index as usize];
                        let least = steps.iter().map(|step| (value - step).abs()).min().unwrap();
                        // (the index is found among even steps; those of the card are that to half a 64th of the range)
                        let slack = 1 + (ends[1] - ends[0]).abs() / 64;
                        assert!(missed.abs() <= least + slack, "{value} among {steps:?}: {index}");
                        error += missed * missed;
                        is_off |= missed.abs() > 16;
                    }
                }
                assert_eq!((errors[lane], off[lane] != 0), (error, is_off), "{steps:?}");
            }
        }
    }
}
