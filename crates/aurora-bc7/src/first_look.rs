//! The first look at every block, eight side by side as they are in a level and 64
//! at a time. It tells which ones have a single colour, or a single alpha, and
//! writes the easy ones at once. Those are the blocks of one colour whose alpha
//! a ramp has exactly (`one_colour`), and the opaque ones whose colours keep to a
//! line as they go from dark to light: three in four of those that have several
//! colours, in most textures.
//!
//! `one_line` looks for the direction in which the colours of a block spread the
//! most, and for the place of each texel along it. Here the place is known before:
//! it is the brightness, the plain sum of the three channels. Sixteen even steps
//! between the darkest texel and the brightest give each one an index, and the line
//! that suits those indices best gives the endpoints. That is as good as the other
//! way as long as red - green and blue - green follow the line too: the sums say
//! how far they are from it, and the blocks where they are too far are left to
//! `one_line`.
//!
//! What a block loses is not computed. The sums also bound the error of each of its
//! values, and a block is only written when that is enough to say that none is off
//! by the rule: nobody counts those.
//!
//! See `one_line` for the way in which the steps are laid out.

#[cfg(test)]
mod tests;

use std::mem::MaybeUninit;

use crate::{
    bits,
    one_colour::ramps_of_14,
    texels::{BATCH, GROUPS, LANES, extremes},
    wide::{BY_CHANNEL, FIRST_BYTE, INTERLEAVE16, LOW_TWICE, Wide},
};

/// How far the two differences of a block may be from its line: the sum of their squares over its texels. A block that is written
/// here loses some 6 % more than what `one_line` makes of it.
const OFF_THE_LINE: f32 = 128.;
/// What that can move one value by at most, squared and in steps of two levels, when those squares sum to 1. (A channel is a third of
/// the brightness and of twice a difference less the other one; and no line leaves all of its error to one of 16 texels.)
const OF_A_VALUE: f32 = 5. / 9. * 15. / 16. / 4.;
/// Each endpoint goes outwards by so much before it is rounded, in steps of two levels. The texels at the ends are the ones that
/// count the most, and there is nothing beyond an endpoint.
const OUTWARDS: f32 = 0.1;

/// What is seen of a batch. For each group: a bit for each lane.
pub(crate) struct Seen {
    /// Every texel of the block has the same colour, and it is not written; every one has the same alpha.
    pub(crate) one_colour: [u8; GROUPS],
    pub(crate) one_alpha: [u8; GROUPS],
    /// The block is written.
    pub(crate) is_done: [u8; GROUPS],
    /// The alpha of the first texel of each block, 255 when nobody keeps it.
    pub(crate) alpha: [u32; BATCH],
    /// The last texel that a block was all of, and that block.
    pub(crate) last: (u32, [u8; 16]),
}
impl Seen {
    pub(crate) const NOTHING: Seen = Seen {
        one_colour: [0; GROUPS],
        one_alpha: [0; GROUPS],
        is_done: [0; GROUPS],
        alpha: [255; BATCH],
        last: (0, bits::one_texel([0; 4]).to_le_bytes()),
    };
}

/// What the steps leave to one another, for a group.
struct Group<W> {
    /// R, G and B of each row: an u8 for each texel, those of a block in the i32 of its lane.
    texels: [[W; 3]; 4],
    /// The same of the alpha, when it is kept.
    alphas: [W; 4],
    /// Eight times the brightness of texels 0 and 2 of each row, then of 1 and 3; the least and the most of each block.
    places: [W; 8],
    least: W,
    most: W,
    /// Eight times the sums of R, G and B.
    sums: [W; 3],
    /// The squares of red - green and of blue - green, once their means are taken off: 1024 times their sum.
    spread: W,
    /// Which lanes are worth a line: a mask.
    is_open: W,
    /// What an index is made of: the first place, twice, and the steps in a unit of place, over 2^15, twice.
    first: W,
    by: W,
    /// The sums of the indices, of their squares, of their products with each channel.
    index_sums: [W; 2],
    products: [W; 3],
    /// The endpoints as they are stored, seven bits, both in each i32.
    endpoints: [W; 3],
}

/// Eight blocks side by side at each of `from`, their rows `stride` bytes apart. The lanes hold them in the order of `encode::ORDER`; those
/// that are written go to `out` in the order of the texture, and nothing says what is left there in the places of the others.
///
/// # Safety
///
/// The instructions of `W`; 4 rows of 128 bytes at each of the first `groups` of `from`, room for 128 at each of as many of `out`.
#[inline(always)]
pub(crate) unsafe fn look<W: Wide, const ALPHA: bool>(
    from: &[*const u8; GROUPS],
    stride: usize,
    out: &[*mut u8; GROUPS],
    groups: usize,
    seen: &mut Seen,
) {
    let mut room = MaybeUninit::<[Group<W>; GROUPS]>::uninit();
    // The groups that have work left, one after the other: a list costs less than a branch in each step.
    let (mut open, mut count) = ([0; GROUPS], 0);
    let (mut ramps, mut ramp_count) = ([0; GROUPS], 0);
    seen.is_done = [0; GROUPS];
    // SAFETY: by contract; the memory is ours, and a step only reads what an earlier one has written for the same groups.
    unsafe {
        let room = room.as_mut_ptr().cast::<Group<W>>();
        let zero = W::all32(0);
        let ones = W::all16(1);
        let by_channel = W::in_both_halves(&BY_CHANNEL);
        let low_twice = W::in_both_halves(&LOW_TWICE);
        let interleave = W::in_both_halves(&INTERLEAVE16);

        // Eight times the texels 0 and 2 of a row, then 1 and 3.
        let halves = [W::all16(8), W::all16(8 << 8)];
        for n in 0..groups.min(GROUPS) {
            let (g, from) = (room.add(n), from[n]);
            // The empty parts of a texture, and those of one colour, have the same texel everywhere: eight blocks at once. Two corners
            // tell nearly always.
            let texel = from.cast::<u32>().read_unaligned() | if ALPHA { 0 } else { 0xff00_0000 };
            let everywhere = W::all32(texel as i32);
            macro_rules! differs {
                ($at:expr) => {
                    W::load(from.add($at)).xor(everywhere)
                };
            }
            macro_rules! is_nothing {
                ($differs:expr) => {{
                    let differs = if ALPHA { $differs } else { $differs.shl32::<8>() };
                    differs.eq32(zero).top_bits() == 255
                }};
            }
            if is_nothing!(differs!(0).or(differs!(3 * stride + 96))) {
                let mut differs = zero;
                for y in 0..4 {
                    let two = differs!(y * stride).or(differs!(y * stride + 32));
                    differs = differs.or(two).or(differs!(y * stride + 64)).or(differs!(y * stride + 96));
                }
                if is_nothing!(differs) {
                    if seen.last.0 != texel {
                        seen.last = (texel, bits::one_texel(texel.to_le_bytes()).to_le_bytes());
                    }
                    let two_blocks = W::in_both_halves(&seen.last.1);
                    for at in [0, 32, 64, 96] {
                        two_blocks.store(out[n].add(at));
                    }
                    (seen.one_colour[n], seen.one_alpha[n], seen.is_done[n]) = (0, 255, 255);
                    continue;
                }
            }
            let (mut least, mut most) = (W::all16(i16::MAX), zero);
            let (mut sums, mut energy) = ([zero; 3], zero);
            let mut alphas = [zero; 4];
            for y in 0..4 {
                macro_rules! two_blocks {
                    ($i:expr) => {
                        W::load(from.add(y * stride + 32 * $i)).pick(by_channel)
                    };
                }
                let (a, b, c, d) = (two_blocks!(0), two_blocks!(1), two_blocks!(2), two_blocks!(3));
                let (rg, ba) = ([a.zip_low32(b), c.zip_low32(d)], [a.zip_high32(b), c.zip_high32(d)]);
                let texels = [rg[0].zip_low64(rg[1]), rg[0].zip_high64(rg[1]), ba[0].zip_low64(ba[1])];
                if ALPHA {
                    alphas[y] = ba[0].zip_high64(ba[1]);
                }
                for i in 0..2 {
                    let half = halves[i];
                    let [red, green, blue] = [texels[0].dot8(half), texels[1].dot8(half), texels[2].dot8(half)];
                    let place = red.add16(green).add16(blue);
                    (*g).places[2 * y + i] = place;
                    (least, most) = (least.min16(place), most.max16(place));
                    let (red, blue) = (red.sub16(green), blue.sub16(green));
                    energy = energy.add32(red.dot16(red)).add32(blue.dot16(blue));
                    sums = [sums[0].add16(red), sums[1].add16(green), sums[2].add16(blue)];
                }
                (*g).texels[y] = texels;
            }
            (*g).alphas = alphas;
            let (least, most) = extremes(least, most);
            ((*g).least, (*g).most) = (least, most);
            let [red, green, blue] = [
                sums[0].dot16(ones).to_float(),
                sums[1].dot16(ones).to_float(),
                sums[2].dot16(ones).to_float(),
            ];
            (*g).sums = [red.addf(green), green, blue.addf(green)];
            // (exactly 0 when neither varies)
            let spread = energy.to_float().mulf(W::allf(16.)).subf(red.mulf(red)).subf(blue.mulf(blue));
            (*g).spread = spread;
            let one_colour = spread.eq32(zero).and(least.eq32(most));
            seen.one_colour[n] = one_colour.top_bits() as u8;
            let mut is_open = W::all32(-1);
            if ALPHA {
                let alpha = alphas[0].pick(W::in_both_halves(&FIRST_BYTE));
                let varies = alphas[0]
                    .xor(alpha)
                    .or(alphas[1].xor(alpha))
                    .or(alphas[2].xor(alpha))
                    .or(alphas[3].xor(alpha));
                let one_alpha = varies.eq32(zero);
                seen.one_alpha[n] = one_alpha.top_bits() as u8;
                ramps[ramp_count] = n;
                ramp_count += usize::from(seen.one_colour[n] & !seen.one_alpha[n] != 0);
                alpha.shr32::<24>().store(seen.alpha.as_mut_ptr().add(LANES * n).cast());
                is_open = one_alpha.and(alpha.eq32(is_open));
            } else {
                seen.one_alpha[n] = 255;
            }
            is_open = is_open.and_not(one_colour);
            (*g).is_open = is_open;
            open[count] = n;
            count += usize::from(is_open.top_bits() != 0);
        }

        // Sixteen even steps between the darkest texel and the brightest.
        macro_rules! steps_in {
            ($range:expr) => {
                W::allf(15. * 32768.)
                    .divf($range)
                    .minf(W::allf(32767.))
                    .rounded()
                    .pick(low_twice)
            };
        }
        for &n in &open[..count] {
            let g = room.add(n);
            (*g).by = steps_in!((*g).most.sub32((*g).least).to_float());
            (*g).first = (*g).least.pick(low_twice);
        }
        for &n in &open[..count] {
            let g = room.add(n);
            let (first, by) = ((*g).first, (*g).by);
            let (mut sums, mut products) = ([zero; 2], [zero; 3]);
            for y in 0..4 {
                let even = (*g).places[2 * y].sub16(first).mul_q15(by);
                let odd = (*g).places[2 * y + 1].sub16(first).mul_q15(by);
                let index = even.or(odd.shl16::<8>());
                sums = [sums[0].add16(even.add16(odd)), sums[1].add16(index.dot8(index))];
                for c in 0..3 {
                    products[c] = products[c].add16((*g).texels[y][c].dot8(index));
                }
            }
            (*g).index_sums = sums;
            (*g).products = products;
        }

        // The line that suits those indices best, and how far the differences are from it.
        for &n in &open[..count] {
            let g = room.add(n);
            let [sum, squares] = (*g).index_sums;
            let (sum, squares) = (sum.dot16(ones).to_float(), squares.dot16(ones).to_float());
            let determinant = squares.mulf(W::allf(16.)).subf(sum.mulf(sum)).maxf(W::allf(1.));
            let over = W::allf(7.5).divf(determinant);
            let (sum_by_eight, by_sum) = (sum.mulf(W::allf(1. / 8.)), sum.mulf(W::allf(1. / 240.)));
            let sign = W::all32(i32::MIN);
            // half of what each channel gains from one endpoint to the other
            let mut gain = [zero; 3];
            // how far the endpoints are beyond what a block holds: the squares of whole steps, no less than those steps
            let mut beyond = zero;
            for c in 0..3 {
                let product = (*g).products[c].dot16(ones).to_float().mulf(W::allf(16.));
                gain[c] = product.subf(sum_by_eight.mulf((*g).sums[c])).mulf(over);
                let outwards = gain[c].and(sign).or(W::allf(OUTWARDS));
                // the endpoints are odd: (e - 1) / 2 is stored
                let middle = (*g).sums[c].mulf(W::allf(1. / 256.)).subf(gain[c].mulf(by_sum)).subf(W::allf(0.5));
                let (first, last) = (middle.subf(outwards), middle.addf(gain[c]).addf(outwards));
                let ends = first.rounded().pack_i16(last.rounded()).pick(interleave);
                (*g).endpoints[c] = ends.max16(zero).min16(W::all16(127));
                let cut = ends.sub16((*g).endpoints[c]);
                beyond = beyond.add32(cut.dot16(cut));
            }
            let sum = (*g).endpoints[0].add16((*g).endpoints[1]).add16((*g).endpoints[2]);
            let range = sum.dot16(W::pairs16(-16, 16));
            let (red, blue) = (gain[0].subf(gain[1]), gain[2].subf(gain[1]));
            let on_the_line = red
                .mulf(red)
                .addf(blue.mulf(blue))
                .mulf(determinant.mulf(W::allf(OF_A_VALUE / 900.)));
            let off = (*g).spread.mulf(W::allf(OF_A_VALUE / 1024.)).subf(on_the_line).maxf(zero);

            // Nobody looks at these blocks again, and no value may be more than 16 levels off. In levels, `all` being half of what the
            // brightness gains from end to end, one is off by no more than the sum of
            // - the root of 4 `off`, for the differences;
            // - 0.16 |gain - all / 3|: a texel is 1.2 steps at most from the line of the brightness, wherever the others are;
            // - 0.0936 |gain|, for the nearest of sixteen colours whose steps are not quite even;
            // - 1.2 + 3.6 |gain| / all: storing an endpoint moves it by 1.2 at most, and moves the places on the line too;
            // - 2 `beyond` (1 + |gain| / all), for the endpoints that have been cut;
            // or, beyond the last colour, than the sum of the same root, 0.16 all / 3, 1.2 and 2 `beyond`.
            // The channel that gains the most is the worst, unless it is one that goes the other way. Below, all this is in steps of two
            // levels, and times `all` instead of dividing by it.
            let all = gain[0].addf(gain[1]).addf(gain[2]);
            let highest = gain[0].maxf(gain[1]).maxf(gain[2]);
            let lowest = gain[0].minf(gain[1]).minf(gain[2]).minf(zero);
            let beyond = beyond.to_float();
            let flat = W::allf(7.5).subf(beyond).mulf(all);
            let third = all.mulf(all).mulf(W::allf(0.08 / 3.));
            let by = all.mulf(W::allf(0.1268)).addf(W::allf(1.8)).addf(beyond);
            let taken = highest.mulf(by).subf(third).maxf(third.subf(lowest.mulf(by)));
            let room = flat.subf(taken).maxf(zero);
            // (endpoints of the same brightness give no place to a texel)
            let is_near = off.mulf(all).mulf(all).ltf(room.mulf(room)).and(range.gt32(zero));
            // where no channel moves by two levels, any index will do
            let is_nearly_flat = highest.subf(lowest).ltf(W::allf(1.));
            let is_done = (*g)
                .is_open
                .and(off.ltf(W::allf(OFF_THE_LINE * OF_A_VALUE)))
                .and(is_near.or(is_nearly_flat));
            seen.is_done[n] = is_done.top_bits() as u8;
            // the places of the endpoints, low bit included
            (*g).first = sum.shl16::<4>().add16(W::all16(24)).pick(low_twice);
            (*g).by = steps_in!(range.to_float());
        }

        // The indices.
        let four_bits = W::all16(0x0f0f);
        for &n in &open[..count] {
            let g = room.add(n);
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
            let low_half = two_rows!(0, 2).or(two_rows!(1, 3).shl16::<4>()).pick(interleave);
            let high_half = two_rows!(4, 6).or(two_rows!(5, 7).shl16::<4>()).pick(interleave);
            let [red, green, blue] = (*g).endpoints;
            let words = bits::line_of_one_low_bit([red, green, blue, W::all16(127)], W::all32(1), [low_half, high_half]);
            bits::store_in_a_row(words, out[n]);
        }

        // (after the lines, which are written over the whole row)
        for &n in &ramps[..ramp_count] {
            let g = room.add(n);
            let asked = seen.one_colour[n] & !seen.one_alpha[n];
            seen.is_done[n] |= ramps_of_14(&(*g).alphas, &(*g).texels[0], asked, out[n]);
        }
    }
}
