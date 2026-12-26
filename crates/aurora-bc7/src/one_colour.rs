//! Blocks of one colour whose alpha varies.
//!
//! In mode 6 both endpoints give their low bit to every channel, so a channel is
//! exact when its own low bit is that one. The others take the value below at one
//! end and the value above at the other, and are exact at the eight middle
//! indices. A ramp of 14 from end to end goes through each of its fifteen values.
//! In mode 5 the colour is always exact, with four values of alpha: better for a
//! cut-out, or for a few values far apart. So a block comes out exact, alpha and
//! all, when its alpha moves by no more than
//! - 13, if the channels have the same low bit, and the alpha is from 1 to 254;
//! - 6, from 4 to 251, if they do not; 5, from 5 to 250, if one of them is 0 or
//!   255, which has no value on one side;
//! - 3 whatever the colour and wherever the alpha is.
//!
//! The first look at a block writes the first of these (`ramps_of_14`). The others
//! come here in batches: mode 5 is made of all of them, and has a third exactly;
//! for the rest, a few endpoints of mode 6 are tried around the line that suits the
//! alpha best.
//!
//! What a block becomes depends on nothing but its texels, never on the seven
//! others of its group: a level made by bands has the blocks of a level made in
//! one go.

use std::mem::MaybeUninit;

use crate::{
    bits::{self, Stored},
    encode::ORDER,
    fit_channel::{ChannelJob, ChannelLine, fit_channel},
    line_format::{LineFormats, MODE_5},
    tables::exact_endpoints,
    texels::{BATCH, EachTexel, GROUPS, LANES, extremes},
    wide::{FIRST_BYTE, INTERLEAVE16, LOW_TWICE, Wide},
};

/// Of eight blocks, those of the lanes `asked`, which have one colour each: the ones that a ramp of 14 has exactly, alpha and all, are
/// written. Returns their lanes. `alphas`: of each row, an u8 for each texel, those of a block in the i32 of its lane; `colour`: the same
/// of R, G and B, for the first row. `out`: where the blocks go in a row, in the order of `encode::ORDER`.
///
/// # Safety
///
/// The instructions of `W`; room for 128 bytes at `out`.
#[inline(always)]
pub(crate) unsafe fn ramps_of_14<W: Wide>(alphas: &[W; 4], colour: &[W; 3], asked: u8, out: *mut u8) -> u8 {
    /// The low byte of each i32 in both of its halves.
    const BYTE_TWICE: [u8; 16] = [0, 128, 0, 128, 4, 128, 4, 128, 8, 128, 8, 128, 12, 128, 12, 128];
    // SAFETY: by contract.
    unsafe {
        let one = W::all32(1);
        let [red, green, blue] = *colour;
        let bit = red.and(one);
        let same_bit = red.xor(green).or(red.xor(blue)).and(one);
        let least = alphas[0].min_u8(alphas[1]).min_u8(alphas[2].min_u8(alphas[3]));
        let least = least.min_u8(least.shr32::<16>());
        let least = least.min_u8(least.shr32::<8>()).and(W::all32(255));
        // the last endpoint is 14 above, 254 or 255 at the most
        let first = least.sub32(least.xor(bit).and(one)).min16(bit.add32(W::all32(240)));

        let from = first.pick(W::in_both_halves(&FIRST_BYTE));
        let (index, both) = (W::in_both_halves(&INDEX), W::pairs16(1 | 16 << 8, 1 | 16 << 8));
        let (mut beyond, mut indices) = (same_bit, [one; 4]);
        for y in 0..4 {
            // (nothing is borrowed from one byte to the next: no alpha is below)
            let place = alphas[y].sub32(from);
            let inside = place.min_u8(W::all16(14 | 14 << 8));
            beyond = beyond.or(place.xor(inside));
            indices[y] = index.pick(inside).dot8(both);
        }
        let is_exact = beyond.eq32(W::all32(0)).and(first.gt32(W::all32(-1))).top_bits() as u8 & asked;
        if is_exact == 0 {
            return 0;
        }

        let interleave = W::in_both_halves(&INTERLEAVE16);
        let halves = [
            indices[0].pack_u8(indices[1]).pick(interleave),
            indices[2].pack_u8(indices[3]).pick(interleave),
        ];
        let twice = W::in_both_halves(&BYTE_TWICE);
        let endpoints = [
            red.pick(twice).shr16::<1>(),
            green.pick(twice).shr16::<1>(),
            blue.pick(twice).shr16::<1>(),
            first.pick(twice).shr16::<1>().add16(W::pairs16(0, 7)),
        ];
        let words = bits::line_of_one_low_bit(endpoints, bit, halves);
        let mut aside = [0u8; 16];
        let aside = aside.as_mut_ptr();
        let to = std::array::from_fn(|lane| {
            if is_exact >> lane & 1 == 1 {
                out.wrapping_add(16 * ORDER[lane])
            } else {
                aside
            }
        });
        bits::store(words, &to);
        is_exact
    }
}

/// The blocks at `blocks`, 64 bytes each, written at `out`. Nobody counts them, for none is off by the rule: a colour is one level off
/// at most, an alpha sixteen (`INWARDS`).
///
/// # Safety
///
/// The instructions of `W`; 64 bytes at each of `blocks`, room for 16 at each of `out`; `count` is 1 at least.
#[inline(always)]
pub(crate) unsafe fn fit<W: Wide>(blocks: &[*const u8; BATCH], out: &[*mut u8; BATCH], count: usize) {
    let count = count.min(BATCH);
    let groups = count.div_ceil(LANES);
    let mut room = MaybeUninit::<[Eight<W>; GROUPS]>::uninit();
    let mut lines = Stored::<BATCH>::new();
    // SAFETY: by contract; the memory is ours, and only the groups that have just been written are read.
    unsafe {
        // Mode 5 first: it has a third of them exactly.
        let room = room.as_mut_ptr().cast::<Eight<W>>();
        let format = LineFormats::all(&MODE_5[1]);
        for n in 0..groups {
            room.add(n).write(Eight::load(&*blocks.as_ptr().add(LANES * n).cast()));
        }
        let jobs: [ChannelJob<W>; GROUPS] = std::array::from_fn(|n| {
            let alpha = &(*room.add(n.min(groups - 1))).alpha;
            ChannelJob {
                values: alpha,
                format: &format,
                shown: alpha,
                alpha,
            }
        });
        let mut alphas = [const { MaybeUninit::<ChannelLine<W>>::uninit() }; GROUPS];
        fit_channel::<W, true, false>(&jobs[..groups], &mut alphas);
        for (n, line) in alphas[..groups].iter().enumerate() {
            let line = line.assume_init_ref();
            // (mode 6 is never off by the rule: it is always better than a line that is)
            let loss = W::all32(i32::MAX).when(line.off, line.error);
            lines.put(LANES * n, &[line.endpoints], &line.indices, loss, W::all32(0));
        }
        macro_rules! in_mode_5 {
            ($block:expr) => {{
                // index 1 everywhere shows the colour
                let [red, green, blue] = (*blocks[$block].cast::<[u8; 3]>()).map(exact_endpoints);
                let colour = [0, 1].map(|end| u32::from_le_bytes([red[end], green[end], blue[end], 0]));
                let made = bits::channel_apart::<{ bits::FIVE }>(0, (colour, 0x1111_1111_1111_1111), lines.line($block));
                out[$block].cast::<[u8; 16]>().write_unaligned(made.to_le_bytes());
            }};
        }
        let (mut left, mut len) = ([0u8; BATCH], 0);
        for block in 0..count {
            if lines.loss(block) == 0 {
                in_mode_5!(block);
            } else {
                left[len] = block as u8;
                len += 1;
            }
        }
        for some in left[..len].chunks(LANES) {
            // (the last one fills the rest)
            let which: [usize; LANES] = std::array::from_fn(|lane| usize::from(some[lane.min(some.len() - 1)]));
            let loss = which.map(|block| lines.loss(block));
            let eight = Eight::<W>::load(&which.map(|block| blocks[block]));
            let better = search(&eight, W::load(loss.as_ptr().cast()), &which.map(|block| out[block]));
            for lane in (0..some.len()).filter(|lane| better >> lane & 1 == 0) {
                in_mode_5!(which[lane]);
            }
        }
    }
}

/// The index that a ramp of 14 has for each of its fifteen values.
const INDEX: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 15];

/// Eight blocks.
struct Eight<W> {
    alpha: EachTexel<W>,
    least: W,
    most: W,
    colour: [W; 3],
    /// Masks: there is an alpha of 0, of 255; it comes out as it is.
    from_zero: W,
    to_full: W,
    /// The largest alpha that an endpoint may have: a block all from 250 to 254 never shows 255.
    largest: W,
    /// How many channels have an odd value, an even one, the value 0 (none below), the value 255 (none above).
    odd: W,
    even: W,
    zeros: W,
    fulls: W,
}

/// How far inwards of the alphas the endpoints may be that the others are tried around, two levels further at most. Whatever the
/// endpoints, an alpha between them comes out ten levels off at most, and one beyond them as far off as it is from the nearest: so
/// none is more than sixteen, and nothing is off by the rule.
const INWARDS: i32 = 14;

/// The endpoints of the alpha that cost the least so far; the cost is the squared error of all the channels.
struct Best<W> {
    cost: W,
    first: W,
    last: W,
}
impl<W: Wide> Best<W> {
    /// # Safety
    ///
    /// The instructions of `W`; so for all that follow.
    #[inline(always)]
    unsafe fn none() -> Self {
        // SAFETY: by contract.
        unsafe {
            Best {
                cost: W::all32(i32::MAX),
                first: W::all32(0),
                last: W::all32(255),
            }
        }
    }
}

impl<W: Wide> Eight<W> {
    /// # Safety
    ///
    /// 64 bytes at each block.
    #[inline(always)]
    unsafe fn load(blocks: &[*const u8; LANES]) -> Self {
        const ALPHA: [u8; 16] = [3, 7, 11, 15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: by contract.
        unsafe {
            let (zero, one, low) = (W::all32(0), W::all32(1), W::all32(255));
            let mut alpha = [zero; 8];
            for y in 0..4 {
                macro_rules! row {
                    ($lane:expr) => {
                        W::load_halves(blocks[$lane].add(16 * y), blocks[$lane + 4].add(16 * y)).pick(W::in_both_halves(&ALPHA))
                    };
                }
                let row = row!(0).zip_low32(row!(1)).zip_low64(row!(2).zip_low32(row!(3)));
                (alpha[2 * y], alpha[2 * y + 1]) = (row.and(W::all16(255)), row.shr16::<8>());
            }
            let (mut least, mut most) = (alpha[0], alpha[0]);
            for alpha in &alpha[1..] {
                least = least.min16(*alpha);
                most = most.max16(*alpha);
            }
            let (least, most) = extremes(least, most);
            let texels = blocks.map(|block| block.cast::<u32>().read_unaligned());
            let texels = W::load(texels.as_ptr().cast());
            let colour = [texels.and(low), texels.shr32::<8>().and(low), texels.shr32::<16>().and(low)];
            let (mut odd, mut zeros, mut fulls) = (zero, zero, zero);
            for value in colour {
                odd = odd.add32(value.and(one));
                zeros = zeros.sub32(value.eq32(zero));
                fulls = fulls.sub32(value.eq32(low));
            }
            let to_full = most.eq32(low);
            Eight {
                alpha,
                least,
                most,
                colour,
                from_zero: least.eq32(zero),
                to_full,
                largest: W::all32(254).when(least.gt32(W::all32(249)).and_not(to_full), low),
                odd,
                even: W::all32(3).sub32(odd),
                zeros,
                fulls,
            }
        }
    }

    /// The squared error of the colours with these endpoints. `beyond`: how many texels have an index of 4 or more, of 8, of 12, in
    /// halves.
    #[inline(always)]
    unsafe fn colour_cost(&self, first: W, last: W, beyond: [W; 3]) -> W {
        // SAFETY: by contract.
        unsafe {
            let (one, ones) = (W::all32(1), W::all16(1));
            let (first_odd, last_odd) = (first.and(one).eq32(one), last.and(one).eq32(one));
            let same = first_odd.eq32(last_odd);
            let (wrong_first, wrong_last) = (self.even.when(first_odd, self.odd), self.even.when(last_odd, self.odd));
            let no_neighbour = self.zeros.when(first_odd, self.fulls);
            // channels one level off at the indices from 0, 4, 8 and 12 on
            let (below, above) = (self.odd.when(last_odd, self.even), self.odd.when(first_odd, self.even));
            let off = [
                wrong_first.when(same, below),
                no_neighbour.when(same, below),
                no_neighbour.when(same, above),
                wrong_last.when(same, above),
            ];
            let mut cost = off[0].shl32::<4>();
            for quarter in 0..3 {
                // (16 texels at most, by 3 channels at most)
                let more = off[quarter + 1].sub32(off[quarter]).and(W::all32(0xffff));
                cost = cost.add32(beyond[quarter].dot16(ones).dot16(more));
            }
            cost
        }
    }

    /// These endpoints where they cost less than `best`, are in order and inside the scale.
    #[inline(always)]
    unsafe fn keep(&self, best: &mut Best<W>, cost: W, first: W, last: W) {
        // SAFETY: by contract.
        unsafe {
            let fits = last.gt32(first).and(first.gt32(W::all32(-1))).and_not(last.gt32(self.largest));
            let less = best.cost.gt32(cost).and(fits);
            *best = Best {
                cost: cost.when(less, best.cost),
                first: first.when(less, best.first),
                last: last.when(less, best.last),
            };
        }
    }

    /// The endpoints of a ramp of 14 around the alphas, their low bit being `bit`.
    #[inline(always)]
    unsafe fn ramp_of_14(&self, bit: W) -> [W; 2] {
        // SAFETY: by contract.
        unsafe {
            let one = W::all32(1);
            let first = self.least.add32(self.most).shr32::<1>().sub32(W::all32(7));
            let first = first.add32(first.xor(bit).and(one));
            let highest = self.largest.sub32(W::all32(14));
            let highest = highest.sub32(highest.xor(bit).and(one));
            let first = first.when(first.gt32(W::all32(0)), bit);
            let first = highest.when(first.gt32(highest), first);
            [first, first.add32(W::all32(14))]
        }
    }

    /// Mode 6 with these endpoints.
    ///
    /// # Safety
    ///
    /// Room for 16 bytes at each of `out`.
    #[inline(always)]
    unsafe fn write(&self, best: &Best<W>, indices: &EachTexel<W>, out: &[*mut u8; LANES]) {
        // SAFETY: by contract.
        unsafe {
            let (zero, one, two) = (W::all32(0), W::all32(1), W::all32(2));
            let (first_bit, last_bit) = (best.first.and(one), best.last.and(one));
            let same = first_bit.eq32(last_bit);
            let mut endpoints = [zero; 4];
            // -1 becomes 1, 256 becomes 254
            macro_rules! inside {
                ($value:expr) => {{
                    let value = $value;
                    let value = value.sub32(value.gt32(W::all32(255)).and(two));
                    value.add32(zero.gt32(value).and(two))
                }};
            }
            for c in 0..3 {
                let value = self.colour[c];
                let (first_off, last_off) = (value.xor(first_bit).and(one), value.xor(last_bit).and(one));
                // one below at the first end and one above at the last; above alone when only one end is off
                let to_first = zero.sub32(first_off).when(same, first_off);
                endpoints[c] = inside!(value.add32(to_first)).or(inside!(value.add32(last_off)).shl32::<16>());
            }
            endpoints[3] = best.first.or(best.last.shl32::<16>());
            bits::mode_6(&endpoints, indices, out);
        }
    }
}

/// Mode 6 with the best endpoints that a few tries find. Returns the lanes where it loses less than `five_loss`, what mode 5 loses.
///
/// # Safety
///
/// The instructions of `W`; room for 16 bytes at each of `out`.
#[inline(always)]
unsafe fn search<W: Wide>(eight: &Eight<W>, five_loss: W, out: &[*mut u8; LANES]) -> u32 {
    // SAFETY: by contract.
    unsafe {
        let (zero, one, ones) = (W::all32(0), W::all32(1), W::all16(1));
        let low_twice = W::in_both_halves(&LOW_TWICE);
        // The steps of the indices in a unit of alpha, over 2^15, twice; these have to fit in 16 bits: small ranges are made
        // sixteen times as large first.
        macro_rules! steps_in {
            ($range:expr) => {{
                let range = $range;
                let grown = W::all32(16).when(W::all32(16).gt32(range), one);
                let steps = W::allf(15. * 32768.)
                    .divf(range.to_float().mulf(grown.to_float()))
                    .minf(W::allf(32767.))
                    .rounded();
                (grown.pick(low_twice), steps.pick(low_twice))
            }};
        }
        let mut best = Best::none();
        macro_rules! try_endpoints {
            ($first:expr, $last:expr, $except:expr) => {{
                let first = $first.and_not(eight.from_zero);
                let last = W::all32(255).when(eight.to_full, $last);
                let range = last.sub32(first);
                let (grown, by) = steps_in!(range);
                let (from, difference) = (first.pick(low_twice), range.pick(low_twice).shl16::<6>());
                let (mut error, mut beyond) = (zero, [zero; 3]);
                for alpha in &eight.alpha {
                    let place = alpha.sub16(from);
                    let index = place.mul16(grown).mul_q15(by).max16(zero).min16(W::all16(15));
                    let weight = index.shl16::<6>().mul_q15(W::all16(2185)).shl16::<3>();
                    let missed = place.sub16(difference.mul_q15(weight));
                    error = error.add32(missed.dot16(missed));
                    beyond = [
                        beyond[0].sub16(index.gt16(W::all16(3))),
                        beyond[1].sub16(index.gt16(W::all16(7))),
                        beyond[2].sub16(index.gt16(W::all16(11))),
                    ];
                }
                let cost = error.add32(eight.colour_cost(first, last, beyond));
                eight.keep(&mut best, W::all32(i32::MAX).when($except, cost), first, last);
            }};
        }
        let range = eight.most.sub32(eight.least);
        let too_wide = range.gt32(W::all32(19));
        if too_wide.top_bits() != 255 {
            for bit in [zero, one] {
                let [first, last] = eight.ramp_of_14(bit);
                try_endpoints!(first, last, too_wide);
            }
        }
        // The line that suits even steps from the least to the most best.
        let (grown, by) = steps_in!(range);
        let from = eight.least.pick(low_twice);
        let (mut distances, mut sum, mut squares, mut products) = (zero, zero, zero, zero);
        for alpha in &eight.alpha {
            let distance = alpha.sub16(from);
            let index = distance.mul16(grown).mul_q15(by);
            distances = distances.add16(distance);
            sum = sum.add16(index);
            squares = squares.add32(index.dot16(index));
            products = products.add32(index.dot16(distance));
        }
        let (distances, sum) = (distances.dot16(ones).to_float(), sum.dot16(ones).to_float());
        let (squares, products) = (squares.to_float(), products.to_float());
        let sixteen = W::allf(16.);
        let determinant = squares.mulf(sixteen).subf(sum.mulf(sum)).maxf(W::allf(1.));
        let step = products.mulf(sixteen).subf(sum.mulf(distances)).divf(determinant);
        let first = distances.subf(step.mulf(sum)).mulf(W::allf(1. / 16.)).addf(eight.least.to_float());
        let last = first.addf(step.mulf(W::allf(15.)));
        // Its endpoints with the low bit that most channels have, then two further on either side of each.
        let bit = eight.odd.gt32(one).and(one);
        let half = bit.to_float().mulf(W::allf(0.5));
        macro_rules! nearest {
            ($value:expr) => {
                $value.mulf(W::allf(0.5)).subf(half).rounded().shl32::<1>().add32(bit)
            };
        }
        let first = nearest!(first);
        let first = first.when(first.gt32(zero), bit);
        let inwards = eight.least.add32(W::all32(INWARDS));
        let first = first.min16(inwards.sub32(inwards.xor(bit).and(one)));
        let highest = eight.largest.sub32(eight.largest.xor(bit).and(one));
        let last = nearest!(last);
        let last = highest.when(last.gt32(highest), last);
        let inwards = eight.most.sub32(W::all32(INWARDS));
        let last = last.max16(inwards.add32(inwards.xor(bit).and(one)));
        for (first_step, last_step) in [(0, 0), (-2, 0), (2, 0), (0, -2), (0, 2)] {
            try_endpoints!(first.add32(W::all32(first_step)), last.add32(W::all32(last_step)), zero);
        }

        let (grown, by) = steps_in!(best.last.sub32(best.first));
        let from = best.first.pick(low_twice);
        let mut indices = [zero; 8];
        for i in 0..8 {
            let place = eight.alpha[i].sub16(from);
            indices[i] = place.mul16(grown).mul_q15(by).max16(zero).min16(W::all16(15));
        }
        eight.write(&best, &indices, out);
        five_loss.gt32(best.cost).top_bits()
    }
}
