//! From the samples of the tiles to the picture: colours, alphas, and the mips that go with them.

use super::rows::{Painting, Rows};
use super::run::BlocksOfTile;
use super::{LAST, StripMaker};
use crate::bands::across::{NOTHING, ROW, ROWS, SHIFT};
use crate::bands::colour::{Counts, Paint};
use crate::bands::down::ROWS_OUT;
use crate::bands::layout::{Layout, Shape};
use crate::bands::loops::{Loops, PaintLoop};
use crate::bands::mips::halve_level;
use crate::block::SIDE;
use std::ops::Range;

/// The alphas of some rows, and how many texels these have.
#[derive(Clone, Copy)]
pub struct PaintedRows {
    pub counts: Counts,
    pub texels: usize,
}

impl PaintedRows {
    pub const NONE: PaintedRows = PaintedRows {
        counts: Counts::NONE,
        texels: 0,
    };
}

/// Some pixels of the picture, and where their samples are.
struct Patch {
    /// The first one is a multiple of 16.
    columns: Range<usize>,
    rows: Range<usize>,
    /// The place of the first sample in the buffer of each component.
    first_sample: usize,
}

/// What makes the pixels of the tiles.
pub struct Painter {
    loops: &'static Loops,
    paint: PaintLoop,
    pub has_alpha: bool,
    /// The buffer of samples that each channel comes from.
    planes: [usize; 4],
    /// Two rows of sixteen pixels at the right border of the picture.
    corner: [u8; 128],
    /// The first rows of the next strip, that were made with the last ones of this one; and their alphas.
    ahead: Vec<u8>,
    painted_ahead: PaintedRows,
    /// The alphas of the strips made.
    pub painted: PaintedRows,
}

impl Painter {
    pub fn new(loops: &'static Loops) -> Painter {
        Painter {
            loops,
            paint: loops.paint(false, false, false),
            has_alpha: false,
            planes: [0; 4],
            corner: [0; 128],
            ahead: Vec::new(),
            painted_ahead: PaintedRows::NONE,
            painted: PaintedRows::NONE,
        }
    }

    /// Gets ready for the strips of a picture.
    pub fn start(&mut self, shape: &Shape) {
        self.has_alpha = shape.components.is_multiple_of(2);
        self.paint = self.loops.paint(shape.lossless, shape.has_colour_transform, self.has_alpha);
        // the alpha of a picture with one more component than grey is the second one
        self.planes = if shape.components < 3 { [0, 0, 0, 1] } else { [0, 1, 2, 3] };
        self.painted = PaintedRows::NONE;
    }

    /// Nothing is ahead of the strip that starts.
    pub fn start_strip(&mut self) {
        self.painted_ahead = PaintedRows::NONE;
    }

    /// Copies the first rows of a strip, that were made with the one before it.
    ///
    /// # Safety
    /// `picture` is valid for `layout.size()` bytes, and nothing else touches `rows`.
    pub unsafe fn bring_rows_ahead(&mut self, layout: &Layout, rows: Range<usize>, picture: *mut u8) {
        let stride = 4 * layout.width();
        let made = &self.ahead[..stride * rows.len()];
        // SAFETY: the caller's word.
        unsafe { std::ptr::copy_nonoverlapping(made.as_ptr(), picture.add(stride * rows.start), made.len()) }
        self.painted.counts.add(self.painted_ahead.counts);
        self.painted.texels += self.painted_ahead.texels;
    }

    /// What a row of tiles gives to the picture. `made`: the rows that come out, `first` being that of the first row of the buffers;
    /// `mip_rows`: those of the first mip that are made already.
    pub fn painting<'a>(&mut self, rows: &Rows<'a>, first: isize, made: Range<usize>, mip_rows: usize) -> Painting<'a> {
        let Rows { layout, ref range, .. } = *rows;
        let (own, ahead) = (made.start.max(range.start)..made.end.min(range.end), range.end..made.end);
        let room = 4 * layout.width() * ahead.len();
        if self.ahead.len() < room {
            self.ahead.resize(room, 0);
        }
        let has_whole_groups = layout.width().is_multiple_of(16) && layout.height() > 1;
        Painting {
            picture: rows.picture,
            first,
            mip: if has_whole_groups { layout.levels().get(1) } else { None },
            mip_rows: mip_rows..own.end / 2,
            rows: own,
            ahead,
        }
    }

    /// Paints the pixels that tile `tile` completes, and the first mip of them. `is_last`: of its row.
    ///
    /// # Safety
    /// The samples of the tile are in the buffers, that start at `samples`. The picture is valid for `layout.size()` bytes, and nothing
    /// else touches the rows of `painting`.
    pub unsafe fn paint_tile(&mut self, layout: &Layout, painting: &Painting, samples: *const i16, tile: usize, is_last: bool) {
        let Painting { rows, ahead, picture, .. } = painting;
        if rows.is_empty() && ahead.is_empty() {
            return;
        }
        let width = layout.width();
        // the last `SHIFT` columns wait for the next tile, that gives them with its own
        let start = (2 * SIDE * tile).saturating_sub(SHIFT);
        let end = if is_last { width } else { 2 * SIDE * (tile + 1) - SHIFT };
        let patch = |rows: &Range<usize>| Patch {
            columns: start..end,
            rows: rows.clone(),
            first_sample: (rows.start as isize - painting.first) as usize * ROW + if tile == 0 { SHIFT } else { 0 },
        };
        if !rows.is_empty() {
            // SAFETY: the caller's word.
            unsafe { self.paint(samples, width, *picture, &patch(rows), false) }
        }
        if !ahead.is_empty() {
            let as_picture = self.ahead.as_mut_ptr().wrapping_sub(4 * width * ahead.start);
            // SAFETY: `ahead` has room for these rows, whose first one is the first of the buffer.
            unsafe { self.paint(samples, width, as_picture, &patch(ahead), true) }
        }
        if let (Some(mip), false) = (painting.mip, painting.mip_rows.is_empty()) {
            let first = painting.mip_rows.start;
            let from = picture.wrapping_add(4 * (2 * first * width + start));
            let to = picture.wrapping_add(mip.start + 4 * (first * mip.width + start / 2));
            // SAFETY: the caller's word: these rows are made, up to this tile.
            unsafe { (self.loops.halve)(from, 4 * width, to, 4 * mip.width, painting.mip_rows.len(), (end - start) / 16) }
        }
    }

    /// Paints a patch of a picture of `width` columns, for the strip or for the next one.
    ///
    /// # Safety
    /// `picture` is valid for the pixels of the patch, that nothing else touches; the samples are in the buffers, from `samples` on.
    unsafe fn paint(&mut self, samples: *const i16, width: usize, picture: *mut u8, patch: &Patch, is_ahead: bool) {
        let Patch {
            columns,
            rows,
            first_sample,
        } = patch;
        let stride = 4 * width;
        let out = picture.wrapping_add(rows.start * stride + 4 * columns.start);
        let painted = if is_ahead { &mut self.painted_ahead } else { &mut self.painted };
        painted.texels += rows.len() * columns.len();
        let planes = self
            .planes
            .map(|component| samples.wrapping_add(component * ROWS_OUT * ROW + first_sample));

        let (groups, pairs) = (columns.len() / 16, rows.len() / 2);
        if groups > 0 && pairs > 0 {
            let work = Paint {
                planes,
                stride: ROW,
                groups,
                pairs,
                out,
                out_stride: stride,
            };
            // SAFETY: the caller's word; the buffers hold `ROWS_OUT` rows of `ROW` samples.
            unsafe { (self.paint)(&work, &mut painted.counts) }
        }
        if groups > 0 && rows.len() % 2 == 1 {
            // the last row, twice in the same place: half of what it counts
            let work = Paint {
                planes: planes.map(|plane| plane.wrapping_add(2 * pairs * ROW)),
                stride: 0,
                groups,
                pairs: 1,
                out: out.wrapping_add(2 * pairs * stride),
                out_stride: 0,
            };
            let mut twice = Counts::NONE;
            // SAFETY: as above.
            unsafe { (self.paint)(&work, &mut twice) }
            twice.clear_and_partial = twice.clear_and_partial.map(|count| count / 2);
            painted.counts.add(twice);
        }
        let rest = columns.len() % 16;
        if rest == 0 {
            return;
        }
        for row in 0..rows.len() {
            let work = Paint {
                planes: planes.map(|plane| plane.wrapping_add(row * ROW + 16 * groups)),
                stride: 0,
                groups: 1,
                pairs: 1,
                out: self.corner.as_mut_ptr(),
                out_stride: 64,
            };
            // only what is inside the picture leaves the corner, and counts
            // SAFETY: as above, and `corner` has room for two rows of sixteen pixels.
            unsafe { (self.paint)(&work, &mut Counts::NONE.clone()) }
            let pixels = &self.corner[..4 * rest];
            let to = out.wrapping_add(row * stride + 64 * groups);
            // SAFETY: the caller's word.
            unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), to, pixels.len()) }
            if self.has_alpha {
                for pixel in pixels.as_chunks::<4>().0 {
                    painted.counts.add(Counts::of(pixel[3]));
                }
            }
        }
    }
}

impl StripMaker {
    /// The mips that the first `rows` rows of the picture allow.
    ///
    /// # Safety
    /// `picture` is valid for `layout.size()` bytes, these rows are made, and nothing else touches the rows of the mips that are not.
    pub(super) unsafe fn halve_rows(&mut self, layout: &Layout, picture: *mut u8, mut rows: usize) {
        for (two, made) in layout.levels().windows(2).zip(&mut self.rows_made[1..]) {
            rows = if rows == two[0].height { two[1].height } else { rows / 2 };
            // SAFETY: the caller's word.
            unsafe { halve_level(self.tiles.loops, &two[0], &two[1], *made..rows, picture) }
            *made = rows;
        }
    }

    /// A strip of a picture without wavelets: a row of its blocks, rows `range` of the picture.
    ///
    /// # Safety
    /// As for [`StripMaker::strip`].
    pub(super) unsafe fn row_of_blocks(&mut self, rows: &mut Rows, range: Range<usize>) {
        let (layout, picture) = (rows.layout, rows.picture);
        self.find_blocks(rows, 0, range.start / SIDE);
        for block in 0..self.levels[0].tiles {
            let columns = SIDE * block..(SIDE * (block + 1)).min(layout.width());
            for start in range.clone().step_by(ROWS) {
                let patch = Patch {
                    columns: columns.clone(),
                    rows: start..(start + ROWS).min(range.end),
                    first_sample: 0,
                };
                for component in 0..self.components {
                    // SAFETY: the caller's word.
                    unsafe { self.scale_block(block, component, &patch.rows, columns.len()) }
                }
                // SAFETY: the caller's word.
                unsafe { self.painter.paint(self.tiles.samples(), layout.width(), picture, &patch, false) }
            }
        }
        // SAFETY: the caller's word.
        unsafe { self.halve_rows(layout, picture, range.end) }
    }

    /// Some rows of a block of a picture without wavelets, to the buffer of its component. `columns`: those of the picture.
    ///
    /// # Safety
    /// As for [`StripMaker::strip`]; `rows` are rows of one row of squares of 8 x 8 samples.
    unsafe fn scale_block(&mut self, block: usize, component: usize, rows: &Range<usize>, columns: usize) {
        let (scale, limit) = (self.levels[0].scales[component][0], self.largest_samples[component]);
        let tiles = &mut self.tiles;
        let BlocksOfTile { cells, maps, most, .. } = tiles.blocks[component * self.levels[0].tiles + block];
        let row = rows.start % SIDE;
        let map = maps[0] >> (row / 8 * 8);
        let groups = std::array::from_fn(|group| {
            if map >> group & 1 == 1 {
                cells[0].wrapping_add(row * SIDE + 8 * group)
            } else {
                NOTHING.0.as_ptr()
            }
        });
        let is_wide = most[0] > limit || tiles.is_always_wide;
        let scale_rows = if is_wide {
            tiles.loops.wide.scale
        } else {
            tiles.loops.wavelets.scale
        };
        // SAFETY: the buffers are always there, and nothing else looks at the samples now.
        let samples = unsafe { &mut (*tiles.memory.buffers()).samples[component] };
        // SAFETY: the caller's word; the buffer has these rows of `ROW` samples.
        let largest = unsafe { scale_rows(&groups, scale, rows.len(), samples.as_mut_ptr(), ROW) };
        if largest > limit {
            // (a cell may hold anything past the last column of the picture)
            let mut rows = samples.as_chunks::<ROW>().0[..rows.len()].iter();
            tiles.is_beyond |= rows.any(|row| goes_past(&row[..columns], limit));
        }
    }
}

/// Whether some samples are above `limit`, those that did not fit being stopped at the ends of 16 bits: `limit` is [`LAST`] at most.
pub fn goes_past(samples: &[i16], limit: i32) -> bool {
    debug_assert!(limit <= LAST);
    samples.iter().any(|&sample| i32::from(sample).abs() > limit)
}
