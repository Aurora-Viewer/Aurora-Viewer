//! By shifts whose count differs from lane to lane, and by tables of up to four registers.

use super::{N16, Neon, zeros_above};
use crate::lanes::look::Look;
use crate::lanes::registers::{Register, inlined};
use crate::lanes::step::nibbles;
use crate::lanes::tables::{self, AROUND, CROSSED, MIX, START, STATES, Table};
use crate::lanes::unit::{Unit, words_of};
use crate::lanes::way::{Around, Way};
use crate::neon::*;

pub struct ByTables;

#[derive(Clone, Copy)]
pub struct Place {
    /// The zeros above the sample in the word of its tile, a byte a lane: 32 without one.
    above: N16,
    /// How far up its string is to be shifted for it to come at bit 7: less than nothing. Without a sample, -128: so far down that nothing
    /// is left.
    up: N16,
}

/// The windows, 18 bits each, by their three bytes. The last one is right in a clean-up alone, and has more than its two bits.
#[derive(Clone, Copy)]
pub struct Windows {
    low: N16,
    high: N16,
    last: N16,
}

/// Several registers beside one another are a table, that is looked up by whole bytes: it gives zero past its end.
#[derive(Clone, Copy)]
pub struct Tables<R> {
    /// By those zeros, how far up a string is to be shifted, with bit 7 changed.
    up: [R; 2],
    /// To be looked up in, not with: the lanes of the first halves of the registers of strings, then those of the second ones ([`counts`]).
    halves: R,
    /// The bits of a byte of neighbours that come from the low byte of a window.
    of_low: R,
    /// The context of a sample is in one table for the three kinds of band, at the sum of two numbers: those of the two halves of the byte
    /// of its neighbours, with the band above them, from 16 on.
    count: [[R; 3]; 2],
    context: [R; 4],
    /// Like `tables::AWAY`, with all four bits of the number of a context.
    away: [R; 2],
    /// Like [`CROSSED`], with sums from 0 on: the weights of the low neighbours, then the contexts by the whole sum.
    crossed: R,
    of_sign: [R; 2],
    /// By the number of a state: Qe, its low byte and its high one; what to add to the state after the more likely symbol, one more, which
    /// is zero from 16 on; and what to add after the other one.
    qe: [[R; 3]; 2],
    likely: R,
    unlikely: [R; 3],
}

const TABLES: Tables<Table> = {
    const fn at(table: &Table, place: u8) -> u8 {
        if place & 0x80 == 0 { table[place as usize & 15] } else { 0 }
    }
    /// What [`Way::context`] says of a byte of neighbours in a kind of band.
    const fn context(neighbours: usize, band: usize) -> u8 {
        let count = MIX.count[0][neighbours & 15].wrapping_add(MIX.count[1][neighbours >> 4]);
        let [of_most, of_hh] = [count ^ tables::CLASSES[0][band], count ^ tables::CLASSES[1][band]];
        let sides = at(&MIX.sides[0], of_most) | at(&MIX.sides[1], of_hh);
        at(
            &MIX.context,
            (sides as i8).saturating_add(at(&MIX.corners, of_most >> 4 & 15) as i8) as u8,
        )
    }
    /// The number of four neighbours: on the left or on the right, below or above, and the two corners beside.
    const fn count(across: bool, down: bool, corners: u8, band: usize) -> u8 {
        let (across, down) = (across as i8, down as i8);
        // No other weights keep the three kinds of band out of the way of one another within 64 (all of them were tried)
        let sides = match band {
            0 => 15 * down - 2 * across,
            1 => 15 * across - 2 * down,
            _ => 3 * (across + down),
        };
        (sides + if band == 2 { -5 } else { 3 } * corners as i8) as u8
    }
    const FIRST: u8 = 20;

    let mut out = Tables {
        up: [[0; 16]; 2],
        halves: [0; 16],
        of_low: [(2 * AROUND) as u8; 16],
        count: [[[0; 16]; 3]; 2],
        context: [[0; 16]; 4],
        away: [[0; 16]; 2],
        crossed: [0; 16],
        of_sign: [CROSSED[4], [0; 16]],
        qe: [[[0; 16]; 3]; 2],
        likely: STATES.likely,
        unlikely: [[0; 16]; 3],
    };
    // (those bits come twice as high, and the high byte of the window has the others)
    assert!(out.of_low[0] ^ (AROUND >> 8) as u8 == 0xFF);
    let mut above = 0;
    while above < 32 {
        // a column is four bits in the word of a tile, and six in its string
        let place = 31 - above;
        out.up[above / 16][above % 16] = (0u8.wrapping_sub((place + 2 * (place / 4)) as u8)) ^ 0x80;
        above += 1;
    }
    let mut i = 0;
    while i < 16 {
        out.halves[i] = (2 * (i % 8) + i / 8) as u8;
        i += 1;
    }
    let mut band = 0;
    while band < 3 {
        let mut i = 0;
        while i < 16 {
            // below, a corner, left, a corner; then a corner, right, a corner, above
            out.count[0][band][i] = FIRST.wrapping_add(count(i & 4 != 0, i & 1 != 0, (i >> 1 & 1) as u8 + (i >> 3) as u8, band));
            out.count[1][band][i] = count(i & 2 != 0, i & 8 != 0, (i & 1) as u8 + (i >> 2 & 1) as u8, band);
            i += 1;
        }
        band += 1;
    }
    // (one more, for zero to be a place that nothing has taken)
    let mut place = 0;
    while place < 3 * 256 {
        let (band, neighbours) = (place / 256, place % 256);
        let sum = out.count[0][band][neighbours & 15].wrapping_add(out.count[1][band][neighbours >> 4]) as usize;
        let (context, there) = (context(neighbours, band) + 1, &mut out.context[sum / 16][sum % 16]);
        assert!(*there == 0 || *there == context);
        *there = context;
        place += 1;
    }
    let mut place = 0;
    while place < 64 {
        let there = &mut out.context[place / 16][place % 16];
        *there = there.saturating_sub(1);
        place += 1;
    }
    let mut i = 0;
    while i < 16 {
        out.away[0][i] = if tables::AWAY[0][i] != 0 { 15 } else { 0 };
        out.away[1][i] = if tables::AWAY[1][i] != 0 { 15 } else { 0 };
        out.crossed[i] = CROSSED[0][i] - START;
        out.of_sign[1][i] = CROSSED[4][i] ^ CROSSED[5][i];
        i += 1;
    }
    let mut number = 0;
    while number < 48 {
        let (third, i) = (number / 16, number % 16);
        let [below, above] = [(number as u8).wrapping_add(112), (number as u8).wrapping_sub(32)];
        let mut halves = [0; 2];
        let mut byte = 0;
        while byte < 2 {
            let [all, first, last] = STATES.half_qe[byte];
            halves[byte] = (all[i] ^ at(&first, below) ^ at(&last, above)) as u16;
            byte += 1;
        }
        let qe = if number == 0 { 0 } else { 2 * (halves[0] | halves[1] << 8) + 1 };
        [out.qe[0][third][i], out.qe[1][third][i]] = qe.to_le_bytes();
        let unlikely = at(&STATES.unlikely[0], below) ^ at(&STATES.unlikely[1], above);
        out.unlikely[third][i] = at(&STATES.likely, below).wrapping_add(2).wrapping_add(unlikely);
        number += 1;
    }
    out
};

/// The byte of each lane at the bottom of its half of the registers of strings, for [`up_64`]. (Anything may be above it: a table for each
/// register would be as many more to read.)
#[inline(always)]
fn counts(bytes: N16, look: &Look<Neon>) -> [N16; 8] {
    let all = bytes.pick(look.way.halves);
    [
        all,
        all.down_64::<8>(),
        all.down_64::<16>(),
        all.down_64::<24>(),
        all.down_64::<32>(),
        all.down_64::<40>(),
        all.down_64::<48>(),
        all.down_64::<56>(),
    ]
}
/// Each pair of words up by the signed count in the low byte of the other register's: down when it is less than nothing.
#[inline(always)]
fn up_64(pairs: N16, counts: N16) -> N16 {
    // SAFETY: a processor that has a register has its instructions (`Register`). That holds for all that follow.
    unsafe { N16(cast(vshlq_u64(cast(pairs.0), cast(counts.0)))) }
}
#[inline(always)]
fn up_32(words: N16, counts: N16) -> N16 {
    // SAFETY: the same.
    unsafe { N16(cast(vshlq_u32(cast(words.0), cast(counts.0)))) }
}
#[inline(always)]
fn less(bytes: N16) -> N16 {
    // SAFETY: the same.
    unsafe { N16(cast(vnegq_s8(cast(bytes.0)))) }
}
/// Where `mask` has a one, the bit of `ones`; the bit of `zeros` elsewhere.
#[inline(always)]
fn chosen(mask: N16, ones: N16, zeros: N16) -> N16 {
    // SAFETY: the same.
    unsafe { N16(vbslq_u8(mask.0, ones.0, zeros.0)) }
}
#[inline(always)]
fn look_up_2(tables: &[N16; 2], places: N16) -> N16 {
    // SAFETY: the same.
    unsafe { N16(vqtbl2q_u8(uint8x16x2_t(tables[0].0, tables[1].0), places.0)) }
}
#[inline(always)]
fn look_up_3(tables: &[N16; 3], places: N16) -> N16 {
    // SAFETY: the same.
    unsafe { N16(vqtbl3q_u8(uint8x16x3_t(tables[0].0, tables[1].0, tables[2].0), places.0)) }
}
#[inline(always)]
fn look_up_4(tables: &[N16; 4], places: N16) -> N16 {
    // SAFETY: the same.
    unsafe {
        N16(vqtbl4q_u8(
            uint8x16x4_t(tables[0].0, tables[1].0, tables[2].0, tables[3].0),
            places.0,
        ))
    }
}

impl Way<Neon> for ByTables {
    type Look = Tables<N16>;
    unsafe fn look() -> Tables<N16> {
        // SAFETY: asked of the caller.
        let all = |table: Table| unsafe { N16::sides(&table) };
        Tables {
            up: TABLES.up.map(all),
            halves: all(TABLES.halves),
            of_low: all(TABLES.of_low),
            count: TABLES.count.map(|tables| tables.map(all)),
            context: TABLES.context.map(all),
            away: TABLES.away.map(all),
            crossed: all(TABLES.crossed),
            of_sign: TABLES.of_sign.map(all),
            qe: TABLES.qe.map(|tables| tables.map(all)),
            likely: all(TABLES.likely),
            unlikely: TABLES.unlikely.map(all),
        }
    }

    type Place = Place;
    fn nowhere(zero: N16) -> Place {
        Place { above: zero, up: zero }
    }
    type Windows = Windows;
    fn no_windows(zero: N16) -> Windows {
        Windows {
            low: zero,
            high: zero,
            last: zero,
        }
    }

    #[inline(always)]
    fn look_around<const CLEANUP: bool, const SIGNS: bool>(unit: &Unit<Neon>, look: &Look<Neon>, around: &mut Around<Neon>) {
        // SAFETY: the same.
        let above = unsafe { N16(zeros_above(around.sample)) };
        // (the table has nothing for 32)
        let up = look_up_2(&look.way.up, above) ^ look.byte::<128>();
        around.place = Place { above, up };
        let up = counts(up, look);
        let windows = inlined(
            #[inline(always)]
            |tile: &[N16; 10]| {
                // SAFETY: the same.
                unsafe {
                    let words = inlined(
                        #[inline(always)]
                        |g: usize| {
                            let (first, second) = (up_64(tile[2 * g], up[2 * g]), up_64(tile[2 * g + 1], up[2 * g + 1]));
                            vuzp1q_u32(cast(first.0), cast(second.0))
                        },
                    );
                    let (a, b, c, d) = (cast(words(0)), cast(words(1)), cast(words(2)), cast(words(3)));
                    let (first, second) = (cast(vuzp1q_u16(a, b)), cast(vuzp1q_u16(c, d)));
                    let last = if CLEANUP {
                        vuzp1q_u8(cast(vuzp2q_u16(a, b)), cast(vuzp2q_u16(c, d)))
                    } else {
                        vdupq_n_u8(0)
                    };
                    Windows {
                        low: N16(vuzp1q_u8(first, second)),
                        high: N16(vuzp2q_u8(first, second)),
                        last: N16(last),
                    }
                }
            },
        );
        around.window = windows(&unit.significant);
        if SIGNS {
            around.negative = windows(&unit.negative);
        }
    }

    #[inline(always)]
    fn neighbours<const CLEANUP: bool, const WORD: u32, const HALF: u16>(windows: &Windows, look: &Look<Neon>) -> N16 {
        const { assert!(WORD & !AROUND == 0) }
        chosen(look.way.of_low, windows.low.add_8(windows.low), windows.high)
    }
    #[inline(always)]
    fn occupied(windows: &Windows, look: &Look<Neon>) -> N16 {
        windows.low | windows.high | windows.last & look.byte::<3>()
    }

    #[inline(always)]
    fn places(place: &Place) -> N16 {
        // SAFETY: the same.
        unsafe { N16(vsubq_u8(vdupq_n_u8(31), place.above.0)) }
    }
    #[inline(always)]
    fn without_sample(places: N16, look: &Look<Neon>) -> N16 {
        places & look.byte::<64>()
    }
    #[inline(always)]
    fn without_context<const SIGNS: bool>(places: N16, phase: N16, look: &Look<Neon>) -> N16 {
        // (15 too for a place that is 255. Bit 7 would be taken for that of a sign)
        // SAFETY: the same.
        let no_sample = unsafe { N16(vqsubq_u8(places.0, look.byte::<240>().0)) };
        no_sample | look.way.away[usize::from(SIGNS)].pick(phase)
    }
    const BY_BITS: bool = true;
    #[inline(always)]
    fn from_sample([a, b, c, d]: [N16; 4], around: &Around<Neon>) -> [N16; 4] {
        let sample = &around.sample;
        [a.mul_32(sample[0]), b.mul_32(sample[1]), c.mul_32(sample[2]), d.mul_32(sample[3])]
    }

    #[inline(always)]
    fn add(unit: &mut Unit<Neon>, look: &Look<Neon>, place: &Place, signs: N16, minus: N16) {
        // (128 is -128: nothing is left)
        let (down, away) = (less(place.up), look.byte::<128>());
        let [new, negative] = [signs, signs & minus].map(|some| counts(chosen(some, down, away), look));
        // SAFETY: the same. The sample is at bit 7 of its window.
        let bit = unsafe { N16::all_64(1 << 7) };
        for i in 0..8 {
            unit.significant[i] = unit.significant[i] | up_64(bit, new[i]);
            unit.negative[i] = unit.negative[i] | up_64(bit, negative[i]);
        }
    }

    #[inline(always)]
    fn next_bits(unit: &Unit<Neon>, look: &Look<Neon>) -> [N16; 4] {
        // SAFETY: the same.
        let (one, top) = unsafe { (N16::all_32(1), N16::all_32(1 << 31)) };
        // (31, less the bits that are gone, and the other way)
        let up = words_of(look, unit.used.sub_8(look.byte::<32>()));
        let taken = counts(unit.taken, look);
        let next = inlined(
            #[inline(always)]
            |i: usize| up_64(unit.ahead[i], taken[i]),
        );
        let more = inlined(
            #[inline(always)]
            |g: usize| {
                // SAFETY: the same.
                let bits = unsafe { N16(cast(vuzp2q_u32(cast(next(2 * g).0), cast(next(2 * g + 1).0)))) };
                (up_32(bits, up[g]) | one).sub_32(up_32(top, up[g]))
            },
        );
        [more(0), more(1), more(2), more(3)]
    }

    /// From bit 4 on.
    const CLASSES: &'static [[u8; 3]; 2] = &[[0, 16, 32], [0; 3]];
    #[inline(always)]
    fn context(neighbours: N16, _halves: [N16; 2], class: &[N16; 2], look: &Look<Neon>) -> N16 {
        let low = chosen(look.byte::<15>(), neighbours, class[0]);
        // SAFETY: the same.
        let high = unsafe { N16(vsriq_n_u8::<4>(class[0].0, neighbours.0)) };
        let count = look_up_3(&look.way.count[0], low).add_8(look_up_3(&look.way.count[1], high));
        look_up_4(&look.way.context, count)
    }
    #[inline(always)]
    fn context_of_sign([low, high]: [N16; 2], negative: N16, look: &Look<Neon>) -> N16 {
        let [negative_low, negative_high] = nibbles(look, negative);
        let significant = look.way.crossed.pick(low).add_8(look.crossed[1].pick(high));
        let negative = look.crossed[2].pick(negative_low).add_8(look.crossed[3].pick(negative_high));
        look_up_2(&look.way.of_sign, significant.add_8(negative))
    }

    #[inline(always)]
    fn of_state(state: N16, look: &Look<Neon>) -> Option<([N16; 2], [N16; 4])> {
        let tables = &look.way;
        let number = state & look.byte::<63>();
        let likely = tables.likely.pick(number).add_8(look.byte::<255>());
        let unlikely = look_up_3(&tables.unlikely, number);
        let (low, high) = (look_up_3(&tables.qe[0], number), look_up_3(&tables.qe[1], number));
        // SAFETY: the same.
        let qe = unsafe {
            let (first, last) = (cast(low.zip_low_8(high).0), cast(low.zip_high_8(high).0));
            [
                vshll_n_u16::<15>(vget_low_u16(first)),
                vshll_high_n_u16::<15>(first),
                vshll_n_u16::<15>(vget_low_u16(last)),
                vshll_high_n_u16::<15>(last),
            ]
        };
        Some(([likely, unlikely], qe.map(|words| N16(cast(words)))))
    }
    #[inline(always)]
    fn change([likely, unlikely]: [N16; 2], is_unlikely: N16, _look: &Look<Neon>) -> N16 {
        // SAFETY: the same.
        let is_unlikely = unsafe { N16(vcltzq_s8(cast(is_unlikely.0))) };
        chosen(is_unlikely, unlikely, likely)
    }
}
