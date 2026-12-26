//! The wavelets, forwards, in the words of annex F: one row or one column at a time.

use super::rect::Rect;

/// Transforms a row or a column in place; `start`: where its first sample is. Low and high samples stay where they are, at the even places
/// and at the odd ones.
fn forward(line: &mut [f64], start: u64, is_reversible: bool) {
    let count = line.len() as i64;
    let is_odd = |index: i64| (start as i64 + index) % 2 != 0;
    if count == 1 {
        if is_odd(0) {
            line[0] *= 2.0;
        }
        return;
    }
    // past its ends, the line goes on as its mirror
    let place = |index: i64| if index < 0 { -index } else { index.min(2 * (count - 1) - index) } as usize;
    let mut step = |of_odd: bool, change: &dyn Fn(f64, f64) -> f64| {
        for index in (0..count).filter(|&index| is_odd(index) == of_odd) {
            line[index as usize] = change(line[index as usize], line[place(index - 1)] + line[place(index + 1)]);
        }
    };
    if is_reversible {
        step(true, &|own, sides| own - (sides / 2.0).floor());
        step(false, &|own, sides| own + ((sides + 2.0) / 4.0).floor());
        return;
    }
    step(true, &|own, sides| own - 1.586_134_342_059_924 * sides);
    step(false, &|own, sides| own - 0.052_980_118_572_961 * sides);
    step(true, &|own, sides| own + 0.882_911_075_530_934 * sides);
    step(false, &|own, sides| own + 0.443_506_852_043_971 * sides);
    const SCALE: f64 = 1.230_174_104_914_001;
    step(true, &|own, _| own * SCALE);
    step(false, &|own, _| own / SCALE);
}

/// Samples of a component, or of a band of it.
#[derive(Clone)]
pub struct Plane {
    pub place: Rect,
    pub samples: Vec<f64>,
}

impl Plane {
    /// A level: the columns, then the rows. The four bands, the low one first.
    pub fn split(mut self, is_reversible: bool) -> [Plane; 4] {
        let width = self.place.width();
        for column in 0..width {
            let mut line: Vec<f64> = self.samples.iter().skip(column).step_by(width).copied().collect();
            forward(&mut line, self.place.rows.start, is_reversible);
            for (place, sample) in self.samples.iter_mut().skip(column).step_by(width).zip(line) {
                *place = sample;
            }
        }
        for row in self.samples.chunks_mut(width.max(1)) {
            forward(row, self.place.columns.start, is_reversible);
        }
        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(across, down)| {
            // sample (u, v) of the band is at (2u + across, 2v + down)
            let is_of_band = |&(column, row): &(u64, u64)| (column % 2, row % 2) == (across, down);
            let places = self.place.places().filter(is_of_band);
            let samples = places.map(|place| self.samples[self.place.index(place)]).collect();
            let half = |place: u64, high: u64| (place - high.min(place)).div_ceil(2);
            let Rect { columns, rows } = &self.place;
            let place = Rect::new(
                half(columns.start, across)..half(columns.end, across),
                half(rows.start, down)..half(rows.end, down),
            );
            Plane { place, samples }
        })
    }
}
