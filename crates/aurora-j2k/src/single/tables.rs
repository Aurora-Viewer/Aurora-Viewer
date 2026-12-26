//! What the passes look up instead of working it out: the states of the arithmetic decoder and the contexts of the samples.

use crate::states::STATES;
use std::ops::{Index, IndexMut};

/// The number of a context. Only this file makes them, all below 19: 0 to 8 tell whether a sample becomes significant, 9 to 13 its sign.
#[derive(Clone, Copy, Debug)]
pub struct Context(u8);

/// The next bit of a significant sample: refined for the first time without a significant neighbour, or with one; or refined before.
pub const ALONE: Context = Context(14);
pub const FIRST: Context = Context(15);
pub const AGAIN: Context = Context(16);
/// A column where nothing is significant: whether it stays so, and if not, which sample is the first that does not.
pub const RUN: Context = Context(17);
pub const UNIFORM: Context = Context(18);

/// All that a context is, in one word: Qe in bits 63 to 48, the decision that led here in bit 7, twice the number of the state plus the
/// more likely symbol in bits 6 to 0. A step of the decoder shifts Qe down to its own scale, and the rest falls off.
pub const fn state_word(state: usize, decision: usize) -> u64 {
    (STATES[state >> 1].qe as u64) << 48 | (decision as u64) << 7 | state as u64
}
/// The bit of a decision in a state word.
pub const DECISION: u64 = 0x80;

/// The state words of the contexts of a block.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct States([u64; 32]);

impl States {
    /// When a block begins (table D.7).
    pub const INITIAL: States = {
        let mut states = [state_word(0, 0); 32];
        states[0] = state_word(2 * 4, 0);
        states[RUN.0 as usize] = state_word(2 * 3, 0);
        states[UNIFORM.0 as usize] = state_word(2 * 46, 0);
        States(states)
    };

    /// From the word of each context, by number: a block that the lanes have begun goes on here, where there are lanes.
    #[cfg(any(test, target_arch = "x86_64", target_arch = "aarch64"))]
    pub fn of(words: [u64; 19]) -> States {
        let mut states = States::INITIAL;
        states.0[..19].copy_from_slice(&words);
        states
    }
}

impl Index<Context> for States {
    type Output = u64;
    #[inline(always)]
    fn index(&self, context: Context) -> &u64 {
        // SAFETY: a context is always below 19.
        unsafe { self.0.get_unchecked(usize::from(context.0)) }
    }
}

impl IndexMut<Context> for States {
    #[inline(always)]
    fn index_mut(&mut self, context: Context) -> &mut u64 {
        // SAFETY: the same.
        unsafe { self.0.get_unchecked_mut(usize::from(context.0)) }
    }
}

/// The words that follow the more and the less likely symbol, by the low byte of a word.
pub const fn next_states() -> [[u64; 256]; 2] {
    let mut next = [[0; 256]; 2];
    let mut byte = 0;
    while byte < 256 {
        let state = byte & 127;
        if state < 2 * STATES.len() {
            let (row, symbol) = (STATES[state >> 1], state & 1);
            next[0][byte] = state_word(row.next_likely as usize * 2 + symbol, symbol);
            next[1][byte] = state_word(row.next_unlikely as usize * 2 + (symbol ^ row.switch as usize), 1 - symbol);
        }
        byte += 1;
    }
    next
}

/// 2^32 / Qe, rounded up, by the low bits of a state word: how many decisions an interval pays for is then one multiplication.
pub const fn inverses() -> [u32; 128] {
    let mut inverses = [0; 128];
    let mut state = 0;
    while state < 2 * STATES.len() {
        let inverse = (1u64 << 32).div_ceil(STATES[state >> 1].qe as u64);
        // (Qe is 1 in one state: a little less than the inverse only makes a run shorter)
        inverses[state] = if inverse > u32::MAX as u64 { u32::MAX } else { inverse as u32 };
        state += 1;
    }
    inverses
}

/// Table D.1, from how many neighbours are significant across, up and down, and at the corners.
const fn zero_context(band: usize, across: u32, down: u32, corners: u32) -> u8 {
    if band == 3 {
        let sides = if across + down > 2 { 2 } else { across + down } as u8;
        return match corners {
            0 => sides,
            1 => 3 + sides,
            2 => 6 + if sides > 1 { 1 } else { sides },
            _ => 8,
        };
    }
    let (across, down) = if band == 1 { (down, across) } else { (across, down) };
    match (across, down) {
        (2, _) => 8,
        (1, 0) => 5 + (corners > 0) as u8,
        (1, _) => 7,
        (_, 0) => {
            if corners > 1 {
                2
            } else {
                corners as u8
            }
        }
        _ => 2 + down as u8,
    }
}

/// Tables D.2 and D.3, from what the neighbours across and those up and down say, -1 to 1: the context of a sign, and in bit 7 whether it
/// is told the other way round.
const fn sign_context(across: i32, down: i32) -> u8 {
    let lean = 3 * across + down;
    (9 + lean.unsigned_abs() as u8) | if lean < 0 { DECISION as u8 } else { 0 }
}

/// Once a tile is shifted down until a sample is at bit 7, the bits of its eight neighbours, and of the four that its sign looks at.
const RING: u64 = 0x7147;
const CROSS: u64 = 0x2142;

/// The contexts by what is around a sample. The bits of its neighbours are the index as they are, without being packed together: only 256
/// indices are possible (81 for a sign, whose neighbours are significant with a sign or not at all), on 64 lines of 64 bytes. These lines
/// hold four tables side by side: the signs, and one a kind of band.
#[repr(transparent)]
pub struct Windows([u8; 0x7180]);

const SIGNS: usize = 8;
const fn zeros(band: usize) -> usize {
    match band {
        1 => 16,
        3 => 24,
        _ => 0,
    }
}

impl Windows {
    /// The context that tells whether a sample becomes significant, from the significant ones of its tile. The sample is at bit `at + 7`.
    #[inline(always)]
    pub fn zero<const BAND: usize>(&self, significant: u64, at: u32) -> Context {
        Context(self.0[zeros(BAND) + (significant >> at & RING) as usize])
    }

    /// The context of its sign, and, in the bit [`DECISION`], whether it is told the other way round. (Other bits are set as well.)
    #[inline(always)]
    pub fn sign(&self, significant: u64, negative: u64, at: u32) -> (Context, u64) {
        let found = self.0[SIGNS + ((significant >> at & CROSS) + 2 * (negative >> at & CROSS)) as usize];
        (Context(found & 31), u64::from(found))
    }

    pub const fn new() -> Windows {
        let mut windows = [0; 0x7180];
        let mut around = 0u32;
        while around < 256 {
            // the column to the left in bits 0 to 2, the samples above and below in 3 and 4, the column to the right in 5 to 7
            let window = (around & 7 | (around >> 3 & 1) << 6 | (around >> 4 & 1) << 8 | (around >> 5) << 12) as usize;
            let across = (around >> 1 & 1) + (around >> 6 & 1);
            let down = (around >> 3 & 1) + (around >> 4 & 1);
            let corners = (around & 1) + (around >> 2 & 1) + (around >> 5 & 1) + (around >> 7);
            windows[window + zeros(0)] = zero_context(0, across, down, corners);
            windows[window + zeros(1)] = zero_context(1, across, down, corners);
            windows[window + zeros(3)] = zero_context(3, across, down, corners);
            around += 1;
        }
        let mut around = 0;
        while around < 81 {
            // to the left, above, below and to the right: 0 not significant, 1 positive, 2 negative
            let sides = [around % 3, around / 3 % 3, around / 9 % 3, around / 27];
            let bits = [1, 6, 8, 13];
            let (mut window, mut says, mut k) = (0, [0; 4], 0);
            while k < 4 {
                // the window is that of the significant samples, with that of the negative ones added one bit higher
                let (seen, lean) = [(0, 0), (1, 1), (3, -1)][sides[k]];
                window += seen << bits[k];
                says[k] = lean;
                k += 1;
            }
            windows[window + SIGNS] = sign_context(together(says[0], says[3]), together(says[1], says[2]));
            around += 1;
        }
        Windows(windows)
    }
}

/// What two neighbours on opposite sides say of a sign (table D.2).
const fn together(a: i32, b: i32) -> i32 {
    match a + b {
        1.. => 1,
        0 => 0,
        _ => -1,
    }
}
