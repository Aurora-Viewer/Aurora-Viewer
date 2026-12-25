//! Several bands of a texture in one call: small levels fill the lanes together.

use crate::{
    Keep, Level,
    encode::{Band, LEVELS, Tally},
    processor::Processor,
};

/// A band of a level as [`Level::band`] takes it, and what it answers.
pub struct Part<'a> {
    pub level: Level,
    /// The first of its rows of blocks that is there.
    pub first: u32,
    pub texels: &'a [u8],
    pub blocks: &'a mut [u8],
    /// Once it is encoded: how many of its blocks that count are off.
    pub off: u32,
}

impl<'a> Part<'a> {
    pub fn new(level: Level, first: u32, texels: &'a [u8], blocks: &'a mut [u8]) -> Self {
        Part {
            level,
            first,
            texels,
            blocks,
            off: 0,
        }
    }
}

/// [`Level::band`] for several bands of a texture at once, in any order, into the same blocks. It is the way for small levels: alone,
/// each of them leaves most of the lanes without work. And those that can have the texture refused go first here, the smallest of them
/// before the others. So all the levels of a texture in one call take a twentieth less time where the first one is 256 texels wide,
/// a fifth less where it is 128 and three tenths less where it is 64.
///
/// False when one of the bands is enough to have its level refused: the texture has to stay as it is, and the rest may not have been
/// written. (Where a level has several bands, in one call or in more, their numbers still have to be added up.)
///
/// # Panics
///
/// As [`Level::band`]; and when some of the levels keep their alpha and others do not.
#[must_use = "the texture may be refused"]
pub fn encode_parts(parts: &mut [Part], keep: &mut Keep) -> bool {
    encode_parts_on(Processor::best(), parts, keep)
}

pub(crate) fn encode_parts_on(processor: Processor, parts: &mut [Part], keep: &mut Keep) -> bool {
    parts.chunks_mut(LEVELS).all(|parts| encode_some::<LEVELS>(processor, parts, keep))
}

/// The same for `MOST` parts at the most, no more than `LEVELS`: a call for one small level does not pay for the room of others.
pub(crate) fn encode_some<const MOST: usize>(processor: Processor, parts: &mut [Part], keep: &mut Keep) -> bool {
    let Some(keep_alpha) = parts.first().map(|part| part.level.keeps_alpha()) else {
        return true;
    };
    let mut tally = Tally::new();
    // (on the stack: to ask for memory costs as much as a dozen blocks)
    let mut bands = [Band::NONE; MOST];
    for (i, part) in parts.iter_mut().enumerate() {
        assert!(part.level.keeps_alpha() == keep_alpha, "levels of one texture");
        bands[i] = part.level.as_band(i as u8, part.first, part.texels, part.blocks);
        tally.may_be_off[i] = part.level.may();
    }
    let bands = &mut bands[..parts.len()];
    // The small levels say whether the texture is refused for the least work; but those that are never looked at say nothing at all.
    bands.sort_unstable_by_key(|band| (band.looked.is_none(), band.columns() * band.rows(), band.level));
    // SAFETY: `as_band` has checked the lengths.
    let is_kept = unsafe { processor.encode(keep_alpha, bands, &mut keep.queues, &mut tally) };
    // (now, for their memory: the next call may be long in coming)
    keep.queues.clear();
    for (part, off) in parts.iter_mut().zip(tally.off) {
        part.off = off;
    }
    is_kept
}
