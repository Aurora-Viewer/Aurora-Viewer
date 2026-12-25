//! What the steps look up, sixteen bytes at a time and in all lanes at once: a table is a register, that is looked up by the low four bits
//! of each byte of another one. It gives zero where bit 7 of that byte is set.

use super::step::{HIGH_BIT, LOW_BIT, SAMPLE, SIGN_DUE};
use crate::states::{STATES as STANDARD, State};

pub type Table = [u8; 16];

/// The contexts of a lane by number: 0 to 8 tell whether a sample becomes significant, in an order of our own for each kind of band
/// (`context_of`); then that of the columns that are told as a whole, and the five of the signs. The uniform one is not among them, as its
/// state never changes; nor are those of the refinements (`refinement`).
pub const CONTEXTS: usize = 15;
pub const COLUMN: usize = 9;
pub const SIGN: usize = 10;

/// A state is a byte: a number of our own below 48, 0 being for a lane that has nothing to decide; the more likely symbol in bit 7.
///
/// In table C.2 a state is followed by the next one after the more likely symbol, from 14 to 44, and by the one two places before it after
/// the other symbol, from 21 on. So these have the numbers from 16 on, backwards: there, one less and two more is all there is to know,
/// but for a few. The state of the uniform context, that nothing ever changes, is out of their way.
const fn state_byte(state: u8, symbol: u8) -> u8 {
    let number = match state {
        0..14 => state + 1,
        14..45 => 60 - state,
        45 => 15,
        _ => 47,
    };
    number | symbol << 7
}
/// The state of a byte as `single` counts them: twice the number of table C.2, plus the more likely symbol.
pub fn state_of(byte: u8) -> usize {
    let state = match usize::from(byte & 127) {
        15 => 45,
        47 => 46,
        number @ 16.. => 60 - number,
        number => number - 1,
    };
    2 * state + usize::from(byte >> 7)
}
/// Those of a block that begins (table D.7). In every kind of band, 0 is the context of a sample without neighbours.
pub const FIRST_STATES: [u8; CONTEXTS] = {
    let mut states = [state_byte(0, 0); CONTEXTS];
    states[0] = state_byte(4, 0);
    states[COLUMN] = state_byte(3, 0);
    states
};
/// By phase, that of the uniform context for the two bits of a place.
pub const UNIFORM_STATE: Table = {
    let mut bytes = [0; 16];
    bytes[HIGH_BIT as usize] = state_byte(46, 0);
    bytes[LOW_BIT as usize] = state_byte(46, 0);
    bytes
};

/// What a state stands for, by its number: tables for the numbers below 16, which are looked up with 112 more, and those from 32 on, with
/// 32 less. For the other numbers bit 7 is then set, and they give zero.
pub struct States<T> {
    /// Half of Qe, which is always odd: its low byte and its high one. For all numbers, those from 16 to 31 being right; and what to xor to
    /// it for the numbers below, then for those above.
    pub half_qe: [[T; 3]; 2],
    /// What to add to the state after the more likely symbol, but for the one less of nearly all of them. (Zero from 16 on.)
    pub likely: T,
    /// After the less likely one, what comes on top of that and of two more. (Zero from 16 to 31.)
    pub unlikely: [T; 2],
}
pub const STATES: States<Table> = {
    let (mut half_qe, mut likely, mut unlikely, mut state) = ([[[0; 16]; 3]; 2], [0; 16], [[0; 16]; 2], 0);
    // (nothing to decide: Qe is zero)
    while state < 47 {
        let State {
            qe,
            next_likely,
            next_unlikely,
            switch,
        } = STANDARD[state];
        let number = state_byte(state as u8, 0);
        let (third, i) = (number as usize / 16, number as usize % 16);
        let halves = [(qe >> 1) as u8, (qe >> 9) as u8];
        // the place of each third among the tables: below 16, 16 to 31, from 32 on
        let table = [1, 0, 2][third];
        half_qe[0][table][i] = halves[0];
        half_qe[1][table][i] = halves[1];
        if state < 46 {
            let after_likely = state_byte(next_likely, 0).wrapping_sub(number).wrapping_add(1);
            let after_unlikely = state_byte(next_unlikely, switch as u8)
                .wrapping_sub(number)
                .wrapping_sub(2)
                .wrapping_sub(after_likely);
            match third {
                0 => (likely[i], unlikely[0][i]) = (after_likely, after_unlikely),
                1 => assert!(after_likely == 0 && after_unlikely == 0),
                _ => {
                    assert!(after_likely == 0);
                    unlikely[1][i] = after_unlikely;
                }
            }
        }
        state += 1;
    }
    let mut i = 0;
    while i < 16 {
        let mut byte = 0;
        while byte < 2 {
            half_qe[byte][1][i] ^= half_qe[byte][0][i];
            half_qe[byte][2][i] ^= half_qe[byte][0][i];
            byte += 1;
        }
        i += 1;
    }
    States { half_qe, likely, unlikely }
};

/// For the columns that are told while a lane changes its tile (`visit`), by the byte of their state: 2^47 over Qe, rounded down, and Qe in
/// bits 15 to 30. A state that expects something in a column has a quotient of zero: none is told then.
pub const PLAIN_COLUMNS: [(u32, u32); 256] = {
    let mut by_state = [(0, 1 << 31); 256];
    let mut number = 0;
    while number < 47 {
        let qe = (STANDARD[number].qe as u32) << 15;
        let quotient = (1u64 << 47) / qe as u64;
        let quotient = if quotient > u32::MAX as u64 { u32::MAX } else { quotient as u32 };
        by_state[state_byte(number as u8, 0) as usize] = (quotient, qe);
        number += 1;
    }
    by_state
};

/// The window of a sample is the 18 bits around it in its tile, three columns of six rows, itself at bit 7. Its eight neighbours there, and
/// the four that its sign looks at.
pub const AROUND: u32 = 0x7147;
pub const CROSS: u32 = 0x2142;

/// Bit `b` of `i`.
const fn bit(i: usize, b: u32) -> u8 {
    (i >> b & 1) as u8
}
const fn least(a: u8, b: u8) -> u8 {
    if a < b { a } else { b }
}

/// Table D.1 for the three kinds of band at once, from the byte of neighbours that a window gives, by its two halves.
pub struct Mix<T> {
    /// Their sum has the corners in its high half, and in the low one a number that tells the neighbours across and those up and down:
    /// `8 - 3 * across + down`. It was chosen for the numbers of LL and LH to share the sixteen places of one table with those of HL, once
    /// bit 3 of these is changed.
    pub count: [T; 2],
    /// Two numbers whose sum tells the context: one by what is on the sides, in a table for LL, LH and HL and another for HH; one by the
    /// corners, which HH counts otherwise.
    pub sides: [T; 2],
    pub corners: T,
    /// From that sum, 15 at most.
    pub context: T,
}
/// By kind of band, what to xor to the count for each of the two tables of `sides`: with bit 7 set, a table gives zero.
pub static CLASSES: [[u8; 3]; 2] = [[0, 8, 0x80], [0x80, 0x80, 0]];
pub const MIX: Mix<Table> = {
    // the sum saturates at 127: from this base, that is 15 more
    const BASE: u8 = 0x70;
    /// LL and LH, by the neighbours across, then by those up and down.
    const fn of_sides(across: usize, down: usize) -> u8 {
        match (across, down) {
            (0, _) => 3 * down as u8,
            (1, 0) => 9,
            (1, _) => 12,
            _ => 15,
        }
    }
    let (mut low, mut high, mut sides, mut sides_hh, mut corners) = ([0; 16], [0; 16], [0; 16], [0; 16], [0; 16]);
    let mut i = 0;
    while i < 16 {
        // below, a corner, left, a corner; then a corner, right, a corner, above
        low[i] = 8 + bit(i, 0) + 16 * (bit(i, 1) + bit(i, 3)) - 3 * bit(i, 2);
        high[i] = (bit(i, 3) + 16 * (bit(i, 0) + bit(i, 2))).wrapping_sub(3 * bit(i, 1));
        i += 1;
    }
    let mut i = 0;
    while i < 9 {
        let (across, down) = (i / 3, i % 3);
        let number = 8 + down - 3 * across;
        sides[number] = BASE + of_sides(across, down);
        // HL is LH with the two directions exchanged
        sides[number ^ 8] = BASE + of_sides(down, across);
        sides_hh[number] = BASE + least((across + down) as u8, 2);
        i += 1;
    }
    let mut i = 0;
    while i < 5 {
        corners[i] = least(i as u8, 2);
        corners[8 + i] = [0, 8, 14, 3, 3][i];
        i += 1;
    }
    Mix {
        count: [low, high],
        sides: [sides, sides_hh],
        corners,
        context: [0, 1, 2, 3, 3, 3, 4, 4, 4, 5, 6, 6, 7, 7, 7, 8],
    }
};
/// The number in the standard of a context of ours, for a kind of band. The order is the same but for HH.
pub fn context_of(band: u8, number: usize) -> usize {
    match number {
        0..COLUMN if band == 2 => [0, 1, 2, 8, 3, 4, 5, 6, 7][number],
        0..COLUMN => number,
        COLUMN => 17,
        _ => number - SIGN + 9,
    }
}

/// Where the sums of the signs start: signed bytes, they saturate at 31 more.
pub const START: u8 = 0x60;
/// Signs (tables D.2 and D.3), from the bytes of the significant neighbours and of the negative ones, by halves: the first four give
/// weights to add, 5 across and 1 up and down, and twice as much less for a negative one. The last two give the context by that sum, to be
/// xored, and in bit 7 whether the sign is told the other way round.
pub const CROSSED: [Table; 6] = {
    const fn of_sign(sum: i32) -> u8 {
        const fn lean(says: i32) -> i32 {
            if says > 0 {
                1
            } else if says < 0 {
                -1
            } else {
                0
            }
        }
        if sum > 24 {
            return 0;
        }
        // (both directions count from 2: two negative neighbours leave zero)
        let k = 3 * lean(sum / 5 - 2) + lean(sum % 5 - 2);
        if k < 0 {
            (SIGN as i32 - k) as u8 | 0x80
        } else {
            (SIGN as i32 + k) as u8
        }
    }
    let (mut all, mut i) = ([[0; 16]; 6], 0);
    while i < 16 {
        all[0][i] = START + 12 + bit(i, 0) + 5 * bit(i, 2);
        all[1][i] = 5 * bit(i, 1) + bit(i, 3);
        all[2][i] = 0u8.wrapping_sub(2 * bit(i, 0) + 10 * bit(i, 2));
        all[3][i] = 0u8.wrapping_sub(10 * bit(i, 1) + 2 * bit(i, 3));
        all[4][i] = of_sign(i as i32);
        all[5][i] = of_sign(i as i32) ^ of_sign(16 + i as i32);
        i += 1;
    }
    all
};

/// Clean-up: by the phase of a lane, by the symbol (4) and by whether it was about a whole column (8).
pub struct Next<T> {
    /// What the next decision is about.
    pub phase: T,
    /// The samples that are done, from the one that the decision was about on.
    pub done: T,
}
/// For a light step, which leaves the signs alone, then for a full one.
pub const NEXT: [Next<Table>; 2] = {
    const fn of(signs: bool) -> Next<Table> {
        let (mut phase, mut done, mut i) = ([0; 16], [0; 16], 0);
        while i < 16 {
            let (symbol, column) = (i & 4 != 0, i & 8 != 0);
            (phase[i], done[i]) = match (i & 3) as u8 {
                SAMPLE => match (column, symbol) {
                    (false, false) => (SAMPLE, 0b0001),
                    (false, true) => (SIGN_DUE, 0),
                    (true, false) => (SAMPLE, 0b1111),
                    (true, true) => (HIGH_BIT, 0),
                },
                // the two bits are the row of the first significant sample: those above it are done
                HIGH_BIT => (LOW_BIT, if symbol { 0b0011 } else { 0 }),
                LOW_BIT => (SIGN_DUE, if symbol { 0b0001 } else { 0 }),
                _ if signs => (SAMPLE, 0b0001),
                _ => (SIGN_DUE, 0),
            };
            i += 1;
        }
        Next { phase, done }
    }
    [of(false), of(true)]
};
/// By phase, a bit that puts the number of a context out of reach, unless the decision is about a sample or a column. For a light step; in
/// a full one, a sign finds its own context.
pub const AWAY: [Table; 2] = {
    let mut light = [0; 16];
    light[HIGH_BIT as usize] = 16;
    light[LOW_BIT as usize] = 16;
    let full = light;
    light[SIGN_DUE as usize] = 16;
    [light, full]
};

/// The neighbours of a sample that the scan has yet to reach, as places after its own in the word of the tile, by its row: the one below,
/// and those of the next column. (In the last row, the one below is in another tile, and so is one of the others.)
pub const AFTER: Table = {
    let (mut bytes, mut place) = ([0; 16], 0);
    while place < 16 {
        bytes[place] = match place % 4 {
            0 => 0b0011_0010,
            3 => 0b0001_1000,
            _ => 0b0011_1010,
        };
        place += 1;
    }
    bytes
};

/// To be looked up in, not with: where the bytes of the lanes of a group are in a register of bytes, each at the bottom of a word, or all
/// over it.
pub const OF_GROUP: [[Table; 4]; 2] = {
    let (mut all, mut i) = ([[[0x80; 16]; 4]; 2], 0);
    while i < 64 {
        let (group, i_of_group) = (i / 16, i % 16);
        let from = (4 * group + i_of_group / 4) as u8;
        if i % 4 == 0 {
            all[0][group][i_of_group] = from;
        }
        all[1][group][i_of_group] = from;
        i += 1;
    }
    all
};
/// The bytes of the lanes of a group.
pub const GROUP: [Table; 4] = {
    let (mut all, mut i) = ([[0; 16]; 4], 0);
    while i < 16 {
        all[i / 4][i] = 0xFF;
        i += 1;
    }
    all
};

/// The constants of the steps and of the fillings: a register full of each, as bytes, halves, words. The first ones are the numbers of the
/// contexts.
pub const BYTES: [u8; 25] = [
    0,
    1,
    2,
    3,
    4,
    5,
    6,
    7,
    8,
    9,
    10,
    11,
    12,
    13,
    14,
    15,
    32,
    63,
    64,
    112,
    START + 16,
    127,
    128,
    240,
    255,
];
pub const HALVES: [u16; 3] = [0x0102, AROUND as u16, CROSS as u16];
pub const WORDS: [u32; 4] = [AROUND, CROSS, 0x3FFFF, 1 << 16];
