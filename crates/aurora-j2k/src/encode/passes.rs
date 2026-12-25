//! The coding passes of a block (annex D of the standard), from its bit-planes to the decisions that an arithmetic coder is given.
//!
//! An encoder knows every bit in advance, so nothing here goes from sample to sample. A bit-plane is a set of samples, and so are the
//! members of a pass, their neighbours, and each bit of their contexts: a few operations on [`sets`] of 256 samples make them. Only the
//! significance propagation pass has a memory along the scan, since a sample that becomes significant brings the next ones in: some turns
//! of a loop on the set.
//!
//! What a pass says of a sample is a byte first, its code ([`codes`]). The codes of a pass are put together, then each gives its decisions.
//!
//! The three passes of a plane are told in one go over the block: a sample is in one of them at most, so its byte is made once and has its
//! place among the others once, whatever its pass. From 128 x 128 up, that takes 5 to 15 % less time than a go for each pass (measured
//! 2026-12-24).

#[cfg(target_arch = "x86_64")]
mod avx2;
mod codes;
mod contexts;
mod gains;
mod portable;
pub mod sets;
#[cfg(test)]
mod tests;

use super::arithmetic::{Decisions, REFINED};
use super::bit_planes::{Block, PLANES, SIDE};
#[cfg(target_arch = "x86_64")]
use super::instructions::Avx2;
use super::instructions::{Instructions, Portable};
use crate::processor::each;
use contexts::Neighbours;
pub use gains::Gain;
use gains::Known;
use sets::{Machine, Set, WRITTEN, bytes_of_bits};
use std::ops::Range;

/// How many passes a block of so many bit-planes has: three a plane, but for the top one, which only has a clean-up.
pub const fn of_planes(planes: usize) -> usize {
    (3 * planes).saturating_sub(2)
}

pub const MOST_PASSES: usize = of_planes(PLANES);

/// What to code of a block.
pub struct Job<'a> {
    pub block: Block<'a>,
    pub width: usize,
    pub height: usize,
    /// 0 LL, 1 HL, 2 LH, 3 HH.
    pub band: u8,
    /// Which passes, among those that there are. None has to be coded again: the first one of a block is number 0, and one that goes on
    /// after others is not a clean-up.
    pub passes: Range<usize>,
    /// The passes from this one on may not be worth their bytes. Before each significance propagation pass among them, `worth` is asked
    /// where those that are worth it end: it is given the plane, the top one being 0, and what the pass finds there.
    pub sure: usize,
    pub worth: &'a mut dyn FnMut(usize, Found) -> usize,
}

/// What a significance propagation pass finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub members: u32,
    /// Those of them that become significant.
    pub new: u32,
}

/// What it takes to turn blocks into decisions, one after another.
pub struct Memory {
    planes: Vec<[u64; SIDE]>,
    state: State,
    /// For each pass of a plane, the bytes that say something of its samples, and what [`Machine::take_out`] and [`Machine::decisions`]
    /// may touch after them.
    told: [Vec<u8>; 3],
    /// The decisions of a pass: there is room for four a sample, more than there ever are, and for what is written past the last one.
    decisions: Vec<u8>,
}

impl Memory {
    /// For blocks of so many samples at most.
    pub fn new(samples: usize) -> Self {
        let state = State {
            significant: [0; MARGIN + SIDE + MARGIN],
            negative: [0; MARGIN + SIDE + MARGIN],
            refined: [0; SIDE],
            found: [0; SIDE],
            fresh: [0; SIDE + MARGIN],
            known: [Known::NONE; 3],
        };
        Memory {
            planes: vec![[0; SIDE]; PLANES],
            state,
            told: std::array::from_fn(|_| vec![0; samples + WRITTEN]),
            decisions: vec![0; 4 * samples + WRITTEN],
        }
    }
}

/// Empty rows before and after those of a block, so that a stripe always has one above and one below.
const MARGIN: usize = 4;

/// The samples of a block that are below zero, and what its passes leave to the next ones.
#[repr(C, align(64))]
struct State {
    /// Row `y` of these two is at `MARGIN + y`.
    significant: [u64; MARGIN + SIDE + MARGIN],
    negative: [u64; MARGIN + SIDE + MARGIN],
    /// Refined once at least.
    refined: [u64; SIDE],
    /// The members of the significance propagation pass of the plane under way, and which of them become significant. (What there is after
    /// the last stripe says nothing: no sample is significant there.)
    found: [u64; SIDE],
    fresh: [u64; SIDE + MARGIN],
    /// What each pass of the plane makes known.
    known: [Known; 3],
}

impl State {
    /// As a block has it before its first pass or, when the passes down to the clean-up of plane `last` are over, as they left it: the
    /// significant samples are those that have a bit there or above, and the refined ones those that have one above.
    fn resume(&mut self, block: &Block, planes: &[[u64; SIDE]], height: usize, last: Option<usize>) {
        block.negative(&mut self.negative[MARGIN..][..height.next_multiple_of(8)]);
        self.significant.fill(0);
        self.refined.fill(0);
        for plane in last.map_or(0..0, |last| last..block.planes()).rev() {
            if Some(plane) == last {
                self.refined[..height].copy_from_slice(&self.significant[MARGIN..MARGIN + height]);
            }
            let rows = self.significant[MARGIN..MARGIN + height].iter_mut().zip(&planes[plane]);
            rows.for_each(|(significant, bits)| *significant |= bits);
        }
    }
}

/// Appends the decisions of the passes to `decisions`, and how much of the squared error each takes off to `gains`.
pub fn code(instructions: Instructions, job: &mut Job, memory: &mut Memory, decisions: &mut Decisions, gains: &mut Vec<Gain>) {
    match instructions {
        Instructions::Portable => code_with(Portable, job, memory, decisions, gains),
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the proof says that the processor has the instructions.
        Instructions::Avx2(proof) => unsafe { code_with_avx2(proof, job, memory, decisions, gains) },
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
fn code_with_avx2(proof: Avx2, job: &mut Job, memory: &mut Memory, decisions: &mut Decisions, gains: &mut Vec<Gain>) {
    code_with(proof, job, memory, decisions, gains);
}

#[inline(always)]
fn code_with<M: Machine>(machine: M, job: &mut Job, memory: &mut Memory, decisions: &mut Decisions, gains: &mut Vec<Gain>) {
    match job.band {
        1 => passes::<M, 1>(machine, job, memory, decisions, gains),
        3 => passes::<M, 3>(machine, job, memory, decisions, gains),
        _ => passes::<M, 0>(machine, job, memory, decisions, gains),
    }
}

#[inline(always)]
fn passes<M: Machine, const BAND: u8>(machine: M, job: &mut Job, memory: &mut Memory, decisions: &mut Decisions, gains: &mut Vec<Gain>) {
    let Job {
        block,
        width,
        height,
        ref passes,
        sure,
        ref mut worth,
        ..
    } = *job;
    let Memory {
        planes,
        state,
        told,
        decisions: to,
    } = memory;
    let mut end = passes.end.min(of_planes(block.planes()));
    for (number, plane) in planes.iter_mut().enumerate().take(block.planes()) {
        block.plane(number, &mut plane[..height.next_multiple_of(8)]);
    }
    // the plane of the first pass, the top one being 0
    let top = passes.start.div_ceil(3);
    state.resume(
        &block,
        planes,
        height,
        (0 < top && passes.start < end).then(|| block.planes() - top),
    );
    decisions.begin(passes.start, width * height);
    // How many planes under its own tell what a pass gains. Two are enough where samples are many, and what lies deeper is any number; the
    // passes of a few samples, or of samples that are alike, may only differ by that.
    let look = if job.band == 0 || width * height <= 1024 { PLANES } else { 2 };
    let columns = u64::MAX >> (SIDE - width);
    let (whole, last) = (machine.rows_of(columns), machine.stripe_of(columns, (height - 1) % 4 + 1));
    for number in top..block.planes() {
        // the plane has a clean-up, and before it two other passes unless it is the top one
        let first = (3 * number).saturating_sub(2);
        if first >= end {
            break;
        }
        let at = block.planes() - 1 - number;
        let plane = Plane {
            machine,
            bits: &planes[at],
            under: &planes[at.saturating_sub(look)..at],
            height,
            columns,
            eights: width.div_ceil(8),
            whole,
            last,
        };
        if number > 0 {
            // (after a significance propagation pass, that pass has to be found again: the two others leave out its members)
            let found = plane.find(state);
            if first >= passes.start && first >= sure {
                end = end.min(worth(number, found));
                if first >= end {
                    break;
                }
            }
        }
        let wanted = first.max(passes.start)..(3 * number + 1).min(end);
        let counts = if number == 0 {
            plane.tell::<BAND, THE_CLEANUP>(state, told)
        } else if wanted.end == first + 1 {
            plane.tell::<BAND, THE_PROPAGATION>(state, told)
        } else {
            plane.tell::<BAND, ALL>(state, told)
        };
        for pass in wanted {
            let kind = pass + 2 - 3 * number;
            let (told, count) = (&told[kind], counts[kind]);
            if kind == REFINEMENT {
                decisions.push(&told[..count]);
            } else {
                let count = machine.decisions(told, count, to);
                decisions.push(&to[..count]);
            }
            gains.push(if kind == REFINEMENT {
                state.known[kind].gain_of_refined(machine, plane.under.len())
            } else {
                state.known[kind].gain_of_new(machine, plane.under.len())
            });
        }
    }
}

/// The passes of a plane in their order: significance propagation, magnitude refinement and clean-up.
const PROPAGATION: usize = 0;
const REFINEMENT: usize = 1;
const CLEANUP: usize = 2;

/// Which of them [`Plane::tell`] tells: the only one that the top plane has, the first one alone where the block ends with it, or all.
const THE_CLEANUP: u8 = 0;
const THE_PROPAGATION: u8 = 1;
const ALL: u8 = 2;

/// A bit-plane under way.
struct Plane<'a, M: Machine> {
    machine: M,
    bits: &'a [u64; SIDE],
    /// Those under it, as far as they are to tell what a pass gains.
    under: &'a [[u64; SIDE]],
    height: usize,
    /// The columns of the block, and how many times eight of them there are.
    columns: u64,
    eights: usize,
    /// The samples of the block in a stripe, and in its last one, which may be lower.
    whole: M::Set,
    last: M::Set,
}

/// What a stripe may take of the memory for codes or decisions.
const ROOM: &str = "there is room for a byte a sample and more";

impl<M: Machine> Plane<'_, M> {
    /// The rows at which stripes start.
    #[inline(always)]
    fn stripes(&self) -> impl Iterator<Item = usize> + use<M> {
        (0..self.height).step_by(4)
    }

    /// The samples that the block has in the stripe of row `y`.
    #[inline(always)]
    fn samples(&self, y: usize) -> M::Set {
        if y + 4 < self.height { self.whole } else { self.last }
    }

    /// D.3.1: which samples have a significant neighbour when the scan comes to them, and which ones become significant.
    #[inline(always)]
    fn find(&self, state: &mut State) -> Found {
        let machine = self.machine;
        let none = machine.none();
        let (mut members, mut new, mut above) = (none, none, none);
        for y in self.stripes() {
            let significant = machine.load(&state.significant, MARGIN + y);
            let below = machine.load(&state.significant, MARGIN + y + 4);
            let quiet = self.samples(y) & !significant;
            let value = machine.load(self.bits, y);
            let column = significant | significant.down(above) | significant.up(below);
            let mut found = quiet & (column | column.further::<1>() | column.back::<1>());
            let mut fresh = found & value;
            let mut last = fresh;
            while !last.is_empty() {
                // the scan has yet to come to the sample under a new one, and to the three of the next column
                let (under, over) = (last.down(none), last.up(none));
                let more = quiet & !found & (under | (last | under | over).further::<1>());
                found = found | more;
                last = more & value;
                fresh = fresh | last;
            }
            above = significant | fresh;
            above.store(&mut state.significant, MARGIN + y);
            found.store(&mut state.found, y);
            fresh.store(&mut state.fresh, y);
            members = machine.count(members, found);
            new = machine.count(new, fresh);
        }
        Found {
            members: machine.total(machine.twice_and(machine.no_sum(), members)) as u32,
            new: machine.total(machine.twice_and(machine.no_sum(), new)) as u32,
        }
    }

    /// What the passes `WHICH` of the plane say, all in one go over the stripes: how many bytes each has put in its part of `told`. What
    /// they make known is left in `state`.
    ///
    /// The members of the magnitude refinement pass (D.3.3) were significant before this plane; those of the clean-up (D.3.4) are all the
    /// samples that the two others leave, and four of a column that have nothing significant around are told together.
    #[inline(always)]
    fn tell<const BAND: u8, const WHICH: u8>(&self, state: &mut State, told: &mut [Vec<u8>; 3]) -> [usize; 3] {
        let machine = self.machine;
        let none = machine.none();
        let (first_row, odd_rows) = (machine.stripe_of(u64::MAX, 1), machine.load(&[0, u64::MAX, 0, u64::MAX], 0));
        let planes = self.under.len();
        if WHICH != THE_PROPAGATION {
            state.known[CLEANUP].forget(machine, planes);
        }
        if WHICH != THE_CLEANUP {
            state.known[PROPAGATION].forget(machine, planes);
            state.known[REFINEMENT].forget(machine, planes);
        }
        let mut counts = [0; 3];
        // the stripe above, as the significance propagation pass has left it, and as the clean-up has
        let (mut above, mut above_all) = (none, none);
        for y in self.stripes() {
            let value = machine.load(self.bits, y);
            let (after, below) = (
                machine.load(&state.significant, MARGIN + y),
                machine.load(&state.significant, MARGIN + y + 4),
            );
            // the members of the three passes, and which ones of the first become significant
            let (found, fresh) = if WHICH == THE_CLEANUP {
                (none, none)
            } else {
                (machine.load(&state.found, y), machine.load(&state.fresh, y))
            };
            let before = if WHICH == THE_CLEANUP { none } else { after & !fresh };
            let rest = match WHICH {
                THE_CLEANUP => self.samples(y),
                THE_PROPAGATION => none,
                _ => self.samples(y) & !(after | found),
            };
            if WHICH == THE_PROPAGATION && found.is_empty() {
                above = after;
                continue;
            }
            // What the clean-up says of its members: the neighbours as it comes to them, and in columns told together what is not a
            // context.
            let mut near = Neighbours::none(machine);
            let (mut all, mut told_rest, mut half, mut low) = (after, none, none, [none; 4]);
            if WHICH != THE_PROPAGATION && !rest.is_empty() {
                let new = rest & value;
                all = after | new;
                // the columns told together: four members, and nothing significant around when the scan comes to them
                let edges = above_all.rows()[3] | below.rows()[0];
                let any = |set: M::Set| set.rows().into_iter().fold(0, |any, row| any | row);
                let around = (any(all) | edges) << 1 | edges | (any(after) | edges) >> 1;
                let together = rest.rows().into_iter().fold(!around, |all, row| all & row);
                let without_one = together & !any(new);
                if without_one == self.columns {
                    // the whole stripe is such columns, and nothing in it becomes significant: its last row is as empty as the one over it
                    let to: &mut [u8; SIDE] = told[CLEANUP][counts[CLEANUP]..].first_chunk_mut().expect(ROOM);
                    to.fill(codes::COLUMN | codes::ALONE << 4);
                    counts[CLEANUP] += self.columns.count_ones() as usize;
                    continue;
                }
                all.store(&mut state.significant, MARGIN + y);
                state.known[CLEANUP].add(machine, new, self.under, y, none);
                near = Neighbours::of(after, all, above_all, below);
                // In a column told together: the first sample that becomes significant, those under it, which are told as usual, and those
                // over it, of which nothing is said. The sample just over it carries the column and one half of the place, and the first
                // sample of a column where there is none carries the column: see `codes`. Their contexts are 0, there being nothing around.
                let together = machine.rows_of(together);
                let ones = new & together;
                let under = ones.down(none);
                let under = under | under.down(none);
                let under = under | under.down(none);
                let first = ones & !under;
                half = first.up(none);
                let column = half | machine.stripe_of(without_one, 1);
                told_rest = rest & !together | under | first | column;
                low = [column | first & odd_rows, first & !first_row, first & first_row, column | first];
            }
            let mut some = none;
            if WHICH != THE_CLEANUP && !(found | before).is_empty() {
                // as the significance propagation pass comes to them: the scan has yet to come to the new ones of the next stripe
                let near_found = Neighbours::of(before, after, above, below & !machine.load(&state.fresh, y + 4));
                some = near_found.some_once_over(after, below);
                near = near_found.or_for(rest, near);
                state.known[PROPAGATION].add(machine, fresh, self.under, y, none);
                if WHICH == ALL {
                    state.known[REFINEMENT].add(machine, before, self.under, y, !value);
                }
            }
            (above, above_all) = (after, all);
            let zero = near.zero_coding::<BAND>();
            let ones = all & !before;
            let sign = each(near.sign_coding(machine, &state.negative, MARGIN + y), |bit| bit | !ones);
            let refined = machine.load(&state.refined, y);
            // (those that have been refined before are among these)
            before.store(&mut state.refined, y);
            let (upper_half, lower_half) = (half & first_row, half & !first_row);
            // Table D.4, for the refined ones: the third context from the second refinement on; before that, the second one with a
            // significant neighbour. The byte is the decision itself.
            const { assert!(REFINED == 1 << 4) };
            let others = !before;
            let bytes = bytes_of_bits(
                machine,
                [
                    zero[0] & others | low[0] | some & !refined & before,
                    zero[1] & others | low[1] | refined,
                    zero[2] & others | low[2],
                    zero[3] & others | low[3],
                    sign[0] & !lower_half,
                    sign[1] & !upper_half & others,
                    sign[2] & others,
                    sign[3] & !half & (value | others),
                ],
            );
            let bytes = machine.arrange(&bytes);
            let [propagation, refinement, cleanup] = told;
            let to_propagation = propagation[counts[PROPAGATION]..].first_chunk_mut().expect(ROOM);
            let to_refinement = refinement[counts[REFINEMENT]..].first_chunk_mut().expect(ROOM);
            let to_cleanup = cleanup[counts[CLEANUP]..].first_chunk_mut().expect(ROOM);
            match WHICH {
                THE_CLEANUP => counts[CLEANUP] += machine.take_out(&bytes, [told_rest], self.eights, [to_cleanup])[0],
                THE_PROPAGATION => counts[PROPAGATION] += machine.take_out(&bytes, [found], self.eights, [to_propagation])[0],
                _ => {
                    let to = [to_propagation, to_refinement, to_cleanup];
                    let more = machine.take_out(&bytes, [found, before, told_rest], self.eights, to);
                    counts = [counts[0] + more[0], counts[1] + more[1], counts[2] + more[2]];
                }
            }
        }
        counts
    }
}

// The bits that `tell` sets for a column told together are those of these codes.
const _: () = {
    assert!(codes::COLUMN == 0b1001 && codes::EVEN == 0b1010 && codes::ODD == 0b1011 && codes::FIRST_ROW == 0b1100);
    assert!(codes::HALF == 0b0101 && codes::ALONE == 0b1111);
};
