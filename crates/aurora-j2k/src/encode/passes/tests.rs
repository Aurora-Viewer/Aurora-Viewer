//! The passes of made-up blocks, coded and read back by the block decoder of the standard.

use super::super::arithmetic::{CodeString, Coder, CoderState, ONE, SIGN, Source};
use super::super::bit_planes::Blocks;
use super::super::bit_planes::tests::block_of;
use super::*;
use crate::witness::blocks::{self, Dice, picture};
use crate::witness::{Samples, Shape, place, samples};

/// A block, as the transform would have left it.
struct Made {
    shape: Shape,
    samples: Samples,
    blocks: Blocks,
}

/// Any size, band and number of planes; from blocks where few samples hold something to full ones.
fn made(dice: &mut Dice) -> Made {
    let side = |dice: &mut Dice| [SIDE, SIDE, SIDE / 2, dice.below(SIDE) + 1, dice.below(9) + 1][dice.below(5)];
    let planes = if dice.one_in(8) { PLANES } else { dice.below(8) + 1 } as u32;
    let shape = Shape {
        w: side(dice),
        h: side(dice),
        band: dice.below(4) as u8,
        planes,
        passes: 3 * planes - 2,
    };
    let mut samples = picture(shape, dice);
    let rare = dice.of(&[1, 1, 3, 30, 1000]);
    let loud = (0..shape.w * shape.h)
        .map(|i| place(i % shape.w, i / shape.w))
        .find(|&i| samples.magnitude[i] >> (planes - 1) == 1);
    for i in 0..samples.magnitude.len() {
        if Some(i) != loud && !dice.one_in(rare) {
            samples.magnitude[i] = 0;
        }
    }
    let sample = |x, y| {
        let i = place(x, y);
        let magnitude = samples.magnitude[i] as i16;
        if samples.negative[i] == 1 { -magnitude } else { magnitude }
    };
    let blocks = block_of(Instructions::best(), shape.w, shape.h, sample);
    Made { shape, samples, blocks }
}

impl Made {
    fn job<'a>(&'a self, passes: Range<usize>, sure: usize, worth: &'a mut dyn FnMut(usize, Found) -> usize) -> Job<'a> {
        Job {
            block: self.blocks.of(0),
            width: self.shape.w,
            height: self.shape.h,
            band: self.shape.band,
            passes,
            sure,
            worth,
        }
    }

    /// The decisions of all passes, and their gains.
    fn coded(&self, instructions: Instructions) -> (Decisions, Vec<Gain>) {
        let (mut decisions, mut gains) = (Decisions::default(), vec![]);
        let mut worth = |_, _| usize::MAX;
        let mut job = self.job(0..usize::MAX, usize::MAX, &mut worth);
        code(instructions, &mut job, &mut Memory::new(SIDE * SIDE), &mut decisions, &mut gains);
        assert_eq!(decisions.passes(), self.shape.passes as usize);
        (decisions, gains)
    }

    /// What the decoder of the standard makes of the first `passes` passes.
    fn read(&self, string: &[u8], passes: usize) -> Samples {
        samples(&blocks::Block {
            data: string.to_vec(),
            w: self.shape.w as u8,
            h: self.shape.h as u8,
            band: self.shape.band,
            planes: self.shape.planes as u8,
            passes: passes as u8,
            lossless: true,
        })
    }

    /// The squared error that a decoder has with these samples: it takes each in the middle of what is known, and so are the true ones.
    fn error(&self, read: &Samples) -> f64 {
        let truth = self.samples.magnitude.iter().map(|&magnitude| f64::from(magnitude) + 0.5);
        let read = (0..read.magnitude.len()).map(|i| (read.magnitude[i], read.significant[i] << read.known[i]));
        let error = truth.zip(read).filter(|(truth, _)| *truth > 0.5);
        error
            .map(|(truth, (magnitude, unit))| (truth - f64::from(magnitude) - 0.5 * f64::from(unit)).powi(2))
            .sum()
    }
}

/// Blocks for an arithmetic coder, and their strings.
struct Strings<'a> {
    blocks: &'a [Made],
    next: usize,
    done: Vec<(Vec<u8>, Vec<u32>)>,
}

impl Source for Strings<'_> {
    fn next(&mut self, decisions: &mut Decisions) -> Option<u32> {
        let mut worth = |_, _| usize::MAX;
        let mut job = self.blocks.get(self.next)?.job(0..usize::MAX, usize::MAX, &mut worth);
        code(
            Instructions::best(),
            &mut job,
            &mut Memory::new(SIDE * SIDE),
            decisions,
            &mut vec![],
        );
        self.next += 1;
        Some(self.next as u32 - 1)
    }

    fn resume(&self, _: u32, string: &mut CodeString) -> CoderState {
        string.clear();
        CoderState::FIRST
    }

    fn done(&mut self, block: u32, string: &mut CodeString, _: CoderState) {
        let (bytes, lengths) = &mut self.done[block as usize];
        string.finish(bytes, lengths);
    }
}

fn blocks(seed: u64, count: usize) -> Vec<Made> {
    let mut dice = Dice::new(seed);
    (0..count).map(|_| made(&mut dice)).collect()
}

#[test]
fn the_decoder_of_the_standard_reads_every_pass_and_finds_the_error_that_it_was_said_to_leave() {
    let blocks = blocks(1, 120);
    let mut strings = Strings {
        blocks: &blocks,
        next: 0,
        done: vec![Default::default(); blocks.len()],
    };
    Coder::default().run(Instructions::best(), false, &mut strings);
    let mut dice = Dice::new(2);
    for (made, (bytes, lengths)) in blocks.iter().zip(&strings.done) {
        let (_, gains) = made.coded(Instructions::best());
        // two passes that follow each other, and the last one
        let all = made.shape.passes as usize;
        let some = dice.below(all);
        let mut before: Option<(usize, f64, Samples)> = None;
        for pass in [some, (some + 1).min(all - 1), all - 1] {
            let read = made.read(&bytes[..lengths[pass] as usize], pass + 1);
            let plane = made.shape.planes as usize - 1 - pass.div_ceil(3);
            for i in 0..read.magnitude.len() {
                let (truth, known) = (made.samples.magnitude[i], read.known[i]);
                if read.significant[i] == 1 {
                    let right = (truth >> known << known, made.samples.negative[i]);
                    assert_eq!((read.magnitude[i], read.negative[i]), right, "{:?}, pass {pass}", made.shape);
                    assert!(known as usize <= plane + 1);
                } else {
                    assert_eq!(truth >> plane >> 1, 0, "{:?}, pass {pass}", made.shape);
                }
                // after a clean-up, all is known down to its plane
                let all_known = truth >> plane == 0 || read.significant[i] == 1 && known as usize == plane;
                assert!(pass % 3 != 0 || all_known, "{:?}, pass {pass}", made.shape);
            }
            let error = made.error(&read);
            if let Some((last, before, had)) = before
                && pass == last + 1
            {
                let gain = f64::from(gains[pass].exact) / 65536.0 * 4_f64.powi(plane as i32);
                assert!(
                    (before - error - gain).abs() < 1e-9 * f64::max(before, 1.0),
                    "{:?}, pass {pass}: {before} - {error}, {gain}",
                    made.shape
                );
                // on average, a new sample takes nine quarters off, and one more bit of another takes one
                let new = (0..read.magnitude.len()).filter(|&i| read.significant[i] > had.significant[i]);
                let more = (0..read.magnitude.len()).filter(|&i| had.significant[i] == 1 && read.known[i] < had.known[i]);
                let quarters = 9 * new.count() + more.count();
                assert_eq!(gains[pass].typical as usize, quarters << 14, "{:?}, pass {pass}", made.shape);
            }
            before = Some((pass, error, read));
        }
        let start = made.error(&Samples::none());
        let taken = gains
            .iter()
            .enumerate()
            .map(|(pass, gain)| f64::from(gain.exact) / 65536.0 * 4_f64.powi((made.shape.planes as usize - 1 - pass.div_ceil(3)) as i32));
        assert!((taken.sum::<f64>() - start).abs() < 1e-9 * start, "{:?}", made.shape);
    }
}

#[test]
fn all_processors_make_the_same_decisions() {
    for made in blocks(3, 150) {
        let (portable, gains) = made.coded(Instructions::Portable);
        let (best, best_gains) = made.coded(Instructions::best());
        assert_eq!(gains, best_gains, "{:?}", made.shape);
        for pass in 0..portable.passes() {
            assert!(portable.of_pass(pass) == best.of_pass(pass), "{:?}, pass {pass}", made.shape);
        }
    }
}

/// That pass alone is told without the two others of its plane.
#[test]
fn a_block_that_ends_with_a_significance_propagation_pass_says_the_same_down_to_there() {
    for made in blocks(6, 60) {
        let (all, all_gains) = made.coded(Instructions::best());
        for instructions in Instructions::all() {
            for end in (2..all.passes()).step_by(3) {
                let (mut decisions, mut gains) = (Decisions::default(), vec![]);
                let mut worth = |_, _| usize::MAX;
                let mut job = made.job(0..end, usize::MAX, &mut worth);
                code(instructions, &mut job, &mut Memory::new(SIDE * SIDE), &mut decisions, &mut gains);
                assert_eq!(gains, all_gains[..end], "{:?}, {end} passes", made.shape);
                for pass in 0..end {
                    assert!(
                        decisions.of_pass(pass) == all.of_pass(pass),
                        "{:?}, pass {pass} of {end}",
                        made.shape
                    );
                }
            }
        }
    }
}

#[test]
fn passes_go_on_where_others_stopped_and_stop_where_they_are_not_worth_it() {
    let mut dice = Dice::new(4);
    for made in blocks(5, 150) {
        let (all, all_gains) = made.coded(Instructions::best());
        let count = all.passes();
        let (from, sure) = (dice.below(count), dice.below(count + 2));
        if from > 0 && from.is_multiple_of(3) {
            continue;
        }
        // for each plane, where the passes end that are worth it: in this plane, after it, or nowhere
        let ends: Vec<usize> = (0..PLANES)
            .map(|plane| if dice.one_in(3) { 3 * plane + dice.below(3) } else { usize::MAX })
            .collect();
        let (mut end, mut wanted) = (from, vec![]);
        let mut most = count;
        while end < most {
            if end % 3 == 1 && end >= sure {
                wanted.push(end / 3 + 1);
                most = most.min(ends[end / 3 + 1]);
                if end >= most {
                    break;
                }
            }
            end += 1;
        }
        for instructions in Instructions::all() {
            let mut asked = vec![];
            let mut worth = |plane, found| {
                asked.push((plane, found));
                ends[plane]
            };
            let (mut some, mut gains) = (Decisions::default(), vec![]);
            let mut job = made.job(from..usize::MAX, sure, &mut worth);
            code(instructions, &mut job, &mut Memory::new(SIDE * SIDE), &mut some, &mut gains);
            assert_eq!(some.passes(), end - from, "{:?}, {from}, {sure}, {instructions:?}", made.shape);
            assert_eq!(gains, all_gains[from..end]);
            for pass in from..end {
                assert!(
                    some.of_pass(pass - from) == all.of_pass(pass),
                    "{:?}, pass {pass} from {from}",
                    made.shape
                );
            }
            assert!(
                asked.iter().map(|&(plane, _)| plane).eq(wanted.iter().copied()),
                "{from}, {sure}, {ends:?}"
            );
            for (plane, found) in asked {
                // one decision a member that is not the sign of a new one
                let members = all.of_pass(3 * plane - 2).iter().filter(|&&decision| decision & !ONE < SIGN);
                let new = members.clone().filter(|&&decision| decision & ONE != 0).count() as u32;
                let members = members.count() as u32;
                assert_eq!(found, Found { members, new }, "{:?}, plane {plane}", made.shape);
            }
        }
    }
}
