//! The work past the blocks, cut into pieces that wait for each other only where they must:
//!
//! ```text
//! blocks ---> strips (wavelets, colour, mips) ---> packs (BC7 of some rows of blocks)
//!        \            \---- all of them ---> end (class of the alpha, lowest mips) ---> last packs
//!         \---- all of them ---> record
//! ```
//!
//! The one that ends the last thing a piece waits for makes it ready; whoever is free takes it. Nothing locks: a bit for each piece says
//! that it may be taken, a counter how many are not over. The cut depends on the picture alone, never on the number of workers.

use super::super::signals::Signals;
use crate::bands::Layout;
use crate::picture::Mip;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};

/// Rows of blocks of level 0 in a pack; the levels below have as many texels in a pack, or fewer.
const ROWS: usize = 8;
/// Levels whose rows of BC7 blocks each belong to one strip (`bands`: the strips start on multiples of 16 rows).
pub const LEVELS_OF_STRIPS: usize = 3;
/// Texels of a picture that is made in one piece, if it has one strip: the words of the others would cost more than the work.
const WHOLE: usize = 1 << 14;
/// The levels that such a picture may have: they may all be in one row.
pub const LEVELS_OF_WHOLE: usize = WHOLE.ilog2() as usize + 1;
/// Whole blocks from which on a level may have the texture refused: the rule of the encoder asks nothing of a smaller one.
const JUDGED: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    Strip(usize),
    Pack(Pack),
    /// Everything that needs the whole picture.
    End,
    /// The record, once every block is over.
    Record,
    /// All of it at once.
    All,
}

/// Some rows of BC7 blocks of a level; and the strip that makes their texels, unless the end does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pack {
    pub level: usize,
    pub first: usize,
    pub end: usize,
    pub strip: Option<usize>,
}

impl Pack {
    pub fn rows(&self) -> Range<usize> {
        self.first..self.end
    }
}

/// Both sides are made of whole blocks of 4 x 4 texels.
pub fn has_whole_blocks(level: &Mip) -> bool {
    level.width.is_multiple_of(4) && level.height.is_multiple_of(4)
}

/// Those of a texture, and how far they are.
#[derive(Default)]
pub struct Pieces {
    /// In the order in which they are taken when several are ready.
    all: Vec<Piece>,
    /// A bit for each that may be taken.
    ready: Vec<AtomicU64>,
    /// How many are not over; and how many nobody has taken, ready or not.
    left: AtomicUsize,
    coming: AtomicUsize,
    /// The texture will never be whole.
    is_broken: AtomicBool,
    /// Someone has said that it is over.
    is_told: AtomicBool,
    /// Of a texture on the board: where those that are ready are counted, among those of a record or of a file.
    counted: Option<(Arc<Signals>, bool)>,
}

impl Pieces {
    /// Those of a picture of these levels: `strips` of them to make, `None` if its pixels are there already. `packs`: BC7 too. `record`: a
    /// record too.
    pub fn cut(&mut self, layout: &Layout, strips: Option<usize>, levels: &[Mip], packs: bool, record: bool) {
        self.clear();
        let strips = strips.unwrap_or(0);
        let texels = levels[0].width * levels[0].height;
        if strips == 1 && texels <= WHOLE {
            self.all.push(Piece::All);
        } else {
            self.all.extend((0..strips).map(Piece::Strip));
            self.all.push(Piece::End);
            if packs {
                self.cut_packs(layout, strips, levels);
            }
            if record {
                self.all.push(Piece::Record);
            }
        }
        self.ready.extend((0..self.all.len().div_ceil(64)).map(|_| AtomicU64::new(0)));
        *self.left.get_mut() = self.all.len();
        *self.coming.get_mut() = self.all.len();
    }

    /// The small levels go first: a texture that BC7 harms often fails there already, for next to nothing. But those that are too small to
    /// say so go last. Measured in December 2026: BC7 takes 12 % less time at 1/8, 19 % at 1/16.
    fn cut_packs(&mut self, layout: &Layout, strips: usize, levels: &[Mip]) {
        let count = |level: usize| ROWS << level.min(2);
        let mut cut = |level: usize, rows: Range<usize>, count: usize, strip: Option<usize>| {
            let end = rows.end;
            let pack = |first| {
                Piece::Pack(Pack {
                    level,
                    first,
                    end: end.min(first + count),
                    strip,
                })
            };
            self.all.extend(rows.step_by(count).map(pack));
        };
        let of_strips = if strips == 0 { 0 } else { LEVELS_OF_STRIPS };
        let belongs_to_strips = |level: usize| level < of_strips && has_whole_blocks(&levels[level]);
        let is_judged = |mip: &Mip| (mip.width / 4) * (mip.height / 4) >= JUDGED;
        let of_the_end = || levels.iter().enumerate().rev().filter(|&(level, _)| !belongs_to_strips(level));
        let judged = of_the_end().filter(|(_, mip)| is_judged(mip));
        for (level, mip) in judged.chain(of_the_end().filter(|(_, mip)| !is_judged(mip))) {
            let rows = mip.height.div_ceil(4);
            // (an odd one is widened first, as one)
            cut(level, 0..rows, if has_whole_blocks(mip) { count(level) } else { rows }, None);
        }
        for strip in 0..strips {
            for level in (0..levels.len().min(of_strips)).rev().filter(|&level| belongs_to_strips(level)) {
                let rows = layout.rows(strip, level);
                cut(level, rows.start / 4..rows.end / 4, count(level), Some(strip));
            }
        }
    }

    /// Nobody else knows the texture any more, or not yet.
    pub fn clear(&mut self) {
        // (one that was given up may leave some that nobody has claimed)
        let left = self
            .ready
            .iter_mut()
            .map(|word| std::mem::take(word.get_mut()).count_ones() as usize)
            .sum();
        if let Some((signals, of_record)) = self.counted.take() {
            signals.pieces(of_record).fetch_sub(left, Relaxed);
        }
        self.all.clear();
        self.ready.clear();
        for counter in [&mut self.left, &mut self.coming] {
            *counter.get_mut() = 0;
        }
        for flag in [&mut self.is_broken, &mut self.is_told] {
            *flag.get_mut() = false;
        }
    }

    /// The texture goes on the board: from now on its pieces count there.
    pub fn count_in(&mut self, signals: &Arc<Signals>, of_record: bool) {
        let ready = self.ready.iter_mut().map(|word| word.get_mut().count_ones() as usize).sum();
        signals.pieces(of_record).fetch_add(ready, Relaxed);
        self.counted = Some((signals.clone(), of_record));
    }

    pub fn all(&self) -> &[Piece] {
        &self.all
    }

    /// The packs, each with its number.
    pub fn packs(&self) -> impl Iterator<Item = (usize, Pack)> {
        self.all.iter().enumerate().filter_map(|(number, piece)| match piece {
            Piece::Pack(pack) => Some((number, *pack)),
            _ => None,
        })
    }

    pub fn packs_of(&self, strip: usize) -> impl Iterator<Item = (usize, Pack)> {
        self.packs().filter(move |(_, pack)| pack.strip == Some(strip))
    }

    /// That one may be taken from now on.
    pub fn free(&self, number: usize) {
        // (counted first: the count is never below what is ready)
        if let Some((signals, of_record)) = &self.counted {
            signals.pieces(*of_record).fetch_add(1, Relaxed);
        }
        self.ready[number / 64].fetch_or(1 << (number % 64), SeqCst);
    }

    /// Every strip is made: the end of the picture may be. (It comes right after them.)
    pub fn free_end(&self, strips: usize) {
        self.free(strips)
    }

    /// Every block is over: the record may be put together, unless that is a part of another piece.
    pub fn free_record(&self) {
        if let Some(Piece::Record) = self.all.last() {
            self.free(self.all.len() - 1)
        }
    }

    /// Some piece may be taken.
    pub fn has_ready(&self) -> bool {
        self.ready.iter().any(|word| word.load(Relaxed) != 0)
    }

    /// The first piece that is ready, for the caller alone.
    pub fn claim(&self) -> Option<usize> {
        for (place, word) in self.ready.iter().enumerate() {
            let mut seen = word.load(SeqCst);
            while seen != 0 {
                let number = 64 * place + seen.trailing_zeros() as usize;
                if self.claim_this(number) {
                    return Some(number);
                }
                seen &= seen - 1;
            }
        }
        None
    }

    /// One that reads what piece `last`, which the caller has just made, wrote or read: it is still in his caches.
    pub fn claim_near(&self, last: usize) -> Option<usize> {
        let (Piece::Strip(strip) | Piece::Pack(Pack { strip: Some(strip), .. })) = self.all[last] else {
            return None;
        };
        self.packs_of(strip).map(|pack| pack.0).find(|&number| self.claim_this(number))
    }

    /// That one, if it is ready and nobody was faster.
    fn claim_this(&self, number: usize) -> bool {
        let (word, bit) = (&self.ready[number / 64], 1 << (number % 64));
        let is_ours = word.load(Relaxed) & bit != 0 && word.fetch_and(!bit, SeqCst) & bit != 0;
        if is_ours {
            if let Some((signals, of_record)) = &self.counted {
                signals.pieces(*of_record).fetch_sub(1, Relaxed);
            }
            self.coming.fetch_sub(1, Relaxed);
        }
        is_ours
    }

    /// Pieces that nobody has taken, ready or not.
    pub fn coming(&self) -> usize {
        self.coming.load(Relaxed)
    }

    /// One more is over. True: that was the last one, and it is up to the caller to say so.
    #[must_use]
    pub fn end_one(&self) -> bool {
        self.left.fetch_sub(1, AcqRel) == 1 && !self.is_told.swap(true, AcqRel)
    }

    /// The texture will never be whole. True: it is up to the caller to say so.
    #[must_use]
    pub fn give_up(&self) -> bool {
        self.is_broken.store(true, Release);
        !self.is_told.swap(true, AcqRel)
    }

    pub fn is_broken(&self) -> bool {
        self.is_broken.load(Acquire)
    }

    /// All pieces are over, and the texture is whole, for one that has failed never counts as over. (What they have written can be seen
    /// from now on.)
    pub fn are_over(&self) -> bool {
        self.left.load(Acquire) == 0
    }

    /// Someone has said that the texture is over, whole or not; or it had no piece at all.
    pub fn is_told(&self) -> bool {
        self.all.is_empty() || self.is_told.load(Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workshop::tests::layout_of;

    fn cut(width: usize, height: usize, packs: bool, record: bool) -> (Pieces, Vec<Mip>) {
        let layout = layout_of(width, height);
        let mut pieces = Pieces::default();
        pieces.cut(&layout, Some(layout.strips().len()), layout.levels(), packs, record);
        (pieces, layout.levels().to_vec())
    }

    #[test]
    fn every_row_of_blocks_is_in_one_pack() {
        for (width, height) in [(256, 256), (512, 640), (300, 500), (1024, 260)] {
            let (pieces, levels) = cut(width, height, true, true);
            for (level, mip) in levels.iter().enumerate() {
                let mut packs: Vec<Pack> = pieces.packs().map(|pack| pack.1).filter(|pack| pack.level == level).collect();
                packs.sort_by_key(|pack| pack.first);
                assert!(
                    packs.windows(2).all(|two| two[0].end == two[1].first),
                    "{width} x {height}, level {level}"
                );
                assert_eq!((packs[0].first, packs[packs.len() - 1].end), (0, mip.height.div_ceil(4)));
                assert!(has_whole_blocks(mip) || packs.len() == 1, "an odd level is made as one");
            }
        }
        assert_eq!(cut(64, 64, true, true).0.all(), [Piece::All]);
        assert_eq!(cut(64, 1024, false, false).0.packs().count(), 0);
    }

    /// The levels that may have the texture refused go first, the smallest of them before the others.
    #[test]
    fn the_small_levels_that_say_something_go_first() {
        let (pieces, levels) = cut(512, 640, true, false);
        let mut of_the_end: Vec<usize> = pieces
            .packs()
            .filter(|(_, pack)| pack.strip.is_none())
            .map(|(_, pack)| pack.level)
            .collect();
        of_the_end.dedup();
        let blocks = |level: usize| (levels[level].width / 4) * (levels[level].height / 4);
        assert_eq!(of_the_end, [4, 3, 9, 8, 7, 6, 5]);
        assert!(blocks(4) >= 64 && blocks(5) < 64);
    }

    /// Every piece that is ready goes to one thread, and the counters of the board say how many there are.
    #[test]
    fn a_piece_goes_to_one() {
        let (mut pieces, _) = cut(2048, 2048, true, true);
        let count = pieces.all().len();
        assert!(count > 64, "{count} pieces: more than a word has bits");
        let signals = Arc::new(Signals::default());
        pieces.free(0);
        pieces.count_in(&signals, false);
        (1..count).for_each(|number| pieces.free(number));
        assert_eq!((signals.ready(), signals.ready_of_files(), pieces.coming()), (count, count, count));
        let taken = AtomicUsize::new(0);
        let last_ones = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let mut last = None;
                    while let Some(number) = last.and_then(|last| pieces.claim_near(last)).or_else(|| pieces.claim()) {
                        taken.fetch_add(number + 1, Relaxed);
                        last = Some(number);
                        last_ones.fetch_add(usize::from(pieces.end_one()), Relaxed);
                    }
                });
            }
        });
        assert_eq!(taken.into_inner(), count * (count + 1) / 2);
        assert_eq!(last_ones.into_inner(), 1, "one of them says that it is over");
        assert_eq!(
            (signals.ready(), pieces.coming(), pieces.are_over(), pieces.is_told()),
            (0, 0, true, true)
        );
    }

    /// What was given up leaves nothing in the counters of the board.
    #[test]
    fn those_that_nobody_claims_are_not_counted_any_more() {
        let (mut pieces, _) = cut(512, 512, true, false);
        let signals = Arc::new(Signals::default());
        pieces.count_in(&signals, true);
        for number in [0, 2, 5] {
            pieces.free(number)
        }
        assert_eq!((pieces.claim(), signals.ready(), signals.ready_of_files()), (Some(0), 2, 0));
        assert!(pieces.give_up() && !pieces.give_up(), "one says so");
        assert!(pieces.is_broken() && pieces.is_told() && !pieces.are_over());
        pieces.clear();
        assert_eq!(signals.ready(), 0);
        assert!(!pieces.is_broken());
    }
}
