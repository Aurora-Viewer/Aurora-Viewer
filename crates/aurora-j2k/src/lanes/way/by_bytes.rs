//! By whole bytes, then by a multiplication.

use super::{Around, Way, by_words};
use crate::lanes::look::Look;
use crate::lanes::registers::{ForWords, Kind, Register, inlined};
use crate::lanes::tables::Table;
use crate::lanes::unit::Unit;

pub struct ByBytes;

/// The place of a sample, a byte a lane, 129 without one; and three for those of the last four columns.
#[derive(Clone, Copy)]
pub struct Place<R> {
    bytes: R,
    beyond: R,
}

/// Most are looked up by the low four bits of a place: a column among four, and a row. The strings of the other four columns are the same,
/// three bytes further.
#[derive(Clone, Copy)]
pub struct Tables<R> {
    /// The first of the four bytes that have the window, and the power of two that then takes it where it belongs: from bit 16 on in a
    /// significance pass, where the first fifteen bits are enough; from bit 7 on in a clean-up, which looks at all eighteen. (A byte before
    /// those of a string has nothing of the window.)
    first: [R; 2],
    power: [R; 2],
    /// Where the sample itself is in the string: its byte, and its bit there.
    byte: R,
    bit: R,
    /// To be looked up in, not with: four bytes for each lane of a group, in the register of the first two or in that of the others.
    four: R,
    /// The bytes of the two lanes of each register of strings, all over their eight; and the number of each byte in a string.
    of_pair: [R; 8],
    eight: R,
    /// The powers of two from 1 to 128, then nothing; and the same from the ninth place on.
    powers: [R; 2],
    /// The last four bytes of two pairs of words, for the lanes of a group in the register of the first two or in that of the others.
    last_four: R,
}
const TABLES: Tables<Table> = {
    let (mut first, mut power, mut byte, mut bit) = ([[0; 16]; 2], [[0; 16]; 2], [0; 16], [0; 16]);
    let (mut of_pair, mut eight, mut powers) = ([[0; 16]; 8], [0; 16], [[0; 16]; 2]);
    let mut i = 0;
    while i < 16 {
        let from: usize = 6 * (i / 4) + i % 4;
        let up = from.div_ceil(8);
        first[0][i] = (up as u8).wrapping_sub(2);
        power[0][i] = 1 << (8 * up - from);
        first[1][i] = (from / 8) as u8;
        power[1][i] = 1 << (7 - from % 8);
        byte[i] = up as u8;
        bit[i] = 1 << ((from + 7) % 8);
        eight[i] = i as u8 % 8;
        powers[i / 8][i] = 1 << (i % 8);
        let mut pair = 0;
        while pair < 8 {
            of_pair[pair][i] = (2 * pair + i / 8) as u8;
            pair += 1;
        }
        i += 1;
    }
    Tables {
        first,
        power,
        byte,
        bit,
        four: [0, 1, 2, 3, 8, 9, 10, 11, 0, 1, 2, 3, 8, 9, 10, 11],
        of_pair,
        eight,
        powers,
        last_four: [4, 5, 6, 7, 12, 13, 14, 15, 4, 5, 6, 7, 12, 13, 14, 15],
    }
};

impl<K: Kind<Way = ByBytes, Lanes: ForWords>> Way<K> for ByBytes {
    type Look = Tables<K::Lanes>;
    unsafe fn look() -> Self::Look {
        // SAFETY: asked of the caller.
        let all = |table: Table| unsafe { <K::Lanes>::sides(&table) };
        Tables {
            first: TABLES.first.map(all),
            power: TABLES.power.map(all),
            byte: all(TABLES.byte),
            bit: all(TABLES.bit),
            four: all(TABLES.four),
            of_pair: TABLES.of_pair.map(all),
            eight: all(TABLES.eight),
            powers: TABLES.powers.map(all),
            last_four: all(TABLES.last_four),
        }
    }

    type Place = Place<K::Lanes>;
    fn nowhere(zero: K::Lanes) -> Self::Place {
        Place { bytes: zero, beyond: zero }
    }

    type Windows = [K::Lanes; 4];
    fn no_windows(zero: K::Lanes) -> Self::Windows {
        [zero; 4]
    }

    #[inline(always)]
    fn look_around<const CLEANUP: bool, const SIGNS: bool>(unit: &Unit<K>, look: &Look<K>, around: &mut Around<K>) {
        let tables = &look.way;
        let bytes = <K::Lanes>::places(around.sample, &look.own);
        let beyond = bytes.is_above_8(look.byte::<15>()) & look.byte::<3>();
        around.place = Place { bytes, beyond };
        let first = tables.first[usize::from(CLEANUP)].look_up(bytes).add_8(beyond);
        // (none without a sample)
        let power = tables.power[usize::from(CLEANUP)].look_up(bytes);
        for g in 0..4 {
            let at = first.look_up(look.of_group[1][g]).add_8(tables.four);
            let power = power.look_up(look.of_group[0][g]);
            let window = inlined(
                #[inline(always)]
                |tile: &[K::Lanes; 10]| {
                    let bytes = tile[2 * g].look_up(at).first_then_second(tile[2 * g + 1].look_up(at));
                    let window = bytes.mul_32(power);
                    if CLEANUP { window.down_32::<7>() } else { window }
                },
            );
            around.window[g] = window(&unit.significant);
            if SIGNS {
                around.negative[g] = window(&unit.negative);
            }
        }
    }

    #[inline(always)]
    fn neighbours<const CLEANUP: bool, const WORD: u32, const HALF: u16>(windows: &Self::Windows, look: &Look<K>) -> K::Lanes {
        if CLEANUP {
            by_words::neighbours::<K, false, WORD, HALF>(windows, look)
        } else {
            by_words::neighbours::<K, true, WORD, HALF>(windows, look)
        }
    }
    #[inline(always)]
    fn occupied(windows: &Self::Windows, look: &Look<K>) -> K::Lanes {
        by_words::occupied(windows, look)
    }

    #[inline(always)]
    fn places(place: &Self::Place) -> K::Lanes {
        place.bytes
    }
    #[inline(always)]
    fn without_sample(places: K::Lanes, look: &Look<K>) -> K::Lanes {
        // (bit 7, which goes down)
        places.down_16::<1>() & look.byte::<64>()
    }
    #[inline(always)]
    fn from_sample(bits: [K::Lanes; 4], around: &Around<K>) -> [K::Lanes; 4] {
        let [a, b, c, d] = bits;
        let sample = &around.sample;
        [a.mul_32(sample[0]), b.mul_32(sample[1]), c.mul_32(sample[2]), d.mul_32(sample[3])]
    }

    #[inline(always)]
    fn add(unit: &mut Unit<K>, look: &Look<K>, place: &Self::Place, signs: K::Lanes, minus: K::Lanes) {
        let tables = &look.way;
        let bit = tables.bit.look_up(place.bytes) & signs;
        let minus = bit & minus;
        let byte = tables.byte.look_up(place.bytes).add_8(place.beyond);
        for i in 0..8 {
            let of_pair = tables.of_pair[i];
            let here = byte.look_up(of_pair).is_8(tables.eight);
            unit.significant[i] = unit.significant[i] | here & bit.look_up(of_pair);
            unit.negative[i] = unit.negative[i] | here & minus.look_up(of_pair);
        }
    }

    #[inline(always)]
    fn next_bits(unit: &Unit<K>, look: &Look<K>) -> [K::Lanes; 4] {
        let (tables, used, taken) = (&look.way, unit.used, unit.taken);
        let seven = look.byte::<7>();
        // the byte that they begin in, and how far they are to go up for the first one to be at the top
        let byte = taken.down_16::<3>() & seven;
        let power = tables.powers[0].look_up(taken & seven);
        // two to the number of the bits that are gone and one more: half a word
        let (low, high) = (tables.powers[0].look_up(used), tables.powers[1].look_up(used));
        let weights = [low.zip_low_8(high), low.zip_high_8(high)];
        let more = inlined(
            #[inline(always)]
            |g: usize| {
                let from = tables.last_four.sub_8(byte.look_up(look.of_group[1][g]));
                let bits = unit.ahead[2 * g]
                    .look_up(from)
                    .first_then_second(unit.ahead[2 * g + 1].look_up(from));
                let bits = bits.mul_32(power.look_up(look.of_group[0][g]));
                // SAFETY: the unit has registers.
                let zero = unsafe { <K::Lanes>::zero() };
                let weight = if g.is_multiple_of(2) {
                    zero.zip_low_16(weights[g / 2])
                } else {
                    zero.zip_high_16(weights[g / 2])
                };
                // all of it in the upper halves of the words
                let new = bits.mul_top_16(weight) | look.numbers.word::<{ 1 << 16 }>();
                new.sub_32(weight.down_32::<1>()).down_signed_32::<16>()
            },
        );
        [more(0), more(1), more(2), more(3)]
    }
}
