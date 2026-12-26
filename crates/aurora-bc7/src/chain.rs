//! Whole textures: every level of a mip chain, in one go.

use crate::{
    Keep, Level,
    parts::{Part, encode_parts_on},
    processor::Processor,
};

/// A mip chain: the width and the height of each level, in texels, and its data; the largest first.
pub type Chain = Vec<(u32, u32, Vec<u8>)>;

/// The longest side that a level can have on a card.
pub(crate) const LONGEST_SIDE: u32 = 16384;

/// Whether a card takes levels of these sizes: no side is above the longest, and they have no more texels in all than the chain of
/// a picture with two such sides.
pub(crate) fn fit_a_card<T>(levels: &[(u32, u32, T)]) -> bool {
    let texels = levels.iter().try_fold(0, |texels, (width, height, _)| {
        (*width.max(height) <= LONGEST_SIDE).then(|| texels + u64::from(*width) * u64::from(*height))
    });
    texels.is_some_and(|texels| texels <= u64::from(LONGEST_SIDE).pow(2) * 4 / 3)
}

/// Bytes of the blocks of a level, whose edges are padded to whole ones. None if that is more than the machine can count.
pub fn level_size(width: u32, height: u32) -> Option<usize> {
    let blocks = u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4));
    // (its texels, four times as many bytes, have to be counted as well)
    usize::try_from(blocks.checked_mul(64)?).ok().map(|bytes| bytes / 4)
}

/// The BC7 blocks of an RGBA8 mip chain, with the same sizes in texels. `keep_alpha`: the texture has see-through texels;
/// otherwise its alpha is not looked at, and everything comes out opaque.
///
/// None when the texture has to stay as it is: BC7 would harm it (`rule`), its first level is not made of whole blocks, which no
/// card takes, or a level is short of texels.
pub fn encode_chain(levels: &[(u32, u32, Vec<u8>)], keep_alpha: bool) -> Option<Chain> {
    starts_with_whole_blocks(levels).then(|| encode_owned(levels, keep_alpha, true))?
}

/// The blocks of a chain without its alpha, whatever they lose: for the pictures that have to be in blocks, since they share a
/// compressed array. The texels that a level is short of are black. No level at all when a side is above 16384, or when there are
/// more texels than in the levels of a picture of 16384 x 16384: no card takes that, and sizes that nothing is there for must not
/// ask for any amount of memory.
pub fn encode_opaque(levels: &[(u32, u32, Vec<u8>)]) -> Chain {
    if !fit_a_card(levels) {
        return vec![];
    }
    encode_owned(levels, false, false).unwrap_or_else(|| {
        let mut whole = levels.to_vec();
        for (width, height, texels) in &mut whole {
            texels.resize(*width as usize * *height as usize * 4, 0);
        }
        encode_owned(&whole, false, false).unwrap_or_default()
    })
}

/// [`encode_chain`] into memory of the caller's: the blocks of each level in turn, at the start of `blocks`. What is there is of
/// no use when the answer is false: for the reasons above, or because `blocks` is short.
pub fn encode_into(levels: &[(u32, u32, &[u8])], keep_alpha: bool, blocks: &mut [u8], keep: &mut Keep) -> bool {
    starts_with_whole_blocks(levels) && encode_on(How::best(keep_alpha, true), levels, blocks, keep)
}

fn starts_with_whole_blocks<T>(levels: &[(u32, u32, T)]) -> bool {
    let whole = |side: u32| side > 0 && side.is_multiple_of(4);
    levels.first().is_some_and(|(width, height, _)| whole(*width) && whole(*height))
}

/// Bytes of the blocks of a level; none when it is short of texels. (So no memory is asked for a size that nothing is there for.)
fn size_of<T: AsRef<[u8]>>((width, height, texels): &(u32, u32, T)) -> Option<usize> {
    // (where the size of the blocks can be counted, so can that of the texels)
    level_size(*width, *height).filter(|_| texels.as_ref().len() >= *width as usize * *height as usize * 4)
}

/// The chain of the blocks, all of them 0 still. None when a level is short of texels.
fn room_for(levels: &[(u32, u32, Vec<u8>)]) -> Option<Chain> {
    levels
        .iter()
        .map(|level| Some((level.0, level.1, vec![0; size_of(level)?])))
        .collect()
}

fn encode_owned(levels: &[(u32, u32, Vec<u8>)], keep_alpha: bool, may_refuse: bool) -> Option<Chain> {
    let mut chain = room_for(levels)?;
    let out = chain.iter_mut().map(|(_, _, blocks)| blocks.as_mut_slice()).collect();
    encode_levels(How::best(keep_alpha, may_refuse), levels, out, &mut Keep::default()).then_some(chain)
}

/// [`encode_into`] in any way.
pub(crate) fn encode_on(how: How, levels: &[(u32, u32, &[u8])], blocks: &mut [u8], keep: &mut Keep) -> bool {
    let mut left = blocks;
    // (room for all of them at once: a list that grows costs a tenth of a small texture)
    let mut out = Vec::with_capacity(levels.len());
    for level in levels {
        let Some(blocks) = size_of(level).and_then(|size| left.split_off_mut(..size)) else {
            return false;
        };
        out.push(blocks);
    }
    encode_levels(how, levels, out, keep)
}

/// How to encode levels.
#[derive(Clone, Copy)]
pub(crate) struct How {
    pub(crate) processor: Processor,
    pub(crate) keep_alpha: bool,
    /// Otherwise BC7 may harm the texture.
    pub(crate) may_refuse: bool,
}
impl How {
    fn best(keep_alpha: bool, may_refuse: bool) -> Self {
        How {
            processor: Processor::best(),
            keep_alpha,
            may_refuse,
        }
    }
}

/// `out`: where the blocks of each level go. False when the texture is refused.
fn encode_levels<T: AsRef<[u8]>>(how: How, levels: &[(u32, u32, T)], out: Vec<&mut [u8]>, keep: &mut Keep) -> bool {
    assert!(levels.len() == out.len(), "room for each level");
    // From the last level to the first: most of the textures that have to be refused are so at a small level already.
    let mut parts = Vec::with_capacity(levels.len());
    for ((width, height, texels), out) in levels.iter().zip(out).rev() {
        // (a side of 0 makes no level)
        let Some(level) = Level::new(*width, *height, how.keep_alpha) else {
            continue;
        };
        let level = if how.may_refuse { level } else { level.always() };
        let texels = &texels.as_ref()[..*width as usize * *height as usize * 4];
        parts.push(Part::new(level, 0, texels, out));
    }
    encode_parts_on(how.processor, &mut parts, keep)
}
