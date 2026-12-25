//! The inverse wavelets, a row at a time from top to bottom, for any corner: what counts there is whether the first coordinate is odd.
//!
//! A level keeps the six rows that it still needs and no more, so that a picture of any height goes through the nearest cache. It asks the
//! level below for a row when it needs one. Small pictures are made all at once instead (`whole`).

mod whole;

use super::sample::Sample;
use super::wide::wide;
pub use whole::{Columns, is_small, whole};

/// The rows that a level keeps: those that its liftings look at, for the wavelet that has the most of them.
const ROWS: usize = 6;

/// One level: it puts a picture together from its low half, which is the level below, and its three high bands.
#[derive(Default)]
pub struct Level<T> {
    width: usize,
    height: usize,
    /// Whether its first column and its first row are odd ones, those of the high halves.
    starts_high: (bool, bool),
    /// Rows put together across so far.
    came: usize,
    /// The last ones, row `y` at `y % (LIFTS + 2)`.
    rows: [Vec<T>; ROWS],
    /// The two halves of a row, with room for one more sample at each end.
    low: Vec<T>,
    high: Vec<T>,
    /// All its rows in halves, for a level that is made all at once.
    halves: Vec<T>,
}

impl<T: Sample> Level<T> {
    /// A picture of that size starts, whose first sample has these coordinates.
    pub fn start(&mut self, (column, row): (u32, u32), (width, height): (u32, u32)) {
        (self.width, self.height) = (width as usize, height as usize);
        self.starts_high = (column % 2 == 1, row % 2 == 1);
        self.came = 0;
        // what the memory held does not matter: a row is written before it is read
        for row in &mut self.rows[..T::LIFTS + 2] {
            row.resize(self.width, T::default());
        }
        let low = if self.starts_high.0 {
            self.width / 2
        } else {
            self.width.div_ceil(2)
        };
        self.low.resize(low + 2, T::default());
        self.high.resize(self.width - low + 2, T::default());
    }

    fn is_high(&self, row: usize) -> bool {
        (row % 2 == 1) != self.starts_high.1
    }
}

/// Where the samples of the bands come from, band 0 being the lowest one, then three a level: high across, high down, both.
pub trait Bands<T> {
    /// Row `row` of a band; the rows of a band are asked one after the other.
    fn row(&mut self, band: usize, row: usize, out: &mut [T]);
    /// All its rows, `stride` apart, on the zeros of `out`.
    fn all(&mut self, band: usize, stride: usize, out: &mut [T]);
}

/// Row `y` of the picture of the last of `levels`; the rows are asked one after the other, from 0 on.
pub fn row<T: Sample>(levels: &mut [Level<T>], y: usize, bands: &mut impl Bands<T>, out: &mut [T]) {
    // a picture without a column has rows all the same
    if out.is_empty() {
        return;
    }
    let last_band = 3 * levels.len();
    let Some((level, below)) = levels.split_last_mut() else {
        return bands.row(0, y, out);
    };
    let (height, ring) = (level.height, T::LIFTS + 2);
    // row `y` is over once the ones that its liftings look at are there
    let needed = if height == 1 { 1 } else { y + T::LIFTS + 1 };
    while level.came < needed {
        let new = level.came;
        level.came += 1;
        if new < height {
            level.across(below, new, last_band, bands);
        }
        if height == 1 {
            break;
        }
        // each row is lifted as soon as its neighbours are there; past the last one, its mirror is the one above
        for step in 0..T::LIFTS {
            let Some(row) = new.checked_sub(step + 1).filter(|&row| row < height) else {
                continue;
            };
            if level.is_high(row) != (step % 2 == 1) {
                continue;
            }
            let above = if row > 0 { row - 1 } else { 1 };
            let under = if row + 1 < height { row + 1 } else { row - 1 };
            // out of the ring meanwhile, for the lifting reads two others
            let mut lifted = std::mem::take(&mut level.rows[row % ring]);
            lift_row(step, &mut lifted, &level.rows[above % ring], &level.rows[under % ring]);
            level.rows[row % ring] = lifted;
        }
    }
    out.copy_from_slice(&level.rows[y % ring]);
    if height == 1 && level.starts_high.1 {
        for sample in out {
            *sample = sample.halve();
        }
    }
}

impl<T: Sample> Level<T> {
    /// Puts row `y` together across, from the low and the high half that hold it. `last_band`: the third band of the level.
    fn across(&mut self, below: &mut [Level<T>], y: usize, last_band: usize, bands: &mut impl Bands<T>) {
        let is_high = self.is_high(y);
        let Level { low, high, rows, .. } = self;
        let (low_end, high_end) = (low.len() - 1, high.len() - 1);
        let low_half = &mut low[1..low_end];
        if is_high {
            bands.row(last_band - 1, y / 2, low_half);
        } else {
            row(below, y / 2, bands, low_half);
        }
        bands.row(if is_high { last_band } else { last_band - 2 }, y / 2, &mut high[1..high_end]);
        let out = &mut rows[y % (T::LIFTS + 2)];
        if self.width > 1 {
            lift_across(low, high, self.starts_high.0, out);
        } else {
            out[0] = if self.starts_high.0 { high[1].halve() } else { low[1] };
        }
    }
}

wide! {
    /// Lifts a row with the ones above and below it.
    fn lift_row<T: Sample>(step: usize, row: &mut [T], above: &[T], below: &[T]) {
        for ((value, &above), &below) in row.iter_mut().zip(above).zip(below) {
            *value = T::lift(step, *value, above, below);
        }
    }
}

wide! {
    /// Puts a row of two samples at least together from its halves, that have room for one more sample at each end. `starts_high`: its
    /// first sample is of the high half.
    fn lift_across<T: Sample>(low: &mut [T], high: &mut [T], starts_high: bool, out: &mut [T]) {
        // past its ends, a row goes on as its mirror: a half, as if with its own last sample
        #[inline(always)]
        fn mirror<T: Copy>(half: &mut [T]) {
            let count = half.len();
            (half[0], half[count - 1]) = (half[1], half[count - 2]);
        }
        mirror(high);
        for step in 0..T::LIFTS {
            // the low samples look at the high ones, then the other way round
            let (to, from, shift) = if step % 2 == 0 {
                (&mut *low, &*high, usize::from(starts_high))
            } else {
                (&mut *high, &*low, usize::from(!starts_high))
            };
            let count = to.len() - 2;
            let from = &from[shift..shift + count + 1];
            for ((value, &before), &after) in to[1..=count].iter_mut().zip(&from[..count]).zip(&from[1..]) {
                *value = T::lift(step, *value, before, after);
            }
            mirror(to);
        }
        let (first, second) = if starts_high { (&high[1..], &low[1..]) } else { (&low[1..], &high[1..]) };
        let count = out.len();
        for ((pair, &first), &second) in out.as_chunks_mut::<2>().0.iter_mut().zip(first).zip(second) {
            (pair[0], pair[1]) = (first, second);
        }
        if count % 2 == 1 {
            out[count - 1] = first[count / 2];
        }
    }
}
