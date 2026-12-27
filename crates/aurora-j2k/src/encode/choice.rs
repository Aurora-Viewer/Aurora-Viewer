//! Which passes are worth coding.
//!
//! Most passes of a lossy picture do not make it into its file, and coding them would be most of the work: 12.5 decisions a pixel for all,
//! 4.1 for those that are chosen here (measured 2026-12-22). The planes of the blocks tell what their passes will take and give
//! ([`guesses`]), close enough to know the slope that the file will stop at. Then each block goes on by itself down to about that slope
//! ([`Choice::end`]): before it codes a pass, it finds its samples, which tells what the pass is worth within a tenth. What the passes have
//! really taken then corrects the guesses, and the few blocks that have stopped too early go on. A last round may be for the end of the
//! file alone ([`Choice::fill_the_end`]).
//!
//! All of this follows from the picture alone, with nothing but the four operations and square roots, whose results are the same
//! everywhere.

mod guesses;
mod slopes;
#[cfg(test)]
mod tests;

use super::layers::{A_BLOCK, A_PACKET, A_PASS_IN_A_LAYER, Corner, MUCH_WORSE};
use super::passes::Found;
use guesses::{Plane, Step, passes_of, steps_of};
use slopes::Slopes;
use std::ops::Range;

/// A guess may be wrong: passes are coded down to this part of the slope of the file.
const MARGIN: f32 = 0.85;

/// And a plane is looked at, before it is coded or left, if its guess is this many times above that slope, or under it.
const NEAR: f32 = 2.5;

/// Passes are never taken for worse than this against their guess: they may even find nothing.
const WORST: f32 = 0.1;

/// A round is worth it if it takes this much more off the error, against what all bytes of the file would at its slope: a few thousandths
/// of a decibel.
const LITTLE: f64 = 0.0005;

/// To fill the end of a file, steps are coded for this many times the bytes that it has left: they have to fit together, and take more or
/// less than was guessed. With twice the bytes, the least good of 88 pictures of 64 x 64 and 128 x 128 is 0.03 dB behind (2026-12-23).
const TO_CHOOSE_FROM: f32 = 3.0;

/// What is known of a block before it is coded.
pub struct Outlook<'a> {
    pub samples: usize,
    /// How many of them have a bit in each plane or above, from the lowest one to the top one.
    pub counts: &'a [u16],
    /// Of those of the top plane, how many are next to another one: see [`super::bit_planes::Block::pairs`].
    pub pairs: u16,
    /// What the square of the unit of the lowest plane adds to the error of the picture.
    pub weight: f32,
    /// Whether that plane is one of those that the file never has to have: see [`Choice::coarse`].
    pub lowest_is_fine: bool,
}

/// What the coding of a block has given so far.
pub struct Coded<'a> {
    /// The bytes that its first passes need, and the corners of these.
    pub lengths: &'a [u32],
    pub corners: &'a [Corner],
    /// What the passes of the last two steps take off the error, typically: see [`super::passes::Gain`].
    pub recent: f64,
}

impl Coded<'_> {
    pub const NOTHING: Coded<'static> = Coded {
        lengths: &[],
        corners: &[],
        recent: 0.0,
    };

    /// The bytes of the first steps.
    fn bytes(&self, steps: usize) -> f32 {
        if steps == 0 {
            0.0
        } else {
            self.lengths[passes_of(steps) - 1] as f32
        }
    }
}

#[derive(Clone, Copy)]
struct Block {
    /// Its steps in the list of all: the first one, how many, and how many of them are not of a plane that is too fine.
    first: u32,
    steps: u8,
    coarse: u8,
    /// The steps that are coded.
    done: u8,
    /// For the round to come: the steps that should be worth it, those that may be, and those that surely are.
    hoped: u8,
    most: u8,
    sure: u8,
    samples: u16,
    weight: f32,
    /// How much better than guessed its last steps were, and how much better the next ones may well be.
    better: f32,
    best: f32,
}

impl Block {
    fn range(&self) -> Range<usize> {
        let first = self.first as usize;
        first..first + usize::from(self.steps)
    }

    /// The bytes of its coarse steps, with those of the headers: what those that are coded took, and guesses for the others.
    fn coarse_bytes(&self, steps: &[Step], coded: &Coded, a_pass: f32) -> f32 {
        let done = usize::from(self.done.min(self.coarse));
        let left = steps[self.range()][done..self.coarse.into()]
            .iter()
            .map(|step| step.bytes)
            .sum::<f32>();
        coded.bytes(done) + headers(passes_of(done), a_pass) + left / self.better
    }
}

/// What a block of so many passes costs in the headers.
fn headers(passes: usize, a_pass: f32) -> f32 {
    if passes == 0 {
        0.0
    } else {
        A_BLOCK as f32 + a_pass * passes as f32
    }
}

/// How many steps of a block are worth it, `done` at least: as long as one more, or several together, take `least` off the error for each
/// byte.
fn worth(steps: &[Step], done: usize, least: f32) -> usize {
    let (mut worth, mut bytes, mut gain) = (done, 0.0, 0.0);
    for (i, step) in steps.iter().enumerate().skip(done) {
        (bytes, gain) = (bytes + step.bytes, gain + step.gain);
        if gain >= least * bytes || step.gain >= least * step.bytes {
            (worth, bytes, gain) = (i + 1, 0.0, 0.0);
        }
    }
    worth
}

/// Chooses the passes of a picture, round after round.
pub struct Choice {
    /// Of all blocks, one after the other. Two for each plane, though the top one has a step alone, the last place being empty.
    steps: Vec<Step>,
    /// By plane, from the top one of each block down: the samples that are significant before it, and after it.
    counts: Vec<[u16; 2]>,
    blocks: Vec<Block>,
    slopes: Slopes,
    /// The slope that the file should stop at.
    slope: f32,
    /// What a pass costs in the headers.
    a_pass: f32,
    /// What all passes of the file may take, with their part of the headers.
    room: f32,
    /// Whether the round to come is for the end of the file alone.
    is_for_the_end: bool,
}

impl Choice {
    /// For a file of `layers` layers of `packets` packets, that may take `room` bytes in all. It has no block yet.
    pub fn new(layers: usize, packets: usize, room: usize) -> Self {
        Choice {
            steps: vec![],
            counts: vec![],
            blocks: vec![],
            slopes: Slopes::default(),
            slope: 0.0,
            a_pass: (A_PASS_IN_A_LAYER * layers as f64) as f32,
            // (a packet of the last layer mostly has something in it)
            room: (room as f64 - ((layers - 1) * packets) as f64 * A_PACKET) as f32,
            is_for_the_end: false,
        }
    }

    /// One more block.
    pub fn push(&mut self, block: &Outlook) {
        let first = self.steps.len();
        let mut plane = Plane {
            samples: block.samples as u32,
            before: 0,
            after: 0,
            unit: block.weight * (1_u64 << (2 * block.counts.len())) as f32,
        };
        for (depth, &count) in block.counts.iter().rev().enumerate() {
            plane = Plane {
                before: plane.after,
                after: count.into(),
                unit: plane.unit / 4.0,
                ..plane
            };
            self.counts.push([plane.before as u16, count]);
            if depth == 0 {
                self.steps.push(plane.first_step(block.pairs.into(), self.a_pass));
            } else {
                self.steps.extend(plane.steps(self.a_pass));
            }
        }
        self.steps.resize(first + 2 * block.counts.len(), Step::default());
        let steps = (2 * block.counts.len()).saturating_sub(1) as u8;
        self.blocks.push(Block {
            first: first as u32,
            steps,
            coarse: if block.lowest_is_fine { steps.saturating_sub(2) } else { steps },
            done: 0,
            hoped: 0,
            most: 0,
            sure: 0,
            samples: block.samples as u16,
            weight: block.weight,
            better: 1.0,
            best: 1.0,
        });
    }

    /// What the passes may take: the room that there is, or as much as all coarse ones need, if that is less.
    fn room_for<'a>(&self, coded: impl Fn(usize) -> Coded<'a>) -> f32 {
        let blocks = self.blocks.iter().enumerate();
        self.room.min(
            blocks
                .map(|(i, block)| block.coarse_bytes(&self.steps, &coded(i), self.a_pass))
                .sum(),
        )
    }

    /// All blocks are there: makes the first choice.
    pub fn guess(&mut self) {
        let room = self.room_for(|_| Coded::NOTHING);
        self.slopes.clear();
        let steps = self.steps.iter().filter(|step| step.bytes > 0.0);
        steps.for_each(|step| self.slopes.add(step.gain / step.bytes, step.bytes));
        (self.slope, _) = self.slopes.best(room);
        self.hope();
    }

    /// Corrects the choice by what the blocks have given, and tells whether another round is worth it.
    pub fn correct<'a>(&mut self, coded: impl Fn(usize) -> Coded<'a>) -> bool {
        // what all blocks took against what was guessed: for those whose own passes say too little
        let (mut taken, mut guessed) = (200.0, 200.0);
        for (i, block) in self.blocks.iter_mut().enumerate() {
            let coded = coded(i);
            block.done = steps_of(coded.lengths.len()) as u8;
            taken += coded.bytes(block.done.into()) + headers(coded.lengths.len(), self.a_pass);
            guessed += self.steps[block.range()][..block.done.into()]
                .iter()
                .map(|step| step.bytes)
                .sum::<f32>();
        }
        let common = guessed / taken;
        for (i, block) in self.blocks.iter_mut().enumerate() {
            let (coded, done) = (coded(i), usize::from(block.done));
            // the last two steps against their guesses
            let last = done.saturating_sub(2);
            let bytes =
                coded.bytes(done) + headers(passes_of(done), self.a_pass) - coded.bytes(last) - headers(passes_of(last), self.a_pass);
            let steps = self.steps[block.range()][last..done].iter();
            let guess = steps.fold((0.0, 0.0), |sum, step| (sum.0 + step.bytes, sum.1 + step.gain));
            let trust = bytes.max(guess.0).min(100.0) / 100.0;
            let own = if done > 0 {
                coded.recent as f32 / bytes.max(1.0) / (guess.1 / guess.0)
            } else {
                0.0
            };
            block.better = (own * trust + common * (1.0 - trust)).max(WORST);
            // Where the contexts tell much, they mostly tell more and more: passes better than guessed by one octave may be followed by
            // some better by an octave and three quarters. (Those that were worse say nothing: the next ones may be as good as guessed.)
            // With no more than the same again, up to 0.6 dB are lost in small pictures; with twice as much, 0.6 dB in soft ones, whose
            // rounds are spent on the wrong blocks (measured 2026-12-23).
            let better = block.better.max(1.0);
            block.best = better * better.sqrt() * better.sqrt().sqrt();
        }
        let room = self.room_for(&coded);
        self.slopes.clear();
        for i in 0..self.blocks.len() {
            let mut before = 0.0;
            for corner in coded(i).corners {
                let bytes = corner.bytes as f32 + headers(corner.passes.into(), self.a_pass);
                self.slopes.add(corner.slope, bytes - before);
                before = bytes;
            }
        }
        let (_, now) = self.slopes.best(room);
        for block in &self.blocks {
            for step in &self.steps[block.range()][block.done.into()..] {
                self.slopes.add(step.gain / step.bytes * block.best, step.bytes / block.best);
            }
        }
        let (slope, all) = self.slopes.best(room);
        self.slope = slope;
        self.hope() && all - now > LITTLE * f64::from(slope) * f64::from(room)
    }

    /// How far each block should be worth coding, and how far it may be. Tells whether any goes further than it is.
    fn hope(&mut self) -> bool {
        let mut any = false;
        for block in &mut self.blocks {
            let (steps, done) = (&self.steps[block.range()], usize::from(block.done));
            let least = self.slope / block.best;
            let hoped = worth(steps, done, MARGIN * least);
            // a plane that was looked at and left stays so
            let left = hoped == done && steps.get(done).is_some_and(|step| step.seen);
            let most = if left { done } else { worth(steps, done, least / NEAR) };
            // (whole planes)
            let sure = steps
                .iter()
                .skip(1)
                .take_while(|step| step.gain >= NEAR * least * step.bytes)
                .count();
            block.sure = (sure / 2 * 2 + 1) as u8;
            block.hoped = hoped.max(most.min(done + 1)) as u8;
            block.most = most as u8;
            any |= block.hoped > block.done;
        }
        any
    }

    /// The file is made, with `passes` of each block, and `gap` bytes are left: what is coded and not in it is too large for them. Chooses
    /// small steps to code for that place alone, and tells whether there is any.
    pub fn fill_the_end<'a>(&mut self, gap: usize, coded: impl Fn(usize) -> Coded<'a>, passes: impl Fn(usize) -> u8) -> bool {
        let gap = gap as f32;
        // the slope of each step, or of the one before it in its block if that is lower; its bytes; and where it is
        let mut small: Vec<(f32, f32, usize, usize)> = vec![];
        for (i, block) in self.blocks.iter_mut().enumerate() {
            let coded = coded(i);
            block.done = steps_of(coded.lengths.len()) as u8;
            (block.hoped, block.most, block.sure) = (block.done, block.done, u8::MAX);
            if coded.corners.last().map_or(0, |corner| corner.passes) != passes(i) {
                continue;
            }
            let (mut slope, mut all) = (f32::MAX, 0.0);
            for (step, guess) in self.steps[block.range()].iter().enumerate().skip(block.done.into()) {
                let bytes = guess.bytes / block.better;
                (slope, all) = (slope.min(guess.gain / bytes), all + bytes);
                if all > gap || slope < self.slope * MUCH_WORSE {
                    break;
                }
                small.push((slope, bytes, i, step));
            }
        }
        // (steps that are as good stay in their order)
        small.sort_by(|one, other| other.0.total_cmp(&one.0));
        let mut left = TO_CHOOSE_FROM * gap;
        for (_, bytes, block, step) in small {
            if left <= 0.0 {
                break;
            }
            left -= bytes;
            let block = &mut self.blocks[block];
            (block.hoped, block.most) = (step as u8 + 1, step as u8 + 1);
            self.is_for_the_end = true;
        }
        self.is_for_the_end
    }

    /// Whether the round to come is for the end of the file alone.
    pub fn is_for_the_end(&self) -> bool {
        self.is_for_the_end
    }

    /// How many passes a block should have once the round is over. This only tells how much work there is.
    pub fn hoped(&self, block: usize) -> usize {
        passes_of(self.blocks[block].hoped.into())
    }

    /// Where the passes of a block end that may be coded in this round, and those that are to be coded whatever they find.
    pub fn ends(&self, block: usize) -> [usize; 2] {
        let block = &self.blocks[block];
        [block.most, block.sure].map(|steps| passes_of(steps.into()))
    }

    /// Where the passes of a block end that are worth coding, now that those of plane `depth`, the top one being 0, are about to be, and
    /// that the first one is known to find `found`.
    pub fn end(&mut self, block: usize, depth: usize, found: Found) -> usize {
        let block = &self.blocks[block];
        let steps = &mut self.steps[block.range()];
        let [before, after] = self.counts[block.first as usize / 2 + depth].map(u32::from);
        let plane = Plane {
            samples: block.samples.into(),
            before,
            after,
            unit: block.weight * (1_u64 << (2 * (usize::from(block.steps) / 2 - depth))) as f32,
        };
        let done = 2 * depth - 1;
        steps[done..done + 2].copy_from_slice(&plane.steps_seen(found, self.a_pass));
        passes_of(worth(steps, done, MARGIN * (self.slope / block.best)))
    }

    /// The coarse passes of a block, and how many bytes they take without headers. The file never needs more than these: they are what a
    /// quantiser with steps of one grey level would give.
    pub fn coarse(&self, block: usize, coded: &Coded) -> (usize, f32) {
        let block = &self.blocks[block];
        let passes = passes_of(block.coarse.into());
        let bytes = block.coarse_bytes(&self.steps, coded, self.a_pass) - headers(passes, self.a_pass);
        (passes, bytes.max(0.0))
    }
}

#[cfg(test)]
impl Choice {
    /// What is guessed of the steps of a block, and how many passes the first ones have.
    pub fn guesses(&self, block: usize) -> impl Iterator<Item = (&Step, usize)> {
        let steps = &self.steps[self.blocks[block].range()];
        steps.iter().enumerate().map(|(i, step)| (step, passes_of(i + 1)))
    }
}
