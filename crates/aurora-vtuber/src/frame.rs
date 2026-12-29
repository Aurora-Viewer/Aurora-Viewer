//! One picture from the camera, RGB, top row first.

use std::time::Instant;

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// width × height × 3 bytes, R G B.
    pub rgb: Vec<u8>,
    /// Counts the pictures of one capture, from 1.
    pub sequence: u64,
    pub at: Instant,
}

impl Frame {
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Option<Self> {
        (width > 0 && height > 0 && rgb.len() == width as usize * height as usize * 3).then(|| Self {
            width,
            height,
            rgb,
            sequence: 0,
            at: Instant::now(),
        })
    }

    /// Left and right swapped: the picture a mirror would show.
    pub fn mirror(&mut self) {
        let row = self.width as usize * 3;
        for line in self.rgb.chunks_exact_mut(row) {
            let pixels = line.len() / 3;
            for x in 0..pixels / 2 {
                let (a, b) = (x * 3, (pixels - 1 - x) * 3);
                for c in 0..3 {
                    line.swap(a + c, b + c);
                }
            }
        }
    }

    /// The colour at a point of the picture (pixel centres at k + 0.5),
    /// bilinear, black outside: MediaPipe's ImageToTensor pads with zeros.
    #[inline]
    pub fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let (w, h) = (i64::from(self.width), i64::from(self.height));
        let mut out = [0.0; 3];
        for (dy, wy) in [(0, 1.0 - ty), (1, ty)] {
            let yy = y0 + dy;
            if wy == 0.0 || yy < 0 || yy >= h {
                continue;
            }
            for (dx, wx) in [(0, 1.0 - tx), (1, tx)] {
                let xx = x0 + dx;
                if wx == 0.0 || xx < 0 || xx >= w {
                    continue;
                }
                let i = ((yy * w + xx) * 3) as usize;
                let k = wx * wy;
                for (c, o) in out.iter_mut().enumerate() {
                    *o += k * f32::from(self.rgb[i + c]);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirror_swaps_left_and_right() {
        let mut f = Frame::new(3, 1, vec![1, 1, 1, 2, 2, 2, 3, 3, 3]).expect("frame");
        f.mirror();
        assert_eq!(f.rgb, vec![3, 3, 3, 2, 2, 2, 1, 1, 1]);
    }

    #[test]
    fn sampling_a_pixel_centre_gives_that_pixel_and_outside_is_black() {
        let f = Frame::new(2, 1, vec![10, 20, 30, 50, 60, 70]).expect("frame");
        assert_eq!(f.sample(0.5, 0.5), [10.0, 20.0, 30.0]);
        assert_eq!(f.sample(1.0, 0.5), [30.0, 40.0, 50.0]);
        assert_eq!(f.sample(-5.0, 0.5), [0.0; 3]);
    }
}
