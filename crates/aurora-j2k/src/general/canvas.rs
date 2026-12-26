//! The pixels: where the rows of the tiles go, then the mips and what the alpha holds.

use super::packets::USED;
use super::wide::wide;
use crate::picture::{Alpha, Mip};
use std::ops::Range;

/// The RGBA8 pixels of a picture that is being made.
pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    /// Components in use, 1 to 4.
    pub used: usize,
    pub pixels: &'a mut [u8],
}

impl Canvas<'_> {
    fn row(&mut self, columns: &Range<usize>, row: usize) -> &mut [u8] {
        &mut self.pixels[4 * (row * self.width + columns.start)..4 * (row * self.width + columns.end)]
    }

    pub fn fill(&mut self, columns: Range<usize>, rows: Range<usize>, pixel: [u8; 4]) {
        for row in rows {
            for to in self.row(&columns, row).as_chunks_mut().0 {
                *to = pixel;
            }
        }
    }

    /// Writes some columns of a row, of components that all have the size of the picture.
    pub fn join(&mut self, columns: &Range<usize>, row: usize, components: [&[u8]; USED]) {
        let used = self.used;
        join(components, used, self.row(columns, row));
    }

    /// Writes some columns of row `row` of one component, whose picture has a size of its own: pixel (X, Y) takes its sample
    /// (X * w / width, Y * h / height).
    pub fn stretch(&mut self, component: usize, columns: &Range<usize>, row: usize, (width, height): (usize, usize), samples: &[u8]) {
        let channels = match (self.used, component) {
            (1 | 2, 0) => 0..3,
            (2, 1) => 3..4,
            _ => component..component + 1,
        };
        let first = |sample: usize, count: usize, pixels: usize| (sample * pixels).div_ceil(count);
        let own = first(columns.start, width, self.width)..first(columns.end, width, self.width);
        for y in first(row, height, self.height)..first(row + 1, height, self.height) {
            let whole = self.width;
            for (x, pixel) in own.clone().zip(self.row(&own, y).as_chunks_mut::<4>().0) {
                pixel[channels.clone()].fill(samples[x * width / whole - columns.start]);
            }
        }
    }
}

wide! {
    /// Bytes of one to four components to pixels: one or two are grey, and alpha.
    fn join(components: [&[u8]; USED], used: usize, out: &mut [u8]) {
        let [first, second, third, fourth] = components;
        let pixels = out.as_chunks_mut::<4>().0.iter_mut();
        match used {
            1 => {
                for (pixel, &grey) in pixels.zip(first) {
                    *pixel = [grey, grey, grey, 255];
                }
            }
            2 => {
                for ((pixel, &grey), &alpha) in pixels.zip(first).zip(second) {
                    *pixel = [grey, grey, grey, alpha];
                }
            }
            3 => {
                for (((pixel, &red), &green), &blue) in pixels.zip(first).zip(second).zip(third) {
                    *pixel = [red, green, blue, 255];
                }
            }
            _ => {
                for ((((pixel, &red), &green), &blue), &alpha) in pixels.zip(first).zip(second).zip(third).zip(fourth) {
                    *pixel = [red, green, blue, alpha];
                }
            }
        }
    }
}

/// Makes the mips under the first level of `pixels`.
pub fn make_mips(levels: &[Mip], pixels: &mut [u8]) {
    for pair in levels.windows(2) {
        let (from, to) = pixels.split_at_mut(pair[1].start);
        halve(&from[pair[0].start..], pair[0].width, pair[0].height, &mut to[..pair[1].bytes()]);
    }
}

wide! {
    /// The level under one of `width` x `height` pixels: each of its pixels is the mean of four, a side of 1 taken twice.
    fn halve(from: &[u8], width: usize, height: usize, out: &mut [u8]) {
        let mean = |sum: u16| ((sum + 2) >> 2) as u8;
        for (y, row) in out.chunks_exact_mut(4 * (width / 2).max(1)).enumerate() {
            let above = &from[8 * y * width..][..4 * width];
            let below = &from[4 * width * if height == 1 { 0 } else { 2 * y + 1 }..][..4 * width];
            if width == 1 {
                for (out, (&above, &below)) in row.iter_mut().zip(above.iter().zip(below)) {
                    *out = mean(2 * u16::from(above) + 2 * u16::from(below));
                }
            }
            // two pixels of each row; none when the row has only one
            let pairs = above.as_chunks::<8>().0.iter().zip(below.as_chunks::<8>().0);
            for (out, (above, below)) in row.as_chunks_mut::<4>().0.iter_mut().zip(pairs) {
                for channel in 0..4 {
                    let sum = |row: &[u8; 8]| u16::from(row[channel]) + u16::from(row[channel + 4]);
                    out[channel] = mean(sum(above) + sum(below));
                }
            }
        }
    }
}

/// What the alphas of some pixels are.
pub fn alpha(pixels: &[u8]) -> Alpha {
    let mut alpha = Alpha {
        clear: 0,
        partial: 0,
        texels: pixels.len() / 4,
        full: true,
    };
    count_alpha(pixels, &mut alpha);
    alpha
}

wide! {
    fn count_alpha(pixels: &[u8], alpha: &mut Alpha) {
        // few enough at a time for 32 bits, whose lanes are twice as many as those of a `usize`
        for some in pixels.chunks(4 * 4096) {
            let (mut clear, mut partial, mut solid) = (0u32, 0u32, 0u32);
            let some = some.as_chunks::<4>().0;
            for &[.., value] in some {
                clear += u32::from(value < 250);
                partial += u32::from((13..=242).contains(&value));
                solid += u32::from(value == 255);
            }
            alpha.clear += clear as usize;
            alpha.partial += partial as usize;
            alpha.full &= solid as usize == some.len();
        }
    }
}
