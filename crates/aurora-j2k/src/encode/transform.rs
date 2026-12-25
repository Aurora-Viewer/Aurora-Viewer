//! From the bytes of a picture to the bit-planes of its blocks: colour transform, forward wavelet, quantiser.
//!
//! All of it goes row by row, through all levels at once, so that the rows at work stay in the processor's cache. A level holds eight rows
//! of what it splits and lifts them in place, each step for a row as soon as the two next to it allow it. It lets out a pair of rows, a low
//! and a high one, which are lifted along themselves and cut into bit-planes at once; what is low both ways is a row of the next level.
//!
//! The scalings of the 9/7 wavelet wait until the quantiser. An addition and a product are never fused, whatever the processor can do: the
//! same picture gives the same bytes everywhere.

#[cfg(target_arch = "x86_64")]
mod avx2;
mod portable;
mod rows;
mod samples;
#[cfg(test)]
mod tests;

use super::bands::{Band, Layout};
use super::bit_planes::{Blocks, EightRows, SIDE};
#[cfg(target_arch = "x86_64")]
use super::instructions::Avx2;
use super::instructions::{Instructions, Portable};
use rows::{LINE, Line, RING, Ring, Row, lines_of, lines_of_row};
pub use samples::Sample;
use samples::{HIGH, LOW};

/// What each kind of instructions does its own way.
pub trait Machine: Copy {
    fn instructions(self) -> Instructions;

    /// Shares a row of pixels out: `to` has a row for each byte of a pixel, the even pixels at its start and the odd ones from `half` on.
    /// Up to 16 bytes more may be written after those of a half, if there is room before its end.
    fn deal(self, pixels: &[u8], half: usize, to: &mut [Vec<u8>]);

    /// The steps that are possible once row `2 pair + 2` of a level is there, one a row, up from the one before it.
    fn lift_down<T: Sample>(self, ring: &mut Ring<T>, pair: usize, height: usize);

    /// All the steps for a row of two samples or more along itself: the even ones become its low half, the odd ones its high half. What the
    /// row holds afterwards is of no use.
    fn lift_along<T: Sample>(self, row: Row<T>, low: Low<T>, high: Steps);

    /// Cuts eight rows of a block into sets, and appends them: the samples below zero, then the bit-planes of the magnitudes, the lowest
    /// first, up to the highest one that holds something. Nothing at all for zeros alone. `WIDTH`: 16, 32, or a whole block.
    fn cut<const WIDTH: usize>(self, rows: [&[i16; WIDTH]; 8], to: &mut Vec<EightRows>);
}

/// Where a row of samples goes on its way to the blocks: whole lines of steps of a quantiser, with zeros after the last one.
pub struct Steps<'a> {
    /// One over a step, times the scalings that the wavelet leaves out.
    scale: f32,
    to: &'a mut [i16],
}

impl Steps<'_> {
    #[inline(always)]
    fn fill<T: Sample>(self, samples: &[Line<T>]) {
        let samples = Line::flat(samples);
        T::quantise(samples, self.scale, &mut self.to[..samples.len()]);
    }
}

/// Where the low half of a row goes.
pub enum Low<'a, T> {
    /// To the next level, which splits it again.
    Further(Row<'a, T>),
    Steps(Steps<'a>),
}

/// The blocks of a picture that is cut as `layout` says.
pub fn transform<T: Sample>(instructions: Instructions, layout: &Layout, pixels: &[u8]) -> Blocks {
    let mut memory = Memory::<T>::new(layout);
    let transform = Transform::new(layout, &mut memory);
    match instructions {
        Instructions::Portable => transform.run(Portable, pixels),
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the proof says that the processor has the instructions.
        Instructions::Avx2(proof) => unsafe { transform.run_avx2(proof, pixels) },
    }
}

/// The rows at work of all levels, and those that wait for others, in one piece each: a small picture has as many of them as a large one,
/// and asking for the memory of each would take a tenth of its time (measured 2026-12-23).
struct Memory<T> {
    lines: Vec<Line<T>>,
    waiting: Vec<i16>,
}

impl<T: Sample> Memory<T> {
    fn new(layout: &Layout) -> Self {
        let rings = (0..layout.levels.max(1)).map(|level| RING * lines_of_row(layout.width.div_ceil(1 << level)));
        let waiting = layout.bands.iter().map(|band| 8 * waiting_width(band));
        Memory {
            lines: vec![Line::default(); layout.components * rings.sum::<usize>()],
            waiting: vec![0; waiting.sum()],
        }
    }
}

/// Takes the first `count` of what is left.
fn take<'a, T>(left: &mut &'a mut [T], count: usize) -> &'a mut [T] {
    let (first, rest) = std::mem::take(left).split_at_mut(count);
    *left = rest;
    first
}

/// The samples that wait of a row of a band: whole lines for one narrow block, or else whole blocks.
fn waiting_width(band: &Band) -> usize {
    let width = band.width.next_multiple_of(LINE);
    if width <= SIDE / 2 { width } else { width.next_multiple_of(SIDE) }
}

/// A band on its way to its blocks.
struct Target<'a> {
    height: usize,
    /// The number of its first block.
    first: usize,
    /// The quantiser: one over its step, times the scalings that the wavelet leaves out.
    scale: f32,
    /// Blocks across, and the last rows that have come, up to eight, which are cut together.
    across: usize,
    waiting: &'a mut [i16],
}

impl<'a> Target<'a> {
    fn new(band: &Band, lossless: bool, waiting: &mut &'a mut [i16]) -> Self {
        // a low sample across and one down for each level, but for the last, where the band may be high
        let highs = band.orientation.count_ones() as usize;
        let lows = (2 * band.level).saturating_sub(highs);
        let left_out = (0..lows).fold(1.0, |product, _| product * LOW) * [1.0, HIGH, HIGH * HIGH][highs];
        Target {
            height: band.height,
            first: band.first,
            scale: if lossless { 1.0 } else { (left_out / band.step_size()) as f32 },
            across: band.across,
            waiting: take(waiting, 8 * waiting_width(band)),
        }
    }

    /// The place of row `y`.
    #[inline(always)]
    fn row(&mut self, y: usize) -> Steps<'_> {
        let width = self.waiting.len() / 8;
        Steps {
            scale: self.scale,
            to: &mut self.waiting[y % 8 * width..][..width],
        }
    }

    /// Row `y` is in its place, and goes to its blocks.
    #[inline(always)]
    fn send<M: Machine>(&mut self, machine: M, y: usize, blocks: &mut Blocks) {
        let width = self.waiting.len() / 8;
        let (row, is_last) = (y % 8, y + 1 == self.height);
        if row < 7 && !is_last {
            return;
        }
        self.waiting[(row + 1) * width..].fill(0);
        match width {
            16 => self.cut::<M, 16>(machine, y, blocks),
            32 => self.cut::<M, 32>(machine, y, blocks),
            _ => self.cut::<M, SIDE>(machine, y, blocks),
        }
    }

    /// The rows that wait go to their blocks, `WIDTH` samples each: row `y` is the last one.
    #[inline(always)]
    fn cut<M: Machine, const WIDTH: usize>(&self, machine: M, y: usize, blocks: &mut Blocks) {
        let is_last = y + 1 == self.height || y % SIDE == SIDE - 1;
        for x in 0..self.across {
            let own = |row: usize| {
                self.waiting[row * self.waiting.len() / 8 + x * SIDE..]
                    .first_chunk()
                    .expect("whole rows")
            };
            let number = self.first + y / SIDE * self.across + x;
            let rows = [own(0), own(1), own(2), own(3), own(4), own(5), own(6), own(7)];
            blocks.append::<WIDTH>(machine.instructions(), number, y % SIDE, rows, is_last);
        }
    }
}

/// A level of a component: what it splits, and the rows of that which are at work.
struct Level<'a, T> {
    height: usize,
    ring: Ring<'a, T>,
    /// Rows that have come, and pairs of rows that have been lifted.
    rows: usize,
    pairs: usize,
    /// Its high samples: HL, LH and HH.
    high: [Target<'a>; 3],
}

impl<T: Sample> Level<'_, T> {
    /// The pairs of rows that have to be lifted after the last one of a level, for the steps of the rows before them. That many pairs
    /// later, a pair has served all the steps of others, too.
    const LATE: usize = T::STEPS / 2;

    /// The place of the next row to come.
    #[inline(always)]
    fn next_row(&mut self) -> Row<'_, T> {
        self.rows += 1;
        self.ring.row(self.rows - 1)
    }

    /// Lifts the next pair of rows, if all the rows that this takes are there, and tells which.
    #[inline(always)]
    fn lift<M: Machine>(&mut self, machine: M) -> Option<usize> {
        let pair = self.pairs;
        let is_there = self.rows > 2 * pair + 2 || self.rows == self.height;
        if !is_there || pair >= self.height.div_ceil(2) + Self::LATE {
            return None;
        }
        machine.lift_down(&mut self.ring, pair, self.height);
        self.pairs += 1;
        Some(pair)
    }

    /// Lifts a pair of rows along themselves, then sends their halves to their blocks, but the low one of both ways to the `next` level, if
    /// there is one.
    #[inline(always)]
    fn send_pair<M: Machine>(&mut self, machine: M, pair: usize, next: Option<&mut Self>, lowest: &mut Target, blocks: &mut Blocks) {
        let [across, down, both] = &mut self.high;
        let row = self.ring.row(2 * pair);
        match next {
            Some(next) => machine.lift_along(row, Low::Further(next.next_row()), across.row(pair)),
            None => {
                machine.lift_along(row, Low::Steps(lowest.row(pair)), across.row(pair));
                lowest.send(machine, pair, blocks);
            }
        }
        across.send(machine, pair, blocks);
        if 2 * pair + 1 < self.height {
            machine.lift_along(self.ring.row(2 * pair + 1), Low::Steps(down.row(pair)), both.row(pair));
            down.send(machine, pair, blocks);
            both.send(machine, pair, blocks);
        }
    }
}

/// A component on its way to its blocks.
struct Component<'a, T> {
    /// The finest one first.
    levels: Vec<Level<'a, T>>,
    /// Where each row comes when there is no level: when a side of the picture is a single pixel.
    alone: Option<Ring<'a, T>>,
    /// What the last level leaves low both ways: LL.
    low: Target<'a>,
}

impl<'a, T: Sample> Component<'a, T> {
    /// From the bands of the component, the finest ones first. It takes its part of the memory that is left.
    fn new<'b>(
        layout: &Layout,
        mut bands: impl Iterator<Item = &'b Band>,
        lines: &mut &'a mut [Line<T>],
        waiting: &mut &'a mut [i16],
    ) -> Self {
        let mut target = || Target::new(bands.next().expect("three bands a level, and LL"), layout.lossless, waiting);
        let mut ring = |width: usize| Ring::new(width, take(lines, RING * lines_of_row(width)));
        let levels = (0..layout.levels).map(|level| {
            let halved = |side: usize| side.div_ceil(1 << level);
            let [both, down, across] = [target(), target(), target()];
            Level {
                height: halved(layout.height),
                ring: ring(halved(layout.width)),
                rows: 0,
                pairs: 0,
                high: [across, down, both],
            }
        });
        Component {
            levels: levels.collect(),
            alone: (layout.levels == 0).then(|| ring(layout.width)),
            low: target(),
        }
    }

    /// The place of the next row to come.
    #[inline(always)]
    fn next_row(&mut self) -> Row<'_, T> {
        match &mut self.alone {
            Some(ring) => ring.row(0),
            None => self.levels[0].next_row(),
        }
    }

    /// Row `y` has come: lifts all the rows that this allows, in all levels, and sends those that are through to their blocks.
    #[inline(always)]
    fn go_on<M: Machine>(&mut self, machine: M, y: usize, blocks: &mut Blocks) {
        if let Some(ring) = &mut self.alone {
            self.low.row(y).fill(&ring.row(0).in_order());
            self.low.send(machine, y, blocks);
            return;
        }
        let mut at = 0;
        loop {
            let (level, coarser) = self.levels[at..].split_first_mut().expect("`at` is the number of a level");
            if let Some(pair) = level.lift(machine) {
                if let Some(pair) = pair.checked_sub(Level::<T>::LATE) {
                    let goes_further = !coarser.is_empty();
                    level.send_pair(machine, pair, coarser.first_mut(), &mut self.low, blocks);
                    // the row that it has given to the next level is dealt with first
                    at += usize::from(goes_further);
                }
            } else if at > 0 {
                at -= 1;
            } else {
                return;
            }
        }
    }
}

/// A picture on its way to its blocks.
struct Transform<'a, T> {
    width: usize,
    /// Whether the first three components go through the colour transform.
    colour: bool,
    components: Vec<Component<'a, T>>,
    /// The bytes of a row of pixels, by component: those of even ones, then those of odd ones.
    bytes: Vec<Vec<u8>>,
    blocks: Blocks,
}

impl<'a, T: Sample> Transform<'a, T> {
    fn new(layout: &Layout, memory: &'a mut Memory<T>) -> Self {
        let bands = |number| layout.bands.iter().rev().filter(move |band| band.component == number);
        let rows = layout.bands.iter().map(|band| band.across * band.height.next_multiple_of(8));
        let (mut lines, mut waiting) = (&mut memory.lines[..], &mut memory.waiting[..]);
        let mut component = |number| Component::new(layout, bands(number), &mut lines, &mut waiting);
        Transform {
            width: layout.width,
            colour: layout.colour,
            components: (0..layout.components).map(&mut component).collect(),
            bytes: vec![vec![0; 2 * lines_of(layout.width) * LINE]; layout.components],
            blocks: Blocks::new(layout.blocks, rows.sum()),
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    fn run_avx2(self, proof: Avx2, pixels: &[u8]) -> Blocks {
        self.run(proof, pixels)
    }

    #[inline(always)]
    fn run<M: Machine>(mut self, machine: M, pixels: &[u8]) -> Blocks {
        for (y, pixels) in pixels.chunks_exact(self.width * self.components.len()).enumerate() {
            self.read(machine, pixels);
            for component in &mut self.components {
                component.go_on(machine, y, &mut self.blocks);
            }
        }
        self.blocks
    }

    /// Brings a row of pixels to those at work.
    #[inline(always)]
    fn read<M: Machine>(&mut self, machine: M, pixels: &[u8]) {
        machine.deal(pixels, lines_of(self.width) * LINE, &mut self.bytes);
        let mut first = 0;
        if self.colour {
            let of_colours = "a picture in colours has three components";
            let [y, blueness, redness] = self.components.first_chunk_mut().expect(of_colours);
            let [red, green, blue] = self.bytes.first_chunk().expect(of_colours);
            Row::fill_with_colours([y.next_row(), blueness.next_row(), redness.next_row()], [red, green, blue]);
            first = 3;
        }
        for (component, bytes) in self.components[first..].iter_mut().zip(&self.bytes[first..]) {
            component.next_row().fill(bytes);
        }
    }
}
