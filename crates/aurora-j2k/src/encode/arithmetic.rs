//! The arithmetic coder (annex C of the standard): the decisions of blocks in, their code strings out, several blocks side by side.
//!
//! An encoder knows all the decisions of a block before it codes the first one. So a coder waits for nothing but its own registers, each
//! decision needing what the one before has left there, and most of the processor stays idle: a block alone takes 17 cycles a decision.
//! Other blocks fill the holes, in step with it and without a branch that depends on the picture: eight at a time in plain registers
//! ([`registers`], [`eight`]) take 4.9 cycles a decision, thirty-two in the lanes of vectors ([`thirty_two`]) 2.7 (measured on a Core
//! i9-12900K, 2026-12-23). The strings are the same.
//!
//! The coder of the standard makes its bytes as it goes, with their stuffed bits and their carries. This one keeps a string as the number
//! that it is ([`code_string`]) and makes the bytes at the end.

mod code_string;
mod eight;
mod registers;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "x86_64")]
mod thirty_two;

use super::bit_planes::PLANES;
use super::instructions::Instructions;
use crate::states::{self, State};
pub use code_string::{CodeString, PassEnd};
use eight::EightLanes;

/// A decision is a byte: its context in the low bits, and its value in the highest one.
pub const ONE: u8 = 0x80;

/// The contexts 0 to 8 tell whether a sample becomes significant. Then come five for signs,
pub const SIGN: u8 = 9;
/// and the one that tells whether four samples of a column all stay as they are.
pub const RUN_LENGTH: u8 = 14;
/// From this one on, there are three for the refinement of samples. (They are alone in their passes, and have one bit more than those that
/// tell whether a sample becomes significant: [`thirty_two`] makes use of that.)
pub const REFINED: u8 = 16;
/// All those that learn are under this number.
const LEARNING: usize = 19;
/// Two contexts have one state for ever, and are called by its number in [`STATES`]: the one that tells where the first sample of a column
/// is, and one that changes nothing in a coder, which fills a pass up to a whole number of groups.
pub const UNIFORM: u8 = 46;
const NOTHING: u8 = 47;

/// The decisions that every block codes at a time: with [`thirty_two`] blocks, and in plain registers.
const GROUP: usize = 32;
const SMALL_GROUP: usize = 8;

/// Table C.2, and the state of [`NOTHING`].
const STATES: [State; 48] = {
    let nothing = State {
        qe: 0,
        next_likely: NOTHING,
        next_unlikely: NOTHING,
        switch: false,
    };
    let mut states = [nothing; 48];
    states.split_at_mut(states::STATES.len()).0.copy_from_slice(&states::STATES);
    states
};

/// Where a coder stands between two passes of a block.
#[derive(Clone, Copy)]
pub struct CoderState {
    /// By context, the number of its state, and 64 more if its more likely value is 1.
    contexts: [u8; LEARNING],
    /// The interval: 16 bits of its start, and its length.
    low: u16,
    range: u16,
}

impl CoderState {
    /// Before the first decision of a block (table D.7).
    pub const FIRST: CoderState = {
        let mut contexts = [0; LEARNING];
        contexts[0] = 4;
        contexts[RUN_LENGTH as usize] = 3;
        CoderState {
            contexts,
            low: 0,
            range: 0x8000,
        }
    };
}

/// The decisions of some passes of a block, one pass after the other.
pub struct Decisions {
    all: Vec<u8>,
    /// Where each pass ends, once filled up to whole groups.
    ends: Vec<u32>,
    /// The number that the first pass has in its block.
    first: usize,
    group: usize,
}

impl Default for Decisions {
    fn default() -> Self {
        Decisions {
            all: Vec::new(),
            ends: Vec::new(),
            first: 0,
            group: GROUP,
        }
    }
}

impl Decisions {
    /// Empty, for a coder that takes `group` decisions at a time.
    fn clear(&mut self, group: usize) {
        self.all.clear();
        self.ends.clear();
        self.group = group;
    }

    /// The passes that come are those of a block of so many samples, from number `first` on.
    pub fn begin(&mut self, first: usize, samples: usize) {
        self.first = first;
        // (enough for most blocks)
        self.all.reserve(4 * samples);
        self.ends.reserve(3 * PLANES);
    }

    /// Appends a pass.
    pub fn push(&mut self, pass: &[u8]) {
        self.all.extend_from_slice(pass);
        self.all.resize(self.all.len().next_multiple_of(self.group), NOTHING);
        self.ends.push(self.all.len() as u32);
    }

    pub fn passes(&self) -> usize {
        self.ends.len()
    }

    /// The decisions of a pass, counted from the first one here.
    #[cfg(test)]
    pub fn of_pass(&self, pass: usize) -> &[u8] {
        let start = pass.checked_sub(1).map_or(0, |before| self.ends[before]);
        let all = &self.all[start as usize..self.ends[pass] as usize];
        let filling = all.iter().rev().take_while(|&&decision| decision == NOTHING).count();
        &all[..all.len() - filling]
    }

    /// Whether a pass, counted from the first one here, refines samples: every third one of a block.
    #[cfg(target_arch = "x86_64")]
    fn refines(&self, pass: usize) -> bool {
        (self.first + pass) % 3 == 2
    }
}

/// Where the blocks come from, and where their strings go.
pub trait Source {
    /// Fills `decisions`, that it finds empty, with passes of a block, one at least, and gives the number of the block. `None` when no
    /// block is left.
    fn next(&mut self, decisions: &mut Decisions) -> Option<u32>;

    /// Gives `string` what the passes before these have left of the block's string, and tells where its coder stood. Asked once for a
    /// block, or twice.
    fn resume(&self, block: u32, string: &mut CodeString) -> CoderState;

    /// The passes are coded: `string` is ready for [`CodeString::finish`].
    fn done(&mut self, block: u32, string: &mut CodeString, state: CoderState);
}

/// Codes blocks, and keeps the memory that it takes.
#[derive(Default)]
pub struct Coder {
    eight: EightLanes,
    /// (small pictures never need them)
    #[cfg(target_arch = "x86_64")]
    thirty_two: Option<thirty_two::Lanes>,
}

impl Coder {
    /// Codes all the blocks of `source`. `few`: they would leave most of thirty-two lanes empty.
    #[cfg_attr(not(target_arch = "x86_64"), expect(unused_variables, reason = "thirty-two lanes need AVX2"))]
    pub fn run(&mut self, instructions: Instructions, few: bool, source: &mut impl Source) {
        let under_way = match instructions {
            #[cfg(target_arch = "x86_64")]
            Instructions::Avx2(proof) if !few => {
                let lanes = self.thirty_two.get_or_insert_default();
                thirty_two::ThirtyTwoLanes::new(proof).run(lanes, source)
            }
            _ => vec![],
        };
        // the last blocks, too few for so many lanes
        self.eight.run(instructions, under_way, source);
    }
}
