//! The state tables of the arithmetic decoder, for sixteen lanes: a table of 16 bytes that a register holds is looked up by all of them at
//! once.
//!
//! The states have other numbers here than in the standard: those that follow each other on the main way (14 to 45, then 0 to 13) follow
//! each other. A likely symbol adds 1 to a number and an unlikely one takes 2 off it, but for a few states, which the tables correct.

use crate::states::STATES;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::__m128i;

/// A register, byte by byte.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Bytes(pub [u8; 16]);

#[cfg(target_arch = "x86_64")]
impl Bytes {
    #[inline(always)]
    pub fn register(self) -> __m128i {
        // SAFETY: 16 bytes in both, and any of them will do.
        unsafe { std::mem::transmute(self) }
    }
    #[inline(always)]
    pub fn of(register: __m128i) -> Bytes {
        // SAFETY: the same.
        unsafe { std::mem::transmute(register) }
    }
}

/// The number here of state `i` of the standard: 1 to 32 for 14 to 45, 33 to 46 for 0 to 13. Number 0 is no decision at all: its Qe is 0,
/// and leaves everything as it is.
const fn number(i: u8) -> u8 {
    if i < 14 { i + 33 } else { i - 13 }
}
const fn state(number: usize) -> usize {
    if number > 32 { number - 33 } else { number + 13 }
}

/// One byte of Qe, by number: table `block` answers for the numbers from `16 * block` on, and is to be xored with those before it, which
/// still answer something there.
const fn qe_byte(block: usize, shift: u32) -> Bytes {
    const fn qe(number: usize) -> u16 {
        if number == 0 || number > 46 { 0 } else { STATES[state(number)].qe }
    }
    let (mut bytes, mut k) = ([0; 16], 0);
    while k < 16 {
        let number = 16 * block + k;
        let before = if block > 0 { qe(number - 16) } else { 0 };
        bytes[k] = ((qe(number) ^ before) >> shift) as u8;
        k += 1;
    }
    Bytes(bytes)
}

/// What a move has beyond the constant: after a likely symbol, or after an unlikely one on top of that. Bit 7 of a number is the more
/// likely symbol, and changes with it. Only the first and the last block of 16 numbers have such states, for the likely symbol the last one
/// alone.
const fn beyond(block: usize, unlikely: bool) -> Bytes {
    let (mut bytes, mut n) = ([0; 16], 1);
    while n < 47 {
        let state = STATES[state(n)];
        let up = number(state.next_likely).wrapping_sub(n as u8).wrapping_sub(1);
        let down = (number(state.next_unlikely) | (state.switch as u8) << 7)
            .wrapping_sub(n as u8)
            .wrapping_add(2)
            .wrapping_sub(up);
        let beyond = if unlikely { down } else { up };
        if n / 16 == block {
            bytes[n % 16] = beyond;
        } else if n / 16 == 1 || (n < 16 && !unlikely) {
            assert!(beyond == 0);
        }
        n += 1;
    }
    Bytes(bytes)
}

/// Qe by number, its high byte and its low one.
pub static QE_HIGH: [Bytes; 3] = [qe_byte(0, 8), qe_byte(1, 8), qe_byte(2, 8)];
pub static QE_LOW: [Bytes; 3] = [qe_byte(0, 0), qe_byte(1, 0), qe_byte(2, 0)];
/// The corrections for a likely symbol, numbers 32 to 47; and for an unlikely one, 0 to 15 and 32 to 47.
pub static LIKELY: Bytes = beyond(2, false);
pub static UNLIKELY: [Bytes; 2] = [beyond(0, true), beyond(2, true)];

/// The power of two that brings an interval back above 8000: by its four top bits, and by the next four when those are zero.
pub static POWER: [Bytes; 2] = [
    Bytes([0, 8, 4, 4, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1]),
    Bytes([0, 128, 64, 64, 32, 32, 32, 32, 16, 16, 16, 16, 16, 16, 16, 16]),
];

/// The place of the only bit of a word, by the top four bits of its product with [`SPREADS`], which are different for each of the 16.
pub static PLACE: Bytes = {
    let (mut place, mut k) = ([0; 16], 0);
    while k < 16 {
        place[((SPREADS << k) >> 12) as usize] = k as u8;
        k += 1;
    }
    Bytes(place)
};
pub const SPREADS: u16 = 0x09AF;

/// 2^n for n below 8.
pub static TWO_TO: Bytes = Bytes([1, 2, 4, 8, 16, 32, 64, 128, 0, 0, 0, 0, 0, 0, 0, 0]);
/// Turns 4 words of 4 bytes over: byte 0 of each, then byte 1 of each...
pub static TURN: Bytes = Bytes([0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15]);
/// The first two bytes of four words, the first one at the top, then the last two.
pub static HALVES: Bytes = Bytes([1, 0, 5, 4, 9, 8, 13, 12, 3, 2, 7, 6, 11, 10, 15, 14]);

/// The number here, with the more likely symbol in bit 7, of the low 7 bits of a state word; and back.
static NUMBER: [u8; 128] = {
    let (mut numbers, mut s) = ([0; 128], 0);
    while s < 2 * 46 {
        numbers[s] = number((s >> 1) as u8) | (s as u8 & 1) << 7;
        s += 1;
    }
    numbers
};
static STATE: [u8; 256] = {
    let (mut states, mut s) = ([0; 256], 0);
    while s < 2 * 46 {
        states[NUMBER[s] as usize] = s as u8;
        s += 1;
    }
    states
};

pub fn number_of(state_word: u64) -> u8 {
    NUMBER[(state_word & 127) as usize]
}
pub fn state_word_of(number: u8) -> u64 {
    crate::single::tables::state_word(STATE[usize::from(number)].into(), 0)
}
