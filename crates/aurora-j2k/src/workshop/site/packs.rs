//! The BC7 blocks of a texture, pack after pack; and whether they harm it.
//!
//! The verdict is about the whole texture, and level 0 takes most of the time. So the small levels go first when there is a doubt: a
//! texture that blocks harm often fails there already, for next to nothing.

use super::pieces::{LEVELS_OF_WHOLE, Pack, has_whole_blocks};
use super::pixels::Pixels;
use super::room::Room;
use crate::picture::Mip;
use aurora_bc7::{Keep, Level, Part, encode_parts, level_size};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

/// Blocks of level 0 that are tried before its packs, in a level that has at least that many; and how many of them blocks may harm: above
/// that share the small levels go first.
const TRIED: usize = 256;
const TRIED_FROM: usize = 8192;
const TRIED_MAY: usize = 10;

#[derive(Default)]
pub struct Packs {
    /// The texture is wanted in blocks, and its size allows them.
    is_on: bool,
    /// Where each level starts, and where the last one ends.
    starts: Vec<usize>,
    room: Room,
    /// Blocks of each level that are harmed.
    harmed: Vec<AtomicU32>,
    /// Blocks tried before level 0, and how many of these are harmed.
    tried: AtomicU32,
    harmed_of_tried: AtomicU32,
    /// The strips whose packs wait for the end of the picture, so that the small levels go first.
    are_held: Vec<AtomicBool>,
    is_refused: AtomicBool,
}

/// How a level is encoded. `has_alpha`: some of the texels are not opaque. `None`: blocks cannot hold a level of that size.
fn encoder_of(level: &Mip, has_alpha: bool) -> Option<Level> {
    Level::new(level.width as u32, level.height as u32, has_alpha)
}

/// Bytes of a level in BC7.
fn size_of(level: &Mip) -> usize {
    level_size(level.width as u32, level.height as u32).unwrap_or(0)
}

/// Bytes of all of these.
pub fn size_of_all(levels: &[Mip]) -> usize {
    levels.iter().map(size_of).sum()
}

impl Packs {
    /// The texture is not known to have any.
    pub fn clear(&mut self) {
        self.is_on = false;
        self.room.leave();
        for counter in [&mut self.tried, &mut self.harmed_of_tried] {
            *counter.get_mut() = 0
        }
        *self.is_refused.get_mut() = false;
    }

    /// Blocks are wanted of a picture of these levels, in so many strips.
    pub fn set(&mut self, levels: &[Mip], strips: usize) {
        self.is_on = true;
        self.starts.clear();
        self.starts.push(0);
        let mut end = 0;
        for level in levels {
            end += size_of(level);
            self.starts.push(end);
        }
        self.room.fit(end);
        self.harmed.clear();
        self.harmed.resize_with(levels.len(), AtomicU32::default);
        self.are_held.clear();
        self.are_held.resize_with(strips, AtomicBool::default);
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }

    /// What is still to be made is worth it.
    pub fn are_wanted(&self) -> bool {
        self.is_on && !self.is_refused.load(Relaxed)
    }

    /// The first `size` bytes, if the texture has blocks and they do not harm it.
    ///
    /// # Safety
    /// The texture is over.
    pub unsafe fn bytes(&self, size: usize) -> Option<&[u8]> {
        // SAFETY: the caller's word.
        self.are_wanted().then(|| unsafe { self.room.bytes(size) })?
    }

    /// Where the blocks of these rows go.
    ///
    /// # Safety
    /// Nobody else writes or reads them.
    #[expect(clippy::mut_from_ref, reason = "the pieces share them out")]
    unsafe fn blocks(&self, levels: &[Mip], level: usize, rows: &Range<usize>) -> &mut [u8] {
        let row = 16 * levels[level].width.div_ceil(4);
        let [start, end] = [self.starts[level] + row * rows.start, self.starts[level] + row * rows.end];
        assert!(start <= end && end <= self.starts[level + 1], "past the end of the level");
        let size = self.starts.last().copied().unwrap_or(0);
        // SAFETY: the caller's word, and there is room for every level.
        unsafe { std::slice::from_raw_parts_mut(self.room.start(size).add(start), end - start) }
    }

    /// The same block everywhere, that of a picture of one colour: it harms none. Nobody else knows the texture.
    pub fn fill(&mut self, colour: [u8; 4], has_alpha: bool, levels: &[Mip], keep: &mut Keep) {
        if !has_whole_blocks(&levels[0]) {
            return;
        }
        let mut block = [0; 16];
        let is_made = aurora_bc7::encode_into(&[(4, 4, &colour.repeat(16))], has_alpha, &mut block, keep);
        debug_assert!(is_made, "a level of one block is never refused");
        self.set(levels, 0);
        let size = size_of_all(levels);
        // SAFETY: nobody else knows this memory, and there is that much of it.
        let blocks = unsafe { std::slice::from_raw_parts_mut(self.room.start(size), size) };
        blocks.as_chunks_mut::<16>().0.fill(block);
    }

    /// Strip `strip` is made: may its packs go, those of level 0 at least? Not if blocks probably harm the texture. (Which packs wait
    /// depends on the order of the strips, what comes out does not.)
    ///
    /// # Safety
    /// The rows of the strip, `rows` in level 0, are made, and nobody writes there any more.
    pub unsafe fn may_go(&self, strip: usize, rows: Range<usize>, pixels: &Pixels, is_opaque: bool, keep: &mut Keep) -> bool {
        // SAFETY: the caller's word.
        let is_held = unsafe { self.is_doubtful(rows, pixels, is_opaque, keep) };
        self.are_held[strip].store(is_held, Relaxed);
        !is_held
    }

    pub fn is_held(&self, strip: usize) -> bool {
        self.are_held[strip].load(Relaxed)
    }

    /// Blocks probably harm this texture, by what a few of them in these rows say, and those of the strips before.
    ///
    /// # Safety
    /// As for [`Packs::may_go`].
    unsafe fn is_doubtful(&self, rows: Range<usize>, pixels: &Pixels, is_opaque: bool, keep: &mut Keep) -> bool {
        let first = pixels.levels()[0];
        let [across, down] = [first.width / 4, first.height / 4];
        if across * down < TRIED_FROM || across.min(down) < 16 {
            return false;
        }
        let seems = |harmed: usize, tried: usize| harmed * TRIED > TRIED_MAY * tried.max(1);
        // what is known already: the blocks tried, and those of the packs (a harmed one took a long search, and one in a mip is a bad sign)
        let harmed = |level: usize| self.harmed[level].load(Relaxed);
        let [had_harmed, had_tried] = [&self.harmed_of_tried, &self.tried].map(|count| count.load(Relaxed) as usize);
        if had_harmed > TRIED_MAY || (1..self.harmed.len()).any(|level| harmed(level) > 0) || harmed(0) >= 4 {
            return true;
        }
        // One block in each square of a grid of 16 x 16, among those that the rule of the encoder looks at: one in four, slantwise.
        let places = (0..TRIED).map(|square| {
            let row = square / 16 * down / 16 + square * 7 % (down / 16);
            let column = square % 16 * across / 16 + square * 5 % (across / 16);
            (column - column.min((column + 2 * row) % 4), row)
        });
        // those of these rows side by side, in a picture that is large enough for the rule to look at it
        const LINE: usize = 16 * TRIED;
        let mut texels = [0; 4 * LINE];
        let mut tried = 0;
        for (column, row) in places.filter(|(_, row)| (rows.start / 4..rows.end / 4).contains(row)) {
            // SAFETY: the caller's word.
            let from = unsafe { pixels.rows(0, 4 * row..4 * row + 4) };
            for (line, from) in from.chunks_exact(4 * first.width).enumerate() {
                texels[line * LINE + 16 * tried..][..16].copy_from_slice(&from[16 * column..][..16]);
            }
            tried += 1;
        }
        if tried == 0 {
            return seems(had_harmed, had_tried);
        }
        let Some(row) = Level::new(4 * TRIED as u32, 4, !is_opaque) else {
            return false;
        };
        let harmed = row.always().band(0, &texels, &mut [0; 16 * TRIED], keep);
        let harmed = self.harmed_of_tried.fetch_add(harmed, Relaxed) + harmed;
        let tried = self.tried.fetch_add(tried as u32, Relaxed) as usize + tried;
        seems(harmed as usize, tried)
    }

    /// Makes the blocks of a pack. Nothing if the texture is refused already.
    ///
    /// # Safety
    /// The texels of these rows are made, nobody writes there any more, and nobody else makes these blocks.
    pub unsafe fn make(&self, pack: Pack, pixels: &Pixels, has_alpha: bool, keep: &mut Keep) {
        if self.is_refused.load(Relaxed) {
            return;
        }
        let levels = pixels.levels();
        let Some(level) = encoder_of(&levels[pack.level], has_alpha) else {
            return self.is_refused.store(true, Relaxed);
        };
        // SAFETY: the caller's word.
        let (texels, blocks) = unsafe {
            (
                texels(pixels, pack.level, pack.rows()),
                self.blocks(levels, pack.level, &pack.rows()),
            )
        };
        let harmed = level.band(pack.first as u32, texels, blocks, keep);
        // (whoever adds the last ones sees them all)
        if harmed > 0 && self.harmed[pack.level].fetch_add(harmed, Relaxed) + harmed > level.may() {
            self.is_refused.store(true, Relaxed)
        }
    }

    /// Makes the blocks of every level of a small picture, in one call: together they fill the lanes of the encoder, and those that may
    /// have the texture refused go first there. Measured in December 2026: a fifth less time for a picture of 128 x 128, three tenths for
    /// one of 64 x 64.
    ///
    /// # Safety
    /// The picture is made, nobody writes there any more, and nobody else makes its blocks.
    pub unsafe fn make_all(&self, pixels: &Pixels, has_alpha: bool, keep: &mut Keep) {
        let levels = pixels.levels();
        let refuse = || self.is_refused.store(true, Relaxed);
        let Some(first) = encoder_of(&levels[0], has_alpha) else {
            return refuse();
        };
        // (on the stack: to ask for memory takes as long as some blocks)
        let mut parts = [(); LEVELS_OF_WHOLE].map(|()| Part::new(first, 0, &[], &mut []));
        let parts = &mut parts[..levels.len()];
        for (level, part) in parts.iter_mut().enumerate() {
            let Some(encoder) = encoder_of(&levels[level], has_alpha) else {
                return refuse();
            };
            let rows = 0..levels[level].height.div_ceil(4);
            // SAFETY: the caller's word, and no two levels are in the same place.
            let (texels, blocks) = unsafe { (texels(pixels, level, rows.clone()), self.blocks(levels, level, &rows)) };
            *part = Part::new(encoder, 0, texels, blocks);
        }
        if !encode_parts(parts, keep) {
            refuse()
        }
    }
}

/// The texels of some rows of blocks of a level.
///
/// # Safety
/// They are made, and nobody writes there any more.
unsafe fn texels(pixels: &Pixels, level: usize, blocks: Range<usize>) -> &[u8] {
    let height = pixels.levels()[level].height;
    // SAFETY: the caller's word.
    unsafe { pixels.rows(level, 4 * blocks.start..height.min(4 * blocks.end)) }
}
