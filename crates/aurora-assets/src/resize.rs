// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/) and from the pnj2k crate, which they call:
//   [Alchemy] llimagej2crs/alimagej2crs.cpp, llimagej2crs/alimagej2crs.h
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
//   pnj2k 0.3.0 (https://github.com/AlchemyViewer/pnj2k), `encode::resize`
//     Copyright (c) 2026 Rye
//     MIT OR Apache-2.0, used here under Apache-2.0
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Pixels brought to another size by what they hold, as the Alchemy viewer
//! resizes an upload (`ALImageJ2CRS::resizeImpl`,
//! llimagej2crs/alimagej2crs.cpp, which hands it to pnj2k): colour is averaged
//! in linear light, which keeps the brightness of a resized picture; the vectors
//! of a normal map come out with the length of one; packed data are averaged as
//! they are. Alpha is averaged as it is in all three, and weighs nothing in the
//! others. What it gives was compared with what pnj2k gives.
//!
//! Along each side, a smaller picture takes the average of the pixels each of
//! its own covers, the two at the ends for their share; a larger one goes in a
//! straight line between the two around each of its own.

use crate::j2k::TextureContent;
use std::sync::LazyLock;

/// What the samples of the new side take from those of the old one: `per` in a
/// row, from `first` on.
struct Side {
    per: usize,
    first: Vec<usize>,
    weights: Vec<f32>,
}

impl Side {
    fn new(from: usize, to: usize) -> Side {
        let ratio = from as f64 / to as f64;
        let per = (if from > to { ratio.ceil() as usize + 1 } else { 2 }).min(from);
        let mut side = Side {
            per,
            first: Vec::with_capacity(to),
            weights: Vec::with_capacity(to * per),
        };
        for i in 0..to {
            let start = i as f64 * ratio;
            // in a larger picture, the place of its middle among the old ones
            let middle = (start + ratio / 2.0 - 0.5).clamp(0.0, (from - 1) as f64);
            let first = (if from > to { start } else { middle } as usize).min(from - per);
            side.first.push(first);
            side.weights.extend((first..first + per).map(|j| {
                let j = j as f64;
                let share = if from > to {
                    ((j + 1.0).min(start + ratio) - j.max(start)) / ratio
                } else {
                    1.0 - (j - middle).abs()
                };
                share.max(0.0) as f32
            }));
        }
        side
    }

    fn weights(&self, i: usize) -> &[f32] {
        &self.weights[i * self.per..(i + 1) * self.per]
    }
}

/// The two ways between a byte of colour and linear light (sRGB).
struct Light {
    linear: [f32; 256],
    /// From where on each byte is the nearest one.
    from: [f32; 257],
    /// The byte at the start of each cell; a cell holds one change at most.
    cells: [u8; CELLS + 1],
}

const CELLS: usize = 4096;

static LIGHT: LazyLock<Light> = LazyLock::new(|| {
    let linear = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let from: [f32; 257] = std::array::from_fn(|v| match v {
        0 => 0.0,
        256 => f32::INFINITY,
        _ => linear((v as f64 - 0.5) / 255.0) as f32,
    });
    Light {
        linear: std::array::from_fn(|v| linear(v as f64 / 255.0) as f32),
        from,
        cells: std::array::from_fn(|c| {
            let start = c as f32 / CELLS as f32;
            (from.partition_point(|&f| f <= start) - 1) as u8
        }),
    }
});

impl Light {
    fn byte(&self, v: f32) -> u8 {
        let guess = self.cells[(v * CELLS as f32) as usize % (CELLS + 1)];
        guess + u8::from(v >= self.from[usize::from(guess) + 1])
    }
}

/// `data`, `k` bytes a pixel (3 or 4) in rows of `width`, at `(to_w, to_h)`.
/// None when `data` is not that large, or a side is nothing.
pub(crate) fn resize(
    data: &[u8],
    (width, height): (u32, u32),
    k: usize,
    (to_w, to_h): (u32, u32),
    content: TextureContent,
) -> Option<Vec<u8>> {
    let (w, h, to_w, to_h) = (width as usize, height as usize, to_w as usize, to_h as usize);
    if !matches!(k, 3 | 4) || w == 0 || h == 0 || to_w == 0 || to_h == 0 || data.len() < w.checked_mul(h)?.checked_mul(k)? {
        return None;
    }
    let light = &*LIGHT;
    let as_it_is: [f32; 256] = std::array::from_fn(|v| v as f32 / 255.0);
    let tables = [
        if content == TextureContent::Colour {
            &light.linear
        } else {
            &as_it_is
        },
        &as_it_is,
    ];
    let (across, down) = (Side::new(w, to_w), Side::new(h, to_h));
    // the last rows of the old picture at the new width: a new row takes
    // `down.per` of them, and never goes back
    let mut rows = vec![0f32; down.per * to_w * k];
    let mut next = 0;
    let mut wide = vec![0f32; w * k];
    let mut sum = vec![0f32; to_w * k];
    let mut out = Vec::with_capacity(to_w * to_h * k);
    for y in 0..to_h {
        let first = down.first[y];
        next = next.max(first);
        while next < first + down.per {
            for (to, from) in wide.chunks_exact_mut(k).zip(data[next * w * k..].chunks_exact(k)) {
                for (c, (to, &from)) in to.iter_mut().zip(from).enumerate() {
                    *to = tables[usize::from(c == 3)][usize::from(from)];
                }
            }
            let row = &mut rows[(next % down.per) * to_w * k..][..to_w * k];
            for (x, to) in row.chunks_exact_mut(k).enumerate() {
                let from = &wide[across.first[x] * k..];
                to.fill(0.0);
                for (from, &weight) in from.chunks_exact(k).zip(across.weights(x)) {
                    for (to, &from) in to.iter_mut().zip(from) {
                        *to += from * weight;
                    }
                }
            }
            next += 1;
        }
        sum.fill(0.0);
        for (j, &weight) in down.weights(y).iter().enumerate().filter(|(_, weight)| **weight > 0.0) {
            let row = &rows[((first + j) % down.per) * to_w * k..][..to_w * k];
            for (sum, &row) in sum.iter_mut().zip(row) {
                *sum += row * weight;
            }
        }
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        match content {
            TextureContent::Colour => {
                for pixel in sum.chunks_exact(k) {
                    out.extend(pixel[..3].iter().map(|&v| light.byte(v)));
                    out.extend(pixel[3..].iter().map(|&v| byte(v)));
                }
            }
            TextureContent::Data => out.extend(sum.iter().map(|&v| byte(v))),
            TextureContent::Normal => {
                for pixel in sum.chunks_exact(k) {
                    let n = [0, 1, 2].map(|c| 2.0 * pixel[c] - 1.0);
                    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    // (opposite vectors: straight up)
                    let n = if length > 1e-6 { n.map(|v| v / length) } else { [0.0, 0.0, 1.0] };
                    out.extend(n.map(|v| byte(v / 2.0 + 0.5)));
                    out.extend(pixel[3..].iter().map(|&v| byte(v)));
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The middle row of a picture of columns, 4 rows high, at another width.
    fn columns(from: usize, to: usize, content: TextureContent, column: impl Fn(usize) -> [u8; 4], k: usize) -> Vec<Vec<u8>> {
        let row: Vec<u8> = (0..from).flat_map(|x| column(x)[..k].to_vec()).collect();
        let out = resize(&row.repeat(4), (from as u32, 4), k, (to as u32, 4), content).expect("resized");
        assert_eq!(out.len(), to * 4 * k);
        out[to * k..2 * to * k].chunks(k).map(<[u8]>::to_vec).collect()
    }

    /// Where one bright column went.
    fn bright(from: usize, to: usize) -> Vec<(usize, u8)> {
        let out = columns(from, to, TextureContent::Data, |x| [if x == from / 2 { 255 } else { 0 }; 4], 3);
        out.iter().enumerate().filter(|(_, p)| p[0] > 0).map(|(i, p)| (i, p[0])).collect()
    }

    #[test]
    fn a_smaller_picture_averages_what_each_pixel_covers() {
        assert_eq!(bright(64, 32), [(16, 128)]);
        assert_eq!(bright(64, 16), [(8, 64)]);
        // 1.5625 old pixels in a new one
        assert_eq!(bright(100, 64), [(32, 163)]);
        assert_eq!(bright(90, 64), [(32, 181)]);
        assert_eq!(bright(2, 1), [(0, 128)]);
    }

    #[test]
    fn a_larger_picture_goes_straight_from_one_pixel_to_the_next() {
        assert_eq!(bright(100, 128), [(63, 28), (64, 227), (65, 84)]);
        assert_eq!(bright(72, 128), [(63, 56), (64, 199), (65, 167), (66, 24)]);
        assert_eq!(bright(1, 4), [(0, 255), (1, 255), (2, 255), (3, 255)]);
    }

    #[test]
    fn each_content_is_averaged_its_own_way() {
        let halves = |a: [u8; 4], b: [u8; 4], content, k| columns(64, 32, content, |x| if x % 2 == 0 { a } else { b }, k)[10].clone();
        let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 64]);
        // colour in linear light, and alpha as it is, which weighs nothing
        assert_eq!(halves(red, green, TextureContent::Colour, 4), [188, 188, 0, 160]);
        assert_eq!(halves(red, green, TextureContent::Data, 4), [128, 128, 0, 160]);
        // a vector keeps its length
        assert_eq!(
            halves([255, 128, 128, 9], [128, 255, 128, 9], TextureContent::Normal, 4),
            [218, 218, 128, 9]
        );
        assert_eq!(
            halves([200, 128, 230, 0], [56, 128, 230, 0], TextureContent::Normal, 3),
            [128, 128, 255]
        );
    }

    #[test]
    fn a_plain_picture_stays_as_it_is() {
        for content in [TextureContent::Colour, TextureContent::Data] {
            for v in 0..=255u8 {
                let data = [v; 4 * 9 * 7];
                for to in [(3, 2), (9, 7), (16, 8), (1, 1)] {
                    let out = resize(&data, (9, 7), 4, to, content).expect("resized");
                    assert!(
                        out.len() == (to.0 * to.1 * 4) as usize && out.iter().all(|&o| o == v),
                        "{v} at {to:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_not_a_picture_is_refused() {
        let resize = |data: &[u8], from, k, to| resize(data, from, k, to, TextureContent::Data);
        assert!(resize(&[0; 11], (2, 2), 3, (4, 4)).is_none());
        assert!(resize(&[0; 12], (2, 2), 2, (4, 4)).is_none());
        assert!(resize(&[0; 12], (0, 2), 3, (4, 4)).is_none() && resize(&[0; 12], (2, 2), 3, (4, 0)).is_none());
        assert!(resize(&[], (u32::MAX, u32::MAX), 4, (4, 4)).is_none());
    }
}
