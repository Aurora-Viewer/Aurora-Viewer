//! The blocks of a picture, coded round after round.
//!
//! In a round, each block goes on from where it was: to its last pass, or as far as the choice finds it worth ([`super::choice`]). The
//! blocks that have the most to do go first, so that the lanes of the coder run out of work together, more or less.

use super::arithmetic::{CodeString, Coder, CoderState, Decisions, PassEnd, Source};
use super::bands::Band;
use super::bit_planes::Blocks;
use super::choice::{Choice, Coded};
use super::instructions::Instructions;
use super::layers::{Corner, corners};
use super::passes::{self, Gain, Job};

/// The coder of thirty-two lanes is used when all blocks together have this many times the work of the longest one: with fewer, too many
/// lanes stay empty.
const ENOUGH: u64 = 16;

/// What a pass takes beside its decisions, in decisions.
const A_PASS: u32 = 256;

/// What the blocks have given, in the order in which they were through. Nothing is moved before the file is written: a block only knows
/// where its part of each list is. If it goes on in a later round, it has a new part there.
#[derive(Default)]
struct Output {
    /// Code strings, as the file has them.
    bytes: Vec<u8>,
    /// How many of these the first pass of a block needs, then the first two, and so on.
    lengths: Vec<u32>,
    gains: Vec<Gain>,
    corners: Vec<Corner>,
    /// For the blocks that have passes left: see [`CodeString::save`].
    unfinished: Vec<u8>,
    pass_ends: Vec<PassEnd>,
}

/// What a block has so far, and where that is.
#[derive(Clone, Copy)]
struct Place {
    /// The passes that are coded, and where the coder stood after them.
    passes: u8,
    state: CoderState,
    /// What the last three take off the error, typically.
    recent: f64,
    /// Where they start in each list of the output; in some, also where they end.
    bytes: u32,
    lengths: u32,
    gains: u32,
    corners: [u32; 2],
    unfinished: [u32; 2],
    pass_ends: u32,
    /// While more passes are on their way through the coder: how many it will have, and where the gains of all of them start.
    coming: u8,
    coming_gains: u32,
}

impl Place {
    const NOTHING: Place = Place {
        passes: 0,
        state: CoderState::FIRST,
        recent: 0.0,
        bytes: 0,
        lengths: 0,
        gains: 0,
        corners: [0; 2],
        unfinished: [0; 2],
        pass_ends: 0,
        coming: 0,
        coming_gains: 0,
    };
}

/// A block that a round is to code further.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Turn {
    /// How long that takes, in decisions, more or less.
    work: u32,
    band: u16,
    block: u16,
}

/// The blocks of a picture, with the passes that are coded.
pub struct CodedBlocks {
    places: Vec<Place>,
    output: Output,
    coder: Coder,
    memory: passes::Memory,
}

impl CodedBlocks {
    /// The blocks of these bands, of which nothing is coded.
    pub fn new(bands: &[Band]) -> Self {
        // (the first block of a band is the largest one)
        let largest = bands
            .iter()
            .map(|band| band.size_of(band.first))
            .map(|(width, height)| width * height);
        CodedBlocks {
            places: vec![Place::NOTHING; bands.iter().map(|band| band.blocks().len()).sum()],
            output: Output::default(),
            coder: Coder::default(),
            memory: passes::Memory::new(largest.max().unwrap_or(0)),
        }
    }

    /// What a block has given so far.
    pub fn of(&self, block: usize) -> Coded<'_> {
        let place = &self.places[block];
        let [start, end] = place.corners.map(|at| at as usize);
        Coded {
            lengths: &self.output.lengths[place.lengths as usize..][..place.passes.into()],
            corners: &self.output.corners[start..end],
            recent: place.recent,
        }
    }

    /// The code string of a block that has passes, with those of others after it.
    pub fn string(&self, block: usize) -> &[u8] {
        &self.output.bytes[self.places[block].bytes as usize..]
    }

    /// Codes the blocks further: as far as `choice` says, or all their passes. The file is to have `layers` layers.
    pub fn code(&mut self, instructions: Instructions, bands: &[Band], blocks: &Blocks, layers: usize, choice: Option<&mut Choice>) {
        let mut turns = Vec::with_capacity(blocks.len());
        for (number, band) in bands.iter().enumerate() {
            for block in band.blocks() {
                let counts = blocks.of(block).counts();
                let from = usize::from(self.places[block].passes);
                let to = choice
                    .as_ref()
                    .map_or(passes::of_planes(counts.len()), |choice| choice.hoped(block));
                if to > from {
                    // the more samples the last pass knows, the more decisions there are
                    let known = counts[(counts.len() - 1).saturating_sub(to.div_ceil(3))];
                    turns.push(Turn {
                        work: (u32::from(known) + A_PASS) * (to - from) as u32,
                        band: number as u16,
                        block: block as u16,
                    });
                }
            }
        }
        turns.sort_unstable_by(|a, b| b.cmp(a));
        let longest = turns.first().map_or(0, |turn| turn.work);
        let few = turns.iter().map(|turn| u64::from(turn.work)).sum::<u64>() < ENOUGH * u64::from(longest);
        let mut round = Round {
            instructions,
            bands,
            blocks,
            layers,
            choice,
            turns: &turns,
            next: 0,
            places: &mut self.places,
            output: &mut self.output,
            memory: &mut self.memory,
        };
        self.coder.run(instructions, few, &mut round);
    }
}

/// A round, that gives its blocks to the coder: they are called by the numbers of their turns.
struct Round<'a> {
    instructions: Instructions,
    bands: &'a [Band],
    blocks: &'a Blocks,
    layers: usize,
    /// Tells how far to go, unless that is to the end.
    choice: Option<&'a mut Choice>,
    turns: &'a [Turn],
    next: usize,
    places: &'a mut [Place],
    output: &'a mut Output,
    memory: &'a mut passes::Memory,
}

impl Round<'_> {
    /// The band and the number of the block that has this turn.
    fn block_of(&self, turn: u32) -> (&Band, usize) {
        let Turn { band, block, .. } = self.turns[turn as usize];
        (&self.bands[usize::from(band)], block.into())
    }
}

impl Source for Round<'_> {
    fn next(&mut self, decisions: &mut Decisions) -> Option<u32> {
        while self.next < self.turns.len() {
            let turn = self.next as u32;
            self.next += 1;
            let (band, block) = self.block_of(turn);
            let (width, height) = band.size_of(block);
            let orientation = band.orientation;
            let place = &mut self.places[block];
            let (passes, before) = (usize::from(place.passes), place.gains as usize);
            let gains = &mut self.output.gains;
            place.coming_gains = gains.len() as u32;
            gains.extend_from_within(before..before + passes);
            let [most, sure] = self.choice.as_ref().map_or([usize::MAX; 2], |choice| choice.ends(block));
            let mut worth = |plane, found| {
                let choice = self.choice.as_mut();
                choice.map_or(usize::MAX, |choice| choice.end(block, plane, found))
            };
            let mut job = Job {
                block: self.blocks.of(block),
                width,
                height,
                band: orientation,
                passes: passes..most,
                sure,
                worth: &mut worth,
            };
            passes::code(self.instructions, &mut job, self.memory, decisions, gains);
            // (with no pass, nothing more of it is worth coding)
            if decisions.passes() > 0 {
                place.coming = (passes + decisions.passes()) as u8;
                return Some(turn);
            }
        }
        None
    }

    fn resume(&self, turn: u32, string: &mut CodeString) -> CoderState {
        let place = &self.places[self.block_of(turn).1];
        if place.passes == 0 {
            string.clear();
        } else {
            let [start, end] = place.unfinished.map(|at| at as usize);
            let pass_ends = &self.output.pass_ends[place.pass_ends as usize..][..place.passes.into()];
            string.restore(&self.output.unfinished[start..end], pass_ends);
        }
        place.state
    }

    fn done(&mut self, turn: u32, string: &mut CodeString, state: CoderState) {
        let (band, block) = self.block_of(turn);
        let (planes, weight) = (self.blocks.of(block).planes(), band.weight);
        let (place, output) = (&mut self.places[block], &mut *self.output);
        let passes = usize::from(place.coming);
        let mut now = Place {
            passes: place.coming,
            state,
            gains: place.coming_gains,
            bytes: output.bytes.len() as u32,
            lengths: output.lengths.len() as u32,
            ..Place::NOTHING
        };
        if passes < passes::of_planes(planes) {
            now.pass_ends = output.pass_ends.len() as u32;
            now.unfinished[0] = output.unfinished.len() as u32;
            string.save(&mut output.unfinished, &mut output.pass_ends);
            now.unfinished[1] = output.unfinished.len() as u32;
        }
        string.finish(&mut output.bytes, &mut output.lengths);
        // from the unit of the plane of each pass to the error of the picture
        let of_picture = |pass: usize, gain: i32| {
            let plane = planes - 1 - pass.div_ceil(3);
            f64::from(gain) * (weight / 65536.0) * (1_u64 << (2 * plane)) as f64
        };
        let gains = output.gains[now.gains as usize..][..passes].iter().enumerate();
        let last = gains.clone().rev().take(3);
        now.recent = last.map(|(pass, gain)| of_picture(pass, gain.typical)).sum();
        let gains = gains.map(|(pass, gain)| of_picture(pass, gain.exact));
        now.corners[0] = output.corners.len() as u32;
        let settled = self.choice.as_ref().filter(|choice| choice.is_for_the_end());
        let settled = settled.map(|_| place.passes.into());
        corners(
            &output.lengths[now.lengths as usize..],
            gains,
            self.layers,
            settled,
            &mut output.corners,
        );
        now.corners[1] = output.corners.len() as u32;
        *place = now;
    }
}
