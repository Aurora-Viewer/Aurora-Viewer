//! The SSD detectors' anchors and their decoding, as MediaPipe's
//! SsdAnchorsCalculator and TensorsToDetectionsCalculator do for the face
//! (BlazeFace short range) and palm detectors: fixed anchor sizes, one
//! aspect ratio plus the interpolated one, so only the centres matter.

use glam::Vec2;

/// The anchors' centres (fractions of the input) for strides grouped as
/// MediaPipe groups equal consecutive strides.
pub fn centers(input: usize, strides: &[usize]) -> Vec<Vec2> {
    let mut out = Vec::new();
    let mut layer = 0;
    while layer < strides.len() {
        let stride = strides[layer];
        let mut count = 0;
        while layer < strides.len() && strides[layer] == stride {
            // aspect ratio 1.0, then the interpolated scale
            count += 2;
            layer += 1;
        }
        let cells = input.div_ceil(stride);
        for y in 0..cells {
            for x in 0..cells {
                let c = Vec2::new((x as f32 + 0.5) / cells as f32, (y as f32 + 0.5) / cells as f32);
                out.extend(std::iter::repeat_n(c, count));
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct Detection {
    pub score: f32,
    /// Box centre and size, fractions of the detector's input.
    pub center: Vec2,
    pub extent: Vec2,
    pub keypoints: Vec<Vec2>,
}

/// The boxes scoring over `threshold`, merged by weighted non-maximum
/// suppression (overlap 0.3, as both graphs set it).
pub fn decode(boxes: &[f32], scores: &[f32], anchors: &[Vec2], keypoints: usize, input: f32, threshold: f32) -> Vec<Detection> {
    let values = 4 + keypoints * 2;
    let mut found: Vec<Detection> = anchors
        .iter()
        .enumerate()
        .filter_map(|(i, anchor)| {
            let score = crate::sigmoid(*scores.get(i)?);
            if score < threshold {
                return None;
            }
            let raw = boxes.get(i * values..(i + 1) * values)?;
            let center = Vec2::new(raw[0], raw[1]) / input + *anchor;
            let extent = Vec2::new(raw[2], raw[3]) / input;
            let keypoints = (0..keypoints)
                .map(|k| Vec2::new(raw[4 + k * 2], raw[5 + k * 2]) / input + *anchor)
                .collect();
            Some(Detection {
                score,
                center,
                extent,
                keypoints,
            })
        })
        .collect();
    // A box with no area, or with a non-finite value, overlaps nothing, not even
    // itself: it would never leave the list below.
    found.retain(|d| d.center.is_finite() && d.extent.is_finite() && d.extent.x > 0.0 && d.extent.y > 0.0);
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut merged = Vec::new();
    while !found.is_empty() {
        let best = found.remove(0);
        let (mut same, rest): (Vec<_>, Vec<_>) = found.into_iter().partition(|d| overlap(&best, d) > 0.3);
        same.insert(0, best.clone());
        found = rest;
        let total: f32 = same.iter().map(|d| d.score).sum();
        let mut out = best.clone();
        out.center = same.iter().map(|d| d.center * d.score).sum::<Vec2>() / total;
        out.extent = same.iter().map(|d| d.extent * d.score).sum::<Vec2>() / total;
        for (k, p) in out.keypoints.iter_mut().enumerate() {
            *p = same.iter().map(|d| d.keypoints[k] * d.score).sum::<Vec2>() / total;
        }
        merged.push(out);
    }
    merged
}

fn overlap(a: &Detection, b: &Detection) -> f32 {
    let (a0, a1) = (a.center - a.extent * 0.5, a.center + a.extent * 0.5);
    let (b0, b1) = (b.center - b.extent * 0.5, b.center + b.extent * 0.5);
    let inter = (a1.min(b1) - a0.max(b0)).max(Vec2::ZERO);
    let i = inter.x * inter.y;
    let u = a.extent.x * a.extent.y + b.extent.x * b.extent.y - i;
    if u > 0.0 { i / u } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_face_and_palm_detectors_have_their_anchor_counts() {
        assert_eq!(centers(128, &[8, 16, 16, 16]).len(), 896);
        assert_eq!(centers(192, &[8, 16, 16, 16]).len(), 2016);
        assert_eq!(centers(128, &[8, 16, 16, 16])[0], Vec2::splat(0.5 / 16.0));
    }

    #[test]
    fn overlapping_boxes_merge_into_one() {
        let anchors = [Vec2::splat(0.5), Vec2::splat(0.5), Vec2::splat(0.1)];
        let boxes = [0.0, 0.0, 10.0, 10.0, 1.0, 0.0, 10.0, 10.0, 0.0, 0.0, 10.0, 10.0];
        let found = decode(&boxes, &[5.0, 5.0, -5.0], &anchors, 0, 100.0, 0.5);
        assert_eq!(found.len(), 1);
        assert!((found[0].center.x - 0.505).abs() < 1e-4);
    }

    #[test]
    fn a_box_with_no_area_is_dropped_instead_of_looping() {
        let anchors = [Vec2::splat(0.5), Vec2::splat(0.5), Vec2::splat(0.2)];
        let boxes = [0.0, 0.0, 0.0, 10.0, 0.0, 0.0, f32::NAN, 10.0, 0.0, 0.0, 10.0, 10.0];
        let found = decode(&boxes, &[5.0, 5.0, 5.0], &anchors, 0, 100.0, 0.5);
        assert_eq!(found.len(), 1);
        assert!((found[0].center.x - 0.2).abs() < 1e-4);
    }
}
