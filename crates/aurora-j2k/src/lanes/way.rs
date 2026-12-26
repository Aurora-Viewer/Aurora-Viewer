//! What takes a shift of its own in each lane: to find the window of a sample in the string of its tile, to put a sample there, to take the
//! next bits of a stream. There are two ways:
//!
//! - [`ByBytes`]: a shuffle moves by whole bytes, and a multiplication by the bits that are left. Every processor with registers has these.
//! - `ByShifts`, for those that shift each word by a count of its own in one operation (`registers::x86`): half as many operations.

mod by_bytes;

use super::look::Look;
use super::registers::Kind;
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

    /// In a significance pass, whether the windows have their first fifteen bits from bit 16 on, and anything below. If not, they are like
    /// those of a clean-up: all their 18 bits from bit 0 on, and anything above.
    const FROM_BIT_16: bool;
    /// Where the samples are whose bits in the words of their tiles are `around.sample`, with their windows in the significant samples,
    /// and with `SIGNS` in the negative ones. A lane without a sample has an empty window.
    fn look_around<const CLEANUP: bool, const SIGNS: bool>(unit: &Unit<K>, look: &Look<K>, around: &mut Around<K>);

    /// The place of each sample in the word of its tile, a byte a lane, whose two lowest bits are its row. The row is not 0 without a
    /// sample.
    fn places(place: &Self::Place) -> K::Lanes;
    /// Bit 6, for the lanes that have no sample, from what `places` gives.
    fn without_sample(places: K::Lanes, look: &Look<K>) -> K::Lanes;
    /// In each lane, some bits moved up from the lowest place of a word to that of the sample. (Nothing is left without a sample.)
    fn from_sample(bits: [K::Lanes; 4], around: &Around<K>) -> [K::Lanes; 4];

    /// The samples of the lanes of `signs` are significant in their strings, and negative where `minus` has all ones.
    fn add(unit: &mut Unit<K>, look: &Look<K>, place: &Self::Place, signs: K::Lanes, minus: K::Lanes);

    /// What takes the fractions of the codes for whole ones again: the bits of `Unit::ahead` that come next, `Unit::used` less one of them,
    /// where the fractions end, then a 1; less the 1 that is in the place of the first of them.
    fn next_bits(unit: &Unit<K>, look: &Look<K>) -> [K::Lanes; 4];
}

/// The sample of each lane, and what is around it.
pub struct Around<K: Kind> {
    /// Its bit in the word of the tile.
    pub sample: [K::Lanes; 4],
    pub place: <K::Way as Way<K>>::Place,
    /// The 18 bits around it, three columns of six rows, in the significant samples and in the negative ones.
    pub window: [K::Lanes; 4],
    pub negative: [K::Lanes; 4],
}
