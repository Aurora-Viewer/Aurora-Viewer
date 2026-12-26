//! By shifts whose count differs from word to word, which AVX2 has.

use super::{Avx2, X32};
use crate::lanes::look::Look;
use crate::lanes::registers::{Register, inlined};
use crate::lanes::tables::Table;
use crate::lanes::unit::{Unit, bytes_of, words_of};
use crate::lanes::way::{Around, Way, neighbours_of_words, occupied_words};
use std::arch::x86_64::*;

pub struct ByShifts;

#[derive(Clone, Copy)]
pub struct Place {
    /// The place of a sample in the word of its tile, 129 without one.
    words: [X32; 4],
    /// How far down the strings are to be shifted for it to come at bit 7, in pairs of words.
    down: [[X32; 2]; 4],
}

/// To be looked up in, not with.
#[derive(Clone, Copy)]
pub struct Tables {
    /// The top bytes of the words of a register as pairs of words: those of the first two words of each side, and those of the other two.
    top_bytes: [X32; 2],
    /// The same for the bytes of all lanes, which give eight registers of pairs, in that order for each group: each byte at the bottom of
    /// a pair, or all over it.
    of_pair: [[X32; 8]; 2],
}
const TOP_BYTES: [Table; 2] = {
    let mut all = [[0x80; 16]; 2];
    (all[0][0], all[0][8]) = (3, 7);
    (all[1][0], all[1][8]) = (11, 15);
    all
};
const OF_PAIR: [[Table; 8]; 2] = {
    let (mut all, mut i) = ([[[0x80; 16]; 8]; 2], 0);
    while i < 128 {
        if i % 8 == 0 {
            all[0][i / 16][i % 16] = i as u8 / 8;
        }
        all[1][i / 16][i % 16] = i as u8 / 8;
        i += 1;
    }
    all
};

/// Every word up, or down, by the count that is in the other register: none is left past its width.
#[inline(always)]
fn up_32(words: X32, counts: X32) -> X32 {
    // SAFETY: a processor that has a register has its instructions. That holds for the others here.
    unsafe { X32(_mm256_sllv_epi32(words.0, counts.0)) }
}
#[inline(always)]
fn up_64(pairs: X32, counts: X32) -> X32 {
    // SAFETY: the same.
    unsafe { X32(_mm256_sllv_epi64(pairs.0, counts.0)) }
}
#[inline(always)]
fn down_64(pairs: X32, counts: X32) -> X32 {
    // SAFETY: the same.
    unsafe { X32(_mm256_srlv_epi64(pairs.0, counts.0)) }
}
/// The low words of the pairs of a group, or the high ones, in the order of its lanes.
#[inline(always)]
fn words<const WHICH: i32>(first: X32, second: X32) -> X32 {
    // SAFETY: the same.
    unsafe {
        X32(_mm256_castps_si256(_mm256_shuffle_ps::<WHICH>(
            _mm256_castsi256_ps(first.0),
            _mm256_castsi256_ps(second.0),
        )))
    }
}
const LOW: i32 = 0b10_00_10_00;
const HIGH: i32 = 0b11_01_11_01;

impl<const PEXT: bool> Way<Avx2<PEXT>> for ByShifts {
    type Look = Tables;
    unsafe fn look() -> Tables {
        // SAFETY: asked of the caller.
        let all = |table: Table| unsafe { X32::sides(&table) };
        Tables {
            top_bytes: TOP_BYTES.map(all),
            of_pair: OF_PAIR.map(|tables| tables.map(all)),
        }
    }

    type Place = Place;
    fn nowhere(zero: X32) -> Place {
        Place {
            words: [zero; 4],
            down: [[zero; 2]; 4],
        }
    }

    type Windows = [X32; 4];
    fn no_windows(zero: X32) -> Self::Windows {
        [zero; 4]
    }

    #[inline(always)]
    fn look_around<const CLEANUP: bool, const SIGNS: bool>(
        unit: &Unit<Avx2<PEXT>>,
        look: &Look<Avx2<PEXT>>,
        around: &mut Around<Avx2<PEXT>>,
    ) {
        let tables = &look.way;
        for g in 0..4 {
            // The place of a bit is the exponent of its float: at the top of the word, once the sign is out and the bias off
            // SAFETY: a processor that has a register has its instructions.
            let place = unsafe {
                let float = X32(_mm256_castps_si256(_mm256_cvtepi32_ps(around.sample[g].0)));
                float.add_32(float).add_32(X32::all_32(0x8100_0000))
            };
            if CLEANUP || SIGNS {
                around.place.words[g] = place.down_32::<24>();
            }
            // a column is four bits in a word of the tile, and six in a string
            // SAFETY: the same.
            let twice_column = place.down_32::<1>() & unsafe { X32::all_32(14 << 24) };
            let down = place.add_32(twice_column);
            around.place.down[g] = [down.look_up(tables.top_bytes[0]), down.look_up(tables.top_bytes[1])];
        }
        for g in 0..4 {
            let [a, b] = around.place.down[g];
            let window = inlined(
                #[inline(always)]
                |tile: &[X32; 10]| words::<LOW>(down_64(tile[2 * g], a), down_64(tile[2 * g + 1], b)),
            );
            around.window[g] = window(&unit.significant);
            if SIGNS {
                around.negative[g] = window(&unit.negative);
            }
        }
    }

    #[inline(always)]
    fn neighbours<const CLEANUP: bool, const WORD: u32, const HALF: u16>(windows: &Self::Windows, look: &Look<Avx2<PEXT>>) -> X32 {
        neighbours_of_words::<_, false, WORD, HALF>(windows, look)
    }
    #[inline(always)]
    fn occupied(windows: &Self::Windows, look: &Look<Avx2<PEXT>>) -> X32 {
        occupied_words(windows, look)
    }

    #[inline(always)]
    fn places(place: &Place) -> X32 {
        // (129 becomes 127)
        bytes_of(place.words)
    }
    #[inline(always)]
    fn without_sample(places: X32, look: &Look<Avx2<PEXT>>) -> X32 {
        places & look.byte::<64>()
    }
    #[inline(always)]
    fn from_sample([a, b, c, d]: [X32; 4], around: &Around<Avx2<PEXT>>) -> [X32; 4] {
        let place = &around.place.words;
        [up_32(a, place[0]), up_32(b, place[1]), up_32(c, place[2]), up_32(d, place[3])]
    }

    #[inline(always)]
    fn add(unit: &mut Unit<Avx2<PEXT>>, look: &Look<Avx2<PEXT>>, place: &Place, signs: X32, minus: X32) {
        let of_pair = &look.way.of_pair;
        // the sample is at bit 7 of its window
        let bit = signs & look.byte::<128>();
        for i in 0..8 {
            let new = up_64(bit.look_up(of_pair[0][i]), place.down[i / 2][i % 2]);
            unit.significant[i] = unit.significant[i] | new;
            unit.negative[i] = unit.negative[i] | new & minus.look_up(of_pair[1][i]);
        }
    }

    #[inline(always)]
    fn next_bits(unit: &Unit<Avx2<PEXT>>, look: &Look<Avx2<PEXT>>) -> [X32; 4] {
        // 31, less the bits that are gone
        let down = words_of(look, look.byte::<32>().sub_8(unit.used));
        let next = inlined(
            #[inline(always)]
            |i: usize| up_64(unit.ahead[i], unit.taken.look_up(look.way.of_pair[0][i])),
        );
        let more = inlined(
            #[inline(always)]
            |g: usize| {
                let bits = words::<HIGH>(next(2 * g), next(2 * g + 1));
                // The 1 in the place of the first one weighs as much as the top bit, and a shift that keeps the sign takes it off once the
                // top bit is the other way round.
                // SAFETY: a processor that has a register has its instructions.
                unsafe {
                    let bits = bits | up_32(X32::all_32(1), down[g]);
                    X32(_mm256_srav_epi32((bits ^ X32::all_32(1 << 31)).0, down[g].0))
                }
            },
        );
        [more(0), more(1), more(2), more(3)]
    }
}
