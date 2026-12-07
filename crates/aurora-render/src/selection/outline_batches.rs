//! Project each transparent prim's conservative sphere and share an outline
//! mask channel between prims whose screen footprints stay disjoint.

use crate::OutlinePrim;
use glam::{Mat4, Vec2, Vec4};

pub(crate) struct Batch {
    /// Indices into OutlinePrims::prims, each referring to all faces of a prim.
    pub prims: Vec<usize>,
    /// Top-left pixel, width and height, including room for the outline filter.
    pub scissor: [u32; 4],
}

/// One word per row, regardless of render resolution. A touched tile is
/// reserved in full. Only the screen grid is bounded; overlapping prims can
/// open as many batches as needed.
const TILES: usize = u64::BITS as usize;
const PADDING: f32 = 4.0; // 3 physical pixels of outline plus rasterization/jitter

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rect {
    min: [u32; 2],
    max: [u32; 2], // exclusive
}

impl Rect {
    fn scissor(self) -> [u32; 4] {
        [self.min[0], self.min[1], self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }

    fn union(&mut self, other: Self) {
        for axis in 0..2 {
            self.min[axis] = self.min[axis].min(other.min[axis]);
            self.max[axis] = self.max[axis].max(other.max[axis]);
        }
    }
}

struct Projection {
    vp: Mat4,
    /// Length of the three spatial coefficients of each clip coordinate.
    row_lengths: Vec4,
    screen: Rect,
    curvature: [f32; 4],
}

impl Projection {
    fn new(vp: Mat4, size: [u32; 2], curvature: [f32; 4]) -> Self {
        Self {
            vp,
            row_lengths: Vec4::from_array(std::array::from_fn(|i| vp.row(i).truncate().length())),
            screen: Rect { min: [0; 2], max: size },
            curvature,
        }
    }

    fn footprint(&self, sphere: [f32; 4]) -> Option<Rect> {
        let [x, y, z, radius] = sphere;
        if radius <= 0.0 || !radius.is_finite() {
            return Some(self.screen);
        }
        let mut position = Vec4::new(x, y, z, 1.0);
        let mut extent = self.row_lengths * radius;
        let [cx, cy, bend, _] = self.curvature;
        if bend != 0.0 {
            let offset = Vec2::new(x - cx, y - cy);
            position.z -= bend * offset.length_squared();
            // | |offset + d|² - |offset|² | <= 2 |offset| r + r².
            // Only world Z moves, so project its extra reach on each clip axis.
            let vertical = bend.abs() * radius * (2.0 * offset.length() + radius);
            extent += self.vp.z_axis.abs() * vertical;
        }
        let center = self.vp * position;
        if !center.is_finite() || !extent.is_finite() {
            return Some(self.screen);
        }
        let near_w = center.w - extent.w;
        let far_w = center.w + extent.w;
        if far_w < 0.0 {
            return None;
        }
        if near_w <= f32::EPSILON * far_w.max(1.0) {
            // Includes the eye, or crosses the plane of the eye. Projecting
            // only the front corners here would underestimate the footprint.
            return Some(self.screen);
        }
        // Bound each homogeneous numerator and w independently, then divide
        // by the endpoint that widens the interval. This also covers tilted
        // perspective projections and the HUD's orthographic projection.
        let limits = |coordinate: f32, delta: f32| {
            let (lo, hi) = (coordinate - delta, coordinate + delta);
            (
                lo / if lo < 0.0 { near_w } else { far_w },
                hi / if hi > 0.0 { near_w } else { far_w },
            )
        };
        let (left, right) = limits(center.x, extent.x);
        let (bottom, top) = limits(center.y, extent.y);
        let pixels = |ndc: f32, axis: usize| (ndc * 0.5 + 0.5) * self.screen.max[axis] as f32;
        let bound = |v: f32, axis: usize| v.clamp(0.0, self.screen.max[axis] as f32) as u32;
        let min = [
            bound(pixels(left, 0).floor() - PADDING, 0),
            bound(pixels(-top, 1).floor() - PADDING, 1),
        ];
        let max = [
            bound(pixels(right, 0).ceil() + PADDING, 0),
            bound(pixels(-bottom, 1).ceil() + PADDING, 1),
        ];
        (min[0] < max[0] && min[1] < max[1]).then_some(Rect { min, max })
    }
}

struct Occupied {
    /// Screen tiles occupied in each row of this batch.
    rows: [u64; TILES],
    roi: Rect,
    prims: Vec<usize>,
}

/// Pack in selection order. The first free batch for the center tile is a
/// lower bound for fitting the whole rectangle. Remember it so a pile of
/// prims at the same spot does not scan all earlier batches each time.
pub(crate) fn pack(prims: &[OutlinePrim], view_proj: Mat4, size: [u32; 2], curvature: [f32; 4]) -> Vec<Batch> {
    if prims.is_empty() || size.contains(&0) {
        return Vec::new();
    }
    let projection = Projection::new(view_proj, size, curvature);
    let tile = size.map(|s| s.div_ceil(TILES as u32));
    let mut first_free = [[0usize; TILES]; TILES];
    let mut occupied: Vec<Occupied> = Vec::new();
    let mut batches = Vec::new();
    for (i, prim) in prims.iter().enumerate() {
        let Some(rect) = projection.footprint(prim.bounds) else { continue };
        if rect == projection.screen {
            // A full-screen prim always needs a channel of its own. Leave it
            // out of the packing search for every subsequent prim.
            batches.push(Batch {
                prims: vec![i],
                scissor: rect.scissor(),
            });
            continue;
        }
        let [left, top] = std::array::from_fn(|a| (rect.min[a] / tile[a]) as usize);
        let [right, bottom] = std::array::from_fn(|a| ((rect.max[a] - 1) / tile[a]) as usize);
        let columns = (u64::MAX << left) & (u64::MAX >> (TILES - 1 - right));
        let center_x = (left + right) / 2;
        let center_y = (top + bottom) / 2;
        let center_bit = 1u64 << center_x;
        let start = &mut first_free[center_y][center_x];
        while *start < occupied.len() && occupied[*start].rows[center_y] & center_bit != 0 {
            *start += 1;
        }
        let index = (*start..occupied.len())
            .find(|&n| occupied[n].rows[top..=bottom].iter().all(|row| row & columns == 0))
            .unwrap_or(occupied.len());
        if index == occupied.len() {
            occupied.push(Occupied {
                rows: [0; TILES],
                roi: rect,
                prims: Vec::new(),
            });
        }
        let batch = &mut occupied[index];
        for row in &mut batch.rows[top..=bottom] {
            *row |= columns;
        }
        batch.roi.union(rect);
        batch.prims.push(i);
    }
    batches.extend(occupied.into_iter().map(|b| Batch {
        prims: b.prims,
        scissor: b.roi.scissor(),
    }));
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn prim(bounds: [f32; 4]) -> OutlinePrim {
        OutlinePrim {
            bounds,
            root: true,
            draws: 0..1,
        }
    }

    #[test]
    fn projection_pads_pixel_bounds_and_clips_at_the_viewport() {
        let p = Projection::new(Mat4::IDENTITY, [128, 128], [0.0; 4]);
        assert_eq!(p.footprint([-0.5, 0.25, 0.0, 0.125]).unwrap().scissor(), [20, 36, 24, 24]);
        assert_eq!(p.footprint([-1.0, 1.0, 0.0, 0.125]).unwrap().scissor(), [0, 0, 12, 12]);
        assert_eq!(p.footprint([2.0, 0.0, 0.0, 0.125]), None);
        assert_eq!(p.footprint([0.0, 0.0, 0.0, 0.0]), Some(p.screen));
        assert_eq!(p.footprint([f32::NAN, 1.0, 0.0, 1.0]), Some(p.screen));
    }

    #[test]
    fn perspective_eye_and_projected_surfaces_in_world_and_hud_space() {
        use std::f32::consts::{FRAC_PI_2, TAU};

        let size = [512, 256];
        let perspective = glam::camera::rh::proj::directx::perspective_infinite_reverse(FRAC_PI_2, 2.0, 0.01);
        let p = Projection::new(perspective, size, [0.0; 4]);
        assert_eq!(p.footprint([0.0, 0.0, -0.1, 0.5]), Some(p.screen));
        assert_eq!(p.footprint([0.0, 0.0, 1.0, 0.3]), None);
        let hud = crate::HudView::new(size, 0.75, -16.0, 24.0).matrix();
        let forward = glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, -4.0, 1.0), Vec3::ZERO, Vec3::Z);
        for (vp, center, r, curvature) in [
            (perspective, Vec3::new(0.8, 0.4, -2.0), 0.35, [0.0; 4]),
            (perspective * forward, Vec3::new(0.4, -0.5, 0.1), 0.35, [-1.0, 1.0, 0.17, 0.0]),
            (hud, Vec3::new(2.0, 0.25, 0.1), 0.08, [0.0; 4]),
        ] {
            let p = Projection::new(vp, size, curvature);
            let bounds = p.footprint([center.x, center.y, center.z, r]).unwrap();
            assert_ne!(bounds, p.screen);
            for latitude in -6..=6 {
                let (s, c) = (latitude as f32 * FRAC_PI_2 / 6.0).sin_cos();
                for longitude in 0..24 {
                    let (sy, cx) = (longitude as f32 * TAU / 24.0).sin_cos();
                    let mut point = center + Vec3::new(cx * c, sy * c, s) * r;
                    let d = point.truncate() - Vec2::new(curvature[0], curvature[1]);
                    point.z -= d.length_squared() * curvature[2];
                    let clip = vp * point.extend(1.0);
                    let x = (0.5 + 0.5 * clip.x / clip.w) * size[0] as f32;
                    let y = (0.5 - 0.5 * clip.y / clip.w) * size[1] as f32;
                    assert!((bounds.min[0] as f32..bounds.max[0] as f32).contains(&x), "{x}: {bounds:?}");
                    assert!((bounds.min[1] as f32..bounds.max[1] as f32).contains(&y), "{y}: {bounds:?}");
                }
            }
        }
    }

    #[test]
    fn overlapping_prims_get_unlimited_batches_and_disjoint_prims_reuse_the_first() {
        let mut prims: Vec<_> = (0..83).map(|_| prim([-0.6, 0.5, 0.0, 0.05])).collect();
        prims.extend([prim([0.65, 0.6, 0.0, 0.03]), prim([0.7, -0.7, 0.0, 0.04])]);
        let batches = pack(&prims, Mat4::IDENTITY, [256, 256], [0.0; 4]);
        assert_eq!(batches.len(), 83);
        assert_eq!(batches[0].prims, [0, 83, 84]);
        for (index, batch) in batches.iter().enumerate().skip(1) {
            assert_eq!(batch.prims, [index]);
            assert!(batch.scissor[2] < batches[0].scissor[2] && batch.scissor[3] < batches[0].scissor[3]);
        }
    }

    #[test]
    fn padded_near_neighbors_and_fullscreen_fallback_are_exclusive() {
        let prims = [
            prim([0.0, 0.0, 0.0, 0.01]),
            prim([0.05, 0.0, 0.0, 0.01]),
            prim([9.0, 8.0, 0.0, 0.0]),
            prim([0.8, 0.6, 0.0, 0.01]),
            prim([-5.0, 0.0, 0.0, 0.01]),
        ];
        let batches = pack(&prims, Mat4::IDENTITY, [128, 128], [0.0; 4]);
        assert_eq!(batches.len(), 3);
        assert!(batches.iter().any(|b| b.prims == [2] && b.scissor == [0, 0, 128, 128]));
        assert!(batches.iter().any(|b| b.prims == [0, 3]));
        assert!(batches.iter().any(|b| b.prims == [1]));
    }
}
