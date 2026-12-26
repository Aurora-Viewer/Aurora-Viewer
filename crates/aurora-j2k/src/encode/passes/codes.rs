//! What a pass says of a sample, as a byte that is made for 256 samples at once: its *code*. A sample that may become significant gives one
//! decision, or two when it does, the second one being its sign. The codes of a pass are gathered first, and turned into decisions
//! afterwards, a table for each half of the byte.

use super::super::arithmetic::{ONE, RUN_LENGTH, SIGN, UNIFORM};

/// The low half of a code: the context of a sample that may become significant, 0 to 8; or, where four samples of a column are told
/// together (D.3.4)..
///
/// ..that none of them becomes significant;
pub const COLUMN: u8 = 9;
/// ..that the first one that does is in row 2, or in row 1 or 3 (the lower bit of its place, the higher one being told by the sample above
/// it: see [`HALF`]);
pub const EVEN: u8 = 10;
pub const ODD: u8 = 11;
/// ..that it is in row 0: there is no sample above it, and all is told here.
pub const FIRST_ROW: u8 = 12;

/// The high half: the context of the sign, 0 to 4, and 8 for a decision that is a one; or the higher bit of the place in a column, 5 or 6;
pub const HALF: u8 = 5;
/// or that there is nothing more to say.
pub const ALONE: u8 = 15;

/// The first decision, by the low half. Its value is the other one when there is a second decision.
pub static FIRST: [u8; 16] = {
    let mut table = [0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 0, 0, 0];
    table[COLUMN as usize] = RUN_LENGTH;
    table[EVEN as usize] = UNIFORM | ONE;
    table[ODD as usize] = UNIFORM;
    table[FIRST_ROW as usize] = FOUR;
    table
};
/// The code gives four decisions: they are in [`DECISIONS`] alone.
pub const FOUR: u8 = 0x40;

/// The second decision, by the high half, 0 when there is none.
pub static SECOND: [u8; 16] = {
    let mut table = [0; 16];
    let mut context = 0;
    while context < 5 {
        table[context] = SIGN + context as u8;
        table[context + 8] = (SIGN + context as u8) | ONE;
        context += 1;
    }
    table[HALF as usize] = UNIFORM;
    table[HALF as usize + 1] = UNIFORM | ONE;
    table
};

/// The decisions of a code, and how many.
static DECISIONS: [([u8; 4], u8); 256] = {
    let mut table = [([0; 4], 0); 256];
    let mut code = 0;
    while code < 256 {
        let (first, second) = (FIRST[code % 16], SECOND[code / 16]);
        table[code] = if first == FOUR {
            ([RUN_LENGTH | ONE, UNIFORM, UNIFORM, second], 4)
        } else if second == 0 {
            ([first, 0, 0, 0], 1)
        } else {
            ([first ^ ONE, second, 0, 0], 2)
        };
        code += 1;
    }
    table
};

/// The decisions of codes, one code after the other: how many. `to` has room for four each.
#[inline(always)]
pub fn one_by_one(codes: &[u8], to: &mut [u8]) -> usize {
    let mut written = 0;
    for &code in codes {
        let (four, count) = DECISIONS[usize::from(code)];
        to[written..written + 4].copy_from_slice(&four);
        written += usize::from(count);
    }
    written
}
