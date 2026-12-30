//! A rectangle of a grid whose corner may be anywhere: a picture, a tile, a band or a precinct.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rect {
    pub columns: Range<u64>,
    pub rows: Range<u64>,
}

impl Rect {
    pub fn new(columns: Range<u64>, rows: Range<u64>) -> Rect {
        Rect { columns, rows }
    }

    pub fn width(&self) -> usize {
        self.columns.end.saturating_sub(self.columns.start) as usize
    }

    pub fn height(&self) -> usize {
        self.rows.end.saturating_sub(self.rows.start) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.width() * self.height() == 0
    }

    /// What of it falls on a coarser grid, that has one place for `step`: those that are multiples of it.
    pub fn divided(&self, step: (u64, u64)) -> Rect {
        let side = |side: &Range<u64>, step: u64| side.start.div_ceil(step)..side.end.div_ceil(step);
        Rect::new(side(&self.columns, step.0), side(&self.rows, step.1))
    }

    pub fn halved(&self, times: u32) -> Rect {
        self.divided((1 << times, 1 << times))
    }

    /// Its places, row after row.
    pub fn places(&self) -> impl Iterator<Item = (u64, u64)> + use<> {
        let columns = self.columns.clone();
        self.rows
            .clone()
            .flat_map(move |row| columns.clone().map(move |column| (column, row)))
    }

    /// Where a place is in a list of them, row after row.
    pub fn index(&self, (column, row): (u64, u64)) -> usize {
        (row - self.rows.start) as usize * self.width() + (column - self.columns.start) as usize
    }
}
