// Ports OpenSeeFace's tracker (tracker.py: Tracker.detect_faces,
// Tracker.landmarks, Tracker.preprocess, Tracker.get_eye_state,
// FeatureExtractor, Feature), from https://github.com/emilianavt/OpenSeeFace.
// Its models (lm_model3, mnv3_detection, mnv3_gaze32_split) come under the
// same licence, with ONNX Runtime's fused convolutions written back as Conv
// and their activation (the weights unchanged). Its notice, as it stands in
// OpenSeeFace's LICENSE (also in NOTICE.md, "OpenSeeFace"):
//
// BSD 2-Clause License
//
// Copyright (c) 2019, Emiliana (https://twitter.com/Emiliana_vt / https://github.com/emilianavt/)
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
// 1. Redistributions of source code must retain the above copyright notice,
//    this list of conditions and the following disclaimer.
//
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.

//! The face as OpenSeeFace tracks it (VSeeFace's tracker): 66 points from
//! a 224×224 crop, the pupils from two 32×32 eye crops, and the
//! expressions measured against the person's own running median, so they
//! settle to their face by themselves. A steadier face than MediaPipe's
//! mesh on a plain webcam; it gives no hands or body (MediaPipe keeps
//! those).

use crate::{
    frame::Frame,
    model::{Model, files},
};
use glam::Vec2;
use tract_onnx::prelude::TractResult;

/// ImageNet's mean and spread, as OpenSeeFace normalises (RGB).
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// OpenSeeFace's 66 points (dlib's 68 without the inner mouth's corners):
/// "right" is the person's.
pub mod point {
    pub const JAW_RIGHT: usize = 0;
    pub const CHIN: usize = 8;
    pub const JAW_LEFT: usize = 16;
    pub const NOSE_TOP: usize = 27;
    pub const NOSE_TIP: usize = 30;
    pub const RIGHT_EYE_OUTER: usize = 36;
    pub const RIGHT_EYE_INNER: usize = 39;
    pub const LEFT_EYE_INNER: usize = 42;
    pub const LEFT_EYE_OUTER: usize = 45;
}

fn logit(p: f32, factor: f32) -> f32 {
    let p = p.clamp(0.000_000_1, 0.999_999_9);
    (p / (1.0 - p)).ln() / factor
}

/// clamp_to_im: inside the picture, whole pixels, and (as the original
/// does) one row lower.
fn clamp(p: Vec2, w: u32, h: u32) -> (i64, i64) {
    let x = p.x.clamp(0.0, w as f32 - 1.0);
    let y = p.y.clamp(0.0, h as f32 - 1.0);
    (x as i64, (y + 1.0) as i64)
}

/// A crop of the picture to `w`×`h` with cv2.resize's linear sampling,
/// normalised, NCHW (`transposed`: NCWH, as the gaze model reads it).
/// `at` maps a crop pixel's centre to the picture.
fn crop(frame: &Frame, w: usize, h: usize, transposed: bool, at: impl Fn(f32, f32) -> Vec2) -> Vec<f32> {
    let mut out = vec![0.0; 3 * w * h];
    for y in 0..h {
        for x in 0..w {
            let p = at(x as f32 + 0.5, y as f32 + 0.5);
            let rgb = frame.sample(p.x, p.y);
            for c in 0..3 {
                let v = (rgb[c] / 255.0 - MEAN[c]) / STD[c];
                let i = if transposed { c * w * h + x * h + y } else { c * w * h + y * w + x };
                out[i] = v;
            }
        }
    }
    out
}

/// One expression as OpenSeeFace measures it: against its median, -1 at
/// the smallest seen, 1 at the largest, the extremes easing back toward
/// the median so that one odd frame does not set them for good.
#[derive(Clone, Debug)]
struct Feature {
    seen: std::collections::VecDeque<f32>,
    median: f32,
    min: Option<f32>,
    max: Option<f32>,
    hard_min: f32,
    hard_max: f32,
    threshold: f32,
    last: f32,
}

impl Feature {
    const ALPHA: f32 = 0.2;
    const HARD: f32 = 0.15;
    const DECAY: f32 = 0.001;
    const WINDOW: usize = 255;

    fn new(threshold: f32) -> Self {
        Self {
            seen: Default::default(),
            median: 0.0,
            min: None,
            max: None,
            hard_min: 0.0,
            hard_max: 0.0,
            threshold,
            last: 0.0,
        }
    }

    fn update(&mut self, x: f32) -> f32 {
        if !x.is_finite() {
            return self.last;
        }
        let new = self.state(x);
        self.last = self.last * Self::ALPHA + new * (1.0 - Self::ALPHA);
        self.last
    }

    fn state(&mut self, x: f32) -> f32 {
        // a running median (OpenSeeFace's remedian, over the last frames)
        if self.seen.len() == Self::WINDOW {
            self.seen.pop_front();
        }
        self.seen.push_back(x);
        let mut sorted: Vec<f32> = self.seen.iter().copied().collect();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        self.median = median;
        let far = |d: f32| d / median.abs().max(1e-6) > self.threshold;
        // a new extreme: past the one seen, or (the first) clearly away from
        // the median
        if x < median && self.min.map_or(far(median - x), |m| x < m) {
            self.min = Some(x);
            self.hard_min = x + Self::HARD * (median - x);
            return -1.0;
        }
        if x > median && self.max.map_or(far(x - median), |m| x > m) {
            self.max = Some(x);
            self.hard_max = x - Self::HARD * (x - median);
            return 1.0;
        }
        // the extremes ease back toward the median; each side works alone
        // (OpenSeeFace waits for both, so a blink showed nothing until the
        // eyes had once opened wide)
        if let Some(min) = &mut self.min
            && *min < self.hard_min
        {
            *min = self.hard_min * Self::DECAY + *min * (1.0 - Self::DECAY);
        }
        if let Some(max) = &mut self.max
            && *max > self.hard_max
        {
            *max = self.hard_max * Self::DECAY + *max * (1.0 - Self::DECAY);
        }
        match (self.min, self.max) {
            (Some(min), _) if x < median => -(1.0 - (x - min) / (median - min).max(1e-6)),
            (_, Some(max)) if x > median => (x - median) / (max - median).max(1e-6),
            _ => 0.0,
        }
    }
}

/// The expressions OpenSeeFace measures (FeatureExtractor), each in about
/// -1..1 around the person's usual.
#[derive(Clone, Debug, Default)]
pub struct Features {
    pub eye_left: f32,
    pub eye_right: f32,
    pub brow_left: f32,
    pub brow_right: f32,
    pub corner_left: f32,
    pub corner_right: f32,
    pub mouth_open: f32,
    pub mouth_wide: f32,
}

#[derive(Clone, Debug)]
struct Extractor {
    eye_l: Feature,
    eye_r: Feature,
    brow_l: Feature,
    brow_r: Feature,
    corner_l: Feature,
    corner_r: Feature,
    open: Feature,
    wide: Feature,
}

impl Default for Extractor {
    fn default() -> Self {
        Self {
            eye_l: Feature::new(0.15),
            eye_r: Feature::new(0.15),
            brow_l: Feature::new(0.15),
            brow_r: Feature::new(0.15),
            corner_l: Feature::new(0.15),
            corner_r: Feature::new(0.15),
            open: Feature::new(0.15),
            wide: Feature::new(0.02),
        }
    }
}

/// The points turned about `a` so that the line from `a` to `b` is level
/// (FeatureExtractor.align_points).
fn align(a: Vec2, b: Vec2, points: &[Vec2]) -> Vec<Vec2> {
    let mut alpha = (b.y - a.y).atan2(b.x - a.x).rem_euclid(std::f32::consts::TAU).to_degrees();
    if alpha >= 90.0 {
        alpha = -(alpha - 180.0);
    }
    if alpha <= -90.0 {
        alpha = -(alpha + 180.0);
    }
    let r = -alpha.to_radians();
    let (s, c) = r.sin_cos();
    points
        .iter()
        .map(|p| a + Vec2::new(c * (p.x - a.x) - s * (p.y - a.y), s * (p.x - a.x) + c * (p.y - a.y)))
        .collect()
}

impl Extractor {
    /// FeatureExtractor.update on the picture's points (its ratios keep
    /// their sign with y down, as with its 3D model's y up).
    fn update(&mut self, p: &[Vec2]) -> Features {
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        let norm_x = mean(&[p[0].x - p[16].x, p[1].x - p[15].x]);
        let norm_y = mean(&[p[27].y - p[28].y, p[28].y - p[29].y, p[29].y - p[30].y]);
        // The ratios that keep their sign divide by the signed nose length; an
        // aperture is a size, so it divides by its length alone: with y down the
        // signed one is negative, and a closing eye would read as opening.
        let size_y = norm_y.abs().max(1e-6);
        let eye = |outer: usize, inner: usize, idx: [usize; 4]| {
            let f = align(p[outer], p[inner], &idx.map(|i| p[i]));
            ((f[0].y + f[1].y) * 0.5 - (f[2].y + f[3].y) * 0.5).abs() / size_y
        };
        let eye_l = eye(42, 45, [43, 44, 47, 46]);
        let eye_r = eye(36, 39, [37, 38, 41, 40]);
        let brow_l = ((p[22].y + p[26].y) * 0.5 - p[27].y) / norm_y;
        let brow_r = ((p[17].y + p[21].y) * 0.5 - p[27].y) / norm_y;
        let upper = mean(&[p[49].y, p[50].y, p[51].y]);
        let corner_l = (upper - p[62].y) / norm_y;
        let corner_r = (upper - p[58].y) / norm_y;
        let open = (mean(&[p[59].y, p[60].y, p[61].y]) - mean(&[p[63].y, p[64].y, p[65].y])).abs() / size_y;
        let wide = (p[58].x - p[62].x).abs() / norm_x.abs().max(1e-6);
        Features {
            eye_left: self.eye_l.update(eye_l),
            eye_right: self.eye_r.update(eye_r),
            brow_left: self.brow_l.update(brow_l),
            brow_right: self.brow_r.update(brow_r),
            corner_left: self.corner_l.update(corner_l),
            corner_right: self.corner_r.update(corner_r),
            mouth_open: self.open.update(open),
            mouth_wide: self.wide.update(wide),
        }
    }
}

#[derive(Clone, Debug)]
pub struct OsfFace {
    /// 66 points, the picture's pixels.
    pub points: Vec<Vec2>,
    pub confidence: f32,
    /// The pupils, [right, left] (the person's), when the gaze model saw
    /// them.
    pub pupils: [Option<Vec2>; 2],
    pub features: Features,
}

pub struct Tracker {
    detector: Model,
    landmarks: Model,
    gaze: Model,
    /// The face's box (x, y, w, h) the next frame starts from.
    face: Option<[f32; 4]>,
    extractor: Extractor,
}

impl Tracker {
    pub fn load() -> TractResult<Self> {
        Ok(Self {
            detector: Model::load(files::OSF_DETECTOR, &[1, 3, 224, 224])?,
            landmarks: Model::load(files::OSF_LANDMARKS, &[1, 3, 224, 224])?,
            gaze: Model::load(files::OSF_GAZE, &[2, 3, 32, 32])?,
            face: None,
            extractor: Extractor::default(),
        })
    }

    /// Tracker.detect_faces: the picture squeezed to 224×224, the strongest
    /// peak of the heat map and its radius.
    fn detect(&self, frame: &Frame) -> TractResult<Option<[f32; 4]>> {
        let (w, h) = (frame.width as f32, frame.height as f32);
        let input = crop(frame, 224, 224, false, |x, y| Vec2::new(x * w / 224.0, y * h / 224.0));
        let out = self.detector.run(input)?;
        let heat = &out[0][..56 * 56];
        let (best, c) = heat
            .iter()
            .enumerate()
            .fold((0, f32::MIN), |b, (i, v)| if *v > b.1 { (i, *v) } else { b });
        if c < 0.6 {
            return Ok(None);
        }
        let r = out[0][56 * 56 + best] * 112.0;
        let (y, x) = ((best / 56) as f32 * 4.0, (best % 56) as f32 * 4.0);
        Ok(Some([
            (x - r) * w / 224.0,
            (y - r) * h / 224.0,
            2.0 * r * w / 224.0,
            2.0 * r * h / 224.0,
        ]))
    }

    pub fn process(&mut self, frame: &Frame) -> TractResult<Option<OsfFace>> {
        let face = match self.face {
            Some(f) => f,
            None => match self.detect(frame)? {
                Some(f) => f,
                None => return Ok(None),
            },
        };
        let Some((confidence, points)) = self.landmarks(frame, face)? else {
            self.face = None;
            return Ok(None);
        };
        let (lo, hi) = points.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
        self.face = Some([lo.x, lo.y, hi.x - lo.x, hi.y - lo.y]);
        let pupils = self.pupils(frame, &points)?;
        let features = self.extractor.update(&points);
        Ok(Some(OsfFace {
            points,
            confidence,
            pupils,
            features,
        }))
    }

    /// Tracker.predict's crop (a tenth wider, an eighth taller) and
    /// Tracker.landmarks: each point's heat map peak, nudged by its offsets.
    fn landmarks(&self, frame: &Frame, [x, y, w, h]: [f32; 4]) -> TractResult<Option<(f32, Vec<Vec2>)>> {
        let (x1, y1) = clamp(Vec2::new(x - (w * 0.1).trunc(), y - (h * 0.125).trunc()), frame.width, frame.height);
        let (x2, y2) = clamp(
            Vec2::new(x + w + (w * 0.1).trunc(), y + h + (h * 0.125).trunc()),
            frame.width,
            frame.height,
        );
        if x2 - x1 < 4 || y2 - y1 < 4 {
            return Ok(None);
        }
        let (sx, sy) = ((x2 - x1) as f32 / 224.0, (y2 - y1) as f32 / 224.0);
        let input = crop(frame, 224, 224, false, |u, v| Vec2::new(x1 as f32 + u * sx, y1 as f32 + v * sy));
        let out = self.landmarks.run(input)?;
        let t = &out[0];
        const CELLS: usize = 28 * 28;
        if t.len() < 198 * CELLS {
            return Ok(None);
        }
        let mut points = Vec::with_capacity(66);
        let mut total = 0.0;
        for k in 0..66 {
            let heat = &t[k * CELLS..(k + 1) * CELLS];
            let (m, conf) = heat
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |b, (i, v)| if *v > b.1 { (i, *v) } else { b });
            total += conf;
            let off_row = 223.0 * logit(t[(66 + k) * CELLS + m], 16.0);
            let off_col = 223.0 * logit(t[(132 + k) * CELLS + m], 16.0);
            let row = y1 as f32 + sy * (223.0 * (m / 28) as f32 / 27.0 + off_row);
            let col = x1 as f32 + sx * (223.0 * (m % 28) as f32 / 27.0 + off_col);
            points.push(Vec2::new(col, row));
        }
        let confidence = total / 66.0;
        Ok((confidence > 0.6 && points.iter().all(|p| p.is_finite())).then_some((confidence, points)))
    }

    /// Tracker.get_eye_state: each eye turned level about its outer corner,
    /// a box 2.8 × 2.4 half-widths around it at 32×32 (the left eye
    /// mirrored), the pupil's heat map peak and offsets, back to the
    /// picture.
    fn pupils(&self, frame: &Frame, p: &[Vec2]) -> TractResult<[Option<Vec2>; 2]> {
        let mut boxes = Vec::new();
        let mut input = Vec::with_capacity(2 * 3 * 32 * 32);
        for (outer, inner, flip) in [(36, 39, false), (42, 45, true)] {
            let (c1, c2) = (p[outer], p[inner]);
            let a = (c2.y - c1.y).atan2(c2.x - c1.x).rem_euclid(std::f32::consts::TAU);
            let (s, c) = a.sin_cos();
            // the inner corner turned level with the outer one
            let level = c1 + Vec2::new(c1.distance(c2), 0.0);
            let center = (c1 + level) * 0.5;
            let radius = c1.distance(level) * 0.5 * Vec2::new(1.4, 1.2);
            let (lo, hi) = (center - radius, center + radius);
            let scale = (hi - lo) / 32.0;
            // a point of the levelled picture back to the picture
            let back = move |q: Vec2| c1 + Vec2::new(c * (q.x - c1.x) - s * (q.y - c1.y), s * (q.x - c1.x) + c * (q.y - c1.y));
            input.extend(crop(frame, 32, 32, true, |u, v| {
                let u = if flip { 32.0 - u } else { u };
                back(lo + Vec2::new(u, v) * scale)
            }));
            boxes.push((lo, scale, flip, back));
        }
        let out = self.gaze.run(input)?;
        let t = &out[0];
        if t.len() < 2 * 3 * 64 {
            return Ok([None, None]);
        }
        let mut pupils = [None, None];
        for (i, (lo, scale, flip, back)) in boxes.into_iter().enumerate() {
            let base = i * 3 * 64;
            let heat = &t[base..base + 64];
            let (m, conf) = heat
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |b, (j, v)| if *v > b.1 { (j, *v) } else { b });
            if conf < 0.2 {
                continue;
            }
            let (gx, gy) = ((m / 8) as f32, (m % 8) as f32);
            let ex = 32.0 * gx / 8.0 + 32.0 * logit(t[base + 64 + m], 8.0);
            let ey = 32.0 * gy / 8.0 + 32.0 * logit(t[base + 128 + m], 8.0);
            let ex = if flip { 32.0 - ex } else { ex };
            let q = back(lo + Vec2::new(ex, ey) * scale);
            pupils[i] = q.is_finite().then_some(q);
        }
        Ok(pupils)
    }

    pub fn reset(&mut self) {
        self.face = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_settles_around_its_median() {
        let mut f = Feature::new(0.15);
        for _ in 0..50 {
            f.update(1.0);
        }
        assert!(f.update(1.0).abs() < 0.05);
        // much smaller than usual: toward -1, larger: toward 1
        for _ in 0..10 {
            f.update(0.5);
        }
        assert!(f.last < -0.8);
        for _ in 0..10 {
            f.update(1.6);
        }
        assert!(f.last > 0.8);
    }

    #[test]
    fn aligning_levels_the_line() {
        let pts = align(Vec2::ZERO, Vec2::new(1.0, 1.0), &[Vec2::new(1.0, 1.0)]);
        assert!(pts[0].y.abs() < 1e-5 && (pts[0].x - 2f32.sqrt()).abs() < 1e-5);
    }
}
