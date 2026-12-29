//! A media plugin's picture as the renderer takes it: opaque RGBA rows, the
//! top one first, at the size the face shows.
//!
//! Most plugins draw at the size they are asked for, in BGRA. The GStreamer
//! one (Linux) does neither: its pixels are RGBA, and its picture has sides
//! of its own (`gstreamer_side`, aurora-media/src/media.rs), so it is scaled
//! here to the size of the media. Alchemy's rewritten plugin has GStreamer
//! scale it; the plugins pack builds the plugin of the Second Life viewer
//! and Firestorm, which cannot.

use crate::frame_par::{self, Grain};
use aurora_media::Frame;

/// Rows of a scaled picture a thread takes at a time: about 4 µs each at
/// 1280 pixels wide (2.9 ms for the 1280 x 720 picture on one thread).
const ROWS: Grain = Grain { chunk: 4, per_helper: 16 };

/// Copy pixels, opaque. `rgba` is the plugin's order ([`Frame::rgba`]).
pub fn copy_row(src: &[u8], dst: &mut [u8], rgba: bool) {
    let (red, blue) = if rgba { (0, 2) } else { (2, 0) };
    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
        *d = [s[red], s[1], s[blue], 255];
    }
}

/// Whether the plugin's picture has another size than the media.
pub fn is_scaled(frame: &Frame<'_>) -> bool {
    (frame.shown_width, frame.shown_height) != (frame.media_width, frame.media_height)
}

/// The whole picture scaled to the media's size, into `out`; false when the
/// shared buffer is too short for the sizes the plugin gave.
pub fn scale(frame: &Frame<'_>, out: &mut Vec<u8>) -> bool {
    let (width, height) = (frame.media_width as usize, frame.media_height as usize);
    let (shown_width, shown_height) = (frame.shown_width as usize, frame.shown_height as usize);
    let stride = frame.texture_width as usize * 4;
    if width == 0 || height == 0 || shown_width == 0 || shown_height == 0 {
        return false;
    }
    if stride < width * 4 || frame.data.len() < (height - 1) * stride + width * 4 {
        return false;
    }
    let (across, down) = (steps(width, shown_width), steps(height, shown_height));
    // a row of the plugin's picture, counted from the top of the media
    let source = |row: usize| {
        let row = if frame.bottom_up { height - 1 - row } else { row };
        frame.data[row * stride..][..width * 4].as_chunks::<4>().0
    };
    let row_len = shown_width * 4;
    out.resize(row_len * shown_height, 0);
    let mut rows: Vec<(Step, &mut [u8])> = down.into_iter().zip(out.chunks_exact_mut(row_len)).collect();
    frame_par::for_each_mut(&mut rows, ROWS, |(step, dst)| {
        let (first, next) = (source(step.first), source(step.next));
        let blended: Vec<u32> = first.iter().zip(next).map(|(a, b)| blend(*a, *b, step.weight)).collect();
        for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
            let pixel = blend(blended[s.first].to_le_bytes(), blended[s.next].to_le_bytes(), s.weight);
            copy_row(&pixel.to_le_bytes(), d, frame.rgba);
        }
    });
    true
}

/// Where a shown pixel falls in the plugin's picture: between two pixels,
/// `weight` / 256 of the way to the second.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Step {
    first: usize,
    next: usize,
    weight: u32,
}

/// The step of each of the `shown` pixels over `drawn` ones, centre to
/// centre. The plugin draws between half and twice the size shown, so two
/// neighbours are enough to leave no pixel out.
fn steps(drawn: usize, shown: usize) -> Vec<Step> {
    let last = drawn - 1;
    (0..shown)
        .map(|i| {
            let at = ((2 * i + 1) * drawn * 128 / shown).saturating_sub(128).min(last * 256);
            Step {
                first: at / 256,
                next: (at / 256 + 1).min(last),
                weight: (at % 256) as u32,
            }
        })
        .collect()
}

/// `weight` / 256 of the way from `a` to `b`, on the four channels at once.
fn blend(a: [u8; 4], b: [u8; 4], weight: u32) -> u32 {
    const EVEN: u32 = 0x00ff_00ff;
    let (a, b, keep) = (u32::from_le_bytes(a), u32::from_le_bytes(b), 256 - weight);
    let even = ((a & EVEN) * keep + (b & EVEN) * weight) >> 8;
    let odd = ((a >> 8) & EVEN) * keep + ((b >> 8) & EVEN) * weight;
    (even & EVEN) | (odd & !EVEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const WHITE: [u8; 4] = [255; 4];

    /// A picture of `width` x `height` RGBA pixels, bottom row first as the
    /// GStreamer plugin sends it, whose quarters are red and green at the
    /// top, blue and white at the bottom.
    fn quarters(width: usize, height: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for row in 0..height {
            for x in 0..width {
                let (top, left) = (row >= height / 2, x < width / 2);
                data.extend(match (top, left) {
                    (true, true) => RED,
                    (true, false) => GREEN,
                    (false, true) => BLUE,
                    (false, false) => WHITE,
                });
            }
        }
        data
    }

    fn frame(data: &[u8], drawn: (u32, u32), shown: (u32, u32)) -> Frame<'_> {
        Frame {
            media_width: drawn.0,
            media_height: drawn.1,
            shown_width: shown.0,
            shown_height: shown.1,
            texture_width: drawn.0,
            texture_height: drawn.1,
            bottom_up: true,
            rgba: true,
            data,
        }
    }

    fn pixel(out: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        [out[at], out[at + 1], out[at + 2], out[at + 3]]
    }

    #[test]
    fn red_and_blue_follow_the_plugins_order() {
        let mut out = [0; 8];
        copy_row(&[1, 2, 3, 0, 4, 5, 6, 0], &mut out, true);
        assert_eq!(out, [1, 2, 3, 255, 4, 5, 6, 255]);
        copy_row(&[1, 2, 3, 0, 4, 5, 6, 0], &mut out, false);
        assert_eq!(out, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn the_whole_picture_fits_the_size_of_the_media() {
        let data = quarters(1024, 1024);
        for (w, h) in [(1280, 720), (1920, 1080), (1024, 576), (800, 600), (513, 2047)] {
            let mut out = Vec::new();
            let f = frame(&data, (1024, 1024), (w, h));
            assert!(is_scaled(&f));
            assert!(scale(&f, &mut out));
            assert_eq!(out.len(), (w * h * 4) as usize);
            // the four corners and the middle of each quarter
            assert_eq!(pixel(&out, w, 0, 0), RED, "{w} x {h}");
            assert_eq!(pixel(&out, w, w - 1, 0), GREEN, "{w} x {h}");
            assert_eq!(pixel(&out, w, 0, h - 1), BLUE, "{w} x {h}");
            assert_eq!(pixel(&out, w, w - 1, h - 1), WHITE, "{w} x {h}");
            assert_eq!(pixel(&out, w, w / 4, h / 4), RED, "{w} x {h}");
            assert_eq!(pixel(&out, w, w * 3 / 4, h * 3 / 4), WHITE, "{w} x {h}");
        }
    }

    #[test]
    fn a_picture_of_the_same_size_is_left_alone() {
        let data = quarters(4, 4);
        let f = frame(&data, (4, 4), (4, 4));
        assert!(!is_scaled(&f));
        let mut out = Vec::new();
        assert!(scale(&f, &mut out));
        // (top row first)
        let expected: Vec<u8> = data.chunks(16).rev().flatten().copied().collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn a_buffer_shorter_than_its_sizes_is_refused() {
        let data = quarters(4, 4);
        let mut out = Vec::new();
        assert!(!scale(&frame(&data, (8, 4), (6, 3)), &mut out));
        assert!(!scale(&frame(&data, (4, 8), (3, 6)), &mut out));
        assert!(!scale(&frame(&data, (0, 4), (3, 3)), &mut out));
        assert!(!scale(&frame(&data, (4, 4), (0, 3)), &mut out));
    }

    #[test]
    fn steps_stay_inside_the_picture_and_cover_it() {
        for (drawn, shown) in [(1024, 1280), (1024, 1920), (1024, 2047), (1024, 720), (1024, 513), (1, 1), (2, 3)] {
            let steps = steps(drawn, shown);
            assert_eq!(steps.len(), shown);
            assert!(steps.iter().all(|s| s.first < drawn && s.next < drawn && s.weight < 256));
            assert!(steps.windows(2).all(|w| w[0].first <= w[1].first && w[1].first - w[0].first <= 2));
            assert_eq!(steps[0].first, 0);
            assert!(steps[shown - 1].next == drawn - 1);
        }
        // half way: an equal share of both neighbours
        assert_eq!(
            steps(2, 1),
            [Step {
                first: 0,
                next: 1,
                weight: 128
            }]
        );
    }

    #[test]
    fn blending_keeps_the_channels_apart() {
        assert_eq!(blend([255; 4], [255; 4], 77).to_le_bytes(), [255; 4]);
        assert_eq!(blend([1, 2, 3, 4], [200; 4], 0).to_le_bytes(), [1, 2, 3, 4]);
        assert_eq!(blend([0, 255, 0, 255], [255, 0, 255, 0], 128).to_le_bytes(), [127; 4]);
    }
}
