//! What the strips must give, worked out one sample at a time over whole pictures: the formulas of `lifting` and `colour` on numbers that
//! never overflow, with the mirrors taken literally. Their constants are written here once more, so that one that changes on one side alone
//! is seen.

use crate::bands::layout::Shape;
use crate::bands::lifting::Scale;
use crate::bands::{Content, Layout, band_of};
use crate::block::{Cell, SIDE};
use crate::witness::blocks::Dice;

/// What a level makes of a constant in one direction, units in a grey level, and how many times more the colours have.
const GAIN: f64 = 1.0 - 4.0 * 6131.0 * 8193.0 / (1_u64 << 30) as f64;
pub const UNIT: f64 = 32768.0 / 695.0;
const CHROMA: f64 = 1.772536;
/// What the wavelets will take away from the samples of each kind of band, or add to them.
const GAINS: [f64; 4] = [1.0 / (GAIN * GAIN), 1.0, 1.0, GAIN * GAIN];

/// The largest sample that the loops hold: one at the end of 16 bits may be what is left of a larger one.
pub const LAST: i64 = 32766;
/// The largest samples that the colours take, by component: lossy, then lossless.
pub const LARGEST: [[i64; 4]; 2] = [[32767 - 6035, LAST, LAST, LAST], [32767 - 128, 16383, 16383, LAST]];

/// `value * factor / 32768`, to the nearest.
fn times(value: i64, factor: i64) -> i64 {
    (value * factor + 0x4000) >> 15
}

/// Rows of numbers.
#[derive(Clone)]
pub struct Field {
    pub width: usize,
    pub values: Vec<i64>,
}

impl Field {
    fn new(width: usize, height: usize) -> Field {
        let values = vec![0; width * height];
        Field { width, values }
    }

    fn get(&self, column: usize, row: usize) -> i64 {
        self.values[row * self.width + column]
    }

    fn largest(&self) -> i64 {
        self.values.iter().map(|value| value.abs()).max().unwrap_or(0)
    }
}

/// `line` has low samples in the even places and high ones in the odd ones, and becomes what they are the samples of.
fn undo(line: &mut [i64], lossless: bool) {
    let count = line.len();
    if count == 1 {
        // a constant: only the gains of the two bands are undone
        if !lossless {
            line[0] += times(2 * times(2 * line[0], -6131), 8193);
        }
        return;
    }
    // past its ends, a line goes on as in a mirror that stands on its last sample
    let period = 2 * (count - 1);
    let mirrored = |place: usize| (place % period).min(period - place % period);
    // the samples from place `first` on, two by two, out of themselves and of their two neighbours
    let step = |line: &mut [i64], first: usize, change: &dyn Fn(i64, i64, i64) -> i64| {
        for place in (first..count).step_by(2) {
            line[place] = change(line[place], line[mirrored(place + period - 1)], line[mirrored(place + 1)]);
        }
    };
    if lossless {
        step(line, 0, &|low, before, after| low - ((before + after + 2) >> 2));
        step(line, 1, &|high, before, after| high + ((before + after) >> 1));
        return;
    }
    step(line, 0, &|low, before, after| low - times(before + after, 14533));
    // `u` in the odd places, `t` in the even ones
    let mut small = line.to_vec();
    step(&mut small, 1, &|high, before, after| {
        times(high, 6944) + times(before + after, -6131)
    });
    step(&mut small, 0, &|_, before, after| before + after);
    step(line, 1, &|high, before, after| high + times(before + after, 23043));
    for (place, sample) in line.iter_mut().enumerate() {
        *sample += if place % 2 == 0 {
            times(small[place], 8193)
        } else {
            times(small[place - 1], 12994) + times(small[mirrored(place + 1)], 12994)
        };
    }
}

/// The pixel that the samples of the components make.
pub fn pixel(samples: &[i64], has_colour_transform: bool, lossless: bool) -> [u8; 4] {
    let factor = |factor: f64| (factor / CHROMA * 32768.0).round() as i64;
    let byte = |sample: i64| (if lossless { sample } else { times(sample, 695) }).clamp(0, 255) as u8;
    let middle = if lossless { 128 } else { 6035 };
    let channel = |component: usize| byte(samples[component] + middle);
    let [red, green, blue] = if has_colour_transform {
        let (luma, u, v) = (samples[0] + middle, samples[1], samples[2]);
        if lossless {
            let green = luma - ((u + v) >> 2);
            [byte(v + green), byte(green), byte(u + green)]
        } else {
            [
                byte(luma + times(v, factor(1.402))),
                byte(luma - times(u, factor(0.344136286)) - times(v, factor(0.714136286))),
                byte(luma + times(u, factor(1.772))),
            ]
        }
    } else if samples.len() < 3 {
        [channel(0); 3]
    } else {
        [channel(0), channel(1), channel(2)]
    };
    let alpha = match samples.len() {
        2 => channel(1),
        4 => channel(3),
        _ => 255,
    };
    [red, green, blue, alpha]
}

/// The samples of a component, and the largest numbers met on the way to them.
pub struct Samples {
    pub all: Field,
    /// Of the coefficients in units, and of the samples between two levels.
    pub largest_coefficient: i64,
    pub largest_between: i64,
}

impl Samples {
    pub fn largest(&self) -> i64 {
        self.all.largest()
    }
}

/// How the coefficients of a band are made up.
#[derive(Clone, Copy)]
enum Texture {
    Silent,
    Flat,
    Sparse,
    Full,
    /// As large everywhere, with signs that come back every four samples: those of the filters are among them, and give the largest sums
    /// that there are.
    Loud,
}

/// A coefficient of the pattern `signs`.
fn loud(level: i64, signs: u64, column: usize, row: usize) -> i64 {
    let is_negative = (signs >> (column % 4) ^ signs >> (4 + row % 4)) & 1 == 1;
    if is_negative { -level } else { level }
}

/// A made-up picture: its shape, and the coefficients of each band of each component.
pub struct Picture {
    pub shape: Shape,
    pub bands: Vec<Vec<Field>>,
    /// What the squares of 8 x 8 samples that the edges of a band go through hold past them.
    pub past_the_edges: i16,
}

impl Picture {
    /// A picture of any kind, with coefficients up to `most`.
    pub fn new(dice: &mut Dice, [width, height]: [usize; 2], levels: usize, most: i64) -> Picture {
        let (components, lossless) = (1 + dice.below(4), dice.one_in(2));
        let mut step = || {
            if lossless {
                1.0
            } else {
                0.004 * 1.7f64.powi(dice.below(13) as i32)
            }
        };
        let steps = (0..=3 * levels).map(|_| step()).collect();
        let shape = Shape {
            width,
            height,
            components,
            has_colour_transform: components >= 3 && !dice.one_in(4),
            lossless,
            levels,
            steps,
        };
        let is_loud = dice.one_in(2);
        let mut bands = Vec::new();
        for _ in 0..components {
            // some have nothing at all in every other stripe of so many columns, or rows: silence, next to something
            let (has_stripes, is_across) = (dice.one_in(3), dice.one_in(2));
            let stripe = if dice.one_in(2) {
                16 * (1 + dice.below(16))
            } else {
                20 + dice.below(300)
            };
            let mut band = |number: usize| {
                let (resolution, kind) = band_of(number);
                let halvings = if number == 0 { levels } else { levels - resolution + 1 };
                let samples = |side: usize, is_high: usize| match halvings {
                    0 => side,
                    _ => (side.div_ceil(1 << (halvings - 1)) + 1 - is_high) / 2,
                };
                let mut field = Field::new(samples(width, kind & 1), samples(height, kind >> 1));
                let across = field.width.max(1);
                let textures = [Texture::Silent, Texture::Flat, Texture::Sparse, Texture::Full, Texture::Full];
                let texture = if is_loud && dice.one_in(2) {
                    Texture::Loud
                } else {
                    dice.of(&textures)
                };
                let any = |dice: &mut Dice| dice.below(2 * most as usize + 1) as i64 - most;
                let (level, signs) = (any(dice), dice.bits());
                for (n, value) in field.values.iter_mut().enumerate() {
                    let (column, row) = (n % across, n / across);
                    *value = match texture {
                        Texture::Silent => 0,
                        Texture::Flat => level,
                        Texture::Sparse => {
                            if dice.one_in(60) {
                                any(dice)
                            } else {
                                0
                            }
                        }
                        Texture::Full => any(dice),
                        Texture::Loud => loud(level, signs, column, row),
                    };
                    let in_picture = (if is_across { column } else { row }) << halvings;
                    if has_stripes && in_picture / stripe % 2 == 1 {
                        *value = 0;
                    }
                    if lossless {
                        // whole numbers, in halves
                        *value &= !1;
                    }
                }
                field
            };
            bands.push((0..=3 * levels).map(&mut band).collect());
        }
        Picture {
            shape,
            bands,
            past_the_edges: 0,
        }
    }

    /// Makes a coefficient of band `n` worth `units[n]` units, and gives each what `of` says, in units: of a component, of a band, in a
    /// column, in a row.
    pub fn fill(&mut self, units: &[f64], of: impl Fn(usize, usize, usize, usize) -> i64) {
        let Shape { lossless, steps, .. } = &mut self.shape;
        for ((number, step), units) in steps.iter_mut().enumerate().zip(units).filter(|_| !*lossless) {
            *step = 2.0 * units / UNIT / GAINS[band_of(number).1];
        }
        for (component, bands) in self.bands.iter_mut().enumerate() {
            for (number, band) in bands.iter_mut().enumerate() {
                for (n, value) in band.values.iter_mut().enumerate() {
                    let asked = of(component, number, n % band.width, n / band.width);
                    *value = if *lossless {
                        // whole numbers, in halves
                        2 * asked.clamp(-16383, 16383)
                    } else {
                        (asked as f64 / units[number]).round().clamp(-32767.0, 32767.0) as i64
                    };
                }
            }
        }
    }

    /// Takes away all that some of the tiles hold: in a band, or in the four of a level.
    pub fn silence_tiles(&mut self, dice: &mut Dice) {
        for bands in &mut self.bands {
            // by tile, one bit each
            let mut of_level = dice.bits() & dice.bits();
            for (number, band) in bands.iter_mut().enumerate() {
                if number > 3 && number % 3 == 1 {
                    of_level = dice.bits() & dice.bits();
                }
                let is_silent = of_level | dice.bits();
                for (n, value) in band.values.iter_mut().enumerate() {
                    let tile = n / band.width / 8 * 7 + n % band.width / SIDE;
                    if is_silent >> (tile % 64) & 1 == 1 {
                        *value = 0;
                    }
                }
            }
        }
    }

    /// Tiles that are silent, quiet, as loud as 16 bits hold, or more, in blocks whose bit-planes only tell of the loudest one: what a tile
    /// leaves to the next one matters then. Most pictures have few loud ones: of two that are too much, one that goes unsaid does not show.
    pub fn patchy(dice: &mut Dice, size: [usize; 2], levels: usize) -> Picture {
        let mut picture = Picture::new(dice, size, levels, 0);
        // other ones for each band: the bit-planes say as much as a coefficient is, or up to twice that
        let units: Vec<f64> = (0..=3 * levels).map(|_| 1.0 + dice.below(25) as f64 / 8.0).collect();
        let share = dice.of(&[2, 8, 40]);
        let mut tiles_of = |band: &Field| -> Vec<(i64, u64)> {
            let blocks = band.width / SIDE + 1;
            let rows = band.values.len() / band.width.max(1) / 8 + 1;
            let mut loudness = vec![0; blocks];
            let mut tile = |tile: usize| {
                if (tile / blocks).is_multiple_of(8) {
                    loudness[tile % blocks] = match dice.below(4 * share) {
                        0 | 1 => 8000 + dice.below(8400),
                        2 => 16400 + dice.below(14000),
                        3 => 40000 + dice.below(25000),
                        _ => dice.of(&[0, 150, 150]),
                    };
                }
                let of_block = loudness[tile % blocks];
                let level = dice.of(&[0, 100, of_block, of_block]);
                (level as i64, if dice.one_in(2) { 0 } else { dice.bits() })
            };
            (0..rows * blocks).map(&mut tile).collect()
        };
        let tiles: Vec<Vec<_>> = picture
            .bands
            .iter()
            .map(|bands| bands.iter().map(&mut tiles_of).collect())
            .collect();
        let widths: Vec<usize> = picture.bands[0].iter().map(|band| band.width).collect();
        picture.fill(&units, |component, number, column, row| {
            let (level, signs) = tiles[component][number][row / 8 * (widths[number] / SIDE + 1) + column / SIDE];
            loud(level, signs, column, row)
        });
        picture
    }

    /// How a coefficient of a band becomes units, with what the wavelets will take away from it: `gain`.
    pub fn scale(&self, component: usize, band: usize, gain: f64) -> Scale {
        if self.shape.lossless {
            return Scale { whole: 1, part: 16384 };
        }
        let is_colour = self.shape.has_colour_transform && (component == 1 || component == 2);
        let unit = UNIT * if is_colour { CHROMA } else { 1.0 };
        Scale::new(0.5 * self.shape.steps[band] * unit * gain)
    }

    /// The samples of a component, as they go to the colours.
    pub fn samples(&self, component: usize) -> Samples {
        let Shape { lossless, levels, .. } = self.shape;
        let scaled = |value: i64, band: usize, gain: f64| {
            let scale = self.scale(component, band, gain);
            times(value * i64::from(scale.whole), i64::from(scale.part))
        };
        let mut low = self.bands[component][0].clone();
        let (mut largest_coefficient, mut largest_between) = (0, 0);
        if levels == 0 {
            low.values.iter_mut().for_each(|value| *value = scaled(*value, 0, 1.0));
        }
        for resolution in 1..=levels {
            let [width, height] = [self.shape.width, self.shape.height].map(|side| side.div_ceil(1 << (levels - resolution)));
            let mut all = Field::new(width, height);
            for (n, sample) in all.values.iter_mut().enumerate() {
                let (column, row) = (n % width, n / width);
                let kind = column % 2 + 2 * (row % 2);
                *sample = if kind == 0 && resolution > 1 {
                    let value = low.get(column / 2, row / 2);
                    value
                        + if lossless {
                            0
                        } else {
                            times(value, ((GAINS[0] - 1.0) * 32768.0).round() as i64)
                        }
                } else {
                    let band = if kind == 0 { 0 } else { 3 * resolution - 3 + kind };
                    let value = scaled(self.bands[component][band].get(column / 2, row / 2), band, GAINS[kind]);
                    largest_coefficient = largest_coefficient.max(value.abs());
                    value
                };
            }
            for line in all.values.chunks_mut(width) {
                undo(line, lossless);
            }
            for column in 0..width {
                let mut line: Vec<i64> = all.values.iter().skip(column).step_by(width).copied().collect();
                undo(&mut line, lossless);
                for (value, made) in all.values.iter_mut().skip(column).step_by(width).zip(line) {
                    *value = made;
                }
            }
            low = all;
            if resolution < levels {
                largest_between = largest_between.max(low.largest());
            }
        }
        Samples {
            all: low,
            largest_coefficient,
            largest_between,
        }
    }

    pub fn pixels(&self, samples: &[Samples]) -> Vec<u8> {
        let of_pixel = |n: usize| -> Vec<i64> { samples.iter().map(|samples| samples.all.values[n]).collect() };
        (0..samples[0].all.values.len())
            .flat_map(|n| pixel(&of_pixel(n), self.shape.has_colour_transform, self.shape.lossless))
            .collect()
    }

    /// Lays the picture out, and gives its blocks with their maps, in the order of their places. A silent square of 8 x 8 samples is told
    /// as such, and then full of rubbish; or it is not. A block that has none but silent ones may be missing from the layout.
    pub fn blocks(&self, layout: &mut Layout, dice: &mut Dice) -> (Vec<Cell>, Vec<u64>) {
        layout.shape = self.shape.clone();
        layout.arrange();
        let (mut cells, mut maps) = (Vec::new(), Vec::new());
        for band in self.bands.iter().flatten().filter(|band| !band.values.is_empty()) {
            let height = band.values.len() / band.width;
            for (top, left) in (0..height)
                .step_by(SIDE)
                .flat_map(|top| (0..band.width).step_by(SIDE).map(move |left| (top, left)))
            {
                let (mut cell, mut map, mut largest) = (Cell([0x7A7A; SIDE * SIDE]), 0_u64, 0);
                for square in 0..64 {
                    let (x, y) = (square % 8 * 8, square / 8 * 8);
                    let (mut samples, mut is_silent) = ([[self.past_the_edges; 8]; 8], true);
                    for (row, samples) in samples.iter_mut().enumerate().take_while(|(row, _)| top + y + row < height) {
                        for (column, sample) in samples
                            .iter_mut()
                            .enumerate()
                            .take_while(|(column, _)| left + x + column < band.width)
                        {
                            *sample = band.get(left + x + column, top + y + row) as i16;
                            largest = largest.max(sample.unsigned_abs());
                            is_silent &= *sample == 0;
                        }
                    }
                    if is_silent && !dice.one_in(3) {
                        continue;
                    }
                    map |= 1 << square;
                    for (row, samples) in samples.iter().enumerate() {
                        cell.0[(y + row) * SIDE + x..][..8].copy_from_slice(samples);
                    }
                }
                let planes = (1..14).find(|&planes| u32::from(largest) < 2 << planes).unwrap_or(14);
                if map != 0 || dice.one_in(2) {
                    layout.set_content(cells.len(), Content::new(cells.len(), planes));
                }
                cells.push(cell);
                maps.push(map);
            }
        }
        (cells, maps)
    }
}
