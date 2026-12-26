//! The rows that a level has at work: how they are held, and lifted.
//!
//! A row has its even samples together, then its odd ones: it is read so, and as lifting turns them into the low and the high half, nothing
//! moves afterwards. Everything goes by whole lines of sixteen samples. What a line has past the end of a half is any number, that no
//! sample ever depends on, until [`Row::halves`] puts zeros there.

use super::Sample;

/// Sixteen samples. Aligned, so that vectors of 32 bytes never lie across two cache lines.
#[derive(Clone, Copy, Default)]
#[repr(C, align(32))]
pub struct Line<T>([T; LINE]);

pub const LINE: usize = 16;

impl<T: Sample> Line<T> {
    /// (a line is nothing but its samples)
    const NO_GAP: () = assert!(size_of::<Self>() == LINE * size_of::<T>());

    #[inline(always)]
    pub fn flat(lines: &[Self]) -> &[T] {
        let () = Self::NO_GAP;
        // SAFETY: lines are arrays of samples, and nothing between.
        unsafe { std::slice::from_raw_parts(lines.as_ptr().cast(), lines.len() * LINE) }
    }

    #[inline(always)]
    pub fn flat_mut(lines: &mut [Self]) -> &mut [T] {
        let () = Self::NO_GAP;
        // SAFETY: as above, and all numbers are samples.
        unsafe { std::slice::from_raw_parts_mut(lines.as_mut_ptr().cast(), lines.len() * LINE) }
    }
}

/// Lines in a half of a row of `width` samples.
#[inline(always)]
pub fn lines_of(width: usize) -> usize {
    width.div_ceil(2).div_ceil(LINE)
}

/// Lines of such a row: those of its even samples, one more, and as many for its odd samples.
#[inline(always)]
pub fn lines_of_row(width: usize) -> usize {
    2 * lines_of(width) + 1
}

/// The rows of a level that are at work: row `k` is at `k % RING`.
pub struct Ring<'a, T> {
    lines: &'a mut [Line<T>],
    width: usize,
}

pub const RING: usize = 8;

impl<'a, T: Sample> Ring<'a, T> {
    /// For rows of `width` samples, in [`RING`] times [`lines_of_row`].
    pub fn new(width: usize, lines: &'a mut [Line<T>]) -> Self {
        Ring { lines, width }
    }

    #[inline(always)]
    pub fn row(&mut self, row: usize) -> Row<'_, T> {
        let size = self.lines.len() / RING;
        Row {
            lines: &mut self.lines[row % RING * size..][..size],
            width: self.width,
        }
    }

    /// The samples of all rows, and how many a row takes.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub fn flat(&mut self) -> (&mut [T], usize) {
        let size = self.lines.len() / RING * LINE;
        (Line::flat_mut(self.lines), size)
    }

    #[cfg(target_arch = "x86_64")]
    pub fn width(&self) -> usize {
        self.width
    }

    /// The steps that are possible once row `2 pair + 2` is there, one a row, up from the one before it.
    #[inline(always)]
    pub fn lift(&mut self, pair: usize, height: usize) {
        let (size, count) = (self.lines.len() / RING, lines_of(self.width));
        for step in 0..T::STEPS {
            let Some(row) = (2 * pair + 1).checked_sub(step).filter(|&row| row < height) else {
                continue;
            };
            let (before, rest) = self.lines.split_at_mut(row % RING * size);
            let (own, after) = rest.split_at_mut(size);
            let other = |other: usize| {
                let (own, other) = (row % RING, other % RING);
                let (rows, at) = if other < own {
                    (&*before, other)
                } else {
                    (&*after, other - own - 1)
                };
                &rows[at * size..][..size]
            };
            // the picture goes on past its edges as in a mirror
            let above = other(if row == 0 { 1 } else { row - 1 });
            let below = other(if row + 1 == height { row - 1 } else { row + 1 });
            for from in [0, size / 2 + 1] {
                let half = from..from + count;
                let (above, below) = (Line::flat(&above[half.clone()]), Line::flat(&below[half.clone()]));
                lift(step, Line::flat_mut(&mut own[half]), above, below);
            }
        }
    }
}

/// A row of a ring.
pub struct Row<'a, T> {
    lines: &'a mut [Line<T>],
    width: usize,
}

impl<T: Sample> Row<'_, T> {
    #[cfg(target_arch = "x86_64")]
    pub fn width(&self) -> usize {
        self.width
    }

    /// The even samples, and the odd ones.
    #[inline(always)]
    pub fn split(&mut self) -> [&mut [Line<T>]; 2] {
        let (even, odd) = self.lines.split_at_mut(self.lines.len() / 2 + 1);
        [even, odd]
    }

    /// The samples of a component that stays as it is, from its bytes: whole lines of even ones, then as many of odd ones.
    #[inline(always)]
    pub fn fill(&mut self, bytes: &[u8]) {
        let halves = bytes.as_chunks::<LINE>().0.chunks_exact(lines_of(self.width));
        for (to, bytes) in self.split().into_iter().zip(halves) {
            to.iter_mut().zip(bytes).for_each(|(to, bytes)| to.0 = T::plain(bytes));
        }
    }

    /// The same for three components at once, through the colour transform: luma, and what blue and red have more than that.
    #[inline(always)]
    pub fn fill_with_colours([mut y, mut blueness, mut redness]: [Self; 3], [red, green, blue]: [&[u8]; 3]) {
        let lines = lines_of(y.width);
        let (y, blueness, redness) = (y.split(), blueness.split(), redness.split());
        let (red, green, blue) = (red.as_chunks().0, green.as_chunks().0, blue.as_chunks().0);
        for half in 0..2 {
            let own = half * lines..(half + 1) * lines;
            let (red, green, blue) = (&red[own.clone()], &green[own.clone()], &blue[own]);
            let (y, blueness, redness) = (&mut y[half][..lines], &mut blueness[half][..lines], &mut redness[half][..lines]);
            for i in 0..lines {
                [y[i].0, blueness[i].0, redness[i].0] = T::coloured(&red[i], &green[i], &blue[i]);
            }
        }
    }

    /// Takes the samples in turn, even and odd, from the lines that have those of the row.
    #[inline(always)]
    pub fn deal(&mut self, samples: &[Line<T>]) {
        let pairs = Line::flat(samples).as_chunks::<2>().0;
        let [even, odd] = self.split();
        for ((pair, even), odd) in pairs.iter().zip(Line::flat_mut(even)).zip(Line::flat_mut(odd)) {
            [*even, *odd] = *pair;
        }
    }

    /// The other way round, with zeros up to a whole number of lines.
    pub fn in_order(&mut self) -> Vec<Line<T>> {
        let width = self.width;
        let [even, odd] = self.split().map(|half| Line::flat(half));
        let mut all = vec![Line::default(); width.div_ceil(LINE)];
        for (x, sample) in Line::flat_mut(&mut all)[..width].iter_mut().enumerate() {
            *sample = if x % 2 == 0 { even[x / 2] } else { odd[x / 2] };
        }
        all
    }

    /// All the steps for a row of two samples or more along itself: the even ones become its low half, the odd ones its high half.
    #[inline(always)]
    pub fn lift(&mut self) {
        let (evens, odds, count) = (self.width.div_ceil(2), self.width / 2, lines_of(self.width) * LINE);
        // the halves, one place more at the end of the first one, and one before the second one: number 0
        let second = (self.lines.len() / 2 + 1) * LINE;
        let (even, odd) = Line::flat_mut(self.lines).split_at_mut(second - 1);
        for step in 0..T::STEPS {
            // The row goes on past its ends as in a mirror: the sample there has the same neighbour twice.
            if step % 2 == 0 {
                if evens == odds {
                    even[evens] = even[evens - 1];
                }
                lift(step, &mut odd[1..=count], &even[..count], &even[1..=count]);
            } else {
                odd[0] = odd[1];
                if odds < evens {
                    odd[odds + 1] = odd[odds];
                }
                lift(step, &mut even[..count], &odd[..count], &odd[1..=count]);
            }
        }
    }

    /// The even and the odd samples, then zeros up to a whole number of lines.
    #[inline(always)]
    pub fn halves(&mut self) -> [&[Line<T>]; 2] {
        #[inline(always)]
        fn padded<T: Sample>(half: &mut [Line<T>], count: usize) -> &[Line<T>] {
            let half = &mut half[..count.div_ceil(LINE)];
            Line::flat_mut(half)[count..].fill(T::default());
            half
        }
        let width = self.width;
        let [even, odd] = self.split();
        [padded(even, width.div_ceil(2)), padded(odd, width / 2)]
    }
}

/// A step for many samples, each of which is between one of `before` and one of `after`.
#[inline(always)]
fn lift<T: Sample>(step: usize, samples: &mut [T], before: &[T], after: &[T]) {
    #[inline(always)]
    fn lift_by<T: Sample, const STEP: usize>(samples: &mut [T], before: &[T], after: &[T]) {
        for ((sample, before), after) in samples.iter_mut().zip(before).zip(after) {
            *sample = sample.lifted::<STEP>(*before, *after);
        }
    }
    match step {
        0 => lift_by::<T, 0>(samples, before, after),
        1 => lift_by::<T, 1>(samples, before, after),
        2 => lift_by::<T, 2>(samples, before, after),
        _ => lift_by::<T, 3>(samples, before, after),
    }
}
