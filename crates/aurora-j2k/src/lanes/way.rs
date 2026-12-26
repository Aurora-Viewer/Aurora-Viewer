//! What takes a shift of its own in each lane: to find the window of a sample in the string of its tile, to put a sample there, to take the
//! next bits of a stream. There are three ways:
//!
//! - [`ByBytes`]: a shuffle moves by whole bytes, and a multiplication by the bits that are left. Every processor with registers has these.
//! - `ByShifts`, for those that shift each word by a count of its own in one operation (`registers::x86`): half as many operations.
//! - `ByTables`, for ARM (`registers::neon`): the same shifts; and an operation looks up four registers there, where the others have one.
//!   So this way also has its own answers to what a step looks up: the context of a sample, that of its sign, what a state stands for.
//!   Those of the two others are here.

mod by_bytes;

use super::look::Look;
use super::registers::{Kind, Register, inlined};
use super::step::nibbles;
use super::tables::{self, START};
use super::unit::Unit;
pub use by_bytes::ByBytes;

pub trait Way<K: Kind>: 'static {
    /// What it looks up.
    type Look: Copy;
    /// # Safety
    /// This processor is a `K`.
    unsafe fn look() -> Self::Look;

    /// Where the sample of each lane is, as this way tells it.
    type Place: Copy;
    /// For a step that has not begun. `zero` is that.
    fn nowhere(zero: K::Lanes) -> Self::Place;

    /// The windows of the samples of all lanes: the 18 bits around each, three columns of six rows.
    type Windows: Copy;
    /// For a step that has not begun.
    fn no_windows(zero: K::Lanes) -> Self::Windows;
    /// Where the samples are whose bits in the words of their tiles are `around.sample`, with their windows in the significant samples,
    /// and with `SIGNS` in the negative ones. A lane without a sample has an empty window.
    fn look_around<const CLEANUP: bool, const SIGNS: bool>(unit: &Unit<K>, look: &Look<K>, around: &mut Around<K>);

    /// The neighbours that `WORD` leaves of the windows of all lanes, a byte each. From bit 0 on: below, the corner above on the left, left,
    /// the corner below on the left; the corner above on the right, right, the corner below on the right, above. `HALF` is `WORD`. (The
    /// corners may be there without being asked for: no table of the signs looks at them.)
    fn neighbours<const CLEANUP: bool, const WORD: u32, const HALF: u16>(windows: &Self::Windows, look: &Look<K>) -> K::Lanes;
    /// In a clean-up: bytes that are zero for the lanes whose windows are empty.
    fn occupied(windows: &Self::Windows, look: &Look<K>) -> K::Lanes;

    /// The place of each sample in the word of its tile, a byte a lane, whose two lowest bits are its row. The row is not 0 without a
    /// sample.
    fn places(place: &Self::Place) -> K::Lanes;
    /// Bit 6, for the lanes that have no sample, from what `places` gives.
    fn without_sample(places: K::Lanes, look: &Look<K>) -> K::Lanes;
    /// Clean-up: bits that no number of a context has, 4 or 6, for the lanes whose decision is not about a sample or a column. (Not bit 7:
    /// it tells something of a sign.)
    #[inline(always)]
    fn without_context<const SIGNS: bool>(places: K::Lanes, phase: K::Lanes, look: &Look<K>) -> K::Lanes {
        Self::without_sample(places, look) | look.away[usize::from(SIGNS)].pick(phase)
    }
    /// In each lane, some bits moved up from the lowest place of a word to that of the sample. (Nothing is left without a sample.)
    fn from_sample(bits: [K::Lanes; 4], around: &Around<K>) -> [K::Lanes; 4];

    /// The samples of the lanes of `signs` are significant in their strings, and negative where `minus` has all ones.
    fn add(unit: &mut Unit<K>, look: &Look<K>, place: &Self::Place, signs: K::Lanes, minus: K::Lanes);

    /// What takes the fractions of the codes for whole ones again: the bits of `Unit::ahead` that come next, `Unit::used` less one of them,
    /// where the fractions end, then a 1; less the 1 that is in the place of the first of them.
    fn next_bits(unit: &Unit<K>, look: &Look<K>) -> [K::Lanes; 4];

    /// Whether a register is chosen out of two by a mask in an operation. The state of a lane is then found by the bits of the number of its
    /// context. Elsewhere this number is compared with all of them: the masks pick the state, and serve again to put it back. With this,
    /// the lanes without a context have the number 15 (`without_context`).
    const BY_BITS: bool = false;

    /// By kind of band, the two bytes of [`Unit::class`].
    const CLASSES: &'static [[u8; 3]; 2] = &tables::CLASSES;
    /// The number of the context of each sample, by the byte of its neighbours, whose [`nibbles`] come with it.
    #[inline(always)]
    fn context(_neighbours: K::Lanes, [low, high]: [K::Lanes; 2], class: &[K::Lanes; 2], look: &Look<K>) -> K::Lanes {
        // the three kinds of band side by side (`Mix`)
        let count = look.mix.count[0].pick(low).add_8(look.mix.count[1].pick(high));
        let [of_most, of_hh] = [count ^ class[0], count ^ class[1]];
        let sides = look.mix.sides[0].look_up(of_most) | look.mix.sides[1].look_up(of_hh);
        let corners = look.mix.corners.pick(nibbles(look, of_most)[1]);
        look.mix.context.look_up(sides.add_signed_capped_8(corners))
    }
    /// That of its sign, by the nibbles of that byte and by the byte of the negative ones. Bit 7 is set for a sign that is told the other way
    /// round.
    #[inline(always)]
    fn context_of_sign([low, high]: [K::Lanes; 2], negative: K::Lanes, look: &Look<K>) -> K::Lanes {
        let [negative_low, negative_high] = nibbles(look, negative);
        let significant = look.crossed[0].pick(low).add_8(look.crossed[1].pick(high));
        let negative = look.crossed[2].pick(negative_low).add_8(look.crossed[3].pick(negative_high));
        let sum = significant.add_8(negative);
        let beyond = sum.sub_8(look.byte::<{ START + 16 }>());
        look.crossed[4].look_up(sum) ^ look.crossed[5].look_up(beyond)
    }

    /// What a state stands for, if this way has it all in its own tables: what [`Way::change`] asks for, and Qe, in bits 15 to 30. `step`
    /// has the tables of the others.
    #[inline(always)]
    fn of_state(_state: K::Lanes, _look: &Look<K>) -> Option<([K::Lanes; 2], [K::Lanes; 4])> {
        None
    }
    /// What the symbol adds to the state, by what is known of it: `is_unlikely` has its top bits set for the less likely one.
    #[inline(always)]
    fn change([likely, unlikely]: [K::Lanes; 2], is_unlikely: K::Lanes, look: &Look<K>) -> K::Lanes {
        // one less after the more likely symbol, two more after the other one, and what the tables have to say
        let more = is_unlikely.is_above_8(look.byte::<255>());
        likely.add_8(more | look.byte::<2>()).add_8(unlikely.without(more))
    }
}

/// [`Way::neighbours`], from windows that are words. In a significance pass, those that are `FROM_BIT_16` have their first fifteen bits
/// from there on, and anything below; the others are like those of a clean-up: all their 18 bits from bit 0 on, and anything above.
#[inline(always)]
pub fn neighbours_of_words<K: Kind, const FROM_BIT_16: bool, const WORD: u32, const HALF: u16>(
    windows: &[K::Lanes; 4],
    look: &Look<K>,
) -> K::Lanes {
    const { assert!(WORD == HALF as u32) }
    // (the bits of the low byte, twice as heavy, fall between those of the high byte)
    let weights = look.half::<0x0102>();
    let two = inlined(
        #[inline(always)]
        |i: usize| {
            let halves = if FROM_BIT_16 {
                windows[i].down_32::<16>().pack_unsigned_32(windows[i + 1].down_32::<16>()) & look.half::<HALF>()
            } else {
                let kept = look.word::<WORD>();
                (windows[i] & kept).pack_unsigned_32(windows[i + 1] & kept)
            };
            halves.weigh(weights)
        },
    );
    two(0).pack_unsigned_16(two(2))
}
/// [`Way::occupied`], from such windows.
#[inline(always)]
pub fn occupied_words<K: Kind>(windows: &[K::Lanes; 4], look: &Look<K>) -> K::Lanes {
    let all = look.word::<0x3FFFF>();
    let [a, b, c, d] = *windows;
    (a & all).pack_32(b & all).pack_unsigned_16((c & all).pack_32(d & all))
}

/// The sample of each lane, and what is around it.
pub struct Around<K: Kind> {
    /// Its bit in the word of the tile.
    pub sample: [K::Lanes; 4],
    pub place: <K::Way as Way<K>>::Place,
    /// Its window, in the significant samples and in the negative ones.
    pub window: <K::Way as Way<K>>::Windows,
    pub negative: <K::Way as Way<K>>::Windows,
}
