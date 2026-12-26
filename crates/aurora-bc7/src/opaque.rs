//! Opaque blocks that one line does not hold: too far from them, by the rule.
//!
//! The sums of a block foretell what each other form would lose: the best partition
//! in two (mode 1) and in three (modes 2 and 0) among those that win most often, the
//! best channel to store apart (modes 4 and 5). The forms are made in the order
//! foretold, as long as the next one promises a fifth less than what there is. The
//! few blocks that none of these saves are looked at again, with every partition and
//! every way to store a channel apart.

use std::{mem::MaybeUninit, ops::Range};

use crate::{
    foretell::{ALL, COLOUR_APART, ChannelApart, Foretold, Kept, OPAQUE, channel_apart, partitions},
    forms::{BY_MODE_0, BY_MODE_1, BY_MODE_2, Form, OFF, Trials},
    processor::Kernels,
    texels::{BATCH, LANES, load, sums},
    wide::Wide,
};

/// What the rounding of the endpoints adds to the squared error foretold, for modes 1, 2 and 0: measured.
const ROUNDING: [f32; 3] = [30., 70., 70.];
/// The first choices: the best partition of each of the three modes, and the best channel apart.
const CHOICES: usize = 4;
/// What the next of these may lose at most, by what is foretold, of what there is: less of a gain than that is not worth a try. (It
/// saves one in five, for 2 % more of the error of these blocks.)
const WORTH_A_TRY: f32 = 0.8;

/// The first `count` blocks, 64 bytes each at `blocks`, whose alpha is not looked at. `loss`: the squared error of what is at
/// `out`, all of which is off; then of what is there after. Returns a bit for each that is off still.
///
/// # Safety
///
/// The instructions of `W`; 64 bytes at each of `blocks`, room for 16 at each of `out`.
#[inline(always)]
pub(crate) unsafe fn first<W: Kernels>(blocks: &[*const u8; BATCH], loss: &mut [u32; BATCH], out: &[*mut u8; BATCH], count: usize) -> u64 {
    let count = count.min(BATCH);
    let mut trials = Trials::new(blocks, out, loss.map(|error| error | OFF));
    // SAFETY: by contract.
    unsafe {
        let every_texel = [W::all16(-1); 8];
        // the forms of each block and what they would lose, the least first
        let mut foretold = [[0f32; BATCH]; CHOICES];
        let mut in_order = [[0u32; BATCH]; CHOICES];
        for first in (0..count).step_by(2 * LANES) {
            let texels = [
                load::<W>(&*blocks.as_ptr().add(first).cast(), 16),
                load::<W>(&*blocks.as_ptr().add(first + LANES).cast(), 16),
            ];
            let sums = [sums::<W, 3>(&texels[0], &every_texel), sums::<W, 3>(&texels[1], &every_texel)];
            let (texels, sums) = ([&texels[0], &texels[1]], [&sums[0], &sums[1]]);
            let best = partitions::<W, 3, false, _, _, _, _, _>(&OPAQUE, texels, sums, None, &mut MaybeUninit::uninit());
            for eight in 0..2 {
                let apart = channel_apart::<W>(sums[eight]);
                let (mut errors, mut forms) = ([apart.error; CHOICES], [apart.form(); CHOICES]);
                for kind in 0..3 {
                    errors[kind] = best[eight].error[kind].addf(W::allf(ROUNDING[kind]));
                    forms[kind] = best[eight].partition[kind].shl32::<8>().or(W::all32(BY_KIND[kind].code() as i32));
                }
                for (a, b) in [(0, 1), (2, 3), (0, 2), (1, 3), (1, 2)] {
                    let change = forms[a].xor(forms[b]).and(errors[b].ltf(errors[a]));
                    (errors[a], errors[b]) = (errors[a].minf(errors[b]), errors[a].maxf(errors[b]));
                    (forms[a], forms[b]) = (forms[a].xor(change), forms[b].xor(change));
                }
                for rank in 0..CHOICES {
                    errors[rank].store(foretold[rank].as_mut_ptr().add(first + LANES * eight).cast());
                    forms[rank].store(in_order[rank].as_mut_ptr().add(first + LANES * eight).cast());
                }
            }
        }
        let mut forms = [(0u8, Form::with_subsets(BY_MODE_1, 0)); BATCH];
        for (foretold, in_order) in foretold.iter().zip(&in_order) {
            let mut len = 0;
            for block in 0..count {
                // those that are off, whose loss has the top bit; those that this form is foretold to do good
                forms[len % BATCH] = (block as u8, Form::from_code(in_order[block]));
                len += usize::from(foretold[block] < WORTH_A_TRY * trials.loss[block] as f32);
            }
            trials.run::<W, false>(&forms[..len], false);
        }
        *loss = trials.loss.map(|loss| loss & !OFF);
        trials.off(count)
    }
}
/// The forms with subsets, in the order of `Foretold`.
const BY_KIND: [Form; 3] = [
    Form::with_subsets(BY_MODE_1, 0),
    Form::with_subsets(BY_MODE_2, 0),
    Form::with_subsets(BY_MODE_0, 0),
];

/// Forms tried for a block that no first choice has saved; and for one whose squared error is in the range below. Of those one
/// in thirty is saved up to 4000, one in five hundred above: measured. (Beyond the range nothing saves them either, but they are
/// few, they show the most, and the next forms often take a good part of what they lose.)
const TRIED: usize = 24;
const TRIED_IN_VAIN: usize = 6;
const HOPELESS: Range<u32> = 3000..8000;

/// Blocks that no first choice has saved, `BATCH` at the most; `loss`: their squared errors. Of all the forms there are, those that lose
/// the least by the sums. Returns a bit for each that is off after that.
///
/// # Safety
///
/// As `first`.
#[inline(always)]
pub(crate) unsafe fn again<W: Kernels>(blocks: &[*const u8], loss: &[u32; BATCH], out: &[*mut u8]) -> u64 {
    let count = blocks.len().min(out.len()).min(BATCH);
    let mut trials = Trials::new(blocks, out, loss.map(|loss| loss | OFF));
    // SAFETY: by contract.
    unsafe {
        let every_texel = [W::all16(-1); 8];
        for first in (0..count).step_by(2 * LANES) {
            let here = (count - first).min(2 * LANES);
            let which: [usize; 2 * LANES] = std::array::from_fn(|i| first + if i < here { i } else { 0 });
            let blocks = which.map(|block| blocks[block]);
            let texels = [
                load::<W>(&*blocks.as_ptr().cast(), 16),
                load::<W>(&*blocks.as_ptr().add(LANES).cast(), 16),
            ];
            let sums = [sums::<W, 3>(&texels[0], &every_texel), sums::<W, 3>(&texels[1], &every_texel)];
            let mut kept = MaybeUninit::uninit();
            let foretold = partitions::<W, 3, true, _, _, _, _, _>(&ALL, [&texels[0], &texels[1]], [&sums[0], &sums[1]], None, &mut kept);
            let apart = [channel_apart::<W>(&sums[0]), channel_apart::<W>(&sums[1])];
            let most = which.map(|block| if HOPELESS.contains(&loss[block]) { TRIED_IN_VAIN } else { TRIED });
            let promising = promising::<W>(&foretold, kept.as_ptr(), &apart, &most);
            let (mut forms, mut len) = ([(0u8, Form::with_subsets(BY_MODE_1, 0)); 2 * LANES * TRIED], 0);
            for i in 0..here {
                // the most promising ones, then as many as there is room for of those that come next, all alike
                let mut room = most[i];
                for step in &promising {
                    for (sixteen, step) in step.iter().enumerate() {
                        let mut set = step[2 * (i % LANES) + i / LANES].reverse_bits();
                        while set != 0 && room > 0 {
                            let form = EVERY_FORM[16 * sixteen + set.trailing_zeros() as usize];
                            forms[len] = (which[i] as u8, form);
                            len += 1;
                            room -= 1;
                            set &= set - 1;
                        }
                    }
                }
            }
            trials.run::<W, false>(&forms[..len], true);
        }
        trials.off(count)
    }
}

/// How many forms an opaque block can have, those of mode 6 aside: the partitions of modes 1, 2 and 0, then each colour apart in
/// three ways.
const PARTITIONS: usize = 64 + 64 + 16;
const FORMS: usize = PARTITIONS + 9;
/// These, and some in excess to make ten times sixteen.
static EVERY_FORM: [Form; 160] = {
    let mut forms = [BY_KIND[0]; 160];
    let mut i = 0;
    while i < FORMS {
        forms[i] = if i < PARTITIONS {
            Form::from_code(BY_KIND[i / 64].code() | ((i % 64) as u32) << 8)
        } else {
            let i = i - PARTITIONS;
            Form::channel_apart(COLOUR_APART[i % 3], (i / 3) as u8 + 1)
        };
        i += 1;
    }
    forms
};

/// Of the forms of sixteen blocks, those foretold to lose the least, `most` of them at the most: first those that are among them
/// for sure, then those of the next step of the scale, of which some have to be left out. A bit for each form, from the top one
/// down, sixteen forms in each u16; a u16 for each block, the second eight blocks in the odd ones.
///
/// # Safety
///
/// The instructions of `W`; `kept` as `partitions` writes it, the partitions in three included.
#[inline(always)]
unsafe fn promising<W: Wide>(
    foretold: &[Foretold<W>; 2],
    kept: *const Kept<W>,
    apart: &[ChannelApart<W>; 2],
    most: &[usize; 2 * LANES],
) -> [[[u16; 2 * LANES]; 10]; 2] {
    // SAFETY: by contract; each cost is written before it is read.
    unsafe {
        let zero = W::all32(0);
        // What each form would lose, on a scale where the best is at 0 and twice as much at 64. Nothing beyond 256 is worth a
        // trial.
        let far = W::allf(256.);
        let (mut best, mut scale) = ([apart[0].error, apart[1].error], [zero; 2]);
        for eight in 0..2 {
            for kind in 0..3 {
                best[eight] = best[eight].minf(foretold[eight].error[kind].addf(W::allf(ROUNDING[kind])));
            }
            scale[eight] = W::allf(64.).divf(best[eight].maxf(W::allf(1.)));
        }
        macro_rules! sixteen {
            ($eight:ident, $value:expr) => {{
                let mut rounded = [zero; 2];
                for $eight in 0..2 {
                    rounded[$eight] = $value.rounded();
                }
                rounded[0].and(W::all32(0xffff)).or(rounded[1].shl32::<16>())
            }};
        }
        let mut costs = MaybeUninit::<[W; 160]>::uninit();
        let costs = costs.as_mut_ptr().cast::<W>();
        for kind in 0..3 {
            let least = sixteen!(
                eight,
                foretold[eight].error[kind]
                    .addf(W::allf(ROUNDING[kind]))
                    .subf(best[eight])
                    .mulf(scale[eight])
                    .minf(far)
            );
            let by = sixteen!(
                eight,
                foretold[eight].unit[kind]
                    .mulf(scale[eight])
                    .mulf(W::allf(32768. / 8.))
                    .minf(W::allf(32767.))
            );
            for i in 0..if kind == 2 { 16 } else { 64 } {
                let less = (*kept).best[kind].sub16((*kept).each[kind][i]).min16(W::all16(4095)).shl16::<3>();
                *costs.add(64 * kind + i) = least.add16_saturating(less.mul_q15(by));
            }
        }
        for colour in 0..3 {
            for form in 0..3 {
                *costs.add(PARTITIONS + 3 * colour + form) = sixteen!(
                    eight,
                    apart[eight].each[colour][form].subf(best[eight]).mulf(scale[eight]).minf(far)
                );
            }
        }
        // The highest step below which there are not too many, by halves.
        let limit: [i16; 2 * LANES] = std::array::from_fn(|i| most[i / 2 + i % 2 * LANES] as i16);
        let limit = W::load(limit.as_ptr().cast());
        let mut step = zero;
        let mut half = 128;
        while half > 0 {
            let next = step.add16(W::all16(half));
            let mut below = zero;
            for i in 0..FORMS {
                below = below.sub16(next.gt16(*costs.add(i)));
            }
            step = step.when(below.gt16(limit), next);
            half /= 2;
        }
        let mut found = [[[0u16; 2 * LANES]; 10]; 2];
        for (sixteen, forms) in (0..FORMS).step_by(16).enumerate() {
            let (mut below, mut there) = (zero, zero);
            for i in forms..forms + 16 {
                let (mut is_below, mut is_there) = (zero, zero);
                if i < FORMS {
                    (is_below, is_there) = (step.gt16(*costs.add(i)), step.eq16(*costs.add(i)));
                }
                below = below.add16(below).sub16(is_below);
                there = there.add16(there).sub16(is_there);
            }
            below.store(found[0][sixteen].as_mut_ptr().cast());
            there.store(found[1][sixteen].as_mut_ptr().cast());
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{tables::subset, tests::pictures::Dice, wide::Portable};

    fn floats(register: Portable) -> [f32; LANES] {
        let mut lanes = [0.; LANES];
        // SAFETY: there is room for 32 bytes.
        unsafe { register.store(lanes.as_mut_ptr().cast()) };
        lanes
    }
    fn halves(register: Portable) -> [i16; 2 * LANES] {
        let mut lanes = [0; 2 * LANES];
        // SAFETY: there is room for 32 bytes.
        unsafe { register.store(lanes.as_mut_ptr().cast()) };
        lanes
    }

    #[test]
    fn the_forms_tried_are_those_foretold_to_lose_the_least() {
        let mut dice = Dice(7);
        for turn in 0..60 {
            // Two colours, by one of the partitions: the nearer to one another and the noisier, the more forms come close to it.
            let blocks: [[u8; 64]; 2 * LANES] = std::array::from_fn(|_| {
                let (first, apart, noise) = (subset(2, dice.below(64) as usize, 0), dice.around(60), dice.below(12) as i32);
                std::array::from_fn(|i| (100 + apart * i32::from(first >> (i / 4) & 1) + dice.around(noise)) as u8)
            });
            let most: [usize; 2 * LANES] = std::array::from_fn(|block| [TRIED_IN_VAIN, TRIED][(block + turn) % 2]);
            let blocks = blocks.each_ref().map(|block| block.as_ptr());
            // SAFETY: plain loops, over sixteen blocks that are there.
            let (foretold, kept, apart, tried) = unsafe {
                let every_texel = [Portable::all16(-1); 8];
                let texels = [0, LANES].map(|first| load::<Portable>(&*blocks.as_ptr().add(first).cast(), 16));
                let sums = [0, 1].map(|eight| sums::<_, 3>(&texels[eight], &every_texel));
                let mut kept = MaybeUninit::uninit();
                let foretold =
                    partitions::<_, 3, true, _, _, _, _, _>(&ALL, [&texels[0], &texels[1]], [&sums[0], &sums[1]], None, &mut kept);
                let apart = [0, 1].map(|eight| channel_apart(&sums[eight]));
                let tried = promising(&foretold, kept.as_ptr(), &apart, &most);
                (foretold, kept, apart, tried)
            };
            for block in 0..2 * LANES {
                let (eight, lane, half) = (block / LANES, block % LANES, 2 * (block % LANES) + block / LANES);
                let of = |register: Portable| floats(register)[lane];
                let first_error = |kind: usize| of(foretold[eight].error[kind]) + ROUNDING[kind];
                let best = (0..3).map(first_error).fold(of(apart[eight].error), f32::min);
                let scale = 64. / best.max(1.);
                // what each form would lose, in steps, as one adds and multiplies
                let steps: Vec<f32> = (0..FORMS)
                    .map(|form| {
                        if form >= PARTITIONS {
                            let form = form - PARTITIONS;
                            return (of(apart[eight].each[form / 3][form % 3]) - best) * scale;
                        }
                        let (kind, partition) = (form / 64, form % 64);
                        // SAFETY: `partitions` has written the 64 of the first two kinds and the 16 of the third.
                        let [the_best, this] = unsafe {
                            let kept = kept.as_ptr();
                            [(*kept).best[kind], (*kept).each[kind][partition]].map(|register| i32::from(halves(register)[half]))
                        };
                        let less = (the_best - this).min(4095) as f32 * (of(foretold[eight].unit[kind]) * scale).min(8.);
                        ((first_error(kind) - best) * scale).min(256.) + less
                    })
                    .collect();
                let is_in = |set: usize, form: usize| tried[set][form / 16][half] << (form % 16) & 0x8000 != 0;
                let sure = (0..FORMS).filter(|form| is_in(0, *form)).count();
                let last = (0..FORMS)
                    .filter(|form| is_in(0, *form) || is_in(1, *form))
                    .map(|form| steps[form])
                    .fold(0., f32::max);
                let tried = (0..FORMS).filter(|form| is_in(0, *form) || is_in(1, *form)).count();
                assert!(sure <= most[block] && tried > 0, "{sure} and {tried} of {}", most[block]);
                for form in (0..FORMS).filter(|form| !is_in(0, *form) && !is_in(1, *form)) {
                    // (the whole numbers of the function are within two steps of these)
                    assert!(
                        steps[form] > last - 4.,
                        "form {form} is left out at {}, another tried at {last}",
                        steps[form]
                    );
                    assert!(
                        tried > most[block] || steps[form] > 252.,
                        "{tried} tried, and room for form {form} at {}",
                        steps[form]
                    );
                }
            }
        }
    }
}
