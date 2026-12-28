//! What is foretold, against the same arithmetic done exactly.

use super::*;
/// (any set of instructions would do that every PC has: they all give the same bits)
#[cfg(target_arch = "aarch64")]
use crate::wide::Neon as Usual;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
use crate::wide::Portable as Usual;
#[cfg(target_arch = "x86_64")]
use crate::wide::Sse2 as Usual;
use crate::{
    forms::{BY_MODE_7, Form, OFF, Trials},
    tables::subset,
    tests::pictures::Dice,
    texels::{BATCH, LANES, load, sums},
    wide::Wide,
};
use std::mem::MaybeUninit;

/// The share of the energy along a line that indices of `steps` steps leave.
fn share(steps: f64) -> f64 {
    0.35 / (steps * steps)
}

/// The texels of a block with an alpha, whose colours count for as much as it shows them on the whole.
fn as_shown(texels: [[f64; 4]; 16]) -> [[f64; 4]; 16] {
    let weight = (texels.iter().map(|texel| (texel[3].max(64.) / 256.).powi(2)).sum::<f64>() / 16.).sqrt();
    texels.map(|[red, green, blue, alpha]| [red * weight, green * weight, blue * weight, alpha])
}

/// What a line through these texels leaves: the energy off its axis, and that share of the energy along it.
fn left(texels: &[[f64; 4]], share: f64) -> f64 {
    let count = texels.len() as f64;
    let mean: [f64; 4] = std::array::from_fn(|a| texels.iter().map(|texel| texel[a]).sum::<f64>() / count);
    let covariance: [[f64; 4]; 4] =
        std::array::from_fn(|a| std::array::from_fn(|b| texels.iter().map(|texel| (texel[a] - mean[a]) * (texel[b] - mean[b])).sum()));
    let energy: f64 = (0..4).map(|a| covariance[a][a]).sum();
    // (the axis comes out of any vector that is not square to it)
    let (mut axis, mut along) = ([0.9, 1., 1.1, 1.05], 0.);
    for _ in 0..12 {
        let turned = covariance.map(|row| row.iter().zip(&axis).map(|(a, b)| a * b).sum::<f64>());
        along = turned.iter().map(|a| a * a).sum::<f64>().sqrt();
        axis = turned.map(|a| a / along.max(1e-9));
    }
    energy - along + share * along
}

/// Blocks of two or three segments, all of them in one plane of colours; `channels`: 3, or 4 when the alpha is one of them.
#[test]
fn a_cut_leaves_what_it_is_said_to() {
    let mut dice = Dice(131);
    // of each kind with three channels, then of the first with four: what the cuts foretold to be the best leave, what they are said
    // to, and what the best ones leave
    let mut all = [[0.; 3]; 4];
    for round in 0..18 {
        let channels = if round % 3 == 2 { 4 } else { 3 };
        let lines = 2 + round as usize % 3 % 2;
        let blocks: [[[u8; 4]; 16]; 2 * LANES] = std::array::from_fn(|_| {
            let [corner, right, up] = [90, 60, 60].map(|most| [(); 4].map(|_| f64::from(dice.around(most))));
            let ends = [(); 3].map(|_| [(); 2].map(|_| [(); 2].map(|_| f64::from(dice.around(64)) / 64.)));
            let cut = if channels == 4 {
                (WITH_ALPHA.two[dice.below(WITH_ALPHA.two.len() as u32) as usize] & 63) as usize
            } else {
                dice.below(if lines == 3 { 16 } else { 64 }) as usize
            };
            std::array::from_fn(|texel| {
                let which = (0..lines).find(|which| subset(lines, cut, *which) >> texel & 1 == 1).unwrap();
                let step = f64::from(dice.below(65)) / 64.;
                let [first, last] = ends[which];
                let [x, y] = std::array::from_fn(|axis| first[axis] + (last[axis] - first[axis]) * step);
                let mut value = std::array::from_fn(|c| (127. + corner[c] / 3. + right[c] * x + up[c] * y).round() as u8);
                if channels == 3 {
                    value[3] = 255;
                }
                value
            })
        });
        let pointers = blocks.each_ref().map(|block| block.as_ptr().cast::<u8>());
        let mut kept = MaybeUninit::uninit();
        // SAFETY: every processor has these instructions, and the blocks are there.
        let foretold = unsafe {
            let texels = [0, LANES].map(|first| load::<Usual>(pointers[first..].first_chunk().unwrap(), 16));
            let every_texel = [Usual::all16(-1); 8];
            let texels = [&texels[0], &texels[1]];
            if channels == 4 {
                let [first, second] =
                    texels.map(|texels| AsShown::new(&texels.map(|texel| texel[3]), &sums::<Usual, 4>(texels, &every_texel)));
                let weights = Some([first.weight, second.weight]);
                partitions::<Usual, 4, false, _, _, _, _, _>(&WITH_ALPHA, texels, [&first.sums, &second.sums], weights, &mut kept)
            } else {
                let sums = texels.map(|texels| sums::<Usual, 3>(texels, &every_texel));
                partitions::<Usual, 3, false, _, _, _, _, _>(&ALL, texels, [&sums[0], &sums[1]], None, &mut kept)
            }
        };
        for (i, block) in blocks.iter().enumerate() {
            let mut texels = block.map(|texel| texel.map(f64::from));
            if channels == 4 {
                texels = as_shown(texels);
            }
            for kind in 0..if channels == 4 { 1 } else { 3 } {
                let (mut partition, mut error) = ([0u32; LANES], [0f32; LANES]);
                // SAFETY: as above.
                unsafe {
                    foretold[i / LANES].partition[kind].store(partition.as_mut_ptr().cast());
                    foretold[i / LANES].error[kind].store(error.as_mut_ptr().cast());
                }
                let (lines, cuts, share) = [
                    (2, 64, if channels == 4 { 0.06 } else { share(7.) }),
                    (3, 64, share(3.)),
                    (3, 16, share(7.)),
                ][kind];
                let of = |cut: usize| -> f64 {
                    let part = |which| -> Vec<[f64; 4]> {
                        let set = subset(lines, cut, which);
                        (0..16).filter(|texel| set >> texel & 1 == 1).map(|texel| texels[texel]).collect()
                    };
                    (0..lines).map(|which| left(&part(which), share)).sum()
                };
                let looked_at = |cut: &usize| channels == 3 || WITH_ALPHA.two.contains(&(*cut as i32 * 0x1_0001));
                let best = (0..cuts).filter(looked_at).map(of).fold(f64::MAX, f64::min);
                let sums = &mut all[if channels == 4 { 3 } else { kind }];
                sums[0] += of(partition[i % LANES] as usize);
                sums[1] += f64::from(error[i % LANES]);
                sums[2] += best;
            }
        }
    }
    // (a little less, each kind in a measure of its own: that is known, and `SHARE` goes with it)
    for ([leaves, is_said_to, best], measured) in all.into_iter().zip([0.947, 0.961, 0.916, 0.975]) {
        assert!(leaves < 1.02 * best, "{all:?}");
        assert!((is_said_to / leaves - measured).abs() < 0.001, "{all:?}");
    }
}

/// Blocks whose colours and alpha go their own ways, more or less: what each form with a channel apart loses, over all of them.
#[test]
fn a_channel_apart_leaves_about_what_it_is_said_to() {
    let mut dice = Dice(137);
    // of each channel apart, and of the three forms: foretold, and lost
    let mut all = [[[0f64; 2]; 3]; 4];
    for _ in 0..12 {
        let blocks: [[[u8; 4]; 16]; BATCH] = std::array::from_fn(|_| {
            let (corner, along) = ([(); 4].map(|_| 128 + dice.around(40)), [(); 4].map(|_| dice.around(50)));
            let (own, noise) = (dice.below(4) as usize, dice.below(6) as i32);
            std::array::from_fn(|_| {
                let (step, own_step) = (dice.around(32), dice.around(32));
                std::array::from_fn(|c| (corner[c] + along[c] * if c == own { own_step } else { step } / 32 + dice.around(noise)) as u8)
            })
        });
        let from = blocks.each_ref().map(|block| block.as_ptr().cast::<u8>());
        for channel in 0..4 {
            for form in 0..3 {
                let forms: [(u8, Form); BATCH] = std::array::from_fn(|block| (block as u8, Form::channel_apart(form, channel as u8)));
                let mut out = [[0u8; 16]; BATCH];
                let to = out.each_mut().map(|block| block.as_mut_ptr());
                let mut trials = Trials::new(&from, &to, [!0; BATCH]);
                // SAFETY: every processor has these instructions; the blocks are there, and so is the room.
                unsafe { trials.run::<Usual, true>(&forms, false) };
                for (eight, lost) in trials.loss.as_chunks::<LANES>().0.iter().enumerate() {
                    let mut foretold = [0f32; LANES];
                    // SAFETY: as above.
                    unsafe {
                        let texels = load::<Usual>(from[LANES * eight..].first_chunk().unwrap(), 16);
                        let sums = sums::<Usual, 4>(&texels, &[Usual::all16(-1); 8]);
                        let apart = AsShown::new(&texels.map(|texel| texel[3]), &sums).apart(channel);
                        apart.loss[form].store(foretold.as_mut_ptr().cast());
                    }
                    let [said, is] = &mut all[channel][form];
                    *said += foretold.iter().map(|loss| f64::from(*loss)).sum::<f64>();
                    *is += lost.iter().map(|loss| f64::from(loss & !OFF) / 256.).sum::<f64>();
                }
            }
        }
    }
    // (what is foretold is meant for pictures, whose texels gather at some places of their line: these are all along it)
    assert!(
        all.iter().flatten().all(|[said, is]| (0.55..0.85).contains(&(said / is))),
        "{all:?}"
    );
}

/// Blocks of two short lines through the four channels, whose endpoints count for the most: what the best cut loses, over all of them.
#[test]
fn two_lines_lose_about_what_they_are_said_to() {
    let mut dice = Dice(139);
    let [mut said, mut is] = [0f64; 2];
    for _ in 0..12 {
        let blocks: [[[u8; 4]; 16]; BATCH] = std::array::from_fn(|_| {
            let cut = WITH_ALPHA.two[dice.below(WITH_ALPHA.two.len() as u32) as usize] & 63;
            let (first, corner) = (subset(2, cut as usize, 0), [(); 4].map(|_| 128 + dice.around(60)));
            let ends = [(); 2].map(|_| [(); 2].map(|_| corner.map(|value| value + dice.around(20))));
            std::array::from_fn(|texel| {
                let ([from, to], step) = (ends[usize::from(first >> texel & 1)], dice.below(33) as i32);
                std::array::from_fn(|c| (from[c] + (to[c] - from[c]) * step / 32) as u8)
            })
        });
        let from = blocks.each_ref().map(|block| block.as_ptr().cast::<u8>());
        let (mut cuts, mut foretold) = ([[0u32; LANES]; BATCH / LANES], [[0f32; LANES]; BATCH / LANES]);
        for (n, from) in from.as_chunks::<{ 2 * LANES }>().0.iter().enumerate() {
            // SAFETY: every processor has these instructions; the blocks are there, and so is the room.
            unsafe {
                let texels = [0, LANES].map(|first| load::<Usual>(from[first..].first_chunk().unwrap(), 16));
                let texels = [&texels[0], &texels[1]];
                let [first, second] =
                    texels.map(|texels| AsShown::new(&texels.map(|texel| texel[3]), &sums::<Usual, 4>(texels, &[Usual::all16(-1); 8])));
                let (sums, weights) = ([&first.sums, &second.sums], Some([first.weight, second.weight]));
                let best = partitions::<Usual, 4, false, _, _, _, _, _>(&WITH_ALPHA, texels, sums, weights, &mut MaybeUninit::uninit());
                for (eight, as_shown) in [&first, &second].into_iter().enumerate() {
                    let loss = best[eight].error[0].addf(as_shown.rounding_of_two_lines());
                    loss.store(foretold[2 * n + eight].as_mut_ptr().cast());
                    best[eight].partition[0].store(cuts[2 * n + eight].as_mut_ptr().cast());
                }
            }
        }
        let cuts = cuts.as_flattened().iter().enumerate();
        let forms: Vec<(u8, Form)> = cuts
            .map(|(block, cut)| (block as u8, Form::with_subsets(BY_MODE_7, *cut as u8)))
            .collect();
        let mut out = [[0u8; 16]; BATCH];
        let to = out.each_mut().map(|block| block.as_mut_ptr());
        let mut trials = Trials::new(&from, &to, [!0; BATCH]);
        // SAFETY: as above.
        unsafe { trials.run::<Usual, true>(&forms, false) };
        said += foretold.as_flattened().iter().map(|loss| f64::from(*loss)).sum::<f64>();
        is += trials.loss.iter().map(|loss| f64::from(loss & !OFF) / 256.).sum::<f64>();
    }
    // (more than that: what the endpoints add has been measured on pictures)
    assert!((said / is - 0.853).abs() < 0.001, "{}", said / is);
}
