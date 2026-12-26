//! Whether these loops can also make the smaller sizes of a picture, from the same blocks. They may not, though they make the picture
//! itself: what is between two levels here goes to the colours there, and these take less than 16 bits.

use super::pixels::goes_past;
use super::{RING, StripMaker};
use crate::bands::across::SHIFT;
use crate::bands::layout::Layout;
use std::ops::Range;

impl StripMaker {
    /// Looks at the smallest size: the coarsest band alone, that never goes to the colours here. Its blocks are judged by their bit-planes.
    pub(super) fn may_smallest_size_be_beyond(&self, layout: &Layout) -> bool {
        let band = &layout.bands[0];
        layout.shape.levels > 0
            && (0..self.components).any(|component| {
                let (scale, limit) = (self.levels[0].scales[component][0], self.largest_samples[component]);
                let first = layout.place_of(component, 0, 0, 0);
                (first..first + band.across * band.down)
                    .filter_map(|place| layout.content(place).get())
                    .any(|(_, planes)| scale.most(planes) > limit)
            })
    }

    /// Looks at rows `made` of a level above the finest one, that its last row of tiles gave.
    pub(super) fn check_smaller_size(&mut self, resolution: usize, made: Range<usize>) {
        let level = &self.levels[resolution];
        for run in &self.runs[level.runs..][..self.components] {
            let limit = self.largest_samples[run.component];
            if run.largest <= limit || self.is_beyond_when_halved {
                continue;
            }
            // the largest one may be past the border, or in the first rows of a fresh start
            let first_right = self.progress[resolution].first_right;
            self.is_beyond_when_halved = (made.start.max(first_right)..made.end).any(|row| {
                let first = level.rows_out[row % RING].wrapping_add(run.column + SHIFT);
                // SAFETY: a row of the ring, that the tiles have just written.
                let samples = unsafe { std::slice::from_raw_parts(first, level.width) };
                goes_past(samples, limit)
            });
        }
    }
}
