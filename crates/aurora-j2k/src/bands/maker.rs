//! From the samples of the blocks to pixels and mips: every level of the wavelets advances with the others, eight rows of its bands at a
//! time, and the picture never waits whole anywhere.
//!
//! A tile is what a column of blocks gives for eight rows of its bands: 128 x 16 samples of a component. The pass across puts it in a small
//! buffer; the pass down sends it to the level below, through a ring of 32 rows, or at the finest level to the colours. These write the
//! pixels in place, and the first mip is made while they are still in the cache. All that a tile knows of what was before it is four
//! vectors for a pair of rows, on its left, and four rows above.
//!
//! What comes out of the pass across is a few columns late. So [`SHIFT`](super::across::SHIFT) columns stay in its buffer for the next
//! tile, and all that follows (pass down, colours, mips) works that much further to the left, on whole vectors of the picture.

mod level;
mod memory;
mod pixels;
mod rows;
mod run;
mod smaller_sizes;
mod tile;
mod wide_tile;

use super::colour::{Counts, LARGEST_SAMPLES, LAST};
use super::layout::Layout;
use super::lifting::STATE;
use super::loops::Loops;
use super::{Alpha, Decoded};
use crate::block::Cell;
use crate::memory::List;
use level::{Level, Progress};
use pixels::{PaintedRows, Painter};
use rows::{ReadBlock, Rows, Samples};
use run::Run;
use tile::TileMaker;

/// Rows of samples between two levels: what a tile gives, on top of what the level below has not read yet.
const RING: usize = 32;
/// Room past the last sample of a row of a ring: two for the mirror, and what the loops read after them.
const PAST: usize = 16;
/// Numbers in the state of a pair of rows, or of sixteen columns.
const HOLD: usize = 16 * STATE;
/// The largest number of 16 bits.
const LARGEST: i32 = i16::MAX as i32;

/// Makes the strips of a picture: wavelets, colours, 8 bits, mips. One a thread; its memory is kept from one picture to the next.
pub struct StripMaker {
    /// What the picture is: components that the pixels come from, 1 to 4.
    components: usize,
    lossless: bool,
    /// The largest samples that the colours take, by component.
    largest_samples: [i32; 4],
    /// The cells of a strip do not all stay in the caches that are close, or they come from other cores: they are asked for in advance. At
    /// 1024 x 1024 that is 3 to 5 % less time; it is up to 2 % more for small pictures, whose cells are close (December 2026).
    asks_in_advance: bool,

    /// The strip that the state left by the last one is for, and whether `alone` made that one: the two do not leave the same.
    follows: (usize, bool),
    /// By resolution: what does not change in a picture, and how far the strip is.
    levels: Vec<Level>,
    progress: Vec<Progress>,
    /// By level, then component. They have pointers to the levels and to the memory of the tiles: both stay where they are until the next
    /// `start`, wherever the maker goes.
    runs: Vec<Run>,
    /// Rows that are made of each level of the picture.
    rows_made: [usize; super::LEVELS_BY_STRIP],
    /// For the strips that read their blocks themselves: a row of blocks of each level, once there was such a strip; the first of them; how
    /// many the picture wants; and whether the last strip was such a one: what the levels know of their blocks is then about these cells.
    cells: List<Cell>,
    first_cell: *mut Cell,
    cells_wanted: usize,
    has_read: bool,
    tiles: TileMaker,
    painter: Painter,
    is_beyond_when_halved: bool,
}

// SAFETY: `first_cell` leads to `cells`, and the pointers of the blocks there too, or are only followed by the call that put them there;
// all the others are to memory that the maker owns too.
unsafe impl Send for StripMaker {}

impl Default for StripMaker {
    fn default() -> Self {
        StripMaker::with_loops(Loops::best(), false)
    }
}

impl StripMaker {
    fn with_loops(loops: &'static Loops, is_always_wide: bool) -> StripMaker {
        StripMaker {
            components: 0,
            lossless: false,
            largest_samples: [LAST; 4],
            asks_in_advance: false,
            follows: (0, false),
            levels: Vec::new(),
            progress: Vec::new(),
            runs: Vec::new(),
            rows_made: Default::default(),
            cells: List::default(),
            first_cell: std::ptr::null_mut(),
            cells_wanted: 0,
            has_read: false,
            tiles: TileMaker::new(loops, is_always_wide),
            painter: Painter::new(loops),
            is_beyond_when_halved: false,
        }
    }

    /// In 32 bits everywhere: the bytes are the same.
    #[cfg(test)]
    pub fn always_wide() -> StripMaker {
        StripMaker::with_loops(Loops::best(), true)
    }

    /// Since `start`: tiles made, passes that checked their sums, and tiles that asked for 32 bits.
    #[cfg(test)]
    pub fn tiles(&self) -> [usize; 3] {
        self.tiles.tiles
    }

    /// Gets ready for the strips of a picture. Not to be called between two strips of the same one: a strip that comes after the one before
    /// it goes on from there, which `start` forgets.
    pub fn start(&mut self, layout: &Layout) {
        let shape = &layout.shape;
        self.components = shape.components;
        self.lossless = shape.lossless;
        self.largest_samples = if shape.has_colour_transform {
            LARGEST_SAMPLES[usize::from(shape.lossless)]
        } else {
            [LAST; 4]
        };
        self.asks_in_advance = shape.width * shape.components >= 1024;
        self.follows = (0, false);
        self.has_read = false;
        self.tiles.start(shape.lossless);
        self.painter.start(shape);
        self.set_levels(layout);
        self.is_beyond_when_halved = self.may_smallest_size_be_beyond(layout);
    }

    /// Makes strip `strip`, the one after the last that this function made since `start`: it goes on from there. (So `alone` is not to be
    /// called in between.)
    ///
    /// # Safety
    /// - `layout` is as it was at `start`, and `blocks` has an entry for each block of the texture; those of the blocks `..needs` of the
    ///   strip that it or a later one reads are filled.
    /// - Their cells are valid, where `map` is not 0, and nothing writes in them during the call.
    /// - `picture` is valid for `layout.size()` bytes, and nothing else touches the rows of this strip and of the next ones during the
    ///   call.
    pub unsafe fn next(&mut self, layout: &Layout, strip: usize, blocks: &[Decoded], picture: *mut u8) {
        assert_eq!(self.follows, (strip, false), "strips are made in order");
        let mut rows = Rows {
            layout,
            samples: Samples::Decoded(blocks),
            range: 0..layout.height(),
            picture,
        };
        // SAFETY: the caller's word.
        unsafe { self.strip(strip, &mut rows, false) }
    }

    /// Makes strip `strip` from the cells alone, whatever was made before: it starts a few rows above, with an empty state. Right after the
    /// strip before it, it goes on from there and costs 5 to 9 % less. The same bytes as [`StripMaker::next`].
    ///
    /// # Safety
    /// - `layout` is as it was at `start`, and `blocks` has an entry for each block of the texture; those that the strip reads alone are
    ///   filled.
    /// - Their cells are valid, where `map` is not 0, and nothing writes in them during the call.
    /// - `picture` is valid for `layout.size()` bytes, and nothing else touches the rows of this strip during the call.
    pub unsafe fn alone(&mut self, layout: &Layout, strip: usize, blocks: &[Decoded], picture: *mut u8) {
        // SAFETY: the caller's word.
        unsafe { self.strip_alone(layout, strip, Samples::Decoded(blocks), picture) }
    }

    /// As [`StripMaker::alone`], but the strip reads its blocks itself, when it comes to them. So their samples stay in the caches that are
    /// close: a level needs one row of its blocks at a time, and the strip after this one, if it is made next, finds there those that it
    /// shares with it. If `read` cannot give a block, the strips are worth nothing, and [`StripMaker::is_beyond`] says so.
    ///
    /// # Safety
    /// - `layout` is as it was at `start`, and `read` tells of the same blocks since then.
    /// - `picture` is valid for `layout.size()` bytes, and nothing else touches the rows of this strip during the call.
    pub unsafe fn alone_reading(&mut self, layout: &Layout, strip: usize, read: &mut ReadBlock, picture: *mut u8) {
        if self.cells.len() < self.cells_wanted {
            // (only after `start`: no level knows anything of these cells yet)
            self.cells.clear();
            self.cells.fit(self.cells_wanted);
            // from here on they are reached through this one only: the pointers of the blocks come from it
            self.first_cell = self.cells.as_mut_ptr();
        }
        // SAFETY: the caller's word.
        unsafe { self.strip_alone(layout, strip, Samples::Read(read), picture) }
    }

    /// # Safety
    /// As for these two.
    unsafe fn strip_alone<'a>(&mut self, layout: &'a Layout, strip: usize, samples: Samples<'a>, picture: *mut u8) {
        let mut rows = Rows {
            layout,
            samples,
            range: layout.strips()[strip].rows.clone(),
            picture,
        };
        // SAFETY: the caller's word.
        unsafe { self.strip(strip, &mut rows, true) }
    }

    /// Since `start`, some samples went further than the loops hold, 390 grey levels away from the middle at least: the strips made since
    /// then may be wrong. Those of a picture stay within 128, and a little more: only a damaged file has such ones, or one made on purpose.
    /// It is for the general decoder.
    pub fn is_beyond(&self) -> bool {
        self.tiles.is_beyond
    }

    /// The same question for the smaller sizes of the picture, once all its strips are made: from the same blocks, are there some that
    /// these loops cannot make? They may ask for less than the picture itself does: what is between two levels here goes to the colours
    /// there, and these take less than 16 bits. No file of the grid has such a size (December 2026). To be asked before the blocks are kept
    /// in a form that only this crate's fast path reads. It may be true for nothing, for a file whose coarsest blocks are said to be that
    /// loud.
    pub fn is_beyond_when_halved(&self) -> bool {
        self.is_beyond_when_halved
    }

    /// The alphas of the strips made since `start`. `None` when the picture has no alpha channel.
    pub fn alpha(&self) -> Option<Alpha> {
        let PaintedRows { counts, texels } = self.painter.painted;
        let Counts { clear_and_partial, least } = counts;
        self.painter.has_alpha.then_some(Alpha {
            clear: clear_and_partial[0],
            partial: clear_and_partial[1],
            texels,
            full: least == 255,
        })
    }

    /// The same, counted anew from here on: for whoever wants them strip by strip.
    pub fn take_alpha(&mut self) -> Option<Alpha> {
        let alpha = self.alpha();
        self.painter.painted = PaintedRows::NONE;
        alpha
    }
}
