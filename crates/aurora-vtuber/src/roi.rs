//! A rotated square region of the picture, and the crop a model reads from
//! it. Follows MediaPipe's NormalizedRect conventions (rotation clockwise in
//! the picture, whose y points down; RectTransformationCalculator,
//! ImageToTensorCalculator), in pixels.

use crate::frame::Frame;
use glam::{Vec2, Vec3};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roi {
    /// Centre, pixels.
    pub center: Vec2,
    /// Side of the square, pixels.
    pub size: f32,
    /// Radians, clockwise on the picture.
    pub angle: f32,
}

/// Wrapped to [-π, π).
pub fn normalize(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// The rotation that brings the line from `a` to `b` to `target` radians
/// (MediaPipe's DetectionsToRectsCalculator::ComputeRotation).
pub fn rotation(a: Vec2, b: Vec2, target: f32) -> f32 {
    normalize(target - (-(b.y - a.y)).atan2(b.x - a.x))
}

impl Roi {
    /// The whole picture, letterboxed into a square.
    pub fn whole(frame: &Frame) -> Self {
        Self {
            center: Vec2::new(frame.width as f32, frame.height as f32) * 0.5,
            size: frame.width.max(frame.height) as f32,
            angle: 0.0,
        }
    }

    fn axes(&self) -> (Vec2, Vec2) {
        let (s, c) = self.angle.sin_cos();
        (Vec2::new(c, s), Vec2::new(-s, c))
    }

    /// A point of the crop, as fractions of its side (0..1, from its top
    /// left), to the picture.
    pub fn to_image(&self, u: f32, v: f32) -> Vec2 {
        let (x, y) = self.axes();
        self.center + x * ((u - 0.5) * self.size) + y * ((v - 0.5) * self.size)
    }

    /// A landmark the model gives in the crop's pixels (`side` wide, z on
    /// x's scale) to the picture's pixels.
    pub fn landmark(&self, p: Vec3, side: f32) -> Vec3 {
        let xy = self.to_image(p.x / side, p.y / side);
        xy.extend(p.z / side * self.size)
    }

    /// A metric point the model gives in the crop's axes, turned back to
    /// the picture's (WorldLandmarkProjectionCalculator).
    pub fn unrotate(&self, p: Vec3) -> Vec3 {
        let (x, y) = self.axes();
        (x * p.x + y * p.y).extend(p.z)
    }

    /// The crop, `side`×`side`, NHWC, each channel from `low` (black) to
    /// `high` (white).
    pub fn crop(&self, frame: &Frame, side: usize, low: f32, high: f32) -> Vec<f32> {
        let mut out = Vec::with_capacity(side * side * 3);
        let k = (high - low) / 255.0;
        let (ax, ay) = self.axes();
        let step = self.size / side as f32;
        let origin = self.center - ax * (self.size * 0.5) - ay * (self.size * 0.5);
        for row in 0..side {
            let line = origin + ay * ((row as f32 + 0.5) * step);
            for col in 0..side {
                let p = line + ax * ((col as f32 + 0.5) * step);
                let rgb = frame.sample(p.x, p.y);
                out.extend(rgb.map(|c| low + c * k));
            }
        }
        out
    }

    /// The square around `points` in the frame turned by `angle`, grown by
    /// `scale` after a shift along its own axes (fractions of its width and
    /// height): RectTransformationCalculator with square_long.
    pub fn around(points: impl IntoIterator<Item = Vec2>, angle: f32, scale: f32, shift: Vec2) -> Option<Self> {
        let (s, c) = angle.sin_cos();
        let (ax, ay) = (Vec2::new(c, s), Vec2::new(-s, c));
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in points {
            let local = Vec2::new(p.dot(ax), p.dot(ay));
            lo = lo.min(local);
            hi = hi.max(local);
        }
        if lo.x > hi.x {
            return None;
        }
        let (mid, extent) = ((lo + hi) * 0.5, hi - lo);
        let center = ax * mid.x + ay * mid.y;
        Self::from_box(center, extent, angle, scale, shift)
    }

    /// A box (centre, width and height in its own axes) shifted, squared on
    /// its longer side and scaled, as RectTransformationCalculator does.
    pub fn from_box(center: Vec2, extent: Vec2, angle: f32, scale: f32, shift: Vec2) -> Option<Self> {
        let (s, c) = angle.sin_cos();
        let (ax, ay) = (Vec2::new(c, s), Vec2::new(-s, c));
        let center = center + ax * (extent.x * shift.x) + ay * (extent.y * shift.y);
        let size = extent.max_element() * scale;
        (size.is_finite() && size > 1.0 && center.is_finite()).then_some(Self { center, size, angle })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_line_needs_no_turn_and_a_falling_one_turns_clockwise() {
        assert!(rotation(Vec2::ZERO, Vec2::new(1.0, 0.0), 0.0).abs() < 1e-6);
        // y points down: b lower than a, to the right
        assert!(rotation(Vec2::ZERO, Vec2::new(1.0, 1.0), 0.0) > 0.7);
        // MediaPipe's pose and hands want their line pointing up (90°)
        assert!(rotation(Vec2::ZERO, Vec2::new(0.0, -1.0), std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn crop_corners_map_back_to_the_picture() {
        let roi = Roi {
            center: Vec2::new(100.0, 50.0),
            size: 40.0,
            angle: std::f32::consts::FRAC_PI_2,
        };
        // turned a quarter clockwise: the crop's top left is the region's top right
        let p = roi.to_image(0.0, 0.0);
        assert!((p - Vec2::new(120.0, 30.0)).length() < 1e-4, "{p}");
        assert!((roi.to_image(0.5, 0.5) - roi.center).length() < 1e-4);
    }

    #[test]
    fn a_shift_moves_along_the_turned_axes() {
        let roi = Roi::from_box(Vec2::ZERO, Vec2::new(10.0, 20.0), 0.0, 2.0, Vec2::new(0.0, -0.5)).expect("roi");
        assert_eq!(roi.center, Vec2::new(0.0, -10.0));
        assert_eq!(roi.size, 40.0);
    }
}
